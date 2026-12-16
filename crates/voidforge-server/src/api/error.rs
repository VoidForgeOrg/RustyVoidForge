//! Every answer that isn't a 200 is a D-045 `ErrorBody`, axum's own rejections included: a wrong
//! content type, a bad body, path or query, an unknown route or method, and a panic (D-049).

use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::header::RETRY_AFTER;
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use voidforge_api_types::error::{ErrorBody, ErrorCode};
use voidforge_host::HostError;
pub use voidforge_telemetry::http::Coded;

/// A non-200 answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    /// The stable code; the status is its [`ErrorCode::status`].
    pub code: ErrorCode,
    /// For people; not the contract.
    pub message: String,
    /// Seconds to wait, on the 503s that promise a retry.
    pub retry_after: Option<u64>,
    /// A status other than the code's own: only `GET /planets/{id}`'s 404 `unknown_planet`
    /// (D-045's table).
    pub status: Option<StatusCode>,
    /// The closed cause, when finer than the code: the span's and the metrics' `error.type` on a
    /// 5xx, and registration's code (P7.6a, D-081). Never on the wire.
    pub cause: Option<&'static str>,
}

impl ApiError {
    /// An error without Retry-After.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retry_after: None,
            status: None,
            cause: None,
        }
    }

    /// The same, with its closed cause (P7.6a, D-081).
    #[must_use]
    pub fn with_cause(mut self, cause: &'static str) -> Self {
        self.cause = Some(cause);
        self
    }

    /// The same, answered with `status` instead of the code's own.
    #[must_use]
    pub fn with_status(mut self, status: StatusCode) -> Self {
        self.status = Some(status);
        self
    }

    /// The same, with Retry-After.
    #[must_use]
    pub fn retry_after(mut self, secs: u64) -> Self {
        self.retry_after = Some(secs);
        self
    }

    /// 500 `internal`, with a generic message: the cause is logged, never shown.
    pub fn internal(cause: &dyn std::fmt::Display) -> Self {
        tracing::error!(error = %cause, "internal error");
        Self::new(
            ErrorCode::Internal,
            "something unexpected failed on the server",
        )
    }
}

/// Seconds a client waits after `busy`: the inbox drains in moments.
pub const BUSY_RETRY_AFTER_SECS: u64 = 1;
/// Seconds a client waits after `unavailable` because the host stopped.
pub const UNAVAILABLE_RETRY_AFTER_SECS: u64 = 5;

/// The one mapping of a host error to its answer, shared by the account path and
/// `POST /commands`, so the two can't drift (the lead's ruling).
pub fn host_error(e: HostError) -> ApiError {
    match e {
        HostError::Busy => ApiError::new(ErrorCode::Busy, "the engine is busy; retry shortly")
            .retry_after(BUSY_RETRY_AFTER_SECS),
        HostError::Stopped => ApiError::new(
            ErrorCode::Unavailable,
            "the engine is not running; retry later",
        )
        .retry_after(UNAVAILABLE_RETRY_AFTER_SECS)
        .with_cause("host_stopped"),
        HostError::KeyConflict { .. } => ApiError::new(
            ErrorCode::IdempotencyKeyConflict,
            "this Idempotency-Key was used for a different command",
        ),
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = self.status.unwrap_or_else(|| {
            StatusCode::from_u16(self.code.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
        });
        let mut response = respond(status, self.code, self.cause, self.message);
        if let Some(secs) = self.retry_after {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from(secs));
        }
        response
    }
}

/// The one writer of an error body (P7.6a, D-081; R1's bar 2): every non-2xx the API sends is
/// built here, so each carries its code to the span and the metrics as a [`Coded`] extension.
/// `ApiError` and auth's `Refusal` both answer through it; a source test fails on an `ErrorBody`
/// built anywhere else.
pub fn respond(
    status: StatusCode,
    code: ErrorCode,
    cause: Option<&'static str>,
    message: String,
) -> Response {
    let mut response = (status, axum::Json(ErrorBody { code, message })).into_response();
    response.extensions_mut().insert(Coded {
        code: code.as_str(),
        cause,
    });
    response
}

/// A JSON body, refused as 400 `malformed_body`: a missing or wrong content type, invalid JSON,
/// an unknown command type (`join_game` included), a missing, unknown or mistyped field, an
/// out-of-range ID, an integral float, or a body over the limit.
pub struct ApiJson<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for ApiJson<T> {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, ApiError> {
        axum::Json::<T>::from_request(req, state)
            .await
            .map(|axum::Json(v)| Self(v))
            .map_err(|e: JsonRejection| {
                ApiError::new(
                    ErrorCode::MalformedBody,
                    format!("the body is malformed: {e}"),
                )
            })
    }
}

/// Query parameters, refused as 400 `invalid_query`.
pub struct ApiQuery<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequestParts<S> for ApiQuery<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        axum::extract::Query::<T>::from_request_parts(parts, state)
            .await
            .map(|axum::extract::Query(v)| Self(v))
            .map_err(|e: QueryRejection| {
                ApiError::new(
                    ErrorCode::InvalidQuery,
                    format!("the query is invalid: {e}"),
                )
            })
    }
}

