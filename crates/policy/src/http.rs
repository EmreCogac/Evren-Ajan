//! Keep outbound HTTP within the EVREN HTTPS origin.

use std::time::Duration;

use bytes::Bytes;
use reqwest::{Certificate, Client, ClientBuilder, Proxy, Response, Url, redirect};
use thiserror::Error;

use crate::config::{AdminPolicyError, CaFile, NetworkConfig, ProxyCredentials};

#[cfg(feature = "open-providers")]
pub mod open;

pub use reqwest::{
    Method, StatusCode,
    header::{self, HeaderMap},
};

const EVREN_HOST: &str = "evren-llmapi.ssyz.org.tr";
const MAX_REDIRECTS: usize = 10;
const READ_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_CA_FILE_BYTES: u64 = 1 << 20;
const MAX_CA_CERTIFICATES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum HttpError {
    #[error("Güvenlik kuralı bu adrese bağlantıya izin vermiyor.")]
    DestinationDenied,
    #[error("Güvenlik kuralı bu isteğe izin vermiyor.")]
    RequestDenied,
    #[error("HTTP yönlendirmesi durduruldu.")]
    RedirectDenied,
    #[error("Güvenli bağlantı hazırlanamadı. BT birimine bildir.")]
    ClientSetup,
    #[error(
        "EVREN'e erişilemiyor. Anahtarını kontrol et veya bağlantıyı test et. Sorun sürerse BT birimine veya amirine bildir."
    )]
    Connection,
    #[error("EVREN yanıtı okunamadı.")]
    ResponseRead,
    #[error(
        "Vekil sunucu (proxy) kullanıcı adı ve parola istiyor. Proxy kullanıcı adını ve parolasını gir veya BT birimine sor."
    )]
    ProxyAuthRequired,
}

/// The checked HTTP client. At this stage both operating modes use the EVREN origin.
///
/// Destinations are checked before any connection, so the allowlist applies
/// the same way with or without an explicit corporate proxy.
#[derive(Clone)]
pub struct PolicyHttpClient {
    client: Client,
}

impl PolicyHttpClient {
    /// The default client: it applies the machine-wide proxy and certificate
    /// settings. Without a policy file that is a direct connection with the
    /// built-in trusted roots. An unreadable or invalid policy yields no client,
    /// so nothing connects when the settings cannot be trusted.
    pub fn new() -> Result<Self, HttpError> {
        Self::from_loaded_network(NetworkConfig::load())
    }

    /// Like [`PolicyHttpClient::new`], with proxy credentials obtained at run
    /// time (never read from `policy.toml`). The machine-wide policy is loaded
    /// and checked here, so there is no way to supply credentials with settings
    /// that skipped the policy. The credentials are refused unless the policy
    /// names an `https://` proxy.
    pub fn with_proxy_credentials(credentials: ProxyCredentials) -> Result<Self, HttpError> {
        Self::from_loaded_credentials(NetworkConfig::load(), credentials)
    }

    /// Like [`PolicyHttpClient::new`], adding the saved proxy credentials when
    /// the policy names an `https://` proxy. `load` is not called otherwise, so
    /// the credential store stays untouched and nothing can reach an `http://`
    /// proxy. `None` (nothing saved, or unreadable) connects without them.
    pub fn with_stored_proxy_credentials(
        load: impl FnOnce() -> Option<ProxyCredentials>,
    ) -> Result<Self, HttpError> {
        Self::from_loaded_stored(NetworkConfig::load(), load)
    }

    fn from_loaded_stored(
        network: Result<NetworkConfig, AdminPolicyError>,
        load: impl FnOnce() -> Option<ProxyCredentials>,
    ) -> Result<Self, HttpError> {
        Self::from_network(&add_stored_credentials(network, load)?)
    }

    fn from_loaded_credentials(
        network: Result<NetworkConfig, AdminPolicyError>,
        credentials: ProxyCredentials,
    ) -> Result<Self, HttpError> {
        Self::from_loaded_network(
            network.map(|network| network.with_proxy_credentials(credentials)),
        )
    }

    fn from_loaded_network(
        network: Result<NetworkConfig, AdminPolicyError>,
    ) -> Result<Self, HttpError> {
        let network = network.map_err(|_| HttpError::ClientSetup)?;
        Self::from_network(&network)
    }

