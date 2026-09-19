use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use keyring::Entry;
use rand::{distr::Alphanumeric, Rng};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::TcpListener;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tiny_http::{Header, Response, Server, StatusCode};
use url::Url;
use uuid::Uuid;

const LINEAR_API: &str = "https://api.linear.app/graphql";
const LINEAR_AUTHORIZE: &str = "https://linear.app/oauth/authorize";
const LINEAR_TOKEN: &str = "https://api.linear.app/oauth/token";
const BUNDLED_LINEAR_CLIENT_ID: &str = "4b646209b6138bfe52d0357349886f64";
const LINEAR_OAUTH_PORT: u16 = 45_459;
const LINEAR_REDIRECT_URI: &str = "http://localhost:45459/oauth/linear/callback";
const KEYRING_SERVICE: &str = "com.autopilot.app.linear";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredOAuthCredential {
    access_token: String,
    refresh_token: String,
    expires_at: i64,
    client_id: String,
}

#[derive(Debug, Deserialize)]
struct OAuthTokenResponse {
    access_token: String,
    refresh_token: String,
    expires_in: i64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LinearOAuthResult {
    connection: Option<IssueConnection>,
    error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct IssueConnection {
    pub id: String,
    pub workspace_id: String,
    pub workspace_name: String,
    pub viewer_id: String,
    pub viewer_name: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct IssueOption {
    pub id: String,
    pub name: String,
    pub key: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LinearConnectionOptions {
    pub teams: Vec<IssueOption>,
    pub projects: Vec<IssueOption>,
    pub states: Vec<LinearStateOption>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LinearStateOption {
    pub id: String,
    pub name: String,
    pub category: String,
    pub team_id: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct IssueState {
    pub id: String,
    pub name: String,
    pub category: String,
    pub color: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct IssueUser {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct IssueContainer {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    pub id: String,
    pub identifier: String,
    pub title: String,
    pub description: String,
    pub url: Option<String>,
    pub state: IssueState,
    pub priority: Option<u64>,
    pub priority_label: Option<String>,
    pub assignee: Option<IssueUser>,
    pub team: Option<IssueContainer>,
    pub project: Option<IssueContainer>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct IssuePage {
    pub issues: Vec<Issue>,
    pub end_cursor: Option<String>,
    pub has_next_page: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateIssueInput {
    pub team_id: String,
    pub title: String,
    pub description: Option<String>,
    pub project_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateIssueInput {
    pub title: Option<String>,
    pub description: Option<String>,
    pub state_id: Option<String>,
    pub priority: Option<u64>,
}

fn entry(connection_id: &str) -> Result<Entry, String> {
    Entry::new(KEYRING_SERVICE, connection_id).map_err(|error| error.to_string())
}

fn stored_credential(connection_id: &str) -> Result<String, String> {
    entry(connection_id)?
        .get_password()
        .map_err(|_| "Linear connection credentials are unavailable. Reconnect Linear.".to_string())
}

fn linear_client_id(configured_client_id: Option<String>) -> Result<String, String> {
    configured_client_id
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var("LINEAR_CLIENT_ID").ok())
        .or_else(|| option_env!("LINEAR_CLIENT_ID").map(str::to_owned))
        .or_else(|| Some(BUNDLED_LINEAR_CLIENT_ID.to_string()))
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            "Linear OAuth is not configured. Add the app client ID in Settings → Integrations."
                .to_string()
        })
}

fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

async fn authorization(connection_id: &str) -> Result<String, String> {
    let stored = stored_credential(connection_id)?;
    let Ok(mut credential) = serde_json::from_str::<StoredOAuthCredential>(&stored) else {
        // Preserve connections created before OAuth support was added.
        return Ok(stored);
    };
    if credential.expires_at > chrono::Utc::now().timestamp() + 60 {
        return Ok(format!("Bearer {}", credential.access_token));
    }
    let response = reqwest::Client::new()
        .post(LINEAR_TOKEN)
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", credential.refresh_token.as_str()),
            ("client_id", credential.client_id.as_str()),
        ])
        .send()
        .await
        .map_err(|error| format!("Failed to refresh Linear access: {error}"))?;
    if !response.status().is_success() {
        return Err("Linear authorization expired. Reconnect Linear.".to_string());
    }
    let refreshed: OAuthTokenResponse = response
        .json()
        .await
        .map_err(|error| format!("Linear returned invalid authorization data: {error}"))?;
    credential.access_token = refreshed.access_token;
    credential.refresh_token = refreshed.refresh_token;
    credential.expires_at = chrono::Utc::now().timestamp() + refreshed.expires_in;
    entry(connection_id)?
        .set_password(&serde_json::to_string(&credential).map_err(|error| error.to_string())?)
        .map_err(|error| format!("Failed to update Linear credentials: {error}"))?;
    Ok(format!("Bearer {}", credential.access_token))
}

async fn graphql(authorization: &str, query: &str, variables: Value) -> Result<Value, String> {
    let response = reqwest::Client::new()
        .post(LINEAR_API)
        .header("Authorization", authorization)
        .json(&json!({ "query": query, "variables": variables }))
        .send()
        .await
        .map_err(|error| format!("Failed to reach Linear: {error}"))?;
    let status = response.status();
    let body: Value = response
        .json()
        .await
        .map_err(|error| format!("Linear returned invalid JSON: {error}"))?;
    if !status.is_success() {
        return Err(format!("Linear request failed ({status})"));
    }
    if let Some(errors) = body.get("errors").and_then(Value::as_array) {
        if !errors.is_empty() {
            let message = errors
                .iter()
                .filter_map(|error| error.get("message").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(if message.is_empty() {
                "Linear returned an error".into()
            } else {
                message
            });
        }
    }
    body.get("data")
        .cloned()
        .ok_or_else(|| "Linear returned no data".to_string())
}

fn required_string(value: &Value, key: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("Linear response is missing {key}"))
}

fn parse_container(value: Option<&Value>) -> Option<IssueContainer> {
    let value = value?.as_object()?;
    Some(IssueContainer {
        id: value.get("id")?.as_str()?.to_owned(),
        name: value.get("name")?.as_str()?.to_owned(),
    })
}

fn parse_issue(value: &Value) -> Result<Issue, String> {
    let state = value
        .get("state")
        .ok_or_else(|| "Linear issue is missing state".to_string())?;
    Ok(Issue {
        id: required_string(value, "id")?,
        identifier: required_string(value, "identifier")?,
        title: required_string(value, "title")?,
        description: value
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        url: value.get("url").and_then(Value::as_str).map(str::to_owned),
        state: IssueState {
            id: required_string(state, "id")?,
            name: required_string(state, "name")?,
            category: required_string(state, "type")?.to_lowercase(),
            color: state
                .get("color")
                .and_then(Value::as_str)
                .map(str::to_owned),
        },
        priority: value
            .get("priority")
            .and_then(Value::as_u64)
            .filter(|priority| *priority > 0),
        priority_label: value
            .get("priorityLabel")
            .and_then(Value::as_str)
            .filter(|label| !label.is_empty())
            .map(str::to_owned),
        assignee: value.get("assignee").and_then(|user| {
            Some(IssueUser {
                id: user.get("id")?.as_str()?.to_owned(),
                name: user.get("name")?.as_str()?.to_owned(),
            })
        }),
        team: parse_container(value.get("team")),
        project: parse_container(value.get("project")),
        created_at: required_string(value, "createdAt")?,
        updated_at: required_string(value, "updatedAt")?,
    })
}

async fn create_connection(authorization: &str) -> Result<IssueConnection, String> {
    let data = graphql(
        authorization,
        "query Connection { viewer { id name organization { id name } } }",
        json!({}),
    )
    .await?;
    let viewer = data
        .get("viewer")
        .ok_or_else(|| "Linear returned no viewer".to_string())?;
    let workspace = viewer
        .get("organization")
        .ok_or_else(|| "Linear returned no workspace".to_string())?;
    Ok(IssueConnection {
        id: Uuid::new_v4().to_string(),
        workspace_id: required_string(workspace, "id")?,
        workspace_name: required_string(workspace, "name")?,
        viewer_id: required_string(viewer, "id")?,
        viewer_name: required_string(viewer, "name")?,
    })
}

#[tauri::command]
pub async fn connect_linear_api_key(api_key: String) -> Result<IssueConnection, String> {
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err("Enter a Linear personal API key.".to_string());
    }
    let connection = create_connection(api_key).await?;
    entry(&connection.id)?
        .set_password(api_key)
        .map_err(|error| format!("Failed to store Linear credentials: {error}"))?;
    Ok(connection)
}

async fn finish_oauth(
    code: &str,
    verifier: &str,
    client_id: &str,
    redirect_uri: &str,
) -> Result<IssueConnection, String> {
    let response = reqwest::Client::new()
        .post(LINEAR_TOKEN)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("client_id", client_id),
            ("code_verifier", verifier),
        ])
        .send()
        .await
        .map_err(|error| format!("Failed to complete Linear authorization: {error}"))?;
    if !response.status().is_success() {
        return Err("Linear rejected the authorization request. Try connecting again.".to_string());
    }
    let token: OAuthTokenResponse = response
        .json()
        .await
        .map_err(|error| format!("Linear returned invalid authorization data: {error}"))?;
    let connection = create_connection(&format!("Bearer {}", token.access_token)).await?;
    let credential = StoredOAuthCredential {
        access_token: token.access_token,
        refresh_token: token.refresh_token,
        expires_at: chrono::Utc::now().timestamp() + token.expires_in,
        client_id: client_id.to_owned(),
    };
    entry(&connection.id)?
        .set_password(&serde_json::to_string(&credential).map_err(|error| error.to_string())?)
        .map_err(|error| format!("Failed to store Linear credentials: {error}"))?;
    Ok(connection)
}

#[tauri::command]
pub fn begin_linear_oauth(app: AppHandle, client_id: Option<String>) -> Result<String, String> {
    let client_id = linear_client_id(client_id)?;
    let listener = TcpListener::bind(("127.0.0.1", LINEAR_OAUTH_PORT)).map_err(|_| {
        "A Linear sign-in is already running. Finish it or try again in five minutes.".to_string()
    })?;
    let server = Server::from_listener(listener, None)
        .map_err(|error| format!("Failed to start the Linear sign-in callback: {error}"))?;
    let redirect_uri = LINEAR_REDIRECT_URI.to_string();
    let state: String = rand::rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect();
    let verifier: String = rand::rng()
        .sample_iter(&Alphanumeric)
        .take(64)
        .map(char::from)
        .collect();
    let challenge = pkce_challenge(&verifier);
    let mut authorize_url = Url::parse(LINEAR_AUTHORIZE).map_err(|error| error.to_string())?;
    authorize_url
        .query_pairs_mut()
        .append_pair("client_id", &client_id)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", "read,write")
        .append_pair("actor", "user")
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");

    std::thread::spawn(move || {
        let result = (|| -> Result<IssueConnection, String> {
            let Some(request) = server
                .recv_timeout(Duration::from_secs(300))
                .map_err(|error| error.to_string())?
            else {
                return Err("Linear sign-in timed out. Try connecting again.".to_string());
            };
            let callback = Url::parse(&format!("http://localhost{}", request.url()))
                .map_err(|_| "Linear returned an invalid callback.".to_string())?;
            let params = callback
                .query_pairs()
                .collect::<std::collections::HashMap<_, _>>();
            let callback_state = params
                .get("state")
                .map(|value| value.as_ref())
                .unwrap_or_default();
            let code = params.get("code").map(|value| value.as_ref());
            let error = params.get("error").map(|value| value.as_ref());
            let outcome = if callback.path() != "/oauth/linear/callback" || callback_state != state
            {
                Err("Linear sign-in could not be verified. Try again.".to_string())
            } else if let Some(error) = error {
                Err(format!("Linear sign-in was not completed: {error}"))
            } else if let Some(code) = code {
                tauri::async_runtime::block_on(finish_oauth(
                    code,
                    &verifier,
                    &client_id,
                    &redirect_uri,
                ))
            } else {
                Err("Linear did not return an authorization code.".to_string())
            };
            let (status, message) = if outcome.is_ok() {
                (
                    StatusCode(200),
                    "Linear is connected. You can close this tab and return to Autopilot.",
                )
            } else {
                (
                    StatusCode(400),
                    "Linear could not be connected. Return to Autopilot for details.",
                )
            };
            let header = Header::from_bytes("Content-Type", "text/html; charset=utf-8")
                .expect("valid header");
            let html = format!("<!doctype html><meta name=viewport content=\"width=device-width\"><title>Autopilot</title><body style=\"font:16px system-ui;max-width:34rem;margin:20vh auto;padding:0 24px;background:#111;color:#eee\"><h1 style=\"font-size:22px\">{message}</h1></body>");
            let _ = request.respond(
                Response::from_string(html)
                    .with_status_code(status)
                    .with_header(header),
            );
            outcome
        })();
        let payload = match result {
            Ok(connection) => LinearOAuthResult {
                connection: Some(connection),
                error: None,
            },
            Err(error) => LinearOAuthResult {
                connection: None,
                error: Some(error),
            },
        };
        let _ = app.emit("linear-oauth-complete", payload);
    });
    Ok(authorize_url.into())
}

#[tauri::command]
pub fn disconnect_linear(connection_id: String) -> Result<(), String> {
    match entry(&connection_id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(format!("Failed to remove Linear credentials: {error}")),
    }
}

#[tauri::command]
pub async fn get_linear_connection_options(
    connection_id: String,
) -> Result<LinearConnectionOptions, String> {
    let data = graphql(&authorization(&connection_id).await?, "query Options { teams { nodes { id name key states { nodes { id name type } } } } projects(first: 100) { nodes { id name } } }", json!({})).await?;
    let parse = |key: &str| -> Vec<IssueOption> {
        data.get(key)
            .and_then(|value| value.get("nodes"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|value| {
                Some(IssueOption {
                    id: value.get("id")?.as_str()?.to_owned(),
                    name: value.get("name")?.as_str()?.to_owned(),
                    key: value.get("key").and_then(Value::as_str).map(str::to_owned),
                })
            })
            .collect()
    };
    let states = data
        .pointer("/teams/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|team| {
            let team_id = team
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            team.pointer("/states/nodes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(move |state| {
                    Some(LinearStateOption {
                        id: state.get("id")?.as_str()?.to_owned(),
                        name: state.get("name")?.as_str()?.to_owned(),
                        category: state.get("type")?.as_str()?.to_lowercase(),
                        team_id: team_id.clone(),
                    })
                })
        })
        .collect();
    Ok(LinearConnectionOptions {
        teams: parse("teams"),
        projects: parse("projects"),
        states,
    })
}

const ISSUE_FIELDS: &str = "id identifier title description url priority priorityLabel createdAt updatedAt state { id name type color } assignee { id name } team { id name } project { id name }";

#[tauri::command]
pub async fn list_linear_issues(
    connection_id: String,
    team_ids: Vec<String>,
    project_ids: Vec<String>,
    cursor: Option<String>,
) -> Result<IssuePage, String> {
    let query = format!("query Issues($after: String) {{ viewer {{ assignedIssues(first: 50, after: $after, orderBy: updatedAt) {{ nodes {{ {ISSUE_FIELDS} }} pageInfo {{ hasNextPage endCursor }} }} }} }}");
    let data = graphql(
        &authorization(&connection_id).await?,
        &query,
        json!({ "after": cursor }),
    )
    .await?;
    let connection = data
        .pointer("/viewer/assignedIssues")
        .ok_or_else(|| "Linear returned no assigned issues".to_string())?;
    let issues = connection
        .get("nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(parse_issue)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|issue| {
            (team_ids.is_empty()
                || issue
                    .team
                    .as_ref()
                    .is_some_and(|team| team_ids.contains(&team.id)))
                && (project_ids.is_empty()
                    || issue
                        .project
                        .as_ref()
                        .is_some_and(|project| project_ids.contains(&project.id)))
                && !matches!(
                    issue.state.category.as_str(),
                    "completed" | "canceled" | "cancelled"
                )
        })
        .collect();
    let page_info = connection.get("pageInfo").unwrap_or(&Value::Null);
    Ok(IssuePage {
        issues,
        end_cursor: page_info
            .get("endCursor")
            .and_then(Value::as_str)
            .map(str::to_owned),
        has_next_page: page_info
            .get("hasNextPage")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

#[tauri::command]
pub async fn create_linear_issue(
    connection_id: String,
    input: CreateIssueInput,
) -> Result<Issue, String> {
    if input.title.trim().is_empty() {
        return Err("Issue title is required".to_string());
    }
    let query = format!("mutation Create($input: IssueCreateInput!) {{ issueCreate(input: $input) {{ success issue {{ {ISSUE_FIELDS} }} }} }}");
    let mut payload = json!({ "teamId": input.team_id, "title": input.title.trim(), "description": input.description.unwrap_or_default() });
    if let Some(project_id) = input.project_id {
        payload["projectId"] = json!(project_id);
    }
    let data = graphql(
        &authorization(&connection_id).await?,
        &query,
        json!({ "input": payload }),
    )
    .await?;
    parse_issue(
        data.pointer("/issueCreate/issue")
            .ok_or_else(|| "Linear did not create the issue".to_string())?,
    )
}

#[tauri::command]
pub async fn update_linear_issue(
    connection_id: String,
    issue_id: String,
    input: UpdateIssueInput,
) -> Result<Issue, String> {
    let query = format!("mutation Update($id: String!, $input: IssueUpdateInput!) {{ issueUpdate(id: $id, input: $input) {{ success issue {{ {ISSUE_FIELDS} }} }} }}");
    let mut payload = serde_json::Map::new();
    if let Some(title) = input.title {
        if title.trim().is_empty() {
            return Err("Issue title is required".to_string());
        }
        payload.insert("title".into(), json!(title.trim()));
    }
    if let Some(description) = input.description {
        payload.insert("description".into(), json!(description));
    }
    if let Some(state_id) = input.state_id {
        payload.insert("stateId".into(), json!(state_id));
    }
    if let Some(priority) = input.priority {
        payload.insert("priority".into(), json!(priority));
    }
    let data = graphql(
        &authorization(&connection_id).await?,
        &query,
        json!({ "id": issue_id, "input": payload }),
    )
    .await?;
    parse_issue(
        data.pointer("/issueUpdate/issue")
            .ok_or_else(|| "Linear did not update the issue".to_string())?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_linear_issue_without_optional_fields() {
        let issue = parse_issue(&json!({
            "id": "issue", "identifier": "ENG-1", "title": "Test", "description": null,
            "url": "https://linear.app/issue/ENG-1", "priority": 0, "priorityLabel": "No priority",
            "createdAt": "2026-01-01", "updatedAt": "2026-01-02",
            "state": { "id": "state", "name": "Todo", "type": "unstarted", "color": "#fff" },
            "assignee": null, "team": { "id": "team", "name": "Engineering" }, "project": null
        }))
        .unwrap();
        assert_eq!(issue.identifier, "ENG-1");
        assert_eq!(issue.state.category, "unstarted");
        assert_eq!(issue.priority, None);
    }

    #[test]
    fn creates_the_standard_pkce_challenge() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn prefers_a_client_id_from_settings() {
        assert_eq!(
            linear_client_id(Some("  configured-client-id  ".to_string())).unwrap(),
            "configured-client-id"
        );
        assert!(!BUNDLED_LINEAR_CLIENT_ID.is_empty());
    }
}
