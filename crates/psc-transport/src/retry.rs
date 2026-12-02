use std::time::{Duration, SystemTime};

use backon::ExponentialBuilder;

use crate::{HttpError, HttpSettings, Response, StatusCode, header};

pub(super) fn backoff(settings: HttpSettings) -> ExponentialBuilder {
    ExponentialBuilder::default()
        .with_min_delay(settings.initial_backoff)
        .with_max_delay(settings.max_backoff)
        .with_max_times(settings.max_retries as usize)
}

pub(super) fn delay(
    result: &Result<Response, HttpError>,
    delays: &mut impl Iterator<Item = Duration>,
    max_wait: Duration,
    now: SystemTime,
) -> Option<Duration> {
    let server_delay = match result {
        Ok(response)
            if response.status() == StatusCode::TOO_MANY_REQUESTS
                || response.status().is_server_error() =>
        {
            response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|value| {
                    value
                        .to_str()
                        .ok()
                        .and_then(|value| retry_after(value, now))
                })
        }
        Err(HttpError::Timeout | HttpError::Connection) => None,
        _ => return None,
    };
    let backoff = delays.next()?;
    let delay = server_delay.unwrap_or(backoff);
    // A long provider delay ends this cycle. Never retry earlier than requested.
    (delay <= max_wait).then_some(delay)
}

/// Parse an HTTP Retry-After value as a delay from the supplied clock.
pub fn retry_after(value: &str, now: SystemTime) -> Option<Duration> {
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        // A numeric delay beyond the representable range must not become a short retry.
        return Some(Duration::from_secs(value.parse().unwrap_or(u64::MAX)));
    }
    let date = httpdate::parse_http_date(value).ok()?;
    Some(date.duration_since(now).unwrap_or_default())
}
