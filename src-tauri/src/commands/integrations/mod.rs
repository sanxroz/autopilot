pub mod github_ops;
pub mod google;
pub mod linear;
pub mod meeting_capture;
pub mod node_agent;
pub mod oauth;
pub mod secure_store;
pub mod slack;
pub mod sync;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::panic::{catch_unwind, AssertUnwindSafe};

fn panic_to_string(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        return (*message).to_string();
    }
    if let Some(message) = payload.downcast_ref::<String>() {
        return message.clone();
    }
    "unknown panic payload".to_string()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKey {
    Google,
    Slack,
    Linear,
    GithubOps,
}

impl ProviderKey {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProviderKey::Google => "google",
            ProviderKey::Slack => "slack",
            ProviderKey::Linear => "linear",
            ProviderKey::GithubOps => "github_ops",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "google" => Some(Self::Google),
            "slack" => Some(Self::Slack),
            "linear" => Some(Self::Linear),
            "github_ops" => Some(Self::GithubOps),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionState {
    pub provider: ProviderKey,
    pub status: String,
    pub connected_account_id: Option<String>,
    pub scopes: Vec<String>,
    pub expires_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthStartResult {
    pub provider: ProviderKey,
    pub authorization_url: String,
    pub state: String,
    pub callback_scheme: String,
}

pub fn open_item_from_payload(payload: &serde_json::Value) -> Result<(), String> {
    let url = payload
        .get("url")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing payload.url".to_string())?;

    tauri_plugin_opener::open_url(url, Option::<&str>::None)
        .map_err(|e| format!("Failed to open URL: {e}"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkItemAction {
    pub id: String,
    pub label: String,
    pub action: String,
    pub provider: ProviderKey,
    pub payload: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkItem {
    pub id: String,
    pub provider: ProviderKey,
    pub provider_object_id: String,
    pub source_fingerprint: String,
    pub category: String,
    pub title: String,
    pub summary: Option<String>,
    pub urgency: String,
    pub start_at: Option<String>,
    pub due_at: Option<String>,
    pub action_url: Option<String>,
    pub actions: Vec<WorkItemAction>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSyncState {
    pub provider: ProviderKey,
    pub status: String,
    pub cursor: Option<String>,
    pub last_synced_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSyncResult {
    pub provider: ProviderKey,
    pub cursor: Option<String>,
    pub synced_at: String,
    pub items_upserted: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSyncPayload {
    pub items: Vec<WorkItem>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingCaptureJob {
    pub job_id: String,
    pub event_id: String,
    pub strategy: String,
    pub status: String,
    pub scheduled_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingArtifact {
    pub artifact_id: String,
    pub conference_id: String,
    pub artifact_type: String,
    pub title: String,
    pub url: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsListFilters {
    pub providers: Option<Vec<ProviderKey>>,
    pub categories: Option<Vec<String>>,
    pub urgency: Option<String>,
    pub search: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentSessionStatus {
    Active,
    Archived,
}

impl AgentSessionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Archived => "archived",
        }
    }

    pub fn from_str(value: &str) -> Self {
        match value {
            "archived" => Self::Archived,
            _ => Self::Active,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentMessageRole {
    User,
    Assistant,
}

impl AgentMessageRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }

    pub fn from_str(value: &str) -> Self {
        match value {
            "assistant" => Self::Assistant,
            _ => Self::User,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolTrustLevel {
    Read,
    Write,
    HighImpact,
}

impl ToolTrustLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::HighImpact => "high_impact",
        }
    }

    pub fn from_str(value: &str) -> Self {
        match value {
            "write" => Self::Write,
            "high_impact" => Self::HighImpact,
            _ => Self::Read,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallStatus {
    Started,
    AwaitingApproval,
    Approved,
    Denied,
    Completed,
    Failed,
}

impl ToolCallStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::AwaitingApproval => "awaiting_approval",
            Self::Approved => "approved",
            Self::Denied => "denied",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    pub fn from_str(value: &str) -> Self {
        match value {
            "awaiting_approval" => Self::AwaitingApproval,
            "approved" => Self::Approved,
            "denied" => Self::Denied,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            _ => Self::Started,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSession {
    pub session_id: String,
    pub title: String,
    pub status: AgentSessionStatus,
    pub created_at: String,
    pub updated_at: String,
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMessage {
    pub message_id: String,
    pub session_id: String,
    pub role: AgentMessageRole,
    pub content: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolCall {
    pub tool_call_id: String,
    pub session_id: String,
    pub message_id: Option<String>,
    pub tool_name: String,
    pub input_json: String,
    pub result_json: Option<String>,
    pub status: ToolCallStatus,
    pub started_at: String,
    pub ended_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentApproval {
    pub approval_id: String,
    pub tool_call_id: String,
    pub required_level: ToolTrustLevel,
    pub decision: String,
    pub reason: Option<String>,
    pub decided_at: String,
}

#[tauri::command]
pub fn oauth_start(provider: ProviderKey, scopes: Vec<String>) -> Result<OAuthStartResult, String> {
    oauth::start_oauth(provider, scopes)
}

#[tauri::command]
pub fn oauth_complete(
    provider: ProviderKey,
    callback_url_or_code: String,
) -> Result<ConnectionState, String> {
    catch_unwind(AssertUnwindSafe(|| {
        oauth::complete_oauth(provider, callback_url_or_code)
    }))
    .map_err(|panic| {
        format!(
            "OAuth completion crashed unexpectedly: {}",
            panic_to_string(panic)
        )
    })?
}

#[tauri::command]
pub fn oauth_restore_connections() -> Result<Vec<ConnectionState>, String> {
    oauth::restore_connections()
}

#[tauri::command]
pub fn provider_disconnect(provider: ProviderKey) -> Result<(), String> {
    secure_store::delete_provider_token(provider)?;
    sync::clear_provider_data(provider)?;
    Ok(())
}

#[tauri::command]
pub fn provider_sync(
    provider: ProviderKey,
    cursor: Option<String>,
) -> Result<ProviderSyncResult, String> {
    let token = oauth::get_valid_provider_token(provider)?;

    let payload = match provider {
        ProviderKey::Google => google::sync(cursor.clone(), &token)?,
        ProviderKey::Slack => slack::sync(cursor.clone(), &token)?,
        ProviderKey::Linear => linear::sync(cursor.clone(), &token)?,
        ProviderKey::GithubOps => github_ops::sync(cursor.clone(), &token)?,
    };

    let upserted = if payload.items.is_empty() {
        sync::clear_work_items_for_provider(provider)?;
        0
    } else {
        sync::upsert_work_items(&payload.items)?
    };
    let synced_at = Utc::now().to_rfc3339();
    let sync_state = ProviderSyncState {
        provider,
        status: "idle".to_string(),
        cursor: payload.next_cursor.clone(),
        last_synced_at: Some(synced_at.clone()),
        last_error: None,
    };
    sync::upsert_provider_sync_state(&sync_state)?;

    Ok(ProviderSyncResult {
        provider,
        cursor: payload.next_cursor,
        synced_at,
        items_upserted: upserted,
    })
}

#[tauri::command]
pub fn provider_action(
    provider: ProviderKey,
    action: String,
    payload: Option<serde_json::Value>,
) -> Result<(), String> {
    let token = oauth::get_valid_provider_token(provider)?;
    match provider {
        ProviderKey::Google => google::run_action(action, payload, &token),
        ProviderKey::Slack => slack::run_action(action, payload, &token),
        ProviderKey::Linear => linear::run_action(action, payload, &token),
        ProviderKey::GithubOps => github_ops::run_action(action, payload, &token),
    }
}

#[tauri::command]
pub fn meet_schedule_capture(
    event_id: String,
    strategy: String,
) -> Result<MeetingCaptureJob, String> {
    meeting_capture::schedule_capture(event_id, strategy)
}

#[tauri::command]
pub fn meet_get_artifacts(conference_id: String) -> Result<Vec<MeetingArtifact>, String> {
    meeting_capture::get_artifacts(conference_id)
}

#[tauri::command]
pub fn ops_list_items(filters: Option<OpsListFilters>) -> Result<Vec<WorkItem>, String> {
    sync::list_work_items(filters)
}

#[tauri::command]
pub fn agent_create_session(title: String) -> Result<AgentSession, String> {
    sync::create_agent_session(title)
}

#[tauri::command]
pub fn agent_list_sessions() -> Result<Vec<AgentSession>, String> {
    sync::list_agent_sessions()
}

#[tauri::command]
pub fn agent_set_session_pinned(session_id: String, pinned: bool) -> Result<(), String> {
    sync::set_agent_session_pinned(session_id, pinned)
}

#[tauri::command]
pub fn agent_delete_session(session_id: String) -> Result<(), String> {
    sync::delete_agent_session(session_id)
}

#[tauri::command]
pub fn agent_add_message(
    session_id: String,
    role: AgentMessageRole,
    content: String,
) -> Result<AgentMessage, String> {
    sync::add_agent_message(session_id, role, content)
}

#[tauri::command]
pub fn agent_get_messages(session_id: String) -> Result<Vec<AgentMessage>, String> {
    sync::get_agent_messages(session_id)
}

#[tauri::command]
pub fn agent_start_tool_call(
    session_id: String,
    message_id: Option<String>,
    tool_name: String,
    input_json: String,
    status: ToolCallStatus,
) -> Result<AgentToolCall, String> {
    sync::start_agent_tool_call(session_id, message_id, tool_name, input_json, status)
}

#[tauri::command]
pub fn agent_finish_tool_call(
    tool_call_id: String,
    status: ToolCallStatus,
    result_json: Option<String>,
) -> Result<(), String> {
    sync::finish_agent_tool_call(tool_call_id, status, result_json)
}

#[tauri::command]
pub fn agent_list_tool_calls(
    session_id: String,
    limit: Option<usize>,
) -> Result<Vec<AgentToolCall>, String> {
    sync::list_agent_tool_calls(session_id, limit)
}

#[tauri::command]
pub fn agent_record_approval(
    tool_call_id: String,
    required_level: ToolTrustLevel,
    decision: String,
    reason: Option<String>,
) -> Result<AgentApproval, String> {
    sync::record_agent_approval(tool_call_id, required_level, decision, reason)
}

#[tauri::command]
pub fn agent_append_audit_event(
    request_id: String,
    session_id: Option<String>,
    event_type: String,
    payload_json: String,
) -> Result<(), String> {
    sync::append_audit_event(request_id, session_id, event_type, payload_json)
}

#[tauri::command]
pub fn meet_run_capture_scheduler_tick(limit: Option<usize>) -> Result<usize, String> {
    meeting_capture::run_scheduler_tick(limit.unwrap_or(10))
}

#[tauri::command]
pub fn agent_stream_run(
    session_id: String,
    user_message: String,
    model: Option<String>,
) -> Result<node_agent::AgentRunResponse, String> {
    node_agent::stream_agent_run(session_id, user_message, model)
}

#[tauri::command]
pub fn agent_stream_run_live(
    app: tauri::AppHandle,
    session_id: String,
    user_message: String,
    model: Option<String>,
) -> Result<String, String> {
    node_agent::stream_agent_run_live(app, session_id, user_message, model)
}

#[tauri::command]
pub fn anthropic_auth_start(
    mode: Option<String>,
) -> Result<node_agent::AnthropicAuthStartResponse, String> {
    node_agent::anthropic_auth_start(mode)
}

#[tauri::command]
pub fn anthropic_auth_complete(
    state: String,
    code: String,
) -> Result<node_agent::AnthropicAuthStatusResponse, String> {
    node_agent::anthropic_auth_complete(state, code)
}

#[tauri::command]
pub fn anthropic_auth_status() -> Result<node_agent::AnthropicAuthStatusResponse, String> {
    node_agent::anthropic_auth_status()
}

#[tauri::command]
pub fn anthropic_auth_disconnect() -> Result<node_agent::AnthropicAuthStatusResponse, String> {
    node_agent::anthropic_auth_disconnect()
}
