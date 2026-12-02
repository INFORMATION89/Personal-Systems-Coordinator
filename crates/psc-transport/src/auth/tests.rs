use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::future::{Ready, ready};

use oauth2::http::header;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::HttpSettings;

const APP_ID: &str = "synthetic-client-registration";
const TOKEN_RESPONSE: &str = include_str!("fixtures/token.json");
const DEVICE_RESPONSE: &str = include_str!("fixtures/device.json");

struct Recorded {
    responses: RefCell<VecDeque<(StatusCode, &'static str)>>,
    requests: RefCell<Vec<(HttpRequest, Instant)>>,
}

impl Recorded {
    fn new(responses: impl IntoIterator<Item = (StatusCode, &'static str)>) -> Self {
        Self {
            responses: RefCell::new(responses.into_iter().collect()),
            requests: RefCell::new(Vec::new()),
        }
    }
}

impl<'a> AsyncHttpClient<'a> for Recorded {
    type Error = HttpError;
    type Future = Ready<Result<HttpResponse, HttpError>>;

    fn call(&'a self, request: HttpRequest) -> Self::Future {
        self.requests.borrow_mut().push((request, Instant::now()));
        ready(self.responses.borrow_mut().pop_front().map_or(
            Err(HttpError::Failed),
            |(status, fixture)| {
                let mut response = HttpResponse::new(fixture.as_bytes().to_vec());
                *response.status_mut() = status;
                Ok(response)
            },
        ))
    }
}

fn browser(redirect: BrowserRedirect) -> Result<BrowserSignIn, Box<dyn Error>> {
    Ok(BrowserSignIn::begin(
        APP_ID.into(),
        Url::parse("https://sign-in.example.invalid/authorize")?,
        Url::parse("https://sign-in.example.invalid/token")?,
        redirect,
        ["example.scope".into()],
    )?)
}

fn field<'a>(fields: &'a BTreeMap<String, String>, name: &str) -> Result<&'a str, Box<dyn Error>> {
    fields
        .get(name)
        .map(String::as_str)
        .ok_or_else(|| std::io::Error::other(format!("missing field {name}")).into())
}

fn form(request: &HttpRequest) -> Result<BTreeMap<String, String>, Box<dyn Error>> {
    let mut parsed = Url::parse("https://example.invalid/")?;
    parsed.set_query(Some(std::str::from_utf8(request.body())?));
    Ok(parsed.query_pairs().into_owned().collect())
}

#[tokio::test]
async fn pkce_checks_the_callback_and_exchanges_using_the_matching_verifier()
-> Result<(), Box<dyn Error>> {
    let redirect = Url::parse("http://127.0.0.1:52417/callback")?;
    let flow = browser(BrowserRedirect::Loopback(redirect.clone()))?;
    let fields: BTreeMap<_, _> = flow
        .authorization_url()
        .query_pairs()
        .into_owned()
        .collect();
    assert_eq!(field(&fields, "redirect_uri")?, redirect.as_str());
    assert_eq!(field(&fields, "code_challenge_method")?, "S256");
    assert_eq!(field(&fields, "scope")?, "example.scope");
    let mut callback = redirect;
    callback
        .query_pairs_mut()
        .append_pair("code", "synthetic-authorization-code")
        .append_pair("state", field(&fields, "state")?);
    let transport = Recorded::new([(StatusCode::OK, TOKEN_RESPONSE)]);
    let token = flow.complete_using(&callback, &transport).await?;
    assert_eq!(token.access_token(), "synthetic-access-token");
    assert_eq!(token.refresh_token(), Some("synthetic-refresh-token"));

    let requests = transport.requests.borrow();
    assert_eq!(requests.len(), 1);
    let request = &requests[0].0;
    assert_eq!(request.uri().path(), "/token");
    assert!(request.headers().get(header::AUTHORIZATION).is_none());
    let body = form(request)?;
    assert_eq!(field(&body, "code")?, "synthetic-authorization-code");
    assert_eq!(field(&body, "client_id")?, APP_ID);
    let verifier = PkceCodeVerifier::new(field(&body, "code_verifier")?.into());
    let challenge = PkceCodeChallenge::from_code_verifier_sha256(&verifier);
    assert_eq!(challenge.as_str(), field(&fields, "code_challenge")?);
    Ok(())
}

