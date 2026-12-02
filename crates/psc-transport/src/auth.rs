//! Native application OAuth flows and host-provided credential storage.

use std::error::Error;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use oauth2::basic::{BasicClient, BasicErrorResponseType, BasicTokenResponse, BasicTokenType};
use oauth2::{
    AccessToken, AsyncHttpClient, AuthType, AuthUrl, AuthorizationCode, ClientId, CsrfToken,
    DeviceAuthorizationUrl, DeviceCodeErrorResponse, DeviceCodeErrorResponseType, EndpointNotSet,
    EndpointSet, HttpRequest, HttpResponse, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl,
    RefreshToken, RequestTokenError, Scope, StandardDeviceAuthorizationResponse, TokenResponse,
    TokenUrl,
};
use tokio::time::{Instant, sleep, timeout_at};

use crate::{Body, HttpClient, HttpError, Request, RequestPolicy, StatusCode, Url};

type BrowserClient =
    BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>;
type DeviceClient =
    BasicClient<EndpointNotSet, EndpointSet, EndpointNotSet, EndpointNotSet, EndpointSet>;

/// Sign-in failures safe to report without exposing the provider payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthError {
    /// An endpoint, redirect, or registration is malformed.
    InvalidConfiguration,
    /// The redirect did not match the active sign-in attempt.
    InvalidCallback,
    /// The person declined authorization.
    Denied,
    /// The sign-in code, token or time budget expired.
    Expired,
    /// The server did not provide a usable authorization response.
    Provider,
    /// The provider request failed with a redacted transport error.
    Transport(HttpError),
}

impl fmt::Display for AuthError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfiguration => formatter.write_str("invalid_auth_configuration"),
            Self::InvalidCallback => formatter.write_str("invalid_auth_callback"),
            Self::Denied => formatter.write_str("auth_denied"),
            Self::Expired => formatter.write_str("auth_expired"),
            Self::Provider => formatter.write_str("auth_provider_error"),
            Self::Transport(error) => error.fmt(formatter),
        }
    }
}

impl Error for AuthError {}

/// Tokens returned by a provider. Secret strings are available for explicit host storage and use.
pub struct Credentials {
    access: AccessToken,
    refresh: Option<RefreshToken>,
    expires_at: Option<u64>,
}

impl Credentials {
    /// Restore credentials and their original Unix-seconds expiry from the platform store.
    pub fn from_stored(access: String, refresh: Option<String>, expires_at: Option<u64>) -> Self {
        Self {
            access: AccessToken::new(access),
            refresh: refresh.map(RefreshToken::new),
            expires_at,
        }
    }

    /// Access token for an authorization header or the platform secure store.
    pub fn access_token(&self) -> &str {
        self.access.secret()
    }

    /// Refresh token for refreshing credentials or storing them securely.
    pub fn refresh_token(&self) -> Option<&str> {
        self.refresh.as_ref().map(|token| token.secret().as_str())
    }

    /// Access token expiry in Unix seconds, if the provider returned a lifetime.
    pub fn expires_at(&self) -> Option<u64> {
        self.expires_at
    }
}

/// Host storage for credentials scoped to an app connection.
pub trait CredentialStore: Send + Sync {
    /// Platform-specific storage failure.
    type Error: Error;
    /// Persist credentials in the platform's secure store.
    fn save(&self, connection: &str, credentials: &Credentials) -> Result<(), Self::Error>;
    /// Load credentials for a previously configured connection.
    fn load(&self, connection: &str) -> Result<Option<Credentials>, Self::Error>;
    /// Remove only the credentials for the given connection.
    fn delete(&self, connection: &str) -> Result<(), Self::Error>;
}

/// Callback destination already registered and prepared by the host.
pub enum BrowserRedirect {
    /// A desktop listener bound to a loopback IP and the port in the URI.
    Loopback(Url),
    /// A mobile external-browser callback claimed by this app.
    Mobile(Url),
}

/// Shared OAuth HTTP configuration.
pub struct AuthClient {
    http: HttpClient,
    max_response_bytes: u64,
}

