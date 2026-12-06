//! Outbound transport abstraction for the EVREN client.
//!
//! All production traffic goes through [`PolicyTransport`], which delegates to
//! the allowlisted HTTP client in `evren-policy`. The [`Transport`] trait only
//! exists so unit tests can inject a `wiremock`-backed transport; it is not a
//! production escape hatch and no other implementation is shipped.

use std::{future::Future, pin::Pin};

use evren_policy::http::{HeaderMap, HttpError, Method, PolicyHttpClient};

pub(crate) struct TransportRequest {
    pub(crate) method: Method,
    pub(crate) url: String,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Option<Vec<u8>>,
}

pub(crate) struct TransportResponse {
    pub(crate) status: u16,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransportError {
    DestinationDenied,
    RequestDenied,
    RedirectDenied,
    Connection,
    ResponseRead,
}

impl From<HttpError> for TransportError {
    fn from(error: HttpError) -> Self {
        match error {
            HttpError::DestinationDenied => Self::DestinationDenied,
            HttpError::RequestDenied => Self::RequestDenied,
            HttpError::RedirectDenied => Self::RedirectDenied,
            HttpError::ClientSetup | HttpError::Connection => Self::Connection,
            HttpError::ResponseRead => Self::ResponseRead,
        }
    }
}

pub(crate) type TransportFuture<'a> =
    Pin<Box<dyn Future<Output = Result<TransportResponse, TransportError>> + Send + 'a>>;

pub(crate) trait Transport: Send + Sync {
    fn send<'a>(&'a self, request: TransportRequest) -> TransportFuture<'a>;
}

/// The production transport: every request passes through the policy client.
pub(crate) struct PolicyTransport {
    client: PolicyHttpClient,
}

impl PolicyTransport {
    pub(crate) fn new() -> Result<Self, TransportError> {
        PolicyHttpClient::new()
            .map(|client| Self { client })
            .map_err(TransportError::from)
    }
}

impl Transport for PolicyTransport {
    fn send<'a>(&'a self, request: TransportRequest) -> TransportFuture<'a> {
        Box::pin(async move {
            let response = self
                .client
                .send(request.method, &request.url, request.headers, request.body)
                .await
                .map_err(TransportError::from)?;
            let status = response.status().as_u16();
            let headers = response.headers().clone();
            let body = response
                .bytes()
                .await
                .map_err(TransportError::from)?
                .to_vec();
            Ok(TransportResponse {
                status,
                headers,
                body,
            })
        })
    }
}

/// A loopback-friendly transport for unit tests only. It bypasses the policy
/// allowlist so `wiremock` servers can be reached; it is never compiled into
/// release builds.
#[cfg(test)]
pub(crate) mod testing {
    use super::{Transport, TransportError, TransportFuture, TransportRequest, TransportResponse};

    pub(crate) struct ReqwestTransport {
        client: reqwest::Client,
    }

    impl ReqwestTransport {
        pub(crate) fn new() -> Self {
            Self {
                client: reqwest::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .expect("local test client should build"),
            }
        }
    }

    impl Transport for ReqwestTransport {
        fn send<'a>(&'a self, request: TransportRequest) -> TransportFuture<'a> {
            Box::pin(async move {
                let mut builder = self
                    .client
                    .request(request.method, &request.url)
                    .headers(request.headers);
                if let Some(body) = request.body {
                    builder = builder.body(body);
                }
                let response = builder
                    .send()
                    .await
                    .map_err(|_| TransportError::Connection)?;
                let status = response.status().as_u16();
                let headers = response.headers().clone();
                let body = response
                    .bytes()
                    .await
                    .map_err(|_| TransportError::ResponseRead)?
                    .to_vec();
                Ok(TransportResponse {
                    status,
                    headers,
                    body,
                })
            })
        }
    }
}
