use super::secure_store::{
    delete_provider_token, get_provider_token, set_provider_token, ProviderToken,
};
use super::{ConnectionState, OAuthStartResult, ProviderKey};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, Duration, Utc};
use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use url::Url;
use uuid::Uuid;

const USER_AGENT: &str = "Autopilot/0.1 (Operations)";
const DEFAULT_OAUTH_BROKER_URL: &str = "https://oauth-broker.vercel.app";

#[derive(Debug, Clone)]
struct PendingOAuth {
    state: String,
    scopes: Vec<String>,
    code_verifier: Option<String>,
    redirect_uri: String,
}

#[derive(Debug, Clone)]
struct OAuthConfig {
    client_id: String,
    client_secret: Option<String>,
    redirect_uri: String,
    auth_url: &'static str,
    token_url: &'static str,
    scope_delimiter: &'static str,
    supports_pkce: bool,
}

#[derive(Debug, Deserialize)]
struct GoogleTokenResponse {
    access_token: Option<String>,
    expires_in: Option<i64>,
    refresh_token: Option<String>,
    scope: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SlackOAuthResponse {
    ok: bool,
    error: Option<String>,
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
    scope: Option<String>,
    team: Option<SlackTeam>,
    authed_user: Option<SlackAuthedUser>,
}

#[derive(Debug, Deserialize)]
struct SlackTeam {
    id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SlackAuthedUser {
    id: Option<String>,
    access_token: Option<String>,
    scope: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SlackAuthTestResponse {
    ok: bool,
    user_id: Option<String>,
    team_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LinearOAuthResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    scope: Option<String>,
    expires_in: Option<i64>,
    error: Option<String>,
    error_description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitHubOAuthResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
    scope: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitHubUserResponse {
    login: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BrokerStartRequest {
    provider: String,
    state: String,
    scopes: Vec<String>,
    redirect_uri: String,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BrokerStartResponse {
    authorization_url: String,
    callback_scheme: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BrokerTokenRequest {
    provider: String,
    code: Option<String>,
    refresh_token: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BrokerTokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    scope: Option<String>,
    expires_in: Option<i64>,
    account_id: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GmailProfileResponse {
    #[serde(rename = "emailAddress")]
    email_address: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LinearGraphQLResponse<T> {
    data: Option<T>,
}

#[derive(Debug, Deserialize)]
struct LinearViewerData {
    viewer: Option<LinearViewer>,
}

#[derive(Debug, Deserialize)]
struct LinearViewer {
    id: Option<String>,
    email: Option<String>,
    name: Option<String>,
}

static PENDING_OAUTH: OnceLock<Mutex<HashMap<ProviderKey, PendingOAuth>>> = OnceLock::new();

fn pending_oauth() -> &'static Mutex<HashMap<ProviderKey, PendingOAuth>> {
    PENDING_OAUTH.get_or_init(|| Mutex::new(HashMap::new()))
}

fn http_client() -> Result<Client, String> {
    Client::builder()
        .user_agent(USER_AGENT)
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}"))
}

fn env_required(name: &str) -> Result<String, String> {
    std::env::var(name)
        .map_err(|_| format!("Missing required environment variable: {}", name))
        .and_then(|value| {
            let trimmed = value.trim().to_string();
            if trimmed.is_empty() {
                Err(format!(
                    "Environment variable '{}' is configured but empty",
                    name
                ))
            } else {
                Ok(trimmed)
            }
        })
}

fn env_optional(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn provider_redirect_var(provider: ProviderKey) -> &'static str {
    match provider {
        ProviderKey::Google => "AUTOPILOT_GOOGLE_REDIRECT_URI",
        ProviderKey::Slack => "AUTOPILOT_SLACK_REDIRECT_URI",
        ProviderKey::Linear => "AUTOPILOT_LINEAR_REDIRECT_URI",
        ProviderKey::GithubOps => "AUTOPILOT_GITHUB_REDIRECT_URI",
    }
}

fn redirect_uri_for_provider(provider: ProviderKey) -> String {
    env_optional(provider_redirect_var(provider)).unwrap_or_else(|| default_redirect_uri(provider))
}

fn oauth_broker_base_url() -> String {
    env_optional("AUTOPILOT_OAUTH_BROKER_URL")
        .unwrap_or_else(|| DEFAULT_OAUTH_BROKER_URL.to_string())
}

fn use_oauth_broker() -> bool {
    !matches!(
        env_optional("AUTOPILOT_OAUTH_DIRECT").as_deref(),
        Some("1") | Some("true")
    )
}

fn broker_endpoint(base: &str, path: &str) -> String {
    format!("{}{}", base.trim_end_matches('/'), path)
}

fn broker_post_json<Req: Serialize, Resp: DeserializeOwned>(
    client: &Client,
    base: &str,
    path: &str,
    payload: &Req,
) -> Result<Resp, String> {
    let endpoint = broker_endpoint(base, path);
    client
        .post(endpoint)
        .header(ACCEPT, "application/json")
        .json(payload)
        .send()
        .map_err(|e| format!("OAuth broker request failed: {e}"))?
        .error_for_status()
        .map_err(|e| format!("OAuth broker returned error status: {e}"))?
        .json::<Resp>()
        .map_err(|e| format!("Failed to parse OAuth broker response: {e}"))
}

fn default_redirect_uri(provider: ProviderKey) -> String {
    format!("autopilot://oauth/callback/{}", provider.as_str())
}

fn oauth_config(provider: ProviderKey) -> Result<OAuthConfig, String> {
    let (
        client_id_var,
        client_secret_var,
        redirect_var,
        auth_url,
        token_url,
        scope_delimiter,
        supports_pkce,
    ) = match provider {
        ProviderKey::Google => (
            "AUTOPILOT_GOOGLE_CLIENT_ID",
            Some("AUTOPILOT_GOOGLE_CLIENT_SECRET"),
            "AUTOPILOT_GOOGLE_REDIRECT_URI",
            "https://accounts.google.com/o/oauth2/v2/auth",
            "https://oauth2.googleapis.com/token",
            " ",
            true,
        ),
        ProviderKey::Slack => (
            "AUTOPILOT_SLACK_CLIENT_ID",
            Some("AUTOPILOT_SLACK_CLIENT_SECRET"),
            "AUTOPILOT_SLACK_REDIRECT_URI",
            "https://slack.com/oauth/v2/authorize",
            "https://slack.com/api/oauth.v2.access",
            ",",
            true,
        ),
        ProviderKey::Linear => (
            "AUTOPILOT_LINEAR_CLIENT_ID",
            Some("AUTOPILOT_LINEAR_CLIENT_SECRET"),
            "AUTOPILOT_LINEAR_REDIRECT_URI",
            "https://linear.app/oauth/authorize",
            "https://api.linear.app/oauth/token",
            " ",
            true,
        ),
        ProviderKey::GithubOps => (
            "AUTOPILOT_GITHUB_CLIENT_ID",
            Some("AUTOPILOT_GITHUB_CLIENT_SECRET"),
            "AUTOPILOT_GITHUB_REDIRECT_URI",
            "https://github.com/login/oauth/authorize",
            "https://github.com/login/oauth/access_token",
            " ",
            true,
        ),
    };

    let client_id = env_required(client_id_var)?;
    let client_secret = client_secret_var.and_then(env_optional);
    let redirect_uri = env_optional(redirect_var).unwrap_or_else(|| default_redirect_uri(provider));

    Ok(OAuthConfig {
        client_id,
        client_secret,
        redirect_uri,
        auth_url,
        token_url,
        scope_delimiter,
        supports_pkce,
    })
}

fn default_scopes(provider: ProviderKey) -> Vec<String> {
    match provider {
        ProviderKey::Google => vec![
            "https://www.googleapis.com/auth/calendar.events".to_string(),
            "https://www.googleapis.com/auth/gmail.modify".to_string(),
            "https://www.googleapis.com/auth/gmail.send".to_string(),
            "https://www.googleapis.com/auth/meetings.space.readonly".to_string(),
        ],
        ProviderKey::Slack => vec![
            "channels:read".to_string(),
            "channels:history".to_string(),
            "groups:read".to_string(),
            "groups:history".to_string(),
            "im:read".to_string(),
            "im:history".to_string(),
            "mpim:read".to_string(),
            "mpim:history".to_string(),
            "users:read".to_string(),
            "chat:write".to_string(),
            "reactions:write".to_string(),
        ],
        ProviderKey::Linear => vec!["read".to_string(), "write".to_string()],
        ProviderKey::GithubOps => vec![
            "repo".to_string(),
            "notifications".to_string(),
            "read:user".to_string(),
        ],
    }
}

fn generate_code_verifier() -> String {
    format!(
        "{}{}",
        Uuid::new_v4().as_simple(),
        Uuid::new_v4().as_simple()
    )
}

fn code_challenge_for(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

fn split_scopes(scopes: &str) -> Vec<String> {
    scopes
        .split(|c: char| c == ' ' || c == ',')
        .filter_map(|s| {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        })
        .collect()
}

fn parse_callback_code_and_state(callback_input: &str) -> Result<(String, Option<String>), String> {
    let input = callback_input.trim();
    if input.is_empty() {
        return Err("OAuth callback URL or authorization code is required".to_string());
    }

    if input.contains("://") {
        let url = Url::parse(input).map_err(|e| format!("Invalid callback URL: {e}"))?;
        let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
        if let Some(error) = query.get("error") {
            return Err(format!("OAuth authorization denied: {}", error));
        }
        let code = query.get("code").cloned().ok_or_else(|| {
            "OAuth callback URL did not contain an authorization code".to_string()
        })?;
        return Ok((code, query.get("state").cloned()));
    }

    if input.contains("code=") {
        let normalized = input.trim_start_matches('?');
        let query: HashMap<String, String> = url::form_urlencoded::parse(normalized.as_bytes())
            .into_owned()
            .collect();
        if let Some(code) = query.get("code") {
            return Ok((code.clone(), query.get("state").cloned()));
        }
    }

    Ok((input.to_string(), None))
}

fn account_id_google(client: &Client, access_token: &str) -> Option<String> {
    client
        .get("https://gmail.googleapis.com/gmail/v1/users/me/profile")
        .bearer_auth(access_token)
        .send()
        .ok()?
        .json::<GmailProfileResponse>()
        .ok()?
        .email_address
}

fn account_id_linear(client: &Client, access_token: &str) -> Option<String> {
    let response = client
        .post("https://api.linear.app/graphql")
        .bearer_auth(access_token)
        .json(&serde_json::json!({
          "query": "query ViewerInfo { viewer { id email name } }"
        }))
        .send()
        .ok()?
        .json::<LinearGraphQLResponse<LinearViewerData>>()
        .ok()?;

    let viewer = response.data?.viewer?;
    viewer
        .email
        .or(viewer.name)
        .or(viewer.id)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn account_id_github(client: &Client, access_token: &str) -> Option<String> {
    client
        .get("https://api.github.com/user")
        .bearer_auth(access_token)
        .header(ACCEPT, "application/vnd.github+json")
        .send()
        .ok()?
        .json::<GitHubUserResponse>()
        .ok()?
        .login
}

fn account_id_slack(client: &Client, access_token: &str) -> Option<String> {
    let response = client
        .post("https://slack.com/api/auth.test")
        .bearer_auth(access_token)
        .send()
        .ok()?
        .json::<SlackAuthTestResponse>()
        .ok()?;

    if !response.ok {
        return None;
    }

    let team_id = response.team_id?;
    let user_id = response.user_id?;
    Some(format!("{}:{}", team_id, user_id))
}

fn resolve_account_id(provider: ProviderKey, client: &Client, access_token: &str) -> String {
    match provider {
        ProviderKey::Google => {
            account_id_google(client, access_token).unwrap_or_else(|| "google-user".to_string())
        }
        ProviderKey::Slack => {
            account_id_slack(client, access_token).unwrap_or_else(|| "team:user".to_string())
        }
        ProviderKey::Linear => {
            account_id_linear(client, access_token).unwrap_or_else(|| "linear-user".to_string())
        }
        ProviderKey::GithubOps => {
            account_id_github(client, access_token).unwrap_or_else(|| "github-user".to_string())
        }
    }
}

fn exchange_code_google(
    client: &Client,
    config: &OAuthConfig,
    pending: &PendingOAuth,
    code: &str,
) -> Result<ProviderToken, String> {
    let mut form: Vec<(&str, String)> = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code.to_string()),
        ("client_id", config.client_id.clone()),
        ("redirect_uri", pending.redirect_uri.clone()),
    ];

    if let Some(secret) = &config.client_secret {
        form.push(("client_secret", secret.clone()));
    }

    if let Some(code_verifier) = &pending.code_verifier {
        form.push(("code_verifier", code_verifier.clone()));
    }

    let response = client
        .post(config.token_url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .form(&form)
        .send()
        .map_err(|e| format!("Google token exchange failed: {e}"))?
        .json::<GoogleTokenResponse>()
        .map_err(|e| format!("Failed to parse Google token response: {e}"))?;

    if let Some(err) = response.error {
        return Err(format!(
            "Google OAuth error: {}{}",
            err,
            response
                .error_description
                .map(|d| format!(" ({d})"))
                .unwrap_or_default()
        ));
    }

    let access_token = response
        .access_token
        .ok_or_else(|| "Google token response did not contain an access token".to_string())?;
    let refresh_token = response.refresh_token;
    let expires_at = response
        .expires_in
        .map(|seconds| (Utc::now() + Duration::seconds(seconds)).to_rfc3339());
    let scopes = response
        .scope
        .as_deref()
        .map(split_scopes)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| pending.scopes.clone());

    let account_id =
        account_id_google(client, &access_token).unwrap_or_else(|| "google-user".to_string());

    Ok(ProviderToken {
        provider: ProviderKey::Google,
        account_id,
        access_token,
        refresh_token,
        scopes,
        expires_at,
    })
}

fn exchange_code_slack(
    client: &Client,
    config: &OAuthConfig,
    pending: &PendingOAuth,
    code: &str,
) -> Result<ProviderToken, String> {
    let mut form: Vec<(&str, String)> = vec![
        ("code", code.to_string()),
        ("client_id", config.client_id.clone()),
        ("redirect_uri", pending.redirect_uri.clone()),
    ];

    let secret = config
        .client_secret
        .clone()
        .ok_or_else(|| "Missing AUTOPILOT_SLACK_CLIENT_SECRET".to_string())?;
    form.push(("client_secret", secret));

    let response = client
        .post(config.token_url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .form(&form)
        .send()
        .map_err(|e| format!("Slack token exchange failed: {e}"))?
        .json::<SlackOAuthResponse>()
        .map_err(|e| format!("Failed to parse Slack token response: {e}"))?;

    if !response.ok {
        return Err(format!(
            "Slack OAuth error: {}",
            response
                .error
                .unwrap_or_else(|| "unknown_error".to_string())
        ));
    }

    let user_token = response
        .authed_user
        .as_ref()
        .and_then(|u| u.access_token.clone());
    let access_token = user_token
        .or(response.access_token)
        .ok_or_else(|| "Slack token response did not contain an access token".to_string())?;

    let scopes = response
        .authed_user
        .as_ref()
        .and_then(|u| u.scope.as_deref())
        .map(split_scopes)
        .or_else(|| response.scope.as_deref().map(split_scopes))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| pending.scopes.clone());
    let expires_at = response
        .expires_in
        .map(|seconds| (Utc::now() + Duration::seconds(seconds)).to_rfc3339());

    let team_id = response
        .team
        .as_ref()
        .and_then(|team| team.id.clone())
        .unwrap_or_else(|| "team".to_string());
    let user_id = response
        .authed_user
        .as_ref()
        .and_then(|user| user.id.clone())
        .unwrap_or_else(|| "user".to_string());

    Ok(ProviderToken {
        provider: ProviderKey::Slack,
        account_id: format!("{}:{}", team_id, user_id),
        access_token,
        refresh_token: response.refresh_token,
        scopes,
        expires_at,
    })
}

fn exchange_code_linear(
    client: &Client,
    config: &OAuthConfig,
    pending: &PendingOAuth,
    code: &str,
) -> Result<ProviderToken, String> {
    let secret = config
        .client_secret
        .clone()
        .ok_or_else(|| "Missing AUTOPILOT_LINEAR_CLIENT_SECRET".to_string())?;

    let mut form: Vec<(&str, String)> = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code.to_string()),
        ("client_id", config.client_id.clone()),
        ("client_secret", secret),
        ("redirect_uri", pending.redirect_uri.clone()),
    ];

    if let Some(code_verifier) = &pending.code_verifier {
        form.push(("code_verifier", code_verifier.clone()));
    }

    let response = client
        .post(config.token_url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .form(&form)
        .send()
        .map_err(|e| format!("Linear token exchange failed: {e}"))?
        .json::<LinearOAuthResponse>()
        .map_err(|e| format!("Failed to parse Linear token response: {e}"))?;

    if let Some(err) = response.error {
        return Err(format!(
            "Linear OAuth error: {}{}",
            err,
            response
                .error_description
                .map(|d| format!(" ({d})"))
                .unwrap_or_default()
        ));
    }

    let access_token = response
        .access_token
        .ok_or_else(|| "Linear token response did not contain an access token".to_string())?;
    let expires_at = response
        .expires_in
        .map(|seconds| (Utc::now() + Duration::seconds(seconds)).to_rfc3339());
    let scopes = response
        .scope
        .as_deref()
        .map(split_scopes)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| pending.scopes.clone());
    let account_id =
        account_id_linear(client, &access_token).unwrap_or_else(|| "linear-user".to_string());

    Ok(ProviderToken {
        provider: ProviderKey::Linear,
        account_id,
        access_token,
        refresh_token: response.refresh_token,
        scopes,
        expires_at,
    })
}

fn exchange_code_github(
    client: &Client,
    config: &OAuthConfig,
    pending: &PendingOAuth,
    code: &str,
) -> Result<ProviderToken, String> {
    let secret = config
        .client_secret
        .clone()
        .ok_or_else(|| "Missing AUTOPILOT_GITHUB_CLIENT_SECRET".to_string())?;

    let mut form: Vec<(&str, String)> = vec![
        ("code", code.to_string()),
        ("client_id", config.client_id.clone()),
        ("client_secret", secret),
        ("redirect_uri", pending.redirect_uri.clone()),
    ];

    if let Some(code_verifier) = &pending.code_verifier {
        form.push(("code_verifier", code_verifier.clone()));
    }

    let response = client
        .post(config.token_url)
        .header(ACCEPT, "application/json")
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .form(&form)
        .send()
        .map_err(|e| format!("GitHub token exchange failed: {e}"))?
        .json::<GitHubOAuthResponse>()
        .map_err(|e| format!("Failed to parse GitHub token response: {e}"))?;

    if let Some(err) = response.error {
        return Err(format!(
            "GitHub OAuth error: {}{}",
            err,
            response
                .error_description
                .map(|d| format!(" ({d})"))
                .unwrap_or_default()
        ));
    }

    let access_token = response
        .access_token
        .ok_or_else(|| "GitHub token response did not contain an access token".to_string())?;
    let scopes = response
        .scope
        .as_deref()
        .map(split_scopes)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| pending.scopes.clone());
    let expires_at = response
        .expires_in
        .map(|seconds| (Utc::now() + Duration::seconds(seconds)).to_rfc3339());
    let account_id =
        account_id_github(client, &access_token).unwrap_or_else(|| "github-user".to_string());

    Ok(ProviderToken {
        provider: ProviderKey::GithubOps,
        account_id,
        access_token,
        refresh_token: response.refresh_token,
        scopes,
        expires_at,
    })
}

fn exchange_code_with_broker(
    client: &Client,
    provider: ProviderKey,
    pending: &PendingOAuth,
    code: &str,
) -> Result<ProviderToken, String> {
    let broker = oauth_broker_base_url();

    let payload = BrokerTokenRequest {
        provider: provider.as_str().to_string(),
        code: Some(code.to_string()),
        refresh_token: None,
        redirect_uri: Some(pending.redirect_uri.clone()),
        code_verifier: pending.code_verifier.clone(),
    };

    let response: BrokerTokenResponse =
        broker_post_json(client, &broker, "/v1/oauth/exchange", &payload)?;

    if let Some(err) = response.error {
        return Err(format!(
            "OAuth broker exchange error: {}{}",
            err,
            response
                .error_description
                .map(|d| format!(" ({d})"))
                .unwrap_or_default()
        ));
    }

    let access_token = response
        .access_token
        .ok_or_else(|| "OAuth broker exchange did not return an access token".to_string())?;
    let scopes = response
        .scope
        .as_deref()
        .map(split_scopes)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| pending.scopes.clone());
    let expires_at = response
        .expires_in
        .map(|seconds| (Utc::now() + Duration::seconds(seconds)).to_rfc3339());
    let account_id = response
        .account_id
        .unwrap_or_else(|| resolve_account_id(provider, client, &access_token));

    Ok(ProviderToken {
        provider,
        account_id,
        access_token,
        refresh_token: response.refresh_token,
        scopes,
        expires_at,
    })
}

fn refresh_with_broker(
    provider: ProviderKey,
    current: &ProviderToken,
) -> Result<ProviderToken, String> {
    let refresh_token = current.refresh_token.clone().ok_or_else(|| {
        format!(
            "Provider '{}' is missing a refresh token",
            provider.as_str()
        )
    })?;
    let broker = oauth_broker_base_url();
    let client = http_client()?;

    let payload = BrokerTokenRequest {
        provider: provider.as_str().to_string(),
        code: None,
        refresh_token: Some(refresh_token.clone()),
        redirect_uri: None,
        code_verifier: None,
    };

    let response: BrokerTokenResponse =
        broker_post_json(&client, &broker, "/v1/oauth/refresh", &payload)?;

    if let Some(err) = response.error {
        return Err(format!(
            "OAuth broker refresh error: {}{}",
            err,
            response
                .error_description
                .map(|d| format!(" ({d})"))
                .unwrap_or_default()
        ));
    }

    let access_token = response
        .access_token
        .ok_or_else(|| "OAuth broker refresh did not return an access token".to_string())?;
    let next_refresh_token = response.refresh_token.or(Some(refresh_token));
    let new_scopes = response
        .scope
        .as_deref()
        .map(split_scopes)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| current.scopes.clone());
    let new_expires_at = response
        .expires_in
        .map(|seconds| (Utc::now() + Duration::seconds(seconds)).to_rfc3339());

    let refreshed = ProviderToken {
        provider,
        account_id: current.account_id.clone(),
        access_token,
        refresh_token: next_refresh_token,
        scopes: new_scopes,
        expires_at: new_expires_at,
    };

    set_provider_token(provider, &refreshed)?;
    Ok(refreshed)
}

fn start_oauth_with_broker(
    client: &Client,
    provider: ProviderKey,
    scopes: Vec<String>,
    state: String,
    redirect_uri: String,
    code_verifier: Option<String>,
) -> Result<(String, String), String> {
    let broker = oauth_broker_base_url();
    let code_challenge = code_verifier.as_ref().map(|v| code_challenge_for(v));

    let payload = BrokerStartRequest {
        provider: provider.as_str().to_string(),
        state,
        scopes,
        redirect_uri: redirect_uri.clone(),
        code_challenge,
        code_challenge_method: Some("S256".to_string()),
    };

    let response: BrokerStartResponse =
        broker_post_json(client, &broker, "/v1/oauth/start", &payload)?;
    Ok((
        response.authorization_url,
        response.callback_scheme.unwrap_or(redirect_uri),
    ))
}

fn refresh_google_token(current: &ProviderToken) -> Result<ProviderToken, String> {
    let refresh_token = current
        .refresh_token
        .clone()
        .ok_or_else(|| "Google token is missing a refresh token".to_string())?;

    let config = oauth_config(ProviderKey::Google)?;
    let client = http_client()?;

    let mut form: Vec<(&str, String)> = vec![
        ("grant_type", "refresh_token".to_string()),
        ("refresh_token", refresh_token.clone()),
        ("client_id", config.client_id.clone()),
    ];

    if let Some(secret) = config.client_secret {
        form.push(("client_secret", secret));
    }

    let response = client
        .post(config.token_url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .form(&form)
        .send()
        .map_err(|e| format!("Google token refresh failed: {e}"))?
        .json::<GoogleTokenResponse>()
        .map_err(|e| format!("Failed to parse Google refresh response: {e}"))?;

    if let Some(err) = response.error {
        return Err(format!(
            "Google token refresh error: {}{}",
            err,
            response
                .error_description
                .map(|d| format!(" ({d})"))
                .unwrap_or_default()
        ));
    }

    let new_access_token = response
        .access_token
        .ok_or_else(|| "Google refresh response did not contain an access token".to_string())?;
    let new_expires_at = response
        .expires_in
        .map(|seconds| (Utc::now() + Duration::seconds(seconds)).to_rfc3339());
    let new_scopes = response
        .scope
        .as_deref()
        .map(split_scopes)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| current.scopes.clone());

    let refreshed = ProviderToken {
        provider: current.provider,
        account_id: current.account_id.clone(),
        access_token: new_access_token,
        refresh_token: Some(refresh_token),
        scopes: new_scopes,
        expires_at: new_expires_at,
    };

    set_provider_token(ProviderKey::Google, &refreshed)?;
    Ok(refreshed)
}

fn refresh_slack_token(current: &ProviderToken) -> Result<ProviderToken, String> {
    let refresh_token = current
        .refresh_token
        .clone()
        .ok_or_else(|| "Slack token is missing a refresh token".to_string())?;

    let config = oauth_config(ProviderKey::Slack)?;
    let client = http_client()?;
    let secret = config
        .client_secret
        .clone()
        .ok_or_else(|| "Missing AUTOPILOT_SLACK_CLIENT_SECRET".to_string())?;

    let form: Vec<(&str, String)> = vec![
        ("grant_type", "refresh_token".to_string()),
        ("refresh_token", refresh_token),
        ("client_id", config.client_id.clone()),
        ("client_secret", secret),
    ];

    let response = client
        .post(config.token_url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .form(&form)
        .send()
        .map_err(|e| format!("Slack token refresh failed: {e}"))?
        .json::<SlackOAuthResponse>()
        .map_err(|e| format!("Failed to parse Slack refresh response: {e}"))?;

    if !response.ok {
        return Err(format!(
            "Slack token refresh error: {}",
            response
                .error
                .unwrap_or_else(|| "unknown_error".to_string())
        ));
    }

    let new_access_token = response
        .access_token
        .or_else(|| {
            response
                .authed_user
                .as_ref()
                .and_then(|u| u.access_token.clone())
        })
        .ok_or_else(|| "Slack refresh response did not contain an access token".to_string())?;
    let new_refresh_token = response
        .refresh_token
        .ok_or_else(|| "Slack refresh response did not contain a refresh token".to_string())?;
    let new_expires_at = response
        .expires_in
        .map(|seconds| (Utc::now() + Duration::seconds(seconds)).to_rfc3339());
    let new_scopes = response
        .authed_user
        .as_ref()
        .and_then(|u| u.scope.as_deref())
        .map(split_scopes)
        .or_else(|| response.scope.as_deref().map(split_scopes))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| current.scopes.clone());

    let refreshed = ProviderToken {
        provider: current.provider,
        account_id: current.account_id.clone(),
        access_token: new_access_token,
        refresh_token: Some(new_refresh_token),
        scopes: new_scopes,
        expires_at: new_expires_at,
    };

    set_provider_token(ProviderKey::Slack, &refreshed)?;
    Ok(refreshed)
}

fn refresh_linear_token(current: &ProviderToken) -> Result<ProviderToken, String> {
    let refresh_token = current
        .refresh_token
        .clone()
        .ok_or_else(|| "Linear token is missing a refresh token".to_string())?;

    let config = oauth_config(ProviderKey::Linear)?;
    let client = http_client()?;

    let secret = config
        .client_secret
        .clone()
        .ok_or_else(|| "Missing AUTOPILOT_LINEAR_CLIENT_SECRET".to_string())?;

    let form: Vec<(&str, String)> = vec![
        ("grant_type", "refresh_token".to_string()),
        ("refresh_token", refresh_token.clone()),
        ("client_id", config.client_id.clone()),
        ("client_secret", secret),
    ];

    let response = client
        .post(config.token_url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .form(&form)
        .send()
        .map_err(|e| format!("Linear token refresh failed: {e}"))?
        .json::<LinearOAuthResponse>()
        .map_err(|e| format!("Failed to parse Linear refresh response: {e}"))?;

    if let Some(err) = response.error {
        return Err(format!(
            "Linear token refresh error: {}{}",
            err,
            response
                .error_description
                .map(|d| format!(" ({d})"))
                .unwrap_or_default()
        ));
    }

    let new_access_token = response
        .access_token
        .ok_or_else(|| "Linear refresh response did not contain an access token".to_string())?;
    let next_refresh_token = response.refresh_token.unwrap_or(refresh_token);
    let new_expires_at = response
        .expires_in
        .map(|seconds| (Utc::now() + Duration::seconds(seconds)).to_rfc3339());
    let new_scopes = response
        .scope
        .as_deref()
        .map(split_scopes)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| current.scopes.clone());

    let refreshed = ProviderToken {
        provider: current.provider,
        account_id: current.account_id.clone(),
        access_token: new_access_token,
        refresh_token: Some(next_refresh_token),
        scopes: new_scopes,
        expires_at: new_expires_at,
    };

    set_provider_token(ProviderKey::Linear, &refreshed)?;
    Ok(refreshed)
}

fn refresh_github_token(current: &ProviderToken) -> Result<ProviderToken, String> {
    let refresh_token = current
        .refresh_token
        .clone()
        .ok_or_else(|| "GitHub token is missing a refresh token".to_string())?;

    let config = oauth_config(ProviderKey::GithubOps)?;
    let client = http_client()?;

    let mut form: Vec<(&str, String)> = vec![
        ("grant_type", "refresh_token".to_string()),
        ("refresh_token", refresh_token),
        ("client_id", config.client_id.clone()),
    ];

    if let Some(secret) = config.client_secret {
        form.push(("client_secret", secret));
    }

    let response = client
        .post(config.token_url)
        .header(ACCEPT, "application/json")
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .form(&form)
        .send()
        .map_err(|e| format!("GitHub token refresh failed: {e}"))?
        .json::<GitHubOAuthResponse>()
        .map_err(|e| format!("Failed to parse GitHub refresh response: {e}"))?;

    if let Some(err) = response.error {
        return Err(format!(
            "GitHub token refresh error: {}{}",
            err,
            response
                .error_description
                .map(|d| format!(" ({d})"))
                .unwrap_or_default()
        ));
    }

    let new_access_token = response
        .access_token
        .ok_or_else(|| "GitHub refresh response did not contain an access token".to_string())?;
    let next_refresh_token = response.refresh_token.or(current.refresh_token.clone());
    let new_expires_at = response
        .expires_in
        .map(|seconds| (Utc::now() + Duration::seconds(seconds)).to_rfc3339());
    let new_scopes = response
        .scope
        .as_deref()
        .map(split_scopes)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| current.scopes.clone());

