use super::secure_store::ProviderToken;
use super::sync;
use super::{ProviderKey, ProviderSyncPayload, WorkItem, WorkItemAction};
use chrono::{Duration, Utc};
use reqwest::blocking::Client;
use reqwest::header::CONTENT_TYPE;
use serde::Deserialize;
use url::Url;

#[derive(Debug, Deserialize)]
struct GoogleCalendarEventList {
    #[serde(default)]
    items: Vec<GoogleCalendarEvent>,
}

#[derive(Debug, Deserialize)]
struct GoogleCalendarEvent {
    id: String,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(rename = "htmlLink", default)]
    html_link: Option<String>,
    #[serde(rename = "hangoutLink", default)]
    hangout_link: Option<String>,
    #[serde(default)]
    start: Option<GoogleEventDateTime>,
    #[serde(default)]
    end: Option<GoogleEventDateTime>,
}

#[derive(Debug, Deserialize)]
struct GoogleEventDateTime {
    #[serde(rename = "dateTime", default)]
    date_time: Option<String>,
    #[serde(default)]
    date: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GmailMessageListResponse {
    #[serde(default)]
    messages: Vec<GmailMessageRef>,
}

#[derive(Debug, Deserialize)]
struct GmailMessageRef {
    id: String,
    #[serde(rename = "threadId")]
    thread_id: String,
}

#[derive(Debug, Deserialize)]
struct GmailMessageResponse {
    id: String,
    #[serde(rename = "threadId")]
    thread_id: String,
    #[serde(default)]
    snippet: Option<String>,
    #[serde(default)]
    payload: Option<GmailMessagePayload>,
}

#[derive(Debug, Deserialize)]
struct GmailMessagePayload {
    #[serde(default)]
    headers: Vec<GmailHeader>,
}

#[derive(Debug, Deserialize)]
struct GmailHeader {
    name: String,
    value: String,
}

fn http_client() -> Result<Client, String> {
    Client::builder()
        .user_agent("Autopilot/0.1 (Operations)")
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}"))
}

fn to_date_time(value: &Option<GoogleEventDateTime>) -> Option<String> {
    let value = value.as_ref()?;
    if let Some(date_time) = &value.date_time {
        return Some(date_time.clone());
    }
    value.date.as_ref().map(|date| format!("{date}T00:00:00Z"))
}

fn parse_urgency_from_start(start_at: Option<&str>) -> String {
    if let Some(start_at) = start_at {
        if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(start_at) {
            let now = Utc::now();
            let delta = parsed.with_timezone(&Utc) - now;
            if delta <= Duration::minutes(30) {
                return "high".to_string();
            }
            if delta <= Duration::hours(3) {
                return "medium".to_string();
            }
        }
    }
    "low".to_string()
}

fn inbox_copy(item: &WorkItem, source_kind: &str) -> WorkItem {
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
        actions: vec![WorkItemAction {
            id: format!("{}:open", item.id),
            label: format!("Open {source_kind}"),
            action: "open_item".to_string(),
            provider: item.provider,
            payload: item
                .action_url
                .as_ref()
                .map(|url| serde_json::json!({ "url": url })),
        }],
    }
}

