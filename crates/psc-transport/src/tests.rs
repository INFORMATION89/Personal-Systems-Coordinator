use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use wiremock::matchers::{header as match_header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

fn settings() -> HttpSettings {
    HttpSettings {
        timeout: Duration::from_secs(4),
        max_retries: 2,
        initial_backoff: Duration::from_millis(1),
        max_backoff: Duration::from_millis(5),
    }
}

fn request(
    server: &MockServer,
    method: Method,
    path: &str,
) -> Result<Request, Box<dyn std::error::Error>> {
    Ok(Request::new(
        method,
        Url::parse(&format!("{}{path}", server.uri()))?,
    ))
}

#[tokio::test]
async fn retries_safe_requests_and_caps_attempts() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503).insert_header("retry-after", "0"))
        .expect(3)
        .mount(&server)
        .await;
    let client = HttpClient::build(settings(), false)?;
    let response = client
        .send(
            request(&server, Method::GET, "/data")?,
            RequestPolicy {
                retry_safe: true,
                ..RequestPolicy::default()
            },
        )
        .await?;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    server.verify().await;
    Ok(())
}

#[tokio::test]
async fn leaves_writes_unrepeated_and_honors_provider_waits()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "120"))
        .expect(1)
        .mount(&server)
        .await;
    let client = HttpClient::build(settings(), false)?;
    let response = client
        .send(
            request(&server, Method::POST, "/write")?,
            RequestPolicy::default(),
        )
        .await?;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let response = client
        .send(
            request(&server, Method::GET, "/data")?,
            RequestPolicy {
                retry_safe: true,
                ..RequestPolicy::default()
            },
        )
        .await?;
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("120")
    );
    assert_eq!(response.retry_after(), Some(Duration::from_secs(120)));
    server.verify().await;
    Ok(())
}

#[tokio::test]
async fn honors_offline_hint_and_timeout() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(2)))
        .expect(1)
        .mount(&server)
        .await;
    let client = HttpClient::build(
        HttpSettings {
            timeout: Duration::from_millis(250),
            ..settings()
        },
        false,
    )?;
    let result = client
        .send(
            request(&server, Method::GET, "/offline")?,
            RequestPolicy {
                offline: true,
                ..RequestPolicy::default()
            },
        )
        .await;
    assert!(matches!(result, Err(HttpError::Offline)));
    let result = client
        .send(
            request(&server, Method::GET, "/slow")?,
            RequestPolicy::default(),
        )
        .await;
    assert!(matches!(result, Err(HttpError::Timeout)));
    server.verify().await;
    Ok(())
}

#[tokio::test]
async fn bounds_response_size_and_does_not_follow_redirects()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    Mock::given(path("/data"))
        .respond_with(ResponseTemplate::new(200).set_body_string("synthetic bytes"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/redirect"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/other"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/other"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let client = HttpClient::build(settings(), false)?;
    let response = client
        .send(
            request(&server, Method::GET, "/data")?,
            RequestPolicy::default(),
        )
        .await?;
    assert_eq!(response.read_body(4).await, Err(HttpError::BodyTooLarge));
    let response = client
        .send(
            request(&server, Method::GET, "/redirect")?,
            RequestPolicy::default(),
        )
        .await?;
    assert_eq!(response.status(), StatusCode::FOUND);
    server.verify().await;
    Ok(())
}

#[test]
fn parses_standard_retry_after_values_and_caps_exponential_delays()
-> Result<(), Box<dyn std::error::Error>> {
    let now = httpdate::parse_http_date("Sun, 06 Nov 1994 08:49:30 GMT")?;
    for (value, seconds) in [
        ("12", 12),
        ("Sun, 06 Nov 1994 08:49:37 GMT", 7),
        ("Sun, 06 Nov 1994 08:49:28 GMT", 0),
        ("99999999999999999999999", u64::MAX),
    ] {
        assert_eq!(
            retry::retry_after(value, now),
            Some(Duration::from_secs(seconds))
        );
    }
    assert_eq!(retry::retry_after("+5", UNIX_EPOCH), None);
    let delays: Vec<_> = retry::backoff(HttpSettings {
        initial_backoff: Duration::from_millis(2),
        max_retries: 4,
        ..settings()
    })
    .build()
    .collect();
    assert_eq!(delays, [2, 4, 5, 5].map(Duration::from_millis));
    Ok(())
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("capture lock"))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn logs_status_and_error_code_without_tokens_or_content() -> Result<(), Box<dyn std::error::Error>>
{
    const TOKEN: &str = "synthetic-bearer-credential";
    const PRIVATE_PATH: &str = "synthetic-private-path";
    const QUERY: &str = "synthetic-query-credential";
    const BODY: &str = "synthetic-private-body";
    let buffer = Capture::default();
    let output = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .without_time()
        .with_writer(move || output.clone())
        .finish();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    tracing::subscriber::set_global_default(subscriber)?;
    runtime.block_on(async {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(match_header(
                "authorization",
                format!("Bearer {TOKEN}").as_str(),
            ))
            .respond_with(ResponseTemplate::new(401).set_body_string(BODY))
            .expect(1)
            .mount(&server)
            .await;
        let mut request = request(
            &server,
            Method::POST,
            &format!("/{PRIVATE_PATH}?code={QUERY}"),
        )?;
        let mut value = header::HeaderValue::from_str(&format!("Bearer {TOKEN}"))?;
        value.set_sensitive(true);
        request.headers_mut().insert(header::AUTHORIZATION, value);
        *request.body_mut() = Some(Body::from(BODY));

        let client = HttpClient::build(settings(), false)?;
        let response = client.send(request, RequestPolicy::default()).await?;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let request = Request::new(
            Method::GET,
            Url::parse(&format!("file:///{PRIVATE_PATH}?token={QUERY}"))?,
        );
        let failure = client.send(request, RequestPolicy::default()).await;
        let Err(error) = failure else {
            return Err(io::Error::other("invalid scheme accepted").into());
        };
        let diagnostic = format!("{error} {error:?}");
        assert!(!diagnostic.contains(PRIVATE_PATH));
        assert!(!diagnostic.contains(QUERY));
        server.verify().await;
        Ok::<_, Box<dyn std::error::Error>>(())
    })?;
    let output = String::from_utf8(
        buffer
            .0
            .lock()
            .map_err(|_| io::Error::other("capture lock"))?
            .clone(),
    )?;
    let logs: Vec<_> = output
        .lines()
        .filter(|line| line.contains("psc_transport"))
        .collect();
    assert!(logs.iter().any(|line| line.contains("status=401")));
    assert!(logs.iter().any(|line| line.contains("request failed")));
    for value in [TOKEN, PRIVATE_PATH, QUERY, BODY] {
        assert!(!output.contains(value));
    }
    Ok(())
}

#[tokio::test]
async fn a_provider_can_handle_rate_limits_without_an_automatic_retry()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0"))
        .expect(1)
        .mount(&server)
        .await;
    let client = HttpClient::build(settings(), false)?;
    let response = client
        .send(
            request(&server, Method::GET, "/data")?,
            RequestPolicy {
                retry_safe: true,
                defer_rate_limits: true,
                ..RequestPolicy::default()
            },
        )
        .await?;
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers()[header::RETRY_AFTER], "0");
    server.verify().await;
    Ok(())
}
