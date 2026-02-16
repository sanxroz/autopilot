use super::secure_store::ProviderToken;
use super::{ProviderKey, ProviderSyncPayload, WorkItem, WorkItemAction};
use chrono::Utc;
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
struct GraphQLResponse<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<GraphQLError>,
}

#[derive(Debug, Deserialize)]
struct GraphQLError {
    message: String,
}

#[derive(Debug, Deserialize)]
struct AssignedIssuesData {
    issues: IssueConnection,
}

#[derive(Debug, Deserialize)]
struct IssueConnection {
    #[serde(default)]
    nodes: Vec<LinearIssue>,
}

#[derive(Debug, Deserialize)]
struct LinearIssue {
    id: String,
    identifier: String,
    title: String,
    #[serde(default)]
    priority: Option<i64>,
    #[serde(rename = "dueDate", default)]
    due_date: Option<String>,
    #[serde(rename = "updatedAt", default)]
    updated_at: Option<String>,
    #[serde(default)]
    url: Option<String>,
    state: Option<LinearIssueState>,
    team: Option<LinearTeam>,
}

#[derive(Debug, Deserialize)]
struct LinearIssueState {
    id: Option<String>,
    name: Option<String>,
    #[serde(rename = "type", default)]
    state_type: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LinearTeam {
    id: String,
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct IssueStatesData {
    issue: Option<IssueWithTeamStates>,
}

#[derive(Debug, Deserialize)]
struct IssueWithTeamStates {
    team: Option<TeamWithStates>,
}

#[derive(Debug, Deserialize)]
struct TeamWithStates {
    states: StateConnection,
}

#[derive(Debug, Deserialize)]
struct StateConnection {
    #[serde(default)]
    nodes: Vec<LinearIssueState>,
}

fn http_client() -> Result<Client, String> {
    Client::builder()
        .user_agent("Autopilot/0.1 (Operations)")
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}"))
}

fn post_graphql<T: for<'de> Deserialize<'de>>(
    client: &Client,
    token: &ProviderToken,
    query: &str,
    variables: Value,
) -> Result<T, String> {
    let response = client
        .post("https://api.linear.app/graphql")
        .bearer_auth(&token.access_token)
        .json(&json!({
          "query": query,
          "variables": variables,
        }))
        .send()
        .map_err(|e| format!("Linear request failed: {e}"))?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response
            .text()
            .unwrap_or_else(|_| "<failed to read response body>".to_string());
        return Err(format!(
            "Linear request failed with status {}: {}",
            status, body
        ));
    }

    let payload = response
        .json::<GraphQLResponse<T>>()
        .map_err(|e| format!("Failed to parse Linear response: {e}"))?;

    if let Some(err) = payload.errors.first() {
        return Err(format!("Linear API error: {}", err.message));
    }

    payload
        .data
        .ok_or_else(|| "Linear API returned no data".to_string())
}

fn priority_to_urgency(priority: Option<i64>) -> String {
    match priority.unwrap_or(0) {
        1 => "critical",
        2 => "high",
        3 => "medium",
        _ => "low",
    }
    .to_string()
}

fn inbox_copy(item: &WorkItem) -> WorkItem {
    WorkItem {
        id: format!("{}:inbox", item.id),
        provider: item.provider,
        provider_object_id: format!("{}:inbox", item.provider_object_id),
        source_fingerprint: format!("{}:inbox", item.source_fingerprint),
        category: "inbox".to_string(),
        title: item.title.clone(),
        summary: item.summary.clone(),
        urgency: item.urgency.clone(),
        start_at: item.start_at.clone(),
        due_at: item.due_at.clone(),
        action_url: item.action_url.clone(),
        actions: item.actions.clone(),
    }
}