fn fetch_calendar_items(client: &Client, token: &ProviderToken) -> Result<Vec<WorkItem>, String> {
    let time_min = Utc::now().to_rfc3339();
    let mut url = Url::parse("https://www.googleapis.com/calendar/v3/calendars/primary/events")
        .map_err(|e| format!("Failed to build Google Calendar URL: {e}"))?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("singleEvents", "true");
        query.append_pair("orderBy", "startTime");
        query.append_pair("timeMin", &time_min);
        query.append_pair("maxResults", "25");
    }

    let response = client
        .get(url)
        .bearer_auth(&token.access_token)
        .send()
        .map_err(|e| format!("Google Calendar sync failed: {e}"))?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response
            .text()
            .unwrap_or_else(|_| "<failed to read response body>".to_string());
        return Err(format!(
            "Google Calendar sync failed with status {}: {}",
            status, body
        ));
    }

    let payload = response
        .json::<GoogleCalendarEventList>()
        .map_err(|e| format!("Failed to decode Google Calendar response: {e}"))?;

    let mut items = Vec::new();
    for event in payload.items {
        let start_at = to_date_time(&event.start);
        let due_at = to_date_time(&event.end).or_else(|| start_at.clone());
        let urgency = parse_urgency_from_start(start_at.as_deref());
        let title = event
            .summary
            .clone()
            .unwrap_or_else(|| "Calendar event".to_string());
        let summary = event.description.clone();
        let action_url = event.html_link.clone().or(event.hangout_link.clone());
        let has_meet_link = event.hangout_link.is_some();

        let calendar_item = WorkItem {
            id: format!("google:calendar:{}", event.id),
            provider: ProviderKey::Google,
            provider_object_id: event.id.clone(),
            source_fingerprint: format!(
                "google-calendar:{}:{}",
                event.id,
                due_at.as_deref().unwrap_or("na")
            ),
            category: "calendar".to_string(),
            title: title.clone(),
            summary: summary.clone(),
            urgency: urgency.clone(),
            start_at: start_at.clone(),
            due_at: due_at.clone(),
            action_url: action_url.clone(),
            actions: vec![WorkItemAction {
                id: format!("google:calendar:{}:capture", event.id),
                label: "Schedule capture".to_string(),
                action: "schedule_meet_capture".to_string(),
                provider: ProviderKey::Google,
                payload: Some(serde_json::json!({
                    "eventId": event.id,
                    "strategy": if has_meet_link { "hybrid" } else { "native" }
                })),
            }],
        };
        items.push(inbox_copy(&calendar_item, "event"));
        items.push(calendar_item);

        if has_meet_link {
            let meeting_item = WorkItem {
                id: format!("google:meet:{}", event.id),
                provider: ProviderKey::Google,
                provider_object_id: format!("meet-{}", event.id),
                source_fingerprint: format!(
                    "google-meet:{}:{}",
                    event.id,
                    due_at.as_deref().unwrap_or("na")
                ),
                category: "meetings".to_string(),
                title: format!("Meeting: {title}"),
                summary: summary.clone(),
                urgency,
                start_at: start_at.clone(),
                due_at,
                action_url: event.hangout_link,
                actions: vec![WorkItemAction {
                    id: format!("google:meet:{}:capture", event.id),
                    label: "Capture now".to_string(),
                    action: "schedule_meet_capture".to_string(),
                    provider: ProviderKey::Google,
                    payload: Some(serde_json::json!({
                        "eventId": event.id,
                        "strategy": "hybrid"
                    })),
                }],
            };
            items.push(meeting_item);
        }
    }

    Ok(items)
}

fn header_value(headers: &[GmailHeader], key: &str) -> Option<String> {
    headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case(key))
        .map(|h| h.value.clone())
}

fn fetch_gmail_items(client: &Client, token: &ProviderToken) -> Result<Vec<WorkItem>, String> {
    let list = client
        .get("https://gmail.googleapis.com/gmail/v1/users/me/messages?labelIds=INBOX&labelIds=UNREAD&maxResults=20")
        .bearer_auth(&token.access_token)
        .send()
        .map_err(|e| format!("Gmail list sync failed: {e}"))?;

    if !list.status().is_success() {
        return Err(format!(
            "Gmail list sync failed with status {}",
            list.status()
        ));
    }

    let payload = list
        .json::<GmailMessageListResponse>()
        .map_err(|e| format!("Failed to parse Gmail list response: {e}"))?;

    let mut items = Vec::new();
    for msg in payload.messages {
        let detail = client
            .get(format!(
                "https://gmail.googleapis.com/gmail/v1/users/me/messages/{}?format=metadata&metadataHeaders=Subject&metadataHeaders=From",
                msg.id
            ))
            .bearer_auth(&token.access_token)
            .send()
            .map_err(|e| format!("Gmail message detail failed: {e}"))?;

        if !detail.status().is_success() {
            continue;
        }

        let detail = detail
            .json::<GmailMessageResponse>()
            .map_err(|e| format!("Failed to parse Gmail message detail: {e}"))?;

        let headers = detail
            .payload
            .as_ref()
            .map(|p| p.headers.as_slice())
            .unwrap_or(&[]);
        let subject =
            header_value(headers, "Subject").unwrap_or_else(|| "Unread email".to_string());
        let from = header_value(headers, "From");
        let summary = detail
            .snippet
            .clone()
            .or(from.map(|f| format!("From {f}")))
            .filter(|v| !v.trim().is_empty());

        let mail_item = WorkItem {
            id: format!("google:gmail:{}", detail.id),
            provider: ProviderKey::Google,
            provider_object_id: detail.id.clone(),
            source_fingerprint: format!("google-gmail:{}:{}", detail.id, detail.thread_id),
            category: "mail".to_string(),
            title: subject,
            summary,
            urgency: "high".to_string(),
            start_at: None,
            due_at: None,
            action_url: Some(format!(
                "https://mail.google.com/mail/u/0/#inbox/{}",
                detail.id
            )),
            actions: vec![
                WorkItemAction {
                    id: format!("google:gmail:{}:read", detail.id),
                    label: "Mark read".to_string(),
                    action: "mark_gmail_read".to_string(),
                    provider: ProviderKey::Google,
                    payload: Some(serde_json::json!({ "messageId": detail.id })),
                },
                WorkItemAction {
                    id: format!("google:gmail:{}:star", detail.id),
                    label: "Star".to_string(),
                    action: "star_gmail_message".to_string(),
                    provider: ProviderKey::Google,
                    payload: Some(serde_json::json!({ "messageId": detail.id })),
                },
            ],
        };
        items.push(inbox_copy(&mail_item, "message"));
        items.push(mail_item);
    }

    Ok(items)
}