    /// Route through the configured proxy and trust the configured extra roots.
    /// Certificate validation always stays on, and environment proxies are ignored.
    /// Proxy credentials are accepted only for an `https://` proxy, because an
    /// `http://` proxy would receive the Basic password unencrypted.
    ///
    /// Private on purpose: a caller-built [`NetworkConfig`] would skip the
    /// machine policy, so every public entry point loads it first.
    fn from_network(network: &NetworkConfig) -> Result<Self, HttpError> {
        let client = client_builder(network)?
            .redirect(redirect::Policy::custom(|attempt| {
                match check_redirect(attempt.url(), attempt.previous().len()) {
                    Ok(()) => attempt.follow(),
                    Err(error) => attempt.error(error),
                }
            }))
            .build()
            .map_err(|_| HttpError::ClientSetup)?;
        Ok(Self { client })
    }

    /// Validate the destination before building or sending a request.
    pub async fn send(
        &self,
        method: Method,
        url: &str,
        headers: HeaderMap,
        body: Option<Vec<u8>>,
    ) -> Result<HttpResponse, HttpError> {
        let url = Url::parse(url).map_err(|_| HttpError::DestinationDenied)?;
        check_destination(&url)?;
        dispatch(&self.client, method, url, headers, body).await
    }
}

/// The saved proxy credentials, added only for an `https://` proxy; `load` is
/// not called otherwise.
fn add_stored_credentials(
    network: Result<NetworkConfig, AdminPolicyError>,
    load: impl FnOnce() -> Option<ProxyCredentials>,
) -> Result<NetworkConfig, HttpError> {
    let mut network = network.map_err(|_| HttpError::ClientSetup)?;
    if network.has_https_proxy()
        && let Some(credentials) = load()
    {
        network = network.with_proxy_credentials(credentials);
    }
    Ok(network)
}

/// TLS, proxy and extra roots, the same for every destination. The caller
/// sets the redirect rule.
fn client_builder(network: &NetworkConfig) -> Result<ClientBuilder, HttpError> {
    let mut builder = Client::builder()
        .use_rustls_tls()
        .https_only(true)
        .no_proxy()
        .referer(false)
        .retry(reqwest::retry::never())
        .read_timeout(READ_TIMEOUT);

    match (network.proxy(), network.credentials()) {
        (Some(url), credentials) => {
            if credentials.is_some() && url.scheme() != "https" {
                return Err(HttpError::ClientSetup);
            }
            // Only HTTPS destinations pass the allowlist, so the proxy only tunnels.
            let mut proxy = Proxy::https(url.as_str()).map_err(|_| HttpError::ClientSetup)?;
            if let Some(credentials) = credentials {
                proxy = proxy.basic_auth(credentials.username(), credentials.password());
            }
            builder = builder.proxy(proxy);
        }
        (None, Some(_)) => return Err(HttpError::ClientSetup),
        (None, None) => {}
    }

    if let Some(ca_file) = network.ca_file() {
        for certificate in read_ca_certificates(ca_file)? {
            builder = builder.add_root_certificate(certificate);
        }
    }
    Ok(builder)
}

/// Sends a request whose destination the caller has already checked.
async fn dispatch(
    client: &Client,
    method: Method,
    url: Url,
    mut headers: HeaderMap,
    body: Option<Vec<u8>>,
) -> Result<HttpResponse, HttpError> {
    if method == Method::CONNECT || headers.contains_key(header::HOST) {
        return Err(HttpError::RequestDenied);
    }
    for name in [header::AUTHORIZATION.as_str(), "x-api-key"] {
        for (key, value) in &mut headers {
            if key == name {
                value.set_sensitive(true);
            }
        }
    }

    let mut request = client.request(method, url).headers(headers);
    if let Some(body) = body {
        request = request.body(body);
    }

    request
        .send()
        .await
        .map(|response| HttpResponse { response })
        .map_err(|error| {
            if error.is_redirect() {
                HttpError::RedirectDenied
            } else if refused_address(&error) {
                HttpError::DestinationDenied
            } else if proxy_wants_credentials(&error) {
                HttpError::ProxyAuthRequired
            } else {
                HttpError::Connection
            }
        })
}

