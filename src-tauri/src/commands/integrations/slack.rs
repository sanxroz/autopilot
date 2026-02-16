use super::secure_store::ProviderToken;
use super::{ProviderKey, ProviderSyncPayload, WorkItem, WorkItemAction};
use chrono::Utc;
use reqwest::blocking::Client;
use reqwest::header::CONTENT_TYPE;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct SlackConversationsListResponse {
    ok: bool,
    error: Option<String>,
    #[serde(default)]
    channels: Vec<SlackChannel>,
}

#[derive(Debug, Deserialize)]
struct SlackChannel {
    id: String,
    name: Option<String>,
    #[serde(default)]
    is_member: bool,
}

#[derive(Debug, Deserialize)]
struct SlackConversationHistoryResponse {
    ok: bool,
    error: Option<String>,
    #[serde(default)]
    messages: Vec<SlackMessage>,
}

#[derive(Debug, Deserialize)]
struct SlackMessage {
    ts: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    thread_ts: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SlackPermalinkResponse {
    ok: bool,
    error: Option<String>,
    permalink: Option<String>,
}

fn http_client() -> Result<Client, String> {
    Client::builder()
        .user_agent("Autopilot/0.1 (Operations)")
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}"))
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

fn account_user_id(token: &ProviderToken) -> Option<String> {
    token
        .account_id
        .split(':')
        .nth(1)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn get_permalink(client: &Client, access_token: &str, channel: &str, ts: &str) -> Option<String> {
    let response = client
        .get("https://slack.com/api/chat.getPermalink")
        .bearer_auth(access_token)
        .query(&[("channel", channel), ("message_ts", ts)])
        .send()
        .ok()?;

    let payload = response.json::<SlackPermalinkResponse>().ok()?;
    if !payload.ok {
        return None;
    }
    payload.permalink
}

pub fn sync(_cursor: Option<String>, token: &ProviderToken) -> Result<ProviderSyncPayload, String> {
    let client = http_client()?;

    let conversations = client
        .get("https://slack.com/api/conversations.list")
        .bearer_auth(&token.access_token)
        .query(&[
            ("types", "public_channel,private_channel,im,mpim"),
            ("exclude_archived", "true"),
            ("limit", "25"),
        ])
        .send()
        .map_err(|e| format!("Slack conversations list failed: {e}"))?;

    let conversations = conversations
        .json::<SlackConversationsListResponse>()
        .map_err(|e| format!("Failed to decode Slack conversations response: {e}"))?;

    if !conversations.ok {
        return Err(format!(
            "Slack conversations list error: {}",
            conversations
                .error
                .unwrap_or_else(|| "unknown_error".to_string())
        ));
    }

    let mention_user = account_user_id(token);
    let mention_marker = mention_user.as_ref().map(|id| format!("<@{id}>"));
    let mut items = Vec::new();

    for channel in conversations
        .channels
        .into_iter()
        .filter(|c| c.is_member)
        .take(10)
    {
        let history = client
            .get("https://slack.com/api/conversations.history")
            .bearer_auth(&token.access_token)
            .query(&[("channel", channel.id.as_str()), ("limit", "30")])
            .send()
            .map_err(|e| format!("Slack conversation history failed: {e}"))?;

        let history = history
            .json::<SlackConversationHistoryResponse>()
            .map_err(|e| format!("Failed to decode Slack history response: {e}"))?;
        if !history.ok {
            continue;
        }

        for message in history.messages {
            if message.text.trim().is_empty() {
                continue;
            }
            if let Some(marker) = &mention_marker {
                if !message.text.contains(marker) {
                    continue;
                }
            }

            let ts = message.ts.clone();
            let thread_ts = message.thread_ts.clone().unwrap_or_else(|| ts.clone());
            let text = message.text.clone();
            let title = format!(
                "{} mention in #{}",
                message.user.unwrap_or_else(|| "Slack".to_string()),
                channel.name.clone().unwrap_or_else(|| channel.id.clone())
            );
            let summary = if text.len() > 220 {
                Some(format!("{}...", &text[..220]))
            } else {
                Some(text)
            };
            let action_url = get_permalink(&client, &token.access_token, &channel.id, &ts);

            let comms_item = WorkItem {
                id: format!("slack:message:{}:{}", channel.id, ts),
                provider: ProviderKey::Slack,
                provider_object_id: format!("{}:{}", channel.id, ts),
                source_fingerprint: format!("slack:{}:{}", channel.id, ts),
                category: "comms".to_string(),
                title,
                summary,
                urgency: "high".to_string(),
                start_at: None,
                due_at: None,
                action_url: action_url.clone(),
                actions: vec![
                    WorkItemAction {
                        id: format!("slack:{}:{}:save", channel.id, ts),
                        label: "Save".to_string(),
                        action: "save_slack_message".to_string(),
                        provider: ProviderKey::Slack,
                        payload: Some(serde_json::json!({
                            "channel": channel.id,
                            "timestamp": ts
                        })),
                    },
                    WorkItemAction {
                        id: format!("slack:{}:{}:reply", channel.id, thread_ts),
                        label: "Reply".to_string(),
                        action: "reply_thread".to_string(),
                        provider: ProviderKey::Slack,
                        payload: Some(serde_json::json!({
                            "channel": channel.id,
                            "threadTs": thread_ts
                        })),
                    },
                ],
            };
            items.push(inbox_copy(&comms_item));
            items.push(comms_item);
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
        "save_slack_message" => {
            let channel = payload
                .get("channel")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.channel".to_string())?;
            let timestamp = payload
                .get("timestamp")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.timestamp".to_string())?;

            let response = client
                .post("https://slack.com/api/reactions.add")
                .bearer_auth(&token.access_token)
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .form(&[
                    ("channel", channel),
                    ("timestamp", timestamp),
                    ("name", "eyes"),
                ])
                .send()
                .map_err(|e| format!("Slack save action failed: {e}"))?;

            let payload: serde_json::Value = response
                .json()
                .map_err(|e| format!("Failed to parse Slack save response: {e}"))?;
            if payload.get("ok").and_then(|v| v.as_bool()) != Some(true) {
                return Err(format!(
                    "Slack save action failed: {}",
                    payload
                        .get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown_error")
                ));
            }
        }
        "reply_thread" => {
            let channel = payload
                .get("channel")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.channel".to_string())?;
            let thread_ts = payload
                .get("threadTs")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.threadTs".to_string())?;
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("Noted.");

            let response = client
                .post("https://slack.com/api/chat.postMessage")
                .bearer_auth(&token.access_token)
                .header(CONTENT_TYPE, "application/json")
                .json(&serde_json::json!({
                    "channel": channel,
                    "thread_ts": thread_ts,
                    "text": text
                }))
                .send()
                .map_err(|e| format!("Slack reply action failed: {e}"))?;

            let payload: serde_json::Value = response
                .json()
                .map_err(|e| format!("Failed to parse Slack reply response: {e}"))?;
            if payload.get("ok").and_then(|v| v.as_bool()) != Some(true) {
                return Err(format!(
                    "Slack reply action failed: {}",
                    payload
                        .get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown_error")
                ));
            }
        }
        "open_item" => super::open_item_from_payload(&payload)?,
        _ => return Err(format!("Unsupported Slack action: {}", action)),
    }

    Ok(())
}
