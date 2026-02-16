use super::secure_store::ProviderToken;
use super::{ProviderKey, ProviderSyncPayload, WorkItem, WorkItemAction};
use chrono::{DateTime, Duration, Utc};
use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde::Deserialize;
use std::collections::HashSet;

const GITHUB_ACCEPT: &str = "application/vnd.github+json";
const GITHUB_API_VERSION: &str = "2022-11-28";

#[derive(Debug, Deserialize)]
struct GitHubNotificationThread {
    id: String,
    reason: Option<String>,
    updated_at: Option<String>,
    subject: GitHubNotificationSubject,
    repository: GitHubRepository,
}

#[derive(Debug, Deserialize)]
struct GitHubNotificationSubject {
    title: String,
    #[serde(rename = "type")]
    subject_type: String,
    url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitHubRepository {
    full_name: String,
    html_url: String,
}

#[derive(Debug, Deserialize)]
struct GitHubAssignedIssue {
    id: u64,
    title: String,
    html_url: String,
    updated_at: Option<String>,
    repository: GitHubRepository,
    #[serde(default)]
    pull_request: Option<serde_json::Value>,
}

fn http_client() -> Result<Client, String> {
    Client::builder()
        .user_agent("Autopilot/0.1 (Operations)")
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}"))
}

fn github_request(
    client: &Client,
    token: &ProviderToken,
    method: reqwest::Method,
    url: &str,
) -> reqwest::blocking::RequestBuilder {
    client
        .request(method, url)
        .bearer_auth(&token.access_token)
        .header(ACCEPT, GITHUB_ACCEPT)
        .header("X-GitHub-Api-Version", GITHUB_API_VERSION)
}

