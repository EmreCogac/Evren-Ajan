//! Outbound transport abstraction for the EVREN client.
//!
//! All production traffic goes through [`PolicyTransport`], which delegates to
//! the allowlisted HTTP client in `evren-policy`. The [`Transport`] trait only
//! exists so unit tests can inject a `wiremock`-backed transport; it is not a
//! production escape hatch and no other implementation is shipped.

use std::{future::Future, pin::Pin};

use evren_policy::config::ProxyCredentials;
use evren_policy::http::{HeaderMap, HttpError, HttpResponse, Method, PolicyHttpClient};

use crate::error::EvrenError;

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
    ProxyAuthRequired,
}

/// What a request that never got an answer means to the caller.
impl From<TransportError> for EvrenError {
    fn from(error: TransportError) -> Self {
        match error {
            TransportError::ProxyAuthRequired => Self::ProxyAuthRequired,
            _ => Self::Connection,
        }
    }
}

impl From<HttpError> for TransportError {
    fn from(error: HttpError) -> Self {
        match error {
            HttpError::DestinationDenied => Self::DestinationDenied,
            HttpError::RequestDenied => Self::RequestDenied,
            HttpError::RedirectDenied => Self::RedirectDenied,
            HttpError::ClientSetup | HttpError::Connection => Self::Connection,
            HttpError::ResponseRead => Self::ResponseRead,
            HttpError::ProxyAuthRequired => Self::ProxyAuthRequired,
        }
    }
}

pub(crate) type TransportFuture<'a> =
    Pin<Box<dyn Future<Output = Result<TransportResponse, TransportError>> + Send + 'a>>;

/// A response whose body has not been read yet.
pub(crate) struct TransportStream {
    pub(crate) status: u16,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Box<dyn BodyStream>,
}

pub(crate) type StreamFuture<'a> =
    Pin<Box<dyn Future<Output = Result<TransportStream, TransportError>> + Send + 'a>>;

pub(crate) type ChunkFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Option<Vec<u8>>, TransportError>> + Send + 'a>>;

/// Pull-based response body. `Ok(None)` means the server closed the body.
pub(crate) trait BodyStream: Send {
    fn next_chunk(&mut self) -> ChunkFuture<'_>;
}

pub(crate) trait Transport: Send + Sync {
    fn send<'a>(&'a self, request: TransportRequest) -> TransportFuture<'a>;

    /// Sends a request and returns as soon as the response headers arrive.
    fn send_stream<'a>(&'a self, request: TransportRequest) -> StreamFuture<'a>;
}

/// The production transport: every request passes through the policy client.
pub(crate) struct PolicyTransport {
    client: PolicyHttpClient,
}

impl PolicyTransport {
    #[cfg(test)]
    pub(crate) fn new() -> Result<Self, TransportError> {
        PolicyHttpClient::new()
            .map(|client| Self { client })
            .map_err(TransportError::from)
    }

    /// See [`PolicyHttpClient::with_stored_proxy_credentials`].
    pub(crate) fn with_stored_proxy_credentials(
        load: impl FnOnce() -> Option<ProxyCredentials>,
    ) -> Result<Self, TransportError> {
        PolicyHttpClient::with_stored_proxy_credentials(load)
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

    fn send_stream<'a>(&'a self, request: TransportRequest) -> StreamFuture<'a> {
        Box::pin(async move {
            let response = self
                .client
                .send(request.method, &request.url, request.headers, request.body)
                .await
                .map_err(TransportError::from)?;
            Ok(TransportStream {
                status: response.status().as_u16(),
                headers: response.headers().clone(),
                body: Box::new(PolicyBody { response }),
            })
        })
    }
}

struct PolicyBody {
    response: HttpResponse,
}

impl BodyStream for PolicyBody {
    fn next_chunk(&mut self) -> ChunkFuture<'_> {
        Box::pin(async move {
            self.response
                .chunk()
                .await
                .map(|chunk| chunk.map(|bytes| bytes.to_vec()))
                .map_err(TransportError::from)
        })
    }
}