/// An HTTP response with status, headers, and buffered or streamed body access.
pub struct HttpResponse {
    response: Response,
}

impl HttpResponse {
    pub fn status(&self) -> StatusCode {
        self.response.status()
    }

    pub fn headers(&self) -> &HeaderMap {
        self.response.headers()
    }

    pub async fn chunk(&mut self) -> Result<Option<Bytes>, HttpError> {
        self.response
            .chunk()
            .await
            .map_err(|_| HttpError::ResponseRead)
    }
}

/// Whether the proxy answered the tunnel request with `407`.
///
/// hyper-util has a typed `TunnelError::ProxyAuthRequired` for this but does
/// not export it, so its fixed text is the only signal. The text never contains
/// anything the proxy sent, and only errors from connecting are looked at. The
/// fake-proxy tests fail if a library update changes it.
fn proxy_wants_credentials(error: &reqwest::Error) -> bool {
    error.is_connect()
        && std::iter::successors(std::error::Error::source(error), |cause| cause.source())
            .any(|cause| cause.to_string() == "tunnel error: proxy authorization required")
}

/// Whether a resolver of ours refused the addresses of the destination.
fn refused_address(error: &reqwest::Error) -> bool {
    std::iter::successors(std::error::Error::source(error), |cause| cause.source())
        .any(|cause| cause.downcast_ref::<HttpError>() == Some(&HttpError::DestinationDenied))
}

/// Read a bounded PEM bundle from the administrator-owned file. Failures never carry
/// the path or file contents.
fn read_ca_certificates(ca_file: &CaFile) -> Result<Vec<Certificate>, HttpError> {
    let pem = ca_file
        .read(MAX_CA_FILE_BYTES)
        .map_err(|_| HttpError::ClientSetup)?;

    let certificates = Certificate::from_pem_bundle(&pem).map_err(|_| HttpError::ClientSetup)?;
    if certificates.is_empty() || certificates.len() > MAX_CA_CERTIFICATES {
        return Err(HttpError::ClientSetup);
    }
    Ok(certificates)
}

fn check_destination(url: &Url) -> Result<(), HttpError> {
    if url.scheme() == "https"
        && url.host_str() == Some(EVREN_HOST)
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
    {
        Ok(())
    } else {
        Err(HttpError::DestinationDenied)
    }
}