fn parse_urgency(updated_at: Option<&str>) -> String {
    if let Some(updated_at) = updated_at {
        if let Ok(updated) = DateTime::parse_from_rfc3339(updated_at) {
            let age = Utc::now() - updated.with_timezone(&Utc);
            if age <= Duration::hours(2) {
                return "high".to_string();
            }
            if age <= Duration::hours(12) {
                return "medium".to_string();
            }
        }
    }
    "low".to_string()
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

fn api_url_to_html_url(api_url: Option<&str>, fallback_repo_url: &str) -> String {
    if let Some(api_url) = api_url {
        if let Some(rest) = api_url.strip_prefix("https://api.github.com/repos/") {
            let mut parts = rest.split('/');
            if let (Some(owner), Some(repo), Some(kind), Some(number)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            {
                return match kind {
                    "issues" => format!("https://github.com/{owner}/{repo}/issues/{number}"),
                    "pulls" => format!("https://github.com/{owner}/{repo}/pull/{number}"),
                    _ => fallback_repo_url.to_string(),
                };
            }
        }
    }
    fallback_repo_url.to_string()
}

pub fn sync(_cursor: Option<String>, token: &ProviderToken) -> Result<ProviderSyncPayload, String> {
    let client = http_client()?;
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    let notifications = github_request(
        &client,
        token,
        reqwest::Method::GET,
        "https://api.github.com/notifications?all=false&participating=false&per_page=40",
    )
    .send()
    .map_err(|e| format!("GitHub notifications sync failed: {e}"))?;

    if notifications.status().is_success() {
        let threads = notifications
            .json::<Vec<GitHubNotificationThread>>()
            .map_err(|e| format!("Failed to parse GitHub notifications: {e}"))?;

        for thread in threads {
            let html_url =
                api_url_to_html_url(thread.subject.url.as_deref(), &thread.repository.html_url);
            let item = WorkItem {
                id: format!("github:notification:{}", thread.id),
                provider: ProviderKey::GithubOps,
                provider_object_id: thread.id.clone(),
                source_fingerprint: format!(
                    "github-thread:{}:{}",
                    thread.id,
                    thread.updated_at.as_deref().unwrap_or("na")
                ),
                category: "tasks".to_string(),
                title: thread.subject.title,
                summary: Some(format!(
                    "{} • {}",
                    thread.repository.full_name,
                    thread.reason.unwrap_or_else(|| "notification".to_string())
                )),
                urgency: parse_urgency(thread.updated_at.as_deref()),
                start_at: None,
                due_at: None,
                action_url: Some(html_url),
                actions: vec![WorkItemAction {
                    id: format!("github:{}:read", thread.id),
                    label: "Mark read".to_string(),
                    action: "mark_notification_read".to_string(),
                    provider: ProviderKey::GithubOps,
                    payload: Some(serde_json::json!({ "threadId": thread.id })),
                }],
            };
            if seen.insert(item.id.clone()) {
                items.push(inbox_copy(&item));
                items.push(item);
            }
        }
    }

    let assigned = github_request(
        &client,
        token,
        reqwest::Method::GET,
        "https://api.github.com/issues?filter=assigned&state=open&per_page=40",
    )
    .send()
    .map_err(|e| format!("GitHub assigned issues sync failed: {e}"))?;

    if assigned.status().is_success() {
        let issues = assigned
            .json::<Vec<GitHubAssignedIssue>>()
            .map_err(|e| format!("Failed to parse GitHub assigned issues: {e}"))?;

        for issue in issues {
            let type_label = if issue.pull_request.is_some() {
                "Pull request"
            } else {
                "Issue"
            };
            let item = WorkItem {
                id: format!("github:assigned:{}", issue.id),
                provider: ProviderKey::GithubOps,
                provider_object_id: issue.id.to_string(),
                source_fingerprint: format!(
                    "github-assigned:{}:{}",
                    issue.id,
                    issue.updated_at.as_deref().unwrap_or("na")
                ),
                category: "tasks".to_string(),
                title: issue.title,
                summary: Some(format!("{type_label} • {}", issue.repository.full_name)),
                urgency: parse_urgency(issue.updated_at.as_deref()),
                start_at: None,
                due_at: None,
                action_url: Some(issue.html_url.clone()),
                actions: vec![],
            };
            if seen.insert(item.id.clone()) {
                items.push(inbox_copy(&item));
                items.push(item);
            }
        }
    }

    Ok(ProviderSyncPayload {
        items,
        next_cursor: Some(Utc::now().timestamp_millis().to_string()),
    })
}

pub fn run_action(
    action: String,
    payload: Option<serde_json::Value>,
    token: &ProviderToken,
) -> Result<(), String> {
    let payload = payload.unwrap_or_default();
    let client = http_client()?;

    match action.as_str() {
        "mark_notification_read" => {
            let thread_id = payload
                .get("threadId")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.threadId".to_string())?;
            let response = github_request(
                &client,
                token,
                reqwest::Method::PATCH,
                &format!("https://api.github.com/notifications/threads/{thread_id}"),
            )
            .send()
            .map_err(|e| format!("GitHub mark-notification-read failed: {e}"))?;

            if !(response.status().is_success() || response.status().as_u16() == 205) {
                return Err(format!(
                    "GitHub mark-notification-read failed with status {}",
                    response.status()
                ));
            }
        }
        "create_issue" => {
            let repo = payload
                .get("repo")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.repo (owner/repo)".to_string())?;
            let title = payload
                .get("title")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.title".to_string())?;
            let body = payload.get("body").and_then(|v| v.as_str()).unwrap_or("");

            let response = github_request(
                &client,
                token,
                reqwest::Method::POST,
                &format!("https://api.github.com/repos/{repo}/issues"),
            )
            .header(CONTENT_TYPE, "application/json")
            .json(&serde_json::json!({ "title": title, "body": body }))
            .send()
            .map_err(|e| format!("GitHub create-issue failed: {e}"))?;

            if !response.status().is_success() {
                return Err(format!(
                    "GitHub create-issue failed with status {}",
                    response.status()
                ));
            }
        }
        "open_item" => super::open_item_from_payload(&payload)?,
        _ => return Err(format!("Unsupported GitHub action: {}", action)),
    }

    Ok(())
}