    let refreshed = ProviderToken {
        provider: current.provider,
        account_id: current.account_id.clone(),
        access_token: new_access_token,
        refresh_token: next_refresh_token,
        scopes: new_scopes,
        expires_at: new_expires_at,
    };

    set_provider_token(ProviderKey::GithubOps, &refreshed)?;
    Ok(refreshed)
}

fn refresh_provider_token(
    provider: ProviderKey,
    current: &ProviderToken,
) -> Result<ProviderToken, String> {
    if use_oauth_broker() {
        return refresh_with_broker(provider, current);
    }

    match provider {
        ProviderKey::Google => refresh_google_token(current),
        ProviderKey::Slack => refresh_slack_token(current),
        ProviderKey::Linear => refresh_linear_token(current),
        ProviderKey::GithubOps => refresh_github_token(current),
    }
}

fn token_needs_refresh(token: &ProviderToken) -> bool {
    match token.expires_at.as_deref() {
        Some(expires_at) => DateTime::parse_from_rfc3339(expires_at)
            .map(|expires| expires.with_timezone(&Utc) <= Utc::now() + Duration::seconds(60))
            .unwrap_or(false),
        None => false,
    }
}

pub fn get_valid_provider_token(provider: ProviderKey) -> Result<ProviderToken, String> {
    let token = get_provider_token(provider)?
        .ok_or_else(|| format!("Provider '{}' is not connected", provider.as_str()))?;

    if token_needs_refresh(&token) {
        return refresh_provider_token(provider, &token);
    }

    Ok(token)
}

fn disconnected_state(provider: ProviderKey, last_error: Option<String>) -> ConnectionState {
    ConnectionState {
        provider,
        status: "disconnected".to_string(),
        connected_account_id: None,
        scopes: Vec::new(),
        expires_at: None,
        last_error,
    }
}

fn connected_state_from_token(token: ProviderToken) -> ConnectionState {
    ConnectionState {
        provider: token.provider,
        status: "connected".to_string(),
        connected_account_id: Some(token.account_id),
        scopes: token.scopes,
        expires_at: token.expires_at,
        last_error: None,
    }
}

pub fn restore_connections() -> Result<Vec<ConnectionState>, String> {
    let providers = [
        ProviderKey::Google,
        ProviderKey::Slack,
        ProviderKey::Linear,
        ProviderKey::GithubOps,
    ];

    let mut states = Vec::with_capacity(providers.len());

    for provider in providers {
        let stored = get_provider_token(provider)?;
        let state = match stored {
            None => disconnected_state(provider, None),
            Some(token) => {
                if token_needs_refresh(&token) {
                    match refresh_provider_token(provider, &token) {
                        Ok(refreshed) => connected_state_from_token(refreshed),
                        Err(e) => {
                            let _ = delete_provider_token(provider);
                            disconnected_state(provider, Some(e))
                        }
                    }
                } else {
                    connected_state_from_token(token)
                }
            }
        };

        states.push(state);
    }

    Ok(states)
}

pub fn start_oauth(provider: ProviderKey, scopes: Vec<String>) -> Result<OAuthStartResult, String> {
    let state = Uuid::new_v4().to_string();
    let scopes = if scopes.is_empty() {
        default_scopes(provider)
    } else {
        scopes
    };
    let redirect_uri = redirect_uri_for_provider(provider);
    let code_verifier = Some(generate_code_verifier());
    let client = http_client()?;

    let (authorization_url, callback_scheme) = if use_oauth_broker() {
        start_oauth_with_broker(
            &client,
            provider,
            scopes.clone(),
            state.clone(),
            redirect_uri.clone(),
            code_verifier.clone(),
        )?
    } else {
        let config = oauth_config(provider)?;
        let mut url = Url::parse(config.auth_url)
            .map_err(|e| format!("Invalid OAuth authorization URL: {e}"))?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("response_type", "code");
            query.append_pair("client_id", &config.client_id);
            query.append_pair("redirect_uri", &config.redirect_uri);
            query.append_pair("state", &state);
            query.append_pair("scope", &scopes.join(config.scope_delimiter));

            if provider == ProviderKey::Google {
                query.append_pair("access_type", "offline");
                query.append_pair("prompt", "consent");
                query.append_pair("include_granted_scopes", "true");
            }

            if let Some(verifier) = &code_verifier {
                query.append_pair("code_challenge", &code_challenge_for(verifier));
                query.append_pair("code_challenge_method", "S256");
            }
        }

        (url.to_string(), config.redirect_uri)
    };