pub fn sync(_cursor: Option<String>, token: &ProviderToken) -> Result<ProviderSyncPayload, String> {
    let client = http_client()?;
    let mut items = Vec::new();

    match fetch_calendar_items(&client, token) {
        Ok(calendar_items) => items.extend(calendar_items),
        Err(calendar_error) if calendar_error.contains("status 403") => {
            eprintln!("Google Calendar sync skipped due to permission error: {calendar_error}");
        }
        Err(calendar_error) => return Err(calendar_error),
    }
    items.extend(fetch_gmail_items(&client, token)?);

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
        "mark_gmail_read" => {
            let message_id = payload
                .get("messageId")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.messageId".to_string())?;
            let response = client
                .post(format!(
                    "https://gmail.googleapis.com/gmail/v1/users/me/messages/{message_id}/modify"
                ))
                .bearer_auth(&token.access_token)
                .header(CONTENT_TYPE, "application/json")
                .json(&serde_json::json!({ "removeLabelIds": ["UNREAD"] }))
                .send()
                .map_err(|e| format!("Gmail mark-read failed: {e}"))?;

            if !response.status().is_success() {
                return Err(format!(
                    "Gmail mark-read failed with status {}",
                    response.status()
                ));
            }
        }
        "star_gmail_message" => {
            let message_id = payload
                .get("messageId")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.messageId".to_string())?;
            let response = client
                .post(format!(
                    "https://gmail.googleapis.com/gmail/v1/users/me/messages/{message_id}/modify"
                ))
                .bearer_auth(&token.access_token)
                .header(CONTENT_TYPE, "application/json")
                .json(&serde_json::json!({ "addLabelIds": ["STARRED"] }))
                .send()
                .map_err(|e| format!("Gmail star failed: {e}"))?;

            if !response.status().is_success() {
                return Err(format!(
                    "Gmail star failed with status {}",
                    response.status()
                ));
            }
        }
        "create_calendar_event" => {
            let summary = payload
                .get("summary")
                .and_then(|v| v.as_str())
                .unwrap_or("New event");
            let start_at = payload
                .get("startAt")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.startAt".to_string())?;
            let end_at = payload
                .get("endAt")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.endAt".to_string())?;
            let description = payload
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("");

            let response = client
                .post("https://www.googleapis.com/calendar/v3/calendars/primary/events")
                .bearer_auth(&token.access_token)
                .header(CONTENT_TYPE, "application/json")
                .json(&serde_json::json!({
                    "summary": summary,
                    "description": description,
                    "start": { "dateTime": start_at },
                    "end": { "dateTime": end_at }
                }))
                .send()
                .map_err(|e| format!("Calendar create event failed: {e}"))?;

            if !response.status().is_success() {
                return Err(format!(
                    "Calendar create event failed with status {}",
                    response.status()
                ));
            }
        }
        "schedule_meet_capture" => {
            let event_id = payload
                .get("eventId")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing payload.eventId".to_string())?;
            let strategy = payload
                .get("strategy")
                .and_then(|v| v.as_str())
                .unwrap_or("hybrid");
            let _job =
                sync::insert_meeting_capture_job(event_id.to_string(), strategy.to_string())?;
        }
        "open_item" => super::open_item_from_payload(&payload)?,
        _ => return Err(format!("Unsupported Google action: {}", action)),
    }

    Ok(())
}
