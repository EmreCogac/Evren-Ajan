//! The client for one other provider the user chose ("Açık Mod"). It exists
//! only in a build with `open-providers` and needs an [`OpenMode`] proof.
//!
//! The EVREN client and its allowlist are not touched by anything here.

use std::fmt;

use reqwest::{Client, Url, redirect};

use super::{
    HeaderMap, HttpError, HttpResponse, Method, add_stored_credentials, client_builder, dispatch,
};
use crate::config::{NetworkConfig, OpenMode, ProxyCredentials};

/// Names that only mean something on this computer or the local network.
const LOCAL_SUFFIXES: [&str; 8] = [
    ".localhost",
    ".local",
    ".localdomain",
    ".internal",
    ".intranet",
    ".lan",
    ".home",
    ".arpa",
];
/// An EVREN key must never leave through this client.
const EVREN_KEY_PREFIXES: [&str; 2] = ["evren_llm_", "evren_plt_"];

/// A provider's address as the user typed it, checked: `https`, a public host
/// name, no user info, query or fragment. Debug shows nothing.
#[derive(Clone)]
pub struct ProviderAddress {
    base: Url,
}

impl ProviderAddress {
    pub fn parse(text: &str) -> Result<Self, HttpError> {
        let url = Url::parse(text).map_err(|_| HttpError::DestinationDenied)?;
        // `domain` is `None` for an IP address, in whatever form it was typed.
        let public = url.domain().is_some_and(|name| {
            name.contains('.')
                && !name.ends_with('.')
                && !LOCAL_SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
        });
        if url.scheme() == "https"
            && public
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
        {
            Ok(Self { base: url })
        } else {
            Err(HttpError::DestinationDenied)
        }
    }

    /// The full address of `path` below this one.
    pub fn join(&self, path: &str) -> String {
        format!(
            "{}/{}",
            self.base.as_str().trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    }

    /// Exactly this scheme, host and port.
    fn allows(&self, url: &Url) -> bool {
        url.scheme() == self.base.scheme()
            && url.host_str() == self.base.host_str()
            && url.port_or_known_default() == self.base.port_or_known_default()
            && url.username().is_empty()
            && url.password().is_none()
    }
}

impl fmt::Debug for ProviderAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProviderAddress(<redacted>)")
    }
}

/// A client that can reach one [`ProviderAddress`] and nothing else. It
/// follows no redirect and applies the machine's proxy and certificate
/// settings as the EVREN client does.
#[derive(Clone)]
pub struct OpenHttpClient {
    client: Client,
    address: ProviderAddress,
}

impl OpenHttpClient {
    /// `load` gives the saved proxy credentials and is called only for an
    /// `https://` proxy.
    pub fn new(
        _proof: OpenMode,
        address: ProviderAddress,
        load: impl FnOnce() -> Option<ProxyCredentials>,
    ) -> Result<Self, HttpError> {
        let network = add_stored_credentials(NetworkConfig::load(), load)?;
        Self::from_network(&network, address)
    }

    fn from_network(network: &NetworkConfig, address: ProviderAddress) -> Result<Self, HttpError> {
        let client = client_builder(network)?
            .redirect(no_redirects())
            .build()
            .map_err(|_| HttpError::ClientSetup)?;
        Ok(Self { client, address })
    }

    /// For mock servers in tests: plain HTTP to a loopback address, no proxy.
    #[cfg(any(test, feature = "test-util"))]
    pub fn for_loopback(_proof: OpenMode, address: &str) -> Result<Self, HttpError> {
        let base = Url::parse(address).map_err(|_| HttpError::DestinationDenied)?;
        if base.scheme() != "http" || !matches!(base.host_str(), Some("127.0.0.1" | "[::1]")) {
            return Err(HttpError::DestinationDenied);
        }
        let client = Client::builder()
            .no_proxy()
            .redirect(no_redirects())
            .build()
            .map_err(|_| HttpError::ClientSetup)?;
        Ok(Self {
            client,
            address: ProviderAddress { base },
        })
    }

    pub fn address(&self) -> &ProviderAddress {
        &self.address
    }

    /// Checks the destination and refuses EVREN keys before anything is sent.
    pub async fn send(
        &self,
        method: Method,
        url: &str,
        headers: HeaderMap,
        body: Option<Vec<u8>>,
    ) -> Result<HttpResponse, HttpError> {
        let url = Url::parse(url).map_err(|_| HttpError::DestinationDenied)?;
        if !self.address.allows(&url) {
            return Err(HttpError::DestinationDenied);
        }
        if holds_evren_key(url.as_str().as_bytes())
            || headers
                .values()
                .any(|value| holds_evren_key(value.as_bytes()))
        {
            return Err(HttpError::RequestDenied);
        }
        dispatch(&self.client, method, url, headers, body).await
    }
}

fn no_redirects() -> redirect::Policy {
    redirect::Policy::custom(|attempt| attempt.error(HttpError::RedirectDenied))
}

