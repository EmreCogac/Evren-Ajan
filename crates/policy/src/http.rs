//! Keep outbound HTTP within the EVREN HTTPS origin.

use std::time::Duration;

use bytes::Bytes;
use reqwest::{Client, Response, Url, redirect};
use thiserror::Error;

pub use reqwest::{
    Method, StatusCode,
    header::{self, HeaderMap},
};

const EVREN_HOST: &str = "evren-llmapi.ssyz.org.tr";
const MAX_REDIRECTS: usize = 10;
const READ_TIMEOUT: Duration = Duration::from_secs(120);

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
}

/// The checked HTTP client. At this stage both operating modes use the EVREN origin.
#[derive(Clone)]
pub struct PolicyHttpClient {
    client: Client,
}

impl PolicyHttpClient {
    pub fn new() -> Result<Self, HttpError> {
        let client = Client::builder()
            .use_rustls_tls()
            .https_only(true)
            .no_proxy()
            .referer(false)
            .retry(reqwest::retry::never())
            .read_timeout(READ_TIMEOUT)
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
        mut headers: HeaderMap,
        body: Option<Vec<u8>>,
    ) -> Result<HttpResponse, HttpError> {
        let url = Url::parse(url).map_err(|_| HttpError::DestinationDenied)?;
        check_destination(&url)?;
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

        let mut request = self.client.request(method, url).headers(headers);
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
                } else {
                    HttpError::Connection
                }
            })
    }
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

    pub async fn bytes(self) -> Result<Bytes, HttpError> {
        self.response
            .bytes()
            .await
            .map_err(|_| HttpError::ResponseRead)
    }

    pub async fn chunk(&mut self) -> Result<Option<Bytes>, HttpError> {
        self.response
            .chunk()
            .await
            .map_err(|_| HttpError::ResponseRead)
    }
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
mod tests {
    use super::*;

    const START: &str = "https://evren-llmapi.ssyz.org.tr/v1/models";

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
