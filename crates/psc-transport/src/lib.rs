//! Shared HTTP transport for provider clients.

#![forbid(unsafe_code)]

pub mod auth;
mod retry;

pub use retry::retry_after;

use std::fmt;
use std::time::{Duration, SystemTime};

use backon::BackoffBuilder;
pub use reqwest::{Body, Method, Request, StatusCode, Url, header};

/// Request timeout and retry limits supplied by the application.
#[derive(Clone, Copy)]
pub struct HttpSettings {
    /// Timeout covering the request and response body.
    pub timeout: Duration,
    /// Number of attempts allowed after the initial request.
    pub max_retries: u32,
    /// First backoff delay when the server supplied no valid delay.
    pub initial_backoff: Duration,
    /// Maximum sleep allowed for one in-cycle retry.
    pub max_backoff: Duration,
}

/// Context for deciding whether to send or repeat a request.
#[derive(Clone, Copy, Default)]
pub struct RequestPolicy {
    /// A host hint that the device is offline.
    pub offline: bool,
    /// Whether repeating this request after an ambiguous failure is safe.
    pub retry_safe: bool,
    /// Let the provider adapter handle 429 responses using its own limit rules.
    pub defer_rate_limits: bool,
}

/// HTTP failures safe to report to the application or the log sink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpError {
    /// The host says the device is offline.
    Offline,
    /// The configured request deadline elapsed.
    Timeout,
    /// A connection to the endpoint could not be established.
    Connection,
    /// Configuration, endpoint, or request construction was invalid.
    InvalidRequest,
    /// The response body exceeded the caller's limit.
    BodyTooLarge,
    /// The transport failed without a usable response.
    Failed,
}

impl HttpError {
    fn code(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::Timeout => "timeout",
            Self::Connection => "connection_failed",
            Self::InvalidRequest => "invalid_request",
            Self::BodyTooLarge => "response_too_large",
            Self::Failed => "transport_failed",
        }
    }
}

impl fmt::Display for HttpError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.code())
    }
}

impl std::error::Error for HttpError {}

/// An HTTPS client with explicit application-controlled retries.
#[derive(Clone)]
pub struct HttpClient {
    inner: reqwest::Client,
    settings: HttpSettings,
}

impl HttpClient {
    /// Configure TLS verification, timeouts and retry limits.
    pub fn new(settings: HttpSettings) -> Result<Self, HttpError> {
        Self::build(settings, true)
    }

    fn build(settings: HttpSettings, https_only: bool) -> Result<Self, HttpError> {
        if settings.timeout.is_zero() || settings.initial_backoff > settings.max_backoff {
            return Err(HttpError::InvalidRequest);
        }
        let inner = reqwest::Client::builder()
            .https_only(https_only)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(settings.timeout)
            .build()
            .map_err(sanitize)?;
        Ok(Self { inner, settings })
    }

    /// Send once by default. Repeat only requests explicitly declared safe to replay.
    ///
    /// Provider status codes and headers are preserved for the route to interpret.
    pub async fn send(
        &self,
        request: Request,
        policy: RequestPolicy,
    ) -> Result<Response, HttpError> {
        if policy.offline {
            return Err(HttpError::Offline);
        }
        let mut backoffs = retry::backoff(self.settings).build();
        let mut next = policy.retry_safe.then(|| request.try_clone()).flatten();
        let mut result = self.attempt(request).await;
        while let Some(request) = next.take() {
            if policy.defer_rate_limits
                && result
                    .as_ref()
                    .is_ok_and(|response| response.status() == StatusCode::TOO_MANY_REQUESTS)
            {
                break;
            }
            let Some(delay) = retry::delay(
                &result,
                &mut backoffs,
                self.settings.max_backoff,
                SystemTime::now(),
            ) else {
                break;
            };
            tracing::debug!(target: "psc_transport", delay_ms = delay.as_millis(), "retry");
            tokio::time::sleep(delay).await;
            next = request.try_clone();
            result = self.attempt(request).await;
        }
        result
    }

    async fn attempt(&self, request: Request) -> Result<Response, HttpError> {
        match self.inner.execute(request).await {
            Ok(response) => {
                tracing::debug!(target: "psc_transport", status = response.status().as_u16(), "response");
                Ok(Response(response))
            }
            Err(error) => {
                let error = sanitize(error);
                tracing::debug!(target: "psc_transport", code = error.code(), "request failed");
                Err(error)
            }
        }
    }
}

/// A provider response whose transport errors omit private request data.
pub struct Response(reqwest::Response);

impl Response {
    /// Numeric HTTP response status.
    pub fn status(&self) -> StatusCode {
        self.0.status()
    }

    /// Headers available to the provider adapter.
    pub fn headers(&self) -> &header::HeaderMap {
        self.0.headers()
    }

    /// Parse the server's minimum wait before a follow-up request.
    pub fn retry_after(&self) -> Option<Duration> {
        self.headers()
            .get(header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| retry::retry_after(value, SystemTime::now()))
    }

    /// Read at most the caller's byte limit.
    pub async fn read_body(mut self, max_bytes: u64) -> Result<Vec<u8>, HttpError> {
        if self
            .0
            .content_length()
            .is_some_and(|length| length > max_bytes)
        {
            return Err(HttpError::BodyTooLarge);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = self.0.chunk().await.map_err(sanitize)? {
            if (bytes.len() as u64).saturating_add(chunk.len() as u64) > max_bytes {
                return Err(HttpError::BodyTooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

fn sanitize(error: reqwest::Error) -> HttpError {
    if error.is_timeout() {
        HttpError::Timeout
    } else if error.is_connect() {
        HttpError::Connection
    } else if error.is_builder() {
        HttpError::InvalidRequest
    } else {
        HttpError::Failed
    }
}

#[cfg(test)]
mod tests;