fn check_redirect(url: &Url, previous: usize) -> Result<(), HttpError> {
    check_destination(url)?;
    if previous > MAX_REDIRECTS {
        return Err(HttpError::RedirectDenied);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use std::fs;

    use crate::trusted_file::tests::Fixture;

    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    const START: &str = "https://evren-llmapi.ssyz.org.tr/v1/models";

    // Throwaway self-signed CA generated for these tests; its key was discarded.
    const TEST_CA_PEM: &str = "-----BEGIN CERTIFICATE-----
MIIBnDCCAUOgAwIBAgIUB42VEXHwOCZVZOm0BR2LdXJFpt8wCgYIKoZIzj0EAwIw
IzEhMB8GA1UEAwwYRXZyZW4gVGVzdCBDQSAobm90IHJlYWwpMCAXDTI2MTIwNjIw
MjczMFoYDzIxMjYxMTEyMjAyNzMwWjAjMSEwHwYDVQQDDBhFdnJlbiBUZXN0IENB
IChub3QgcmVhbCkwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAATqcu8p0gGkLM0v
mFOZ6GQzJvStBXZBu17Yc6Ch/0AgFcQN0qoDMoPtA3f/2sZsYNDimK3tyats6cVi
2lNTEYZTo1MwUTAdBgNVHQ4EFgQUQxxcSrHLJNd/uReFX+yHSei+AjYwHwYDVR0j
BBgwFoAUQxxcSrHLJNd/uReFX+yHSei+AjYwDwYDVR0TAQH/BAUwAwEB/zAKBggq
hkjOPQQDAgNHADBEAiBIwv0xPXN4S2FciFvGGs26tC9cx932ZYfMAYhaYGW08gIg
b+11z3ZfBqtA1SSJuKkIJJkGHjqEKZGWxMPfcAk//c4=
-----END CERTIFICATE-----
";

    fn parse_network(toml: &str) -> Result<NetworkConfig, AdminPolicyError> {
        let fixture = Fixture::new("http-parse");
        NetworkConfig::from_toml(toml, &fixture.trust)
    }

    /// A network setting whose extra root file holds `contents`, inside the
    /// fixture's administrator directory.
    fn ca_network(fixture: &Fixture, contents: &[u8]) -> NetworkConfig {
        let file = fixture.write("ca.pem", contents);
        NetworkConfig::from_toml(
            &format!("[network]\nca_file = '{}'", file.to_string_lossy()),
            &fixture.trust,
        )
        .unwrap()
    }

    /// A local stand-in for a corporate proxy. It records the first request head
    /// and refuses the tunnel, so nothing leaves this machine.
    async fn fake_proxy() -> (NetworkConfig, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let network = proxy_network(listener.local_addr().unwrap().port());
        let head = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut received = Vec::new();
            let mut buffer = [0u8; 1024];
            while !received.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).await.unwrap();
                if read == 0 {
                    break;
                }
                received.extend_from_slice(&buffer[..read]);
            }
            let _ = stream
                .write_all(
                    b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
            String::from_utf8_lossy(&received).into_owned()
        });
        (network, head)
    }

    pub(crate) fn proxy_network(port: u16) -> NetworkConfig {
        parse_network(&format!("[network]\nproxy = 'http://127.0.0.1:{port}'")).unwrap()
    }

    async fn get(client: &PolicyHttpClient, url: &str) -> Result<HttpResponse, HttpError> {
        client.send(Method::GET, url, HeaderMap::new(), None).await
    }

    #[tokio::test]
    async fn allowed_destination_is_tunnelled_through_the_configured_proxy_only() {
        let (network, head) = fake_proxy().await;
        let client = PolicyHttpClient::from_network(&network).unwrap();

        assert!(matches!(
            get(&client, START).await,
            Err(HttpError::Connection)
        ));
        let head = head.await.unwrap();
        assert!(
            head.starts_with("CONNECT evren-llmapi.ssyz.org.tr:443 HTTP/1.1\r\n"),
            "{head}"
        );
        assert!(!head.to_ascii_lowercase().contains("proxy-authorization"));
    }

    #[tokio::test]
    async fn allowlist_still_blocks_destinations_before_the_proxy_is_contacted() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let network = proxy_network(listener.local_addr().unwrap().port());
        let client = PolicyHttpClient::from_network(&network).unwrap();

        for address in [
            "https://example.com/",
            "http://evren-llmapi.ssyz.org.tr/v1/models",
            "https://evren-llmapi.ssyz.org.tr:8443/v1/models",
            "https://user:pw@evren-llmapi.ssyz.org.tr/v1/models",
            "https://sub.evren-llmapi.ssyz.org.tr/v1/models",
        ] {
            assert!(
                matches!(
                    get(&client, address).await,
                    Err(HttpError::DestinationDenied)
                ),
                "{address}"
            );
        }
        let contacted = tokio::time::timeout(Duration::from_millis(200), listener.accept()).await;
        assert!(contacted.is_err(), "the proxy was contacted");
    }

    pub(crate) fn credentials() -> ProxyCredentials {
        ProxyCredentials::new("user", "secret-pass")
    }

    #[tokio::test]
    async fn proxy_credentials_are_refused_for_a_plain_http_proxy_without_any_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let network = proxy_network(listener.local_addr().unwrap().port())
            .with_proxy_credentials(credentials());

        let error = PolicyHttpClient::from_network(&network).err().unwrap();
        assert_eq!(error, HttpError::ClientSetup);
        for output in [
            error.to_string(),
            format!("{error:?}"),
            format!("{network:?}"),
        ] {
            assert!(!output.contains("secret-pass"));
            assert!(!output.contains("127.0.0.1"));
        }
        let contacted = tokio::time::timeout(Duration::from_millis(200), listener.accept()).await;
        assert!(contacted.is_err(), "the proxy was contacted");
    }

    #[tokio::test]
    async fn proxy_credentials_for_an_https_proxy_never_travel_in_clear_text() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let network = parse_network(&format!("[network]\nproxy = 'https://127.0.0.1:{port}'"))
            .unwrap()
            .with_proxy_credentials(credentials());
        let client = PolicyHttpClient::from_network(&network).unwrap();
        let first_bytes = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = [0u8; 4096];
            let read = stream.read(&mut buffer).await.unwrap();
            buffer[..read].to_vec()
        });

        let error = get(&client, START).await.err().unwrap();
        assert_eq!(error, HttpError::Connection);
        let received = first_bytes.await.unwrap();
        // A TLS handshake record, not an HTTP CONNECT head.
        assert_eq!(received.first(), Some(&0x16));
        let text = String::from_utf8_lossy(&received).to_ascii_lowercase();
        assert!(!text.contains("connect") && !text.contains("proxy-authorization"));
        // base64("user:secret-pass")
        assert!(!text.contains("dxnlcjpzzwnyzxqtcgfzcw"));
        assert!(!format!("{error} {error:?} {network:?}").contains("secret-pass"));
    }

    /// base64("user:secret-pass")
    pub(crate) const BASIC: &str = "dXNlcjpzZWNyZXQtcGFzcw==";

    pub(crate) struct Seen {
        pub(crate) connect: String,
        pub(crate) origin: Option<String>,
        pub(crate) connections: usize,
    }

    pub(crate) async fn read_head(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> String {
        let mut received = Vec::new();
        let mut buffer = [0u8; 1024];
        while !received.windows(4).any(|window| window == b"\r\n\r\n") {
            match stream.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(read) => received.extend_from_slice(&buffer[..read]),
            }
        }
        String::from_utf8_lossy(&received).into_owned()
    }

    /// An `https://` proxy on this machine that demands `user:secret-pass`.
    /// Behind an accepted tunnel it also plays the EVREN origin, answering
    /// with `origin_answer`, so nothing leaves this machine.
    pub(crate) async fn tls_proxy(
        fixture: &Fixture,
        origin_answer: &'static str,
    ) -> (NetworkConfig, tokio::task::JoinHandle<Seen>) {
        use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
        use tokio_rustls::rustls::{ServerConfig, crypto::ring, pki_types::PrivatePkcs8KeyDer};

        let mut params = CertificateParams::new(Vec::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let ca = CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap();
        let key = KeyPair::generate().unwrap();
        let leaf = CertificateParams::new(vec![
            "127.0.0.1".to_owned(),
            EVREN_HOST.to_owned(),
            "provider.example".to_owned(),
        ])
        .unwrap()
        .signed_by(&key, &ca)
        .unwrap();
        let config = ServerConfig::builder_with_provider(ring::default_provider().into())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![leaf.der().clone()],
                PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
            )
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(config));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let file = fixture.write("ca.pem", ca.pem().as_bytes());
        let network = NetworkConfig::from_toml(
            &format!(
                "[network]\nproxy = 'https://127.0.0.1:{}'\nca_file = '{}'",
                listener.local_addr().unwrap().port(),
                file.to_string_lossy()
            ),
            &fixture.trust,
        )
        .unwrap();

        let seen = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut proxy = acceptor.accept(stream).await.unwrap();
            let connect = read_head(&mut proxy).await;
            let mut origin = None;
            if connect.contains(&format!("Basic {BASIC}\r\n")) {
                proxy
                    .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    .await
                    .unwrap();
                let mut tunnel = acceptor.accept(proxy).await.unwrap();
                origin = Some(read_head(&mut tunnel).await);
                tunnel.write_all(origin_answer.as_bytes()).await.unwrap();
                let _ = tunnel.shutdown().await;
            } else {
                proxy
                    .write_all(
                        b"HTTP/1.1 407 Proxy Authentication Required\r\n\
                          Proxy-Authenticate: Basic realm=\"corp\"\r\nContent-Length: 0\r\n\r\n",
                    )
                    .await
                    .unwrap();
                let _ = proxy.shutdown().await;
            }
            let mut connections = 1;
            while tokio::time::timeout(Duration::from_millis(200), listener.accept())
                .await
                .is_ok()
            {
                connections += 1;
            }
            Seen {
                connect,
                origin,
                connections,
            }
        });
        (network, seen)
    }

    pub(crate) const OK: &str =
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";

    #[tokio::test]
    async fn right_credentials_open_the_tunnel_and_never_reach_the_origin() {
        let fixture = Fixture::new("http-auth-ok");
        let (network, seen) = tls_proxy(&fixture, OK).await;
        let client =
            PolicyHttpClient::from_loaded_stored(Ok(network), || Some(credentials())).unwrap();

        let response = get(&client, START).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let seen = seen.await.unwrap();
        assert!(
            seen.connect
                .starts_with("CONNECT evren-llmapi.ssyz.org.tr:443 ")
        );
        let origin = seen.origin.unwrap().to_ascii_lowercase();
        assert!(origin.starts_with("get /v1/models "), "{origin}");
        assert!(!origin.contains("proxy-authorization"));
        assert!(!origin.contains(&BASIC.to_ascii_lowercase()));
    }

    #[tokio::test]
    async fn a_redirect_away_from_evren_is_refused_behind_an_authenticated_proxy() {
        let fixture = Fixture::new("http-auth-redirect");
        let (network, seen) = tls_proxy(
            &fixture,
            "HTTP/1.1 302 Found\r\nLocation: https://other.invalid/\r\n\
             Content-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await;
        let client =
            PolicyHttpClient::from_loaded_stored(Ok(network), || Some(credentials())).unwrap();

        assert_eq!(
            get(&client, START).await.err(),
            Some(HttpError::RedirectDenied)
        );
        assert_eq!(seen.await.unwrap().connections, 1);
    }

    #[tokio::test]
    async fn wrong_or_missing_credentials_are_their_own_error_without_secrets() {
        for sent in [
            Some(ProxyCredentials::new("user", "wrong-pass")),
            None::<ProxyCredentials>,
        ] {
            let fixture = Fixture::new("http-auth-refused");
            let (network, seen) = tls_proxy(&fixture, OK).await;
            let had_credentials = sent.is_some();
            let client = PolicyHttpClient::from_loaded_stored(Ok(network), || sent).unwrap();

            let error = get(&client, START).await.err().unwrap();
            assert_eq!(error, HttpError::ProxyAuthRequired);
            let shown = format!("{error} {error:?}");
            for secret in ["wrong-pass", "secret-pass", BASIC, "127.0.0.1", "corp"] {
                assert!(!shown.contains(secret), "{secret}");
            }
            assert!(shown.contains("BT birimine"));
            let seen = seen.await.unwrap();
            assert_eq!(
                seen.connect.contains("Proxy-Authorization"),
                had_credentials
            );
            assert!(seen.origin.is_none());
        }
    }

    /// Answers one plain-text CONNECT with `answer`.
    async fn plain_proxy(answer: &'static str) -> (NetworkConfig, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let network = proxy_network(listener.local_addr().unwrap().port());
        let head = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let head = read_head(&mut stream).await;
            stream.write_all(answer.as_bytes()).await.unwrap();
            head
        });
        (network, head)
    }

    #[tokio::test]
    async fn an_http_proxy_never_gets_the_stored_credentials() {
        let (network, head) =
            plain_proxy("HTTP/1.1 407 Proxy Authentication Required\r\n\r\n").await;
        let client = PolicyHttpClient::from_loaded_stored(Ok(network), || {
            panic!("the credential store must not be read for an http proxy")
        })
        .unwrap();

        assert_eq!(
            get(&client, START).await.err(),
            Some(HttpError::ProxyAuthRequired)
        );
        assert!(!head.await.unwrap().contains("Proxy-Authorization"));
    }

    #[tokio::test]
    async fn only_a_407_status_means_the_proxy_wants_credentials() {
        for answer in [
            "HTTP/1.1 502 proxy authorization required\r\n\r\n",
            "HTTP/1.1 403 Forbidden\r\n\r\n",
            "garbage proxy authorization required\r\n\r\n",
        ] {
            let (network, head) = plain_proxy(answer).await;
            let client = PolicyHttpClient::from_network(&network).unwrap();
            assert_eq!(
                get(&client, START).await.err(),
                Some(HttpError::Connection),
                "{answer}"
            );
            head.await.unwrap();
        }
    }

    #[test]
    fn the_store_is_read_only_for_an_https_proxy_and_an_empty_one_still_connects() {
        let direct = PolicyHttpClient::from_loaded_stored(Ok(NetworkConfig::default()), || {
            panic!("no proxy, no credentials")
        });
        assert!(direct.is_ok());
        let https = parse_network("[network]\nproxy = 'https://proxy.example:8443'").unwrap();
        let mut reads = 0;
        let client = PolicyHttpClient::from_loaded_stored(Ok(https), || {
            reads += 1;
            None
        });
        assert!(client.is_ok());
        assert_eq!(reads, 1);
        let refused =
            PolicyHttpClient::from_loaded_stored(Err(AdminPolicyError::Untrusted), || {
                panic!("an untrusted policy reads nothing")
            });
        assert_eq!(refused.err(), Some(HttpError::ClientSetup));
    }

    #[test]
    fn credentials_without_any_proxy_or_with_an_http_proxy_are_refused() {
        for network in [
            NetworkConfig::default().with_proxy_credentials(credentials()),
            proxy_network(3128).with_proxy_credentials(credentials()),
            parse_network("[network]\nproxy = 'http://proxy.example'")
                .unwrap()
                .with_proxy_credentials(credentials()),
        ] {
            assert!(matches!(
                PolicyHttpClient::from_network(&network),
                Err(HttpError::ClientSetup)
            ));
        }
        let https = parse_network("[network]\nproxy = 'https://proxy.example:8443'")
            .unwrap()
            .with_proxy_credentials(credentials());
        assert!(PolicyHttpClient::from_network(&https).is_ok());
    }

    #[test]
    fn the_default_client_refuses_to_start_when_the_machine_policy_cannot_be_trusted() {
        for error in [
            AdminPolicyError::Unreadable,
            AdminPolicyError::Invalid,
            AdminPolicyError::Untrusted,
        ] {
            let refused = PolicyHttpClient::from_loaded_network(Err(error));
            assert_eq!(refused.err(), Some(HttpError::ClientSetup));
        }
        let direct = PolicyHttpClient::from_loaded_network(Ok(NetworkConfig::default()));
        assert!(direct.is_ok());
        let fixture = Fixture::new("http-loaded");
        let network = ca_network(&fixture, TEST_CA_PEM.as_bytes());
        assert!(PolicyHttpClient::from_loaded_network(Ok(network)).is_ok());
    }

    #[test]
    fn credentials_always_pass_through_the_loaded_machine_policy() {
        for error in [
            AdminPolicyError::Unreadable,
            AdminPolicyError::Invalid,
            AdminPolicyError::Untrusted,
        ] {
            let refused = PolicyHttpClient::from_loaded_credentials(Err(error), credentials());
            assert_eq!(refused.err(), Some(HttpError::ClientSetup));
        }
        // No policy proxy, or a plain http one: nowhere safe to send the password.
        for network in [NetworkConfig::default(), proxy_network(3128)] {
            let refused = PolicyHttpClient::from_loaded_credentials(Ok(network), credentials());
            assert_eq!(refused.err(), Some(HttpError::ClientSetup));
        }
        let https = parse_network(
            "[network]
proxy = 'https://proxy.example:8443'",
        )
        .unwrap();
        assert!(PolicyHttpClient::from_loaded_credentials(Ok(https), credentials()).is_ok());
    }

    #[test]
    fn extra_root_certificates_are_loaded_from_a_pem_file() {
        let fixture = Fixture::new("http-valid");
        let network = ca_network(&fixture, TEST_CA_PEM.as_bytes());
        assert!(PolicyHttpClient::from_network(&network).is_ok());

        let bundle = format!("{TEST_CA_PEM}{TEST_CA_PEM}");
        let network = ca_network(&fixture, bundle.as_bytes());
        assert!(PolicyHttpClient::from_network(&network).is_ok());
    }

    #[test]
    fn a_certificate_file_that_cannot_be_trusted_is_never_used() {
        // A perfectly valid certificate, but not placed by an administrator.
        let Some(fixture) = Fixture::foreign_owner("http-foreign") else {
            return;
        };
        let network = ca_network(&fixture, TEST_CA_PEM.as_bytes());
        assert_eq!(
            PolicyHttpClient::from_network(&network).err(),
            Some(HttpError::ClientSetup)
        );
        assert_eq!(
            PolicyHttpClient::from_loaded_network(Ok(network)).err(),
            Some(HttpError::ClientSetup)
        );
    }

    #[test]
    fn a_certificate_file_that_is_swapped_after_loading_the_policy_is_checked_again() {
        let fixture = Fixture::new("http-swap");
        let network = ca_network(&fixture, TEST_CA_PEM.as_bytes());
        assert!(PolicyHttpClient::from_network(&network).is_ok());

        // The path is vetted again on every read, so a missing file is refused.
        fs::remove_file(fixture.admin().join("ca.pem")).unwrap();
        assert_eq!(
            PolicyHttpClient::from_network(&network).err(),
            Some(HttpError::ClientSetup)
        );
    }

    #[test]
    fn unusable_ca_files_fail_closed_without_leaking_the_path() {
        let too_large = vec![b'#'; (MAX_CA_FILE_BYTES + 1) as usize];
        let too_many = TEST_CA_PEM.repeat(MAX_CA_CERTIFICATES + 1);
        let cases: [(&str, &[u8]); 5] = [
            ("empty", b""),
            ("garbage", b"secret-marker is not a certificate"),
            ("truncated", &TEST_CA_PEM.as_bytes()[..120]),
            ("large", &too_large),
            ("many", too_many.as_bytes()),
        ];
        for (name, contents) in cases {
            let fixture = Fixture::new(name);
            let error = PolicyHttpClient::from_network(&ca_network(&fixture, contents))
                .err()
                .unwrap_or_else(|| panic!("{name} was accepted"));
            assert_eq!(error, HttpError::ClientSetup, "{name}");
            let shown = format!("{error} {error:?}");
            assert!(!shown.contains("secret-marker") && !shown.contains("evren-policy"));
        }

        // A directory where the file should be.
        let fixture = Fixture::new("http-dir");
        let directory = fixture.admin().join("sub");
        fs::create_dir(&directory).unwrap();
        let network = NetworkConfig::from_toml(
            &format!("[network]\nca_file = '{}'", directory.to_string_lossy()),
            &fixture.trust,
        )
        .unwrap();
        assert!(matches!(
            PolicyHttpClient::from_network(&network),
            Err(HttpError::ClientSetup)
        ));
    }

    #[test]
    fn accepts_exact_https_origin_with_default_port() {
        for address in [
            START,
            "https://EVREN-LLMAPI.SSYZ.ORG.TR:443/v1/terms/status",
        ] {
            assert_eq!(check_destination(&Url::parse(address).unwrap()), Ok(()));
        }
    }

    #[test]
    fn rejects_other_destinations_and_credentials() {
        for address in [
            "http://evren-llmapi.ssyz.org.tr:443/v1/models",
            "https://evren-llmapi.ssyz.org.tr:444/v1/models",
            "https://evren-llmapi.ssyz.org.tr./v1/models",
            "https://sub.evren-llmapi.ssyz.org.tr/v1/models",
            "https://evren-llmapi.ssyz.org.tr.example.com/v1/models",
            "https://evren-llmapi.ssyz.org.tr@invalid.example/v1/models",
            "https://u@evren-llmapi.ssyz.org.tr/v1/models",
            "https://:p@evren-llmapi.ssyz.org.tr/v1/models",
            "https://u:p@evren-llmapi.ssyz.org.tr/v1/models",
            "https://127.0.0.1/v1/models",
            "https://[::1]/v1/models",
            "file:///etc/passwd",
        ] {
            assert_eq!(
                check_destination(&Url::parse(address).unwrap()),
                Err(HttpError::DestinationDenied),
                "{address}"
            );
        }
    }

    #[test]
    fn checks_resolved_redirect_targets_and_limits_hops() {
        let initial = Url::parse(START).unwrap();
        let allowed = initial.join("/v1/terms/status").unwrap();
        assert_eq!(check_redirect(&allowed, MAX_REDIRECTS), Ok(()));
        assert_eq!(
            check_redirect(&allowed, MAX_REDIRECTS + 1),
            Err(HttpError::RedirectDenied)
        );

        for target in [
            "//invalid.example/v1/models",
            "http://evren-llmapi.ssyz.org.tr/v1/models",
            "//evren-llmapi.ssyz.org.tr:444/v1/models",
            "//u:p@evren-llmapi.ssyz.org.tr/v1/models",
        ] {
            let redirect = initial.join(target).unwrap();
            assert_eq!(
                check_redirect(&redirect, 1),
                Err(HttpError::DestinationDenied)
            );
        }
    }
}