pub fn sync(_cursor: Option<String>, token: &ProviderToken) -> Result<ProviderSyncPayload, String> {
    let client = http_client()?;
    let query = r#"
      query AssignedIssues {
        issues(
          filter: { assignee: { isMe: { eq: true } }, state: { type: { nin: [completed, canceled] } } }
          first: 40
          orderBy: updatedAt
        ) {
          nodes {
            id
            identifier
            title
            priority
            dueDate
            updatedAt
            url
            state { id name type }
            team { id name }
          }
        }
      }
    "#;

    let fallback_query = r#"
      query AssignedIssuesFallback {
        issues(first: 40, orderBy: updatedAt) {
          nodes {
            id
            identifier
            title
            priority
            dueDate
            updatedAt
            url
            state { id name type }
            team { id name }
          }
        }
      }
    "#;

    let payload: AssignedIssuesData = match post_graphql(&client, token, query, json!({})) {
        Ok(data) => data,
        Err(primary_error) if primary_error.contains("status 400") => {
            post_graphql(&client, token, fallback_query, json!({}))?
        }
        Err(primary_error) => return Err(primary_error),
    };
    let mut items = Vec::new();

    for issue in payload.issues.nodes {
        let state_name = issue
            .state
            .as_ref()
            .and_then(|s| s.name.clone())
            .unwrap_or_else(|| "Open".to_string());
        let team_label = issue
            .team
            .as_ref()
            .and_then(|t| t.name.clone())
            .or_else(|| issue.team.as_ref().map(|t| t.id.clone()))
            .unwrap_or_else(|| "Team".to_string());
        let summary = Some(format!("{} • {}", state_name, team_label));
        let item = WorkItem {
            id: format!("linear:issue:{}", issue.id),
            provider: ProviderKey::Linear,
            provider_object_id: issue.id.clone(),
            source_fingerprint: format!(
                "linear:{}:{}",
                issue.id,
                issue.updated_at.as_deref().unwrap_or("na")
            ),
            category: "tasks".to_string(),
            title: format!("{} {}", issue.identifier, issue.title),
            summary,
            urgency: priority_to_urgency(issue.priority),
            start_at: None,
            due_at: issue.due_date.map(|d| format!("{d}T23:59:59Z")),
            action_url: issue.url.clone(),
            actions: vec![
                WorkItemAction {
                    id: format!("linear:{}:progress", issue.id),
                    label: "In progress".to_string(),
                    action: "update_issue_status".to_string(),
                    provider: ProviderKey::Linear,
                    payload: Some(json!({
                        "issueId": issue.id,
                        "status": "in_progress"
                    })),
                },
                WorkItemAction {
                    id: format!("linear:{}:done", issue.id),
                    label: "Mark done".to_string(),
                    action: "update_issue_status".to_string(),
                    provider: ProviderKey::Linear,
                    payload: Some(json!({
                        "issueId": issue.id,
                        "status": "done"
                    })),
                },
            ],
        };
        items.push(inbox_copy(&item));
        items.push(item);
    }

    Ok(ProviderSyncPayload {
        items,
        next_cursor: Some(Utc::now().timestamp_millis().to_string()),
    })
}

fn resolve_state_id(
    client: &Client,
    token: &ProviderToken,
    issue_id: &str,
    target_status: &str,
) -> Result<String, String> {
    let query = r#"
      query IssueStates($id: String!) {
        issue(id: $id) {
          team {
            states {
              nodes { id name type }
            }
          }
        }
      }
    "#;
    let payload: IssueStatesData = post_graphql(client, token, query, json!({ "id": issue_id }))?;
    let states = payload
        .issue
        .and_then(|i| i.team)
        .map(|t| t.states.nodes)
        .unwrap_or_default();

    let pick_type = match target_status {
        "in_progress" => "started",
        "done" => "completed",
        "todo" => "unstarted",
        _ => "started",
    };

    if let Some(state) = states
        .iter()
        .find(|s| s.state_type.as_deref() == Some(pick_type))
        .and_then(|s| s.id.clone())
    {
        return Ok(state);
    }

    if let Some(state) = states
        .iter()
        .find(|s| {
            s.name
                .as_deref()
                .map(|name| name.eq_ignore_ascii_case(target_status))
                .unwrap_or(false)
        })
        .and_then(|s| s.id.clone())
    {
        return Ok(state);
    }

    Err(format!(
        "No Linear workflow state found for target status '{}'",
        target_status
    ))
}

pub fn run_action(
    action: String,
    payload: Option<serde_json::Value>,
    token: &ProviderToken,
) -> Result<(), String> {
    let payload = payload.unwrap_or_default();
    let client = http_client()?;

    match action.as_str() {
        "update_issue_status" => {
            let issue_id = payload
                .get("issueId")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.issueId".to_string())?;
            let status = payload
                .get("status")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.status".to_string())?;
            let state_id = resolve_state_id(&client, token, issue_id, status)?;

            let mutation = r#"
              mutation UpdateIssueStatus($id: String!, $stateId: String!) {
                issueUpdate(id: $id, input: { stateId: $stateId }) {
                  success
                }
              }
            "#;
            let _response: serde_json::Value = post_graphql(
                &client,
                token,
                mutation,
                json!({
                    "id": issue_id,
                    "stateId": state_id,
                }),
            )?;
        }
        "create_issue" => {
            let team_id = payload
                .get("teamId")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.teamId".to_string())?;
            let title = payload
                .get("title")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.title".to_string())?;
            let description = payload
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("");

            let mutation = r#"
              mutation CreateIssue($teamId: String!, $title: String!, $description: String) {
                issueCreate(
                  input: { teamId: $teamId, title: $title, description: $description }
                ) {
                  success
                }
              }
            "#;
            let _response: serde_json::Value = post_graphql(
                &client,
                token,
                mutation,
                json!({
                  "teamId": team_id,
                  "title": title,
                  "description": description,
                }),
            )?;
        }
        "open_item" => super::open_item_from_payload(&payload)?,
        _ => return Err(format!("Unsupported Linear action: {}", action)),
    }

    Ok(())
}