impl AuthClient {
    /// Use the shared transport, with a separate bound for OAuth response data.
    pub fn new(http: HttpClient, max_response_bytes: u64) -> Self {
        Self {
            http,
            max_response_bytes,
        }
    }

    async fn request(&self, oauth: HttpRequest) -> Result<HttpResponse, HttpError> {
        let (parts, body) = oauth.into_parts();
        let url = Url::parse(&parts.uri.to_string()).map_err(|_| HttpError::InvalidRequest)?;
        let mut request = Request::new(parts.method, url);
        *request.headers_mut() = parts.headers;
        *request.body_mut() = Some(Body::from(body));
        let response = self.http.send(request, RequestPolicy::default()).await?;
        // Preserve GitHub device-flow errors expressed as JSON with a successful HTTP status.
        let status = response.status();
        let body = response.read_body(self.max_response_bytes).await?;
        let oauth_error = serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .is_some_and(|value| {
                value["error"]
                    .as_str()
                    .is_some_and(|error| !error.is_empty())
            });
        let mut response = HttpResponse::new(body);
        *response.status_mut() = if status == StatusCode::OK && oauth_error {
            StatusCode::BAD_REQUEST
        } else {
            status
        };
        Ok(response)
    }
}

impl<'a> AsyncHttpClient<'a> for AuthClient {
    type Error = HttpError;
    type Future = Pin<Box<dyn Future<Output = Result<HttpResponse, Self::Error>> + Send + 'a>>;

    fn call(&'a self, request: HttpRequest) -> Self::Future {
        Box::pin(self.request(request))
    }
}

/// A single browser sign-in attempt with a fresh challenge and state.
pub struct BrowserSignIn {
    client: BrowserClient,
    redirect: Url,
    state: CsrfToken,
    verifier: PkceCodeVerifier,
    authorization_url: Url,
}

impl BrowserSignIn {
    /// Prepare a PKCE S256 authorization URL for the system browser.
    pub fn begin(
        client_id: String,
        authorization_endpoint: Url,
        token_endpoint: Url,
        redirect: BrowserRedirect,
        scopes: impl IntoIterator<Item = String>,
    ) -> Result<Self, AuthError> {
        let redirect = validate_redirect(redirect)?;
        let authorization_endpoint = AuthUrl::from_url(validate_https(authorization_endpoint)?);
        let token_endpoint = TokenUrl::from_url(validate_https(token_endpoint)?);
        let client = BasicClient::new(client_id_checked(client_id)?)
            .set_auth_type(AuthType::RequestBody)
            .set_auth_uri(authorization_endpoint)
            .set_token_uri(token_endpoint)
            .set_redirect_uri(RedirectUrl::from_url(redirect.clone()));

        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (authorization_url, state) = client
            .authorize_url(CsrfToken::new_random)
            .add_scopes(scopes.into_iter().map(Scope::new))
            .set_pkce_challenge(challenge)
            .url();
        Ok(Self {
            client,
            redirect,
            state,
            verifier,
            authorization_url,
        })
    }

    /// URL the host opens in the system browser.
    pub fn authorization_url(&self) -> &Url {
        &self.authorization_url
    }

    /// Consume the attempt, verify the host callback, and exchange the code once.
    pub async fn complete(
        self,
        callback: &Url,
        auth: &AuthClient,
    ) -> Result<Credentials, AuthError> {
        self.complete_using(callback, auth).await
    }

    async fn complete_using(
        self,
        callback: &Url,
        transport: &impl for<'a> AsyncHttpClient<'a, Error = HttpError>,
    ) -> Result<Credentials, AuthError> {
        let code = callback_code(&self.redirect, &self.state, callback)?;
        let token = self
            .client
            .exchange_code(code)
            .set_pkce_verifier(self.verifier)
            .request_async(transport)
            .await
            .map_err(basic_error)?;
        credentials(token, None)
    }
}

/// GitHub App device sign-in, with user-facing details separate from the device secret.
pub struct DeviceSignIn {
    client: DeviceClient,
    response: StandardDeviceAuthorizationResponse,
    deadline: Instant,
}