/// A plain HTTP transport for mock servers on this machine. It is compiled for
/// tests only and is reachable only through `EvrenClient::for_loopback`.
#[cfg(any(test, feature = "test-support"))]
pub(crate) mod loopback {
    use super::*;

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
                let TransportStream {
                    status,
                    headers,
                    mut body,
                } = reqwest_stream(&self.client, request).await?;
                let mut bytes = Vec::new();
                while let Some(chunk) = body.next_chunk().await? {
                    bytes.extend_from_slice(&chunk);
                }
                Ok(TransportResponse {
                    status,
                    headers,
                    body: bytes,
                })
            })
        }

        fn send_stream<'a>(&'a self, request: TransportRequest) -> StreamFuture<'a> {
            reqwest_stream(&self.client, request)
        }
    }

    pub(crate) fn reqwest_stream(
        client: &reqwest::Client,
        request: TransportRequest,
    ) -> StreamFuture<'_> {
        Box::pin(async move {
            let mut builder = client
                .request(request.method, &request.url)
                .headers(request.headers);
            if let Some(body) = request.body {
                builder = builder.body(body);
            }
            let response = builder
                .send()
                .await
                .map_err(|_| TransportError::Connection)?;
            Ok(TransportStream {
                status: response.status().as_u16(),
                headers: response.headers().clone(),
                body: Box::new(ReqwestBody { response }),
            })
        })
    }

    struct ReqwestBody {
        response: reqwest::Response,
    }

    impl BodyStream for ReqwestBody {
        fn next_chunk(&mut self) -> ChunkFuture<'_> {
            Box::pin(async move {
                self.response
                    .chunk()
                    .await
                    .map(|chunk| chunk.map(|bytes| bytes.to_vec()))
                    .map_err(|_| TransportError::ResponseRead)
            })
        }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    //! Transports for unit tests: a real HTTP one for `wiremock`, and a
    //! scripted one that delivers chosen chunks, drops and stalls.

    use std::{
        collections::VecDeque,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };

    pub(crate) use super::loopback::ReqwestTransport;
    use super::*;

    /// One scripted body event. After the last step the body ends cleanly.
    pub(crate) enum Step {
        Chunk(Vec<u8>),
        /// A read error, like a dropped connection.
        Fail,
        /// Never delivers anything again.
        Hang,
        /// Waits, then continues with the next step.
        Delay(Duration),
    }

    /// What a request looked like when it reached the transport.
    pub(crate) struct SeenRequest {
        pub(crate) url: String,
        pub(crate) body: Option<Vec<u8>>,
    }

    pub(crate) struct ScriptedTransport {
        status: u16,
        content_type: Option<&'static str>,
        body_dropped: Arc<AtomicBool>,
        steps: Mutex<Option<VecDeque<Step>>>,
        seen: Mutex<Vec<SeenRequest>>,
        fail_connect: bool,
    }

    impl ScriptedTransport {
        pub(crate) fn new(status: u16, steps: Vec<Step>) -> Self {
            Self {
                status,
                content_type: Some("text/event-stream; charset=utf-8"),
                body_dropped: Arc::new(AtomicBool::new(false)),
                steps: Mutex::new(Some(steps.into())),
                seen: Mutex::new(Vec::new()),
                fail_connect: false,
            }
        }

        /// A transport that cannot connect at all.
        pub(crate) fn failing() -> Self {
            Self {
                fail_connect: true,
                ..Self::new(200, Vec::new())
            }
        }

        pub(crate) fn with_content_type(mut self, content_type: &'static str) -> Self {
            self.content_type = Some(content_type);
            self
        }

        /// Answers without any `Content-Type` header.
        pub(crate) fn without_content_type(mut self) -> Self {
            self.content_type = None;
            self
        }

        /// Turns true once the response body handed out has been dropped.
        pub(crate) fn body_dropped(&self) -> Arc<AtomicBool> {
            Arc::clone(&self.body_dropped)
        }

        pub(crate) fn seen(&self) -> std::sync::MutexGuard<'_, Vec<SeenRequest>> {
            self.seen.lock().expect("test lock")
        }
    }

    impl Transport for ScriptedTransport {
        fn send<'a>(&'a self, _request: TransportRequest) -> TransportFuture<'a> {
            Box::pin(async { Err(TransportError::Connection) })
        }

        fn send_stream<'a>(&'a self, request: TransportRequest) -> StreamFuture<'a> {
            Box::pin(async move {
                self.seen.lock().expect("test lock").push(SeenRequest {
                    url: request.url,
                    body: request.body,
                });
                if self.fail_connect {
                    return Err(TransportError::Connection);
                }
                let steps = self
                    .steps
                    .lock()
                    .expect("test lock")
                    .take()
                    .expect("a scripted transport answers one request");
                let mut headers = HeaderMap::new();
                if let Some(content_type) = self.content_type {
                    headers.insert(
                        evren_policy::http::header::CONTENT_TYPE,
                        evren_policy::http::header::HeaderValue::from_static(content_type),
                    );
                }
                Ok(TransportStream {
                    status: self.status,
                    headers,
                    body: Box::new(ScriptedBody::new(steps, Arc::clone(&self.body_dropped))),
                })
            })
        }
    }

    pub(crate) struct ScriptedBody {
        steps: VecDeque<Step>,
        dropped: Arc<AtomicBool>,
    }

    impl ScriptedBody {
        pub(crate) fn new(steps: impl Into<VecDeque<Step>>, dropped: Arc<AtomicBool>) -> Self {
            Self {
                steps: steps.into(),
                dropped,
            }
        }
    }

    impl Drop for ScriptedBody {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    impl BodyStream for ScriptedBody {
        fn next_chunk(&mut self) -> ChunkFuture<'_> {
            Box::pin(async move {
                loop {
                    match self.steps.pop_front() {
                        None => return Ok(None),
                        Some(Step::Chunk(bytes)) => return Ok(Some(bytes)),
                        Some(Step::Fail) => return Err(TransportError::ResponseRead),
                        Some(Step::Hang) => std::future::pending::<()>().await,
                        Some(Step::Delay(wait)) => tokio::time::sleep(wait).await,
                    }
                }
            })
        }
    }
}