/// Path parameters, refused as 400 `invalid_query`.
pub struct ApiPath<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned + Send> FromRequestParts<S> for ApiPath<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        axum::extract::Path::<T>::from_request_parts(parts, state)
            .await
            .map(|axum::extract::Path(v)| Self(v))
            .map_err(|e: PathRejection| {
                ApiError::new(ErrorCode::InvalidQuery, format!("the path is invalid: {e}"))
            })
    }
}

/// An unknown route, or a known route with another method: 404 `not_found`. The code list is
/// closed, so there is no 405 (D-049, T3).
pub async fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "no such route or method")
}

/// HEAD is refused like any other method the document doesn't name: 404 `not_found` (D-049 T3,
/// D-055). axum's `get` would otherwise answer HEAD by running the GET handler, `Player`
/// included, so a HEAD could join and spend read budget (review-r1's R1-G2). This runs before
/// routing, so no extractor sees a HEAD.
pub async fn refuse_head(req: Request, next: Next) -> Response {
    if req.method() == Method::HEAD {
        return not_found().await.into_response();
    }
    next.run(req).await
}

/// A panicking handler answers 500 `internal`, never a dropped connection. Each request runs as
/// its own task, so a panic surfaces as a `JoinError` here. Its telemetry names the panic's
/// location, never its payload (the Phase 7 gate, D-086: [`crate::panics`]).
pub async fn catch_panic(req: Request, next: Next) -> Response {
    match tokio::spawn(next.run(req)).await {
        Ok(response) => response,
        Err(e) => ApiError::internal(&format_args!("a handler {}", crate::panics::joined(&e)))
            .with_cause("panic")
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D-086: a panicking handler answers 500 and logs where it panicked, never what the panic
    /// said (its payload can quote anything the handler held).
    #[test]
    fn a_handler_panic_is_logged_by_location_never_by_payload() {
        const SECRET: &str = "canary-handler-secret@example.test";

        #[derive(Clone, Default)]
        struct Sink(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Sink {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        async fn boom() -> &'static str {
            panic!("{SECRET}")
        }

        let sink = Sink::default();
        let writer = sink.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        // A current-thread runtime: the server's tasks run on this thread, under the subscriber.
        let reply = tracing::subscriber::with_default(subscriber, || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let app = axum::Router::new()
                        .route("/boom", axum::routing::get(boom))
                        .layer(axum::middleware::from_fn(catch_panic));
                    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                    let addr = listener.local_addr().unwrap();
                    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
                    tokio::task::spawn_blocking(move || {
                        use std::io::{Read, Write};
                        let mut stream = std::net::TcpStream::connect(addr).unwrap();
                        stream
                            .write_all(
                                b"GET /boom HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n",
                            )
                            .unwrap();
                        let mut reply = String::new();
                        stream.read_to_string(&mut reply).unwrap();
                        reply
                    })
                    .await
                    .unwrap()
                })
        });
        let logged = String::from_utf8(sink.0.lock().unwrap().clone()).unwrap();
        assert!(reply.starts_with("HTTP/1.1 500"), "{reply}");
        // The control: the line was captured, and it names the panic.
        assert!(
            logged.contains("internal error") && logged.contains("a handler panicked at"),
            "{logged}"
        );
        assert!(!logged.contains(SECRET), "{logged}");
        assert!(!reply.contains(SECRET), "{reply}");
    }

    /// P7.6a (D-081; R1's bar 2): each kind of `ApiError` carries its code and cause to the span
    /// and the metrics, its status unchanged.
    #[tokio::test]
    async fn every_api_error_carries_its_code() {
        for (error, status, code, cause) in [
            (
                ApiError::new(ErrorCode::MalformedBody, "x"),
                400,
                "malformed_body",
                None,
            ),
            (
                ApiError::new(ErrorCode::UnknownPlanet, "x").with_status(StatusCode::NOT_FOUND),
                404,
                "unknown_planet",
                None,
            ),
            (not_found().await, 404, "not_found", None),
            (host_error(HostError::Busy), 503, "busy", None),
            (
                host_error(HostError::Stopped),
                503,
                "unavailable",
                Some("host_stopped"),
            ),
            (
                ApiError::internal(&"x").with_cause("panic"),
                500,
                "internal",
                Some("panic"),
            ),
        ] {
            let response = error.into_response();
            assert_eq!(response.status().as_u16(), status);
            let coded = response.extensions().get::<Coded>().copied().unwrap();
            assert_eq!((coded.code, coded.cause), (code, cause));
        }
    }

    /// The one error writer is the only place an `ErrorBody` is built (R1's bar 2): a new
    /// builder elsewhere would answer without its code reaching the span and the metrics.
    #[test]
    fn no_error_body_is_built_outside_the_one_writer() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        let mut dirs = vec![src];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for (n, line) in text.lines().enumerate() {
                        if line.contains(concat!("ErrorBody", " {"))
                            && !line.trim_start().starts_with("//")
                        {
                            found.push(format!("{}:{}", path.display(), n + 1));
                        }
                    }
                }
            }
        }
        assert_eq!(found.len(), 1, "only `respond` builds one: {found:?}");
        assert!(found[0].contains("api/error.rs"), "{found:?}");
    }
}