impl DeviceSignIn {
    /// Request a GitHub device code. A GitHub App uses its configured permissions.
    pub async fn begin(
        client_id: String,
        device_endpoint: Url,
        token_endpoint: Url,
        max_wait: Duration,
        auth: &AuthClient,
    ) -> Result<Self, AuthError> {
        Self::begin_using(client_id, device_endpoint, token_endpoint, max_wait, auth).await
    }

    async fn begin_using(
        client_id: String,
        device_endpoint: Url,
        token_endpoint: Url,
        max_wait: Duration,
        transport: &impl for<'a> AsyncHttpClient<'a, Error = HttpError>,
    ) -> Result<Self, AuthError> {
        let device_endpoint = validate_https(device_endpoint)?;
        let client = device_client(client_id, &device_endpoint, token_endpoint)?;
        let response: StandardDeviceAuthorizationResponse = client
            .exchange_device_code()
            .request_async(transport)
            .await
            .map_err(basic_error)?;
        let verification = response.verification_uri().url();
        if response.user_code().secret().is_empty()
            || response.device_code().secret().is_empty()
            || response.interval().is_zero()
            || verification.origin() != device_endpoint.origin()
            || !valid_endpoint(verification)
        {
            return Err(AuthError::Provider);
        }
        let deadline = Instant::now()
            .checked_add(response.expires_in().min(max_wait))
            .ok_or(AuthError::InvalidConfiguration)?;
        Ok(Self {
            client,
            response,
            deadline,
        })
    }

    /// Verification page to open in the system browser.
    pub fn verification_url(&self) -> &Url {
        self.response.verification_uri().url()
    }

    /// Code the host shows to the person authorizing the device.
    pub fn user_code(&self) -> &str {
        self.response.user_code().secret()
    }

    /// Poll after the required delay and honor the provider's polling instructions.
    pub async fn complete(self, auth: &AuthClient) -> Result<Credentials, AuthError> {
        self.complete_using(auth).await
    }

    async fn complete_using(
        self,
        transport: &impl for<'a> AsyncHttpClient<'a, Error = HttpError>,
    ) -> Result<Credentials, AuthError> {
        let token = timeout_at(self.deadline, async {
            sleep(self.response.interval()).await;
            self.client
                .exchange_device_access_token(&self.response)
                .request_async(transport, sleep, Some(self.response.expires_in()))
                .await
                .map_err(device_error)
        })
        .await
        .map_err(|_| AuthError::Expired)??;
        credentials(token, None)
    }

    /// Refresh a previously issued GitHub device-flow token without a client secret.
    pub async fn refresh(
        client_id: String,
        token_endpoint: Url,
        current: &Credentials,
        auth: &AuthClient,
    ) -> Result<Credentials, AuthError> {
        Self::refresh_using(client_id, token_endpoint, current, auth).await
    }

    async fn refresh_using(
        client_id: String,
        token_endpoint: Url,
        current: &Credentials,
        transport: &impl for<'a> AsyncHttpClient<'a, Error = HttpError>,
    ) -> Result<Credentials, AuthError> {
        let refresh = current.refresh.as_ref().ok_or(AuthError::Expired)?;
        let token_endpoint = TokenUrl::from_url(validate_https(token_endpoint)?);
        let client = BasicClient::new(client_id_checked(client_id)?)
            .set_auth_type(AuthType::RequestBody)
            .set_token_uri(token_endpoint);
        let token = client
            .exchange_refresh_token(refresh)
            .request_async(transport)
            .await
            .map_err(basic_error)?;
        credentials(token, Some(refresh))
    }
}

fn device_client(
    client_id: String,
    device_endpoint: &Url,
    token_endpoint: Url,
) -> Result<DeviceClient, AuthError> {
    Ok(BasicClient::new(client_id_checked(client_id)?)
        .set_auth_type(AuthType::RequestBody)
        .set_device_authorization_url(DeviceAuthorizationUrl::from_url(device_endpoint.clone()))
        .set_token_uri(TokenUrl::from_url(validate_https(token_endpoint)?)))
}

fn client_id_checked(id: String) -> Result<ClientId, AuthError> {
    if id.is_empty() {
        return Err(AuthError::InvalidConfiguration);
    }
    Ok(ClientId::new(id))
}