#[tokio::test]
async fn mobile_handoff_rejects_invalid_or_duplicate_callback_state() -> Result<(), Box<dyn Error>>
{
    let redirect = Url::parse("org.example.psc:/oauth2redirect")?;
    let transport = Recorded::new([]);
    for query in [
        "code=synthetic&state=wrong",
        "code=synthetic&state=wrong&state=again",
    ] {
        let flow = browser(BrowserRedirect::Mobile(redirect.clone()))?;
        let mut callback = redirect.clone();
        callback.set_query(Some(query));
        assert!(matches!(
            flow.complete_using(&callback, &transport).await,
            Err(AuthError::InvalidCallback)
        ));
    }
    let flow = browser(BrowserRedirect::Mobile(redirect.clone()))?;
    let fields: BTreeMap<_, _> = flow
        .authorization_url()
        .query_pairs()
        .into_owned()
        .collect();
    let mut unexpected = Url::parse("org.example.psc:/wrong-callback")?;
    unexpected
        .query_pairs_mut()
        .append_pair("state", field(&fields, "state")?)
        .append_pair("code", "synthetic");
    assert!(matches!(
        flow.complete_using(&unexpected, &transport).await,
        Err(AuthError::InvalidCallback)
    ));
    assert!(transport.requests.borrow().is_empty());
    assert!(
        browser(BrowserRedirect::Loopback(Url::parse(
            "http://192.0.2.1:52417/callback"
        )?))
        .is_err()
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn device_polling_obeys_interval_pending_and_slow_down() -> Result<(), Box<dyn Error>> {
    let transport = Recorded::new([
        (StatusCode::OK, DEVICE_RESPONSE),
        (
            StatusCode::BAD_REQUEST,
            include_str!("fixtures/pending.json"),
        ),
        (
            StatusCode::BAD_REQUEST,
            include_str!("fixtures/slow-down.json"),
        ),
        (StatusCode::OK, TOKEN_RESPONSE),
    ]);
    let flow = DeviceSignIn::begin_using(
        APP_ID.into(),
        Url::parse("https://sign-in.example.invalid/login/device/code")?,
        Url::parse("https://sign-in.example.invalid/login/oauth/access_token")?,
        Duration::from_secs(30),
        &transport,
    )
    .await?;
    assert_eq!(flow.user_code(), "TEST-CODE");
    assert_eq!(flow.verification_url().path(), "/login/device");
    assert_eq!(
        flow.complete_using(&transport).await?.access_token(),
        "synthetic-access-token"
    );

    let requests = transport.requests.borrow();
    assert_eq!(requests.len(), 4);
    let delays: Vec<_> = requests
        .windows(2)
        .map(|pair| pair[1].1 - pair[0].1)
        .collect();
    assert_eq!(delays, [2, 2, 7].map(Duration::from_secs));
    assert!(!form(&requests[0].0)?.contains_key("scope"));
    let poll = form(&requests[1].0)?;
    assert_eq!(field(&poll, "device_code")?, "synthetic-device-code");
    assert!(!poll.contains_key("client_secret"));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn device_budget_can_expire_before_first_poll() -> Result<(), Box<dyn Error>> {
    let transport = Recorded::new([(StatusCode::OK, DEVICE_RESPONSE)]);
    let flow = DeviceSignIn::begin_using(
        APP_ID.into(),
        Url::parse("https://sign-in.example.invalid/device")?,
        Url::parse("https://sign-in.example.invalid/token")?,
        Duration::from_secs(1),
        &transport,
    )
    .await?;
    assert!(matches!(
        flow.complete_using(&transport).await,
        Err(AuthError::Expired)
    ));
    assert_eq!(transport.requests.borrow().len(), 1);
    Ok(())
}

#[tokio::test]
async fn github_success_status_with_oauth_error_is_normalized() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(include_str!("fixtures/pending.json"), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let client = HttpClient::build(
        HttpSettings {
            timeout: Duration::from_secs(2),
            max_retries: 0,
            initial_backoff: Duration::ZERO,
            max_backoff: Duration::ZERO,
        },
        false,
    )?;
    let auth = AuthClient::new(client, 4096);
    let mut request = HttpRequest::new(Vec::new());
    *request.method_mut() = crate::Method::POST;
    *request.uri_mut() = format!("{}/token", server.uri()).parse()?;
    let response = auth.request(request).await?;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        response.body(),
        include_str!("fixtures/pending.json").as_bytes()
    );
    server.verify().await;
    Ok(())
}

#[tokio::test]
async fn device_refresh_sends_no_client_secret_and_keeps_rotated_credentials()
-> Result<(), Box<dyn Error>> {
    let current = Credentials::from_stored(
        "old-synthetic-access".into(),
        Some("old-synthetic-refresh".into()),
        None,
    );
    let transport = Recorded::new([(StatusCode::OK, TOKEN_RESPONSE)]);
    let started_at = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let token = DeviceSignIn::refresh_using(
        APP_ID.into(),
        Url::parse("https://sign-in.example.invalid/token")?,
        &current,
        &transport,
    )
    .await?;
    assert_eq!(token.refresh_token(), Some("synthetic-refresh-token"));
    let finished_at = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let expires_at = token.expires_at().ok_or(AuthError::Provider)?;
    assert!((started_at + 300..=finished_at + 300).contains(&expires_at));
    let restored = Credentials::from_stored(
        token.access_token().into(),
        token.refresh_token().map(str::to_owned),
        token.expires_at(),
    );
    assert_eq!(restored.expires_at(), Some(expires_at));
    let requests = transport.requests.borrow();
    assert_eq!(requests.len(), 1);
    let body = form(&requests[0].0)?;
    assert_eq!(field(&body, "grant_type")?, "refresh_token");
    assert_eq!(field(&body, "refresh_token")?, "old-synthetic-refresh");
    assert!(!body.contains_key("client_secret"));
    Ok(())
}

#[tokio::test]
async fn refresh_distinguishes_expired_credentials_from_other_provider_errors()
-> Result<(), Box<dyn Error>> {
    let current = Credentials::from_stored(
        "old-synthetic-access".into(),
        Some("old-synthetic-refresh".into()),
        Some(1234),
    );
    assert_eq!(current.expires_at(), Some(1234));
    for (response, expected) in [
        (r#"{"error":"bad_refresh_token"}"#, AuthError::Expired),
        (r#"{"error":"invalid_grant"}"#, AuthError::Expired),
        (
            r#"{"error":"incorrect_client_credentials"}"#,
            AuthError::Provider,
        ),
    ] {
        let transport = Recorded::new([(StatusCode::BAD_REQUEST, response)]);
        let result = DeviceSignIn::refresh_using(
            APP_ID.into(),
            Url::parse("https://sign-in.example.invalid/token")?,
            &current,
            &transport,
        )
        .await;
        assert_eq!(result.err(), Some(expected));
    }
    Ok(())
}