fn holds_evren_key(bytes: &[u8]) -> bool {
    let lower = bytes.to_ascii_lowercase();
    EVREN_KEY_PREFIXES.iter().any(|prefix| {
        lower
            .windows(prefix.len())
            .any(|window| window == prefix.as_bytes())
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;
    use crate::{
        config::PolicyConfig,
        http::{
            header,
            tests::{credentials, proxy_network, tls_proxy},
        },
        trusted_file::tests::Fixture,
    };

    fn address(text: &str) -> ProviderAddress {
        ProviderAddress::parse(text).unwrap()
    }

    fn proof() -> OpenMode {
        PolicyConfig::open_for_tests(false).open_mode().unwrap()
    }

    async fn get(client: &OpenHttpClient, url: &str) -> Option<HttpError> {
        client
            .send(Method::GET, url, HeaderMap::new(), None)
            .await
            .err()
    }

    async fn untouched(listener: &TcpListener) {
        let contacted = tokio::time::timeout(Duration::from_millis(200), listener.accept()).await;
        assert!(contacted.is_err(), "something was sent");
    }

    #[test]
    fn secure_mode_and_a_lock_give_no_proof() {
        for config in [
            PolicyConfig::for_tests(None, false),
            PolicyConfig::unusable_for_tests(),
            PolicyConfig::open_for_tests(true),
            PolicyConfig::from_toml("mode = 'open'"),
        ] {
            assert!(config.open_mode().is_none(), "{config:?}");
        }
    }

    #[test]
    fn only_a_public_https_name_is_an_address() {
        for good in [
            "https://provider.example",
            "https://provider.example:8443/v1/",
            "HTTPS://Api.Provider.Example/v1",
        ] {
            assert!(ProviderAddress::parse(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "provider.example",
            "http://provider.example",
            "ftp://provider.example",
            "https://user@provider.example",
            "https://user:pw@provider.example",
            "https://provider.example/v1?key=x",
            "https://provider.example/#x",
            "https://127.0.0.1",
            "https://10.0.0.5/v1",
            "https://192.168.1.1",
            "https://8.8.8.8",
            "https://2130706433",
            "https://0x7f.1",
            "https://[::1]",
            "https://[fd00::1]",
            "https://localhost",
            "https://LOCALHOST:8080",
            "https://localhost.",
            "https://a.localhost",
            "https://printer.local",
            "https://intranet",
            "https://db.internal",
            "https://router.home.arpa",
            "https://nas.lan",
            "https://provider.example.",
        ] {
            assert!(ProviderAddress::parse(bad).is_err(), "{bad}");
        }
        let shown = format!("{:?}", address("https://provider.example/secret-path"));
        assert!(!shown.contains("provider") && !shown.contains("secret-path"));
        assert_eq!(
            address("https://provider.example/v1/").join("/chat"),
            "https://provider.example/v1/chat"
        );
    }

    #[tokio::test]
    async fn everything_but_the_one_origin_is_refused_before_anything_is_sent() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let network = proxy_network(listener.local_addr().unwrap().port());
        let client =
            OpenHttpClient::from_network(&network, address("https://provider.example/v1")).unwrap();

        for url in [
            "http://provider.example/v1",
            "https://other.example/v1",
            "https://sub.provider.example/v1",
            "https://provider.example:8443/v1",
            "https://user:pw@provider.example/v1",
            "https://127.0.0.1/v1",
            "https://localhost/v1",
            "https://evren-llmapi.ssyz.org.tr/v1",
        ] {
            assert_eq!(
                get(&client, url).await,
                Some(HttpError::DestinationDenied),
                "{url}"
            );
        }
        let url = client.address().join("models");
        for (name, value) in [
            (header::AUTHORIZATION, "Bearer evren_llm_abc"),
            (
                header::HeaderName::from_static("x-api-key"),
                "EVREN_PLT_abc",
            ),
            (header::HOST, "other.example"),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(name, value.parse().unwrap());
            let refused = client.send(Method::GET, &url, headers, None).await.err();
            assert_eq!(refused, Some(HttpError::RequestDenied), "{value}");
        }
        assert_eq!(
            get(&client, &format!("{url}?k=evren_llm_abc")).await,
            Some(HttpError::RequestDenied)
        );
        untouched(&listener).await;
    }

    #[tokio::test]
    async fn the_machine_proxy_and_roots_apply_and_a_redirect_is_refused() {
        // Also a redirect that stays on the same origin.
        for location in ["https://other.invalid/", "https://provider.example/next"] {
            let answer = format!(
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let fixture = Fixture::new("open-redirect");
            let (network, seen) = tls_proxy(&fixture, answer.leak()).await;
            let network = add_stored_credentials(Ok(network), || Some(credentials())).unwrap();
            let client =
                OpenHttpClient::from_network(&network, address("https://provider.example"))
                    .unwrap();

            assert_eq!(
                get(&client, &client.address().join("start")).await,
                Some(HttpError::RedirectDenied)
            );
            let seen = seen.await.unwrap();
            assert!(seen.connect.starts_with("CONNECT provider.example:443 "));
            assert!(seen.origin.unwrap().starts_with("GET /start "));
            assert_eq!(seen.connections, 1);
        }
    }

    #[tokio::test]
    async fn the_test_client_reaches_its_loopback_server_only() {
        for bad in [
            "http://provider.example",
            "http://10.0.0.1",
            "https://127.0.0.1",
        ] {
            assert!(OpenHttpClient::for_loopback(proof(), bad).is_err(), "{bad}");
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let other = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let elsewhere = format!("http://{}/", other.local_addr().unwrap());
        let client = OpenHttpClient::for_loopback(proof(), &base).unwrap();
        assert_eq!(
            get(&client, &elsewhere).await,
            Some(HttpError::DestinationDenied)
        );
        let answer = format!(
            "HTTP/1.1 302 Found\r\nLocation: {elsewhere}\r\nContent-Length: 0\r\n\
             Connection: close\r\n\r\n"
        );
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = [0u8; 1024];
            let _ = stream.read(&mut buffer).await;
            let _ = stream.write_all(answer.as_bytes()).await;
        });
        assert_eq!(
            get(&client, &client.address().join("x")).await,
            Some(HttpError::RedirectDenied)
        );
        untouched(&other).await;
    }
}