fn credentials(
    token: BasicTokenResponse,
    old_refresh: Option<&RefreshToken>,
) -> Result<Credentials, AuthError> {
    if token.token_type() != &BasicTokenType::Bearer || token.access_token().secret().is_empty() {
        return Err(AuthError::Provider);
    }
    let expires_at = match token.expires_in() {
        Some(lifetime) => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| AuthError::Provider)?;
            Some(now.saturating_add(lifetime).as_secs())
        }
        None => None,
    };
    Ok(Credentials {
        access: token.access_token().clone(),
        refresh: token.refresh_token().or(old_refresh).cloned(),
        expires_at,
    })
}

fn valid_endpoint(url: &Url) -> bool {
    url.username().is_empty() && url.password().is_none() && url.fragment().is_none()
}

fn validate_https(url: Url) -> Result<Url, AuthError> {
    if url.scheme() == "https" && url.host().is_some() && valid_endpoint(&url) {
        Ok(url)
    } else {
        Err(AuthError::InvalidConfiguration)
    }
}

fn validate_redirect(redirect: BrowserRedirect) -> Result<Url, AuthError> {
    let (url, valid) = match redirect {
        BrowserRedirect::Loopback(url) => {
            let valid = url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
                && url.port().is_some_and(|port| port != 0);
            (url, valid)
        }
        BrowserRedirect::Mobile(url) => {
            let valid = (url.scheme() == "https" && url.host().is_some())
                || (url.scheme().contains('.')
                    && url.host().is_none()
                    && url.path().starts_with('/'));
            (url, valid)
        }
    };
    if valid && valid_endpoint(&url) && url.query().is_none() {
        Ok(url)
    } else {
        Err(AuthError::InvalidConfiguration)
    }
}

fn callback_code(
    redirect: &Url,
    state: &CsrfToken,
    callback: &Url,
) -> Result<AuthorizationCode, AuthError> {
    let mut target = callback.clone();
    target.set_query(None);
    if target != *redirect {
        return Err(AuthError::InvalidCallback);
    }
    let mut returned_state = None;
    let mut code = None;
    let mut error = None;
    for (name, value) in callback.query_pairs() {
        let destination = match name.as_ref() {
            "state" => &mut returned_state,
            "code" => &mut code,
            "error" => &mut error,
            _ => continue,
        };
        if destination.replace(value.into_owned()).is_some() {
            return Err(AuthError::InvalidCallback);
        }
    }
    if returned_state.map(CsrfToken::new).as_ref() != Some(state) {
        return Err(AuthError::InvalidCallback);
    }
    match (code, error.as_deref()) {
        (Some(code), None) if !code.is_empty() => Ok(AuthorizationCode::new(code)),
        (None, Some("access_denied")) => Err(AuthError::Denied),
        (None, Some(_)) => Err(AuthError::Provider),
        _ => Err(AuthError::InvalidCallback),
    }
}

fn basic_error(
    error: RequestTokenError<HttpError, oauth2::basic::BasicErrorResponse>,
) -> AuthError {
    match error {
        RequestTokenError::Request(error) => AuthError::Transport(error),
        RequestTokenError::ServerResponse(error) => match error.error() {
            BasicErrorResponseType::InvalidGrant => AuthError::Expired,
            BasicErrorResponseType::Extension(code) if code == "bad_refresh_token" => {
                AuthError::Expired
            }
            _ => AuthError::Provider,
        },
        _ => AuthError::Provider,
    }
}

fn device_error(error: RequestTokenError<HttpError, DeviceCodeErrorResponse>) -> AuthError {
    match error {
        RequestTokenError::Request(error) => AuthError::Transport(error),
        RequestTokenError::ServerResponse(error) => match error.error() {
            DeviceCodeErrorResponseType::AccessDenied => AuthError::Denied,
            DeviceCodeErrorResponseType::ExpiredToken => AuthError::Expired,
            _ => AuthError::Provider,
        },
        _ => AuthError::Provider,
    }
}

#[cfg(test)]
mod tests;
