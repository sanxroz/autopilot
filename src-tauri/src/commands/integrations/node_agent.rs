use super::{sync, OpsListFilters, ProviderKey};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tiny_http::{Header, Method, Response, Server, StatusCode};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRunResponse {
    pub request_id: String,
    pub output_text: String,
    pub events: Vec<serde_json::Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentRunRequest {
    session_id: String,
    user_message: String,
    model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnthropicAuthStartResponse {
    pub state: String,
    pub authorization_url: String,
    pub instructions: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnthropicAuthStatusResponse {
    pub connected: bool,
    pub source: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AnthropicAuthStartRequest {
    mode: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AnthropicAuthCompleteRequest {
    state: String,
    code: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentStreamEventEnvelope {
    session_id: String,
    event: serde_json::Value,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentStreamStartRequest {
    session_id: String,
    user_message: String,
    model: Option<String>,
    history: Vec<AgentHistoryMessage>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentHistoryMessage {
    role: String,
    content: String,
}

#[derive(Default)]
struct AgentSidecarState {
    child: Option<Child>,
}

static AGENT_SIDECAR: OnceLock<Mutex<AgentSidecarState>> = OnceLock::new();
static AGENT_BRIDGE_STARTED: OnceLock<Mutex<bool>> = OnceLock::new();

fn sidecar_state() -> &'static Mutex<AgentSidecarState> {
    AGENT_SIDECAR.get_or_init(|| Mutex::new(AgentSidecarState::default()))
}

fn backend_base_url() -> String {
    std::env::var("AUTOPILOT_AGENT_BACKEND_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:8788".to_string())
}

fn bridge_base_url() -> String {
    std::env::var("AUTOPILOT_AGENT_BRIDGE_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:8790".to_string())
}

fn bridge_bind_addr() -> String {
    std::env::var("AUTOPILOT_AGENT_BRIDGE_BIND").unwrap_or_else(|_| "127.0.0.1:8790".to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BridgeListWorkItemsRequest {
    filters: Option<OpsListFilters>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BridgeNextMeetingRequest {
    within_hours: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BridgeAgendaRequest {
    date: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BridgeProviderSyncRequest {
    provider: ProviderKey,
    cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BridgeProviderActionRequest {
    provider: ProviderKey,
    action: String,
    payload: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BridgeProviderTokenRequest {
    provider: ProviderKey,
}

fn backend_client() -> Result<Client, String> {
    Client::builder()
        .connect_timeout(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .map_err(|e| format!("Failed to initialize agent HTTP client: {e}"))
}

fn backend_healthcheck() -> bool {
    let base_url = backend_base_url();
    let endpoint = format!("{}/v1/health", base_url.trim_end_matches('/'));
    let client = match Client::builder()
        .connect_timeout(Duration::from_millis(600))
        .timeout(Duration::from_millis(800))
        .build()
    {
        Ok(client) => client,
        Err(_) => return false,
    };

    client
        .get(endpoint)
        .send()
        .map(|resp| resp.status().is_success())
        .unwrap_or(false)
}

fn relay_pipe(pipe: impl std::io::Read + Send + 'static, prefix: &'static str) {
    thread::spawn(move || {
        let reader = BufReader::new(pipe);
        for line in reader.lines() {
            match line {
                Ok(line) => eprintln!("[{prefix}] {line}"),
                Err(_) => break,
            }
        }
    });
}

fn spawn_agent_sidecar() -> Result<Child, String> {
    let backend_bin =
        std::env::var("AUTOPILOT_AGENT_BACKEND_BIN").unwrap_or_else(|_| "node".to_string());
    let backend_args = std::env::var("AUTOPILOT_AGENT_BACKEND_ARGS")
        .unwrap_or_else(|_| "agent-backend/server.mjs".to_string());
    let backend_cwd = std::env::var("AUTOPILOT_AGENT_BACKEND_CWD").ok();

    let mut cmd = Command::new(backend_bin);
    for arg in backend_args.split_whitespace() {
        cmd.arg(arg);
    }
    if let Some(cwd) = backend_cwd {
        cmd.current_dir(cwd);
    } else if let Ok(current_dir) = std::env::current_dir() {
        // Tauri runs with CWD=src-tauri/ but agent-backend/ lives at the project root
        let project_root = if current_dir.ends_with("src-tauri") {
            current_dir.parent().unwrap_or(&current_dir).to_path_buf()
        } else {
            current_dir
        };
        cmd.current_dir(project_root);
    }

    cmd.env("AUTOPILOT_AGENT_BRIDGE_URL", bridge_base_url());
    cmd.env(
        "AUTOPILOT_WORK_ITEMS_ENDPOINT",
        format!("{}/work-items/list", bridge_base_url()),
    );

    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| {
        format!(
            "Failed to launch managed agent backend. Set AUTOPILOT_AGENT_BACKEND_BIN/AUTOPILOT_AGENT_BACKEND_ARGS if needed: {e}"
        )
    })?;

    if let Some(stdout) = child.stdout.take() {
        relay_pipe(stdout, "agent-backend");
    }
    if let Some(stderr) = child.stderr.take() {
        relay_pipe(stderr, "agent-backend");
    }

    Ok(child)
}

fn json_response(status: u16, value: serde_json::Value) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = value.to_string();
    let mut response = Response::from_string(body).with_status_code(StatusCode(status));
    if let Ok(header) = Header::from_bytes("Content-Type", "application/json") {
        response = response.with_header(header);
    }
    response
}

fn request_json<T: for<'de> Deserialize<'de>>(
    request: &mut tiny_http::Request,
) -> Result<T, String> {
    let mut body = String::new();
    request
        .as_reader()
        .read_to_string(&mut body)
        .map_err(|e| format!("Failed to read request body: {e}"))?;
    serde_json::from_str(&body).map_err(|e| format!("Failed to parse JSON body: {e}"))
}

fn parse_datetime(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|dt| dt.with_timezone(&Utc))
        .ok()
}

fn handle_next_meeting(within_hours: Option<i64>) -> Result<serde_json::Value, String> {
    let items = sync::list_work_items(Some(OpsListFilters {
        providers: Some(vec![ProviderKey::Google]),
        categories: Some(vec!["calendar".to_string(), "meetings".to_string()]),
        urgency: None,
        search: None,
        limit: Some(200),
    }))?;

    let now = Utc::now();
    let latest = within_hours
        .filter(|h| *h > 0)
        .map(|h| now + ChronoDuration::hours(h));

    let next = items
        .into_iter()
        .filter_map(|item| {
            let start = item.start_at.as_ref().and_then(|s| parse_datetime(s))?;
            if start < now {
                return None;
            }
            if let Some(max_time) = latest {
                if start > max_time {
                    return None;
                }
            }
            Some((start, item))
        })
        .min_by_key(|(start, _)| *start)
        .map(|(_, item)| item);

    Ok(serde_json::json!({
        "meeting": next,
        "now": now.to_rfc3339(),
    }))
}

fn handle_agenda(date: Option<String>, limit: Option<usize>) -> Result<serde_json::Value, String> {
    let selected_date = date
        .as_deref()
        .and_then(|v| chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d").ok())
        .unwrap_or_else(|| Utc::now().date_naive());
    let start = selected_date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| "Failed to build day start".to_string())?;
    let end = selected_date
        .and_hms_opt(23, 59, 59)
        .ok_or_else(|| "Failed to build day end".to_string())?;
    let start_utc = DateTime::<Utc>::from_naive_utc_and_offset(start, Utc);
    let end_utc = DateTime::<Utc>::from_naive_utc_and_offset(end, Utc);

    let items = sync::list_work_items(Some(OpsListFilters {
        providers: None,
        categories: None,
        urgency: None,
        search: None,
        limit: Some(limit.unwrap_or(200).max(1)),
    }))?;

    let mut agenda: Vec<serde_json::Value> = items
        .into_iter()
        .filter_map(|item| {
            let at = item
                .start_at
                .as_ref()
                .and_then(|v| parse_datetime(v))
                .or_else(|| item.due_at.as_ref().and_then(|v| parse_datetime(v)));
            let at = at?;
            if at < start_utc || at > end_utc {
                return None;
            }
            Some(serde_json::json!({
                "at": at.to_rfc3339(),
                "item": item
            }))
        })
        .collect();

    agenda.sort_by(|a, b| {
        let av = a.get("at").and_then(|v| v.as_str()).unwrap_or("");
        let bv = b.get("at").and_then(|v| v.as_str()).unwrap_or("");
        av.cmp(bv)
    });

    Ok(serde_json::json!({
        "date": selected_date.to_string(),
        "entries": agenda,
    }))
}

fn is_local_bridge_request(request: &tiny_http::Request) -> bool {
    for header in request.headers() {
        if header.field.equiv("Host") {
            let host = header.value.as_str().split(':').next().unwrap_or("");
            return host == "127.0.0.1" || host == "localhost" || host == "::1";
        }
    }
    // No Host header (e.g. direct tool call) — allow
    true
}

fn run_bridge_server() -> Result<(), String> {
    let addr = bridge_bind_addr();
    let server =
        Server::http(&addr).map_err(|e| format!("Failed to start agent bridge on {addr}: {e}"))?;

    for mut request in server.incoming_requests() {
        if !is_local_bridge_request(&request) {
            let _ = request.respond(json_response(
                403,
                serde_json::json!({ "error": "forbidden" }),
            ));
            continue;
        }

        let path = request.url().to_string();
        let method = request.method().clone();

        let response = if method == Method::Post && path == "/work-items/list" {
            match request_json::<BridgeListWorkItemsRequest>(&mut request)
                .and_then(|payload| sync::list_work_items(payload.filters))
            {
                Ok(items) => json_response(
                    200,
                    serde_json::json!({ "source": "tauri-bridge", "items": items }),
                ),
                Err(err) => json_response(500, serde_json::json!({ "error": err })),
            }
        } else if method == Method::Post && path == "/work-items/next-meeting" {
            match request_json::<BridgeNextMeetingRequest>(&mut request)
                .and_then(|payload| handle_next_meeting(payload.within_hours))
            {
                Ok(body) => json_response(200, body),
                Err(err) => json_response(500, serde_json::json!({ "error": err })),
            }
        } else if method == Method::Post && path == "/agenda/day" {
            match request_json::<BridgeAgendaRequest>(&mut request)
                .and_then(|payload| handle_agenda(payload.date, payload.limit))
            {
                Ok(body) => json_response(200, body),
                Err(err) => json_response(500, serde_json::json!({ "error": err })),
            }
        } else if method == Method::Post && path == "/provider/sync" {
            match request_json::<BridgeProviderSyncRequest>(&mut request)
                .and_then(|payload| super::provider_sync(payload.provider, payload.cursor))
            {
                Ok(result) => json_response(200, serde_json::json!({ "result": result })),
                Err(err) => json_response(500, serde_json::json!({ "error": err })),
            }
        } else if method == Method::Post && path == "/provider/action" {
            match request_json::<BridgeProviderActionRequest>(&mut request).and_then(|payload| {
                super::provider_action(payload.provider, payload.action, payload.payload)
            }) {
                Ok(()) => json_response(200, serde_json::json!({ "ok": true })),
                Err(err) => json_response(500, serde_json::json!({ "error": err })),
            }
        } else if method == Method::Post && path == "/provider/token" {
            match request_json::<BridgeProviderTokenRequest>(&mut request)
                .and_then(|payload| super::oauth::get_valid_provider_token(payload.provider))
            {
                Ok(token) => json_response(
                    200,
                    serde_json::json!({
                        "provider": token.provider,
                        "accountId": token.account_id,
                        "accessToken": token.access_token,
                        "expiresAt": token.expires_at,
                        "scopes": token.scopes,
                    }),
                ),
                Err(err) => json_response(500, serde_json::json!({ "error": err })),
            }
        } else {
            json_response(404, serde_json::json!({ "error": "not_found" }))
        };

        let _ = request.respond(response);
    }

    Ok(())
}

fn ensure_bridge_running() -> Result<(), String> {
    let started_lock = AGENT_BRIDGE_STARTED.get_or_init(|| Mutex::new(false));
    let mut started = started_lock
        .lock()
        .map_err(|_| "Failed to lock bridge started state".to_string())?;

    if !*started {
        thread::spawn(|| {
            let _ = run_bridge_server();
        });
        *started = true;
    }
    drop(started);

    let health_url = format!("{}/work-items/list", bridge_base_url());
    let client = Client::builder()
        .connect_timeout(Duration::from_millis(400))
        .timeout(Duration::from_millis(700))
        .build()
        .map_err(|e| format!("Failed to create bridge health client: {e}"))?;

    for _ in 0..30 {
        let ok = client
            .post(&health_url)
            .json(&serde_json::json!({"filters": {"limit": 1}}))
            .send()
            .map(|resp| resp.status().is_success())
            .unwrap_or(false);
        if ok {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }

    Err("Agent bridge did not become healthy in time".to_string())
}

fn ensure_backend_running() -> Result<(), String> {
    ensure_bridge_running()?;
    if backend_healthcheck() {
        return Ok(());
    }

    {
        let mut state = sidecar_state()
            .lock()
            .map_err(|_| "Failed to lock sidecar state".to_string())?;

        if let Some(child) = state.child.as_mut() {
            if child
                .try_wait()
                .map_err(|e| format!("Failed to inspect sidecar process: {e}"))?
                .is_none()
            {
                drop(state);
                for _ in 0..40 {
                    if backend_healthcheck() {
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(200));
                }
                return Err("Agent backend process is running but healthcheck failed".to_string());
            }
            state.child = None;
        }

        state.child = Some(spawn_agent_sidecar()?);
    }

    for _ in 0..50 {
        if backend_healthcheck() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }

    Err(
        "Managed agent backend did not become healthy. Check AUTOPILOT_AGENT_BACKEND_BIN and AUTOPILOT_AGENT_BACKEND_ARGS."
            .to_string(),
    )
}

fn post_json<TReq: Serialize, TResp: for<'de> Deserialize<'de>>(
    path: &str,
    payload: &TReq,
) -> Result<TResp, String> {
    ensure_backend_running()?;
    let base_url = backend_base_url();
    let endpoint = format!(
        "{}/{}",
        base_url.trim_end_matches('/'),
        path.trim_start_matches('/')
    );
    let client = backend_client()?;
    let response = client
        .post(endpoint)
        .json(payload)
        .send()
        .map_err(|e| {
            if e.is_connect() {
                format!(
                    "Agent backend request failed: {e}. Ensure `npm run agent-backend` is running."
                )
            } else if e.is_timeout() {
                format!(
                    "Agent backend request timed out: {e}. Anthropic exchange can take longer; retry once."
                )
            } else {
                format!("Agent backend request failed: {e}")
            }
        })?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response
            .text()
            .unwrap_or_else(|_| "<failed to read response body>".to_string());
        return Err(format!("Agent backend returned status {status}: {body}"));
    }

    response
        .json::<TResp>()
        .map_err(|e| format!("Failed to parse agent backend response: {e}"))
}

fn emit_stream_event(app: &AppHandle, session_id: &str, event: serde_json::Value) {
    let _ = app.emit(
        "agent-stream-event",
        AgentStreamEventEnvelope {
            session_id: session_id.to_string(),
            event,
        },
    );
}

pub fn stream_agent_run_live(
    app: AppHandle,
    session_id: String,
    user_message: String,
    model: Option<String>,
) -> Result<String, String> {
    ensure_backend_running()?;

    let base_url = backend_base_url();
    let endpoint = format!("{}/v1/agent/stream", base_url.trim_end_matches('/'));
    let run_id = Uuid::new_v4().to_string();

    thread::spawn(move || {
        let client = match Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(600))
            .build()
        {
            Ok(client) => client,
            Err(e) => {
                emit_stream_event(
                    &app,
                    &session_id,
                    serde_json::json!({ "type": "run.error", "message": format!("Failed to initialize stream client: {e}") }),
                );
                return;
            }
        };

        let history = sync::get_agent_messages(session_id.clone())
            .unwrap_or_default()
            .into_iter()
            .map(|m| AgentHistoryMessage {
                role: m.role.as_str().to_string(),
                content: m.content,
            })
            .collect::<Vec<_>>();

        let response = match client
            .post(endpoint)
            .json(&AgentStreamStartRequest {
                session_id: session_id.clone(),
                user_message,
                model,
                history,
            })
            .send()
        {
            Ok(response) => response,
            Err(e) => {
                emit_stream_event(
                    &app,
                    &session_id,
                    serde_json::json!({ "type": "run.error", "message": format!("Agent stream request failed: {e}") }),
                );
                return;
            }
        };

        if !response.status().is_success() {
            let status = response.status();
            let body = response
                .text()
                .unwrap_or_else(|_| "<failed to read response body>".to_string());
            emit_stream_event(
                &app,
                &session_id,
                serde_json::json!({
                    "type": "run.error",
                    "message": format!("Agent stream status {status}: {body}")
                }),
            );
            return;
        }

        let reader = BufReader::new(response);
        let mut saw_terminal = false;
        for line in reader.lines() {
            let line = match line {
                Ok(line) => line,
                Err(e) => {
                    emit_stream_event(
                        &app,
                        &session_id,
                        serde_json::json!({ "type": "run.error", "message": format!("Stream read failed: {e}") }),
                    );
                    return;
                }
            };

            if !line.starts_with("data: ") {
                continue;
            }

            let payload = line.trim_start_matches("data: ").trim();
            if payload.is_empty() {
                continue;
            }

            if let Ok(event) = serde_json::from_str::<serde_json::Value>(payload) {
                if matches!(
                    event.get("type").and_then(|v| v.as_str()),
                    Some("run.completed") | Some("run.error")
                ) {
                    saw_terminal = true;
                }
                emit_stream_event(&app, &session_id, event);
            }
        }

        if !saw_terminal {
            emit_stream_event(
                &app,
                &session_id,
                serde_json::json!({
                    "type": "run.error",
                    "message": "Agent stream ended unexpectedly before completion"
                }),
            );
        }
    });

    Ok(run_id)
}

pub fn stream_agent_run(
    session_id: String,
    user_message: String,
    model: Option<String>,
) -> Result<AgentRunResponse, String> {
    post_json(
        "/v1/agent/stream",
        &AgentRunRequest {
            session_id,
            user_message,
            model,
        },
    )
}

pub fn anthropic_auth_start(mode: Option<String>) -> Result<AnthropicAuthStartResponse, String> {
    post_json(
        "/v1/auth/anthropic/start",
        &AnthropicAuthStartRequest {
            mode: mode.unwrap_or_else(|| "max".to_string()),
        },
    )
}

pub fn anthropic_auth_complete(
    state: String,
    code: String,
) -> Result<AnthropicAuthStatusResponse, String> {
    post_json(
        "/v1/auth/anthropic/complete",
        &AnthropicAuthCompleteRequest { state, code },
    )
}

pub fn anthropic_auth_status() -> Result<AnthropicAuthStatusResponse, String> {
    post_json("/v1/auth/anthropic/status", &serde_json::json!({}))
}

pub fn anthropic_auth_disconnect() -> Result<AnthropicAuthStatusResponse, String> {
    post_json("/v1/auth/anthropic/disconnect", &serde_json::json!({}))
}