    let mut pending = pending_oauth()
        .lock()
        .map_err(|_| "Failed to lock OAuth state".to_string())?;
    pending.insert(
        provider,
        PendingOAuth {
            state: state.clone(),
            scopes: scopes.clone(),
            code_verifier,
            redirect_uri: redirect_uri.clone(),
        },
    );

    Ok(OAuthStartResult {
        provider,
        authorization_url,
        state,
        callback_scheme,
    })
}

pub fn complete_oauth(
    provider: ProviderKey,
    callback_url_or_code: String,
) -> Result<ConnectionState, String> {
    let (code, callback_state) = parse_callback_code_and_state(&callback_url_or_code)?;

    let mut pending = pending_oauth()
        .lock()
        .map_err(|_| "Failed to lock OAuth state".to_string())?;

    let pending_state = pending.remove(&provider).ok_or_else(|| {
        format!(
            "No OAuth session pending for provider '{}'. Start OAuth first.",
            provider.as_str()
        )
    })?;
    drop(pending);

    if let Some(state) = callback_state {
        if state != pending_state.state {
            return Err("OAuth callback state mismatch".to_string());
        }
    }

    let client = http_client()?;

    let token = if use_oauth_broker() {
        exchange_code_with_broker(&client, provider, &pending_state, &code)?
    } else {
        let config = oauth_config(provider)?;
        match provider {
            ProviderKey::Google => exchange_code_google(&client, &config, &pending_state, &code)?,
            ProviderKey::Slack => exchange_code_slack(&client, &config, &pending_state, &code)?,
            ProviderKey::Linear => exchange_code_linear(&client, &config, &pending_state, &code)?,
            ProviderKey::GithubOps => {
                exchange_code_github(&client, &config, &pending_state, &code)?
            }
        }
    };

    set_provider_token(provider, &token)?;

    Ok(ConnectionState {
        provider,
        status: "connected".to_string(),
        connected_account_id: Some(token.account_id),
        scopes: token.scopes,
        expires_at: token.expires_at,
        last_error: None,
    })
}
