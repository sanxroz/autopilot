use super::{
    AgentApproval, AgentMessage, AgentMessageRole, AgentSession, AgentSessionStatus, AgentToolCall,
    MeetingArtifact, MeetingCaptureJob, OpsListFilters, ProviderKey, ProviderSyncState,
    ToolCallStatus, ToolTrustLevel, WorkItem, WorkItemAction,
};
use chrono::Utc;
use rusqlite::{params, Connection};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use uuid::Uuid;

static MIGRATIONS_APPLIED: AtomicBool = AtomicBool::new(false);

const LATEST_SCHEMA_VERSION: i64 = 3;

fn db_path() -> Result<PathBuf, String> {
    let mut path = dirs::data_local_dir().unwrap_or_else(std::env::temp_dir);
    path.push("autopilot");
    fs::create_dir_all(&path).map_err(|e| format!("Failed to create operations data dir: {e}"))?;
    path.push("operations_cache.sqlite3");
    Ok(path)
}

fn open_connection() -> Result<Connection, String> {
    let path = db_path()?;
    let conn =
        Connection::open(path).map_err(|e| format!("Failed to open operations cache DB: {e}"))?;
    if !MIGRATIONS_APPLIED.load(Ordering::Acquire) {
        run_migrations(&conn)?;
        MIGRATIONS_APPLIED.store(true, Ordering::Release);
    }
    Ok(conn)
}

fn ensure_schema_version_table(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS schema_version (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL
        );
        "#,
    )
    .map_err(|e| format!("Failed to initialize schema version table: {e}"))?;
    Ok(())
}

fn migration_1_base_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS work_items (
            id TEXT PRIMARY KEY,
            provider TEXT NOT NULL,
            provider_object_id TEXT NOT NULL,
            source_fingerprint TEXT NOT NULL,
            category TEXT NOT NULL,
            title TEXT NOT NULL,
            summary TEXT,
            urgency TEXT NOT NULL,
            start_at TEXT,
            due_at TEXT,
            action_url TEXT,
            actions_json TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE UNIQUE INDEX IF NOT EXISTS idx_work_items_provider_source
            ON work_items(provider, provider_object_id, source_fingerprint);

        CREATE TABLE IF NOT EXISTS provider_sync_states (
            provider TEXT PRIMARY KEY,
            status TEXT NOT NULL,
            cursor TEXT,
            last_synced_at TEXT,
            last_error TEXT
        );

        CREATE TABLE IF NOT EXISTS meeting_capture_jobs (
            job_id TEXT PRIMARY KEY,
            event_id TEXT NOT NULL,
            strategy TEXT NOT NULL,
            status TEXT NOT NULL,
            scheduled_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS meeting_artifacts (
            artifact_id TEXT PRIMARY KEY,
            conference_id TEXT NOT NULL,
            artifact_type TEXT NOT NULL,
            title TEXT NOT NULL,
            url TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        "#,
    )
    .map_err(|e| format!("Failed to initialize operations cache schema: {e}"))?;
    Ok(())
}

fn migration_2_agent_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS agent_sessions (
            session_id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            status TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            pinned INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS agent_messages (
            message_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            role TEXT NOT NULL,
            content TEXT NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES agent_sessions(session_id)
        );

        CREATE TABLE IF NOT EXISTS agent_tool_calls (
            tool_call_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            message_id TEXT,
            tool_name TEXT NOT NULL,
            input_json TEXT NOT NULL,
            result_json TEXT,
            status TEXT NOT NULL,
            started_at TEXT NOT NULL,
            ended_at TEXT,
            FOREIGN KEY(session_id) REFERENCES agent_sessions(session_id),
            FOREIGN KEY(message_id) REFERENCES agent_messages(message_id)
        );

        CREATE TABLE IF NOT EXISTS agent_approvals (
            approval_id TEXT PRIMARY KEY,
            tool_call_id TEXT NOT NULL,
            required_level TEXT NOT NULL,
            decision TEXT NOT NULL,
            reason TEXT,
            decided_at TEXT NOT NULL,
            FOREIGN KEY(tool_call_id) REFERENCES agent_tool_calls(tool_call_id)
        );

        CREATE TABLE IF NOT EXISTS audit_log (
            audit_id TEXT PRIMARY KEY,
            request_id TEXT NOT NULL,
            session_id TEXT,
            event_type TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES agent_sessions(session_id)
        );

        CREATE INDEX IF NOT EXISTS idx_agent_sessions_updated_at ON agent_sessions(updated_at DESC);
        CREATE INDEX IF NOT EXISTS idx_agent_messages_session_id ON agent_messages(session_id, created_at ASC);
        CREATE INDEX IF NOT EXISTS idx_agent_tool_calls_session_id ON agent_tool_calls(session_id, started_at DESC);
        CREATE INDEX IF NOT EXISTS idx_agent_approvals_tool_call_id ON agent_approvals(tool_call_id, decided_at DESC);
        CREATE INDEX IF NOT EXISTS idx_audit_log_request_id ON audit_log(request_id, created_at DESC);
        "#,
    )
    .map_err(|e| format!("Failed to initialize agent schema: {e}"))?;
    Ok(())
}

fn table_has_column(
    conn: &Connection,
    table_name: &str,
    column_name: &str,
) -> Result<bool, String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table_name})"))
        .map_err(|e| format!("Failed to inspect table {table_name}: {e}"))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("Failed to read table info for {table_name}: {e}"))?;
    for row in rows {
        if row.map_err(|e| format!("Failed to parse table info row: {e}"))? == column_name {
            return Ok(true);
        }
    }
    Ok(false)
}

fn migration_3_meeting_worker_reliability(conn: &Connection) -> Result<(), String> {
    let columns = [
        ("idempotency_key", "TEXT"),
        ("attempt_count", "INTEGER NOT NULL DEFAULT 0"),
        ("max_attempts", "INTEGER NOT NULL DEFAULT 5"),
        ("next_attempt_at", "TEXT"),
        ("last_error", "TEXT"),
        ("started_at", "TEXT"),
        ("completed_at", "TEXT"),
        ("lock_owner", "TEXT"),
        ("lock_expires_at", "TEXT"),
        ("updated_at", "TEXT NOT NULL DEFAULT (datetime('now'))"),
    ];

    for (name, def) in columns {
        if !table_has_column(conn, "meeting_capture_jobs", name)? {
            conn.execute(
                &format!("ALTER TABLE meeting_capture_jobs ADD COLUMN {name} {def}"),
                [],
            )
            .map_err(|e| format!("Failed to add meeting_capture_jobs.{name}: {e}"))?;
        }
    }

    conn.execute_batch(
        r#"
        CREATE UNIQUE INDEX IF NOT EXISTS idx_meeting_capture_jobs_idempotency
            ON meeting_capture_jobs(idempotency_key);

        CREATE INDEX IF NOT EXISTS idx_meeting_capture_jobs_status_next_attempt
            ON meeting_capture_jobs(status, next_attempt_at);

        UPDATE meeting_capture_jobs
        SET
            idempotency_key = COALESCE(idempotency_key, event_id || ':' || strategy),
            next_attempt_at = COALESCE(next_attempt_at, scheduled_at),
            updated_at = COALESCE(updated_at, datetime('now'));
        "#,
    )
    .map_err(|e| format!("Failed to finalize meeting worker migration: {e}"))?;
    Ok(())
}

fn current_schema_version(conn: &Connection) -> Result<i64, String> {
    ensure_schema_version_table(conn)?;
    conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_version",
        [],
        |row| row.get(0),
    )
    .map_err(|e| format!("Failed to read schema version: {e}"))
}

fn mark_schema_version(conn: &Connection, version: i64) -> Result<(), String> {
    conn.execute(
        "INSERT OR REPLACE INTO schema_version (version, applied_at) VALUES (?1, ?2)",
        params![version, Utc::now().to_rfc3339()],
    )
    .map_err(|e| format!("Failed to mark schema version {version}: {e}"))?;
    Ok(())
}

fn run_migrations(conn: &Connection) -> Result<(), String> {
    ensure_schema_version_table(conn)?;
    let mut version = current_schema_version(conn)?;

    while version < LATEST_SCHEMA_VERSION {
        let next = version + 1;
        match next {
            1 => migration_1_base_schema(conn)?,
            2 => migration_2_agent_schema(conn)?,
            3 => migration_3_meeting_worker_reliability(conn)?,
            _ => break,
        }
        mark_schema_version(conn, next)?;
        version = next;
    }

    Ok(())
}

pub fn upsert_work_items(items: &[WorkItem]) -> Result<usize, String> {
    if items.is_empty() {
        return Ok(0);
    }

    let mut conn = open_connection()?;
    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed to start operations transaction: {e}"))?;
    let now = Utc::now().to_rfc3339();

    for item in items {
        let actions_json = serde_json::to_string(&item.actions)
            .map_err(|e| format!("Failed to serialize work item actions: {e}"))?;

        tx.execute(
            r#"
            INSERT INTO work_items (
              id, provider, provider_object_id, source_fingerprint,
              category, title, summary, urgency, start_at, due_at, action_url,
              actions_json, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            ON CONFLICT(id) DO UPDATE SET
              provider = excluded.provider,
              provider_object_id = excluded.provider_object_id,
              source_fingerprint = excluded.source_fingerprint,
              category = excluded.category,
              title = excluded.title,
              summary = excluded.summary,
              urgency = excluded.urgency,
              start_at = excluded.start_at,
              due_at = excluded.due_at,
              action_url = excluded.action_url,
              actions_json = excluded.actions_json,
              updated_at = excluded.updated_at
            "#,
            params![
                item.id,
                item.provider.as_str(),
                item.provider_object_id,
                item.source_fingerprint,
                item.category,
                item.title,
                item.summary,
                item.urgency,
                item.start_at,
                item.due_at,
                item.action_url,
                actions_json,
                now
            ],
        )
        .map_err(|e| format!("Failed to upsert work item: {e}"))?;
    }

    tx.commit()
        .map_err(|e| format!("Failed to commit operations transaction: {e}"))?;
    Ok(items.len())
}

pub fn clear_work_items_for_provider(provider: ProviderKey) -> Result<(), String> {
    let conn = open_connection()?;
    conn.execute(
        "DELETE FROM work_items WHERE provider = ?1",
        params![provider.as_str()],
    )
    .map_err(|e| format!("Failed to clear provider work items: {e}"))?;
    Ok(())
}

pub fn list_work_items(filters: Option<OpsListFilters>) -> Result<Vec<WorkItem>, String> {
    let conn = open_connection()?;

    let mut conditions: Vec<String> = Vec::new();
    let mut sql_params: Vec<String> = Vec::new();

    if let Some(ref f) = filters {
        if let Some(ref providers) = f.providers {
            if !providers.is_empty() {
                let start = sql_params.len() + 1;
                let placeholders: Vec<String> = (0..providers.len())
                    .map(|i| format!("?{}", start + i))
                    .collect();
                conditions.push(format!("provider IN ({})", placeholders.join(", ")));
                for p in providers {
                    sql_params.push(p.as_str().to_string());
                }
            }
        }
        if let Some(ref categories) = f.categories {
            if !categories.is_empty() {
                let start = sql_params.len() + 1;
                let placeholders: Vec<String> = (0..categories.len())
                    .map(|i| format!("?{}", start + i))
                    .collect();
                conditions.push(format!("category IN ({})", placeholders.join(", ")));
                for c in categories {
                    sql_params.push(c.clone());
                }
            }
        }
        if let Some(ref urgency) = f.urgency {
            sql_params.push(urgency.clone());
            conditions.push(format!("urgency = ?{}", sql_params.len()));
        }
        if let Some(ref search) = f.search {
            let pattern = format!(
                "%{}%",
                search
                    .to_lowercase()
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            );
            sql_params.push(pattern.clone());
            let title_idx = sql_params.len();
            sql_params.push(pattern);
            let summary_idx = sql_params.len();
            conditions.push(format!(
                "(LOWER(title) LIKE ?{} ESCAPE '\\' OR LOWER(COALESCE(summary, '')) LIKE ?{} ESCAPE '\\')",
                title_idx, summary_idx
            ));
        }
    }

    let where_clause = if conditions.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conditions.join(" AND "))
    };

    let limit_clause = filters
        .as_ref()
        .and_then(|f| f.limit)
        .map(|l| format!("LIMIT {l}"))
        .unwrap_or_default();

    let sql = format!(
        r#"
        SELECT
          id, provider, provider_object_id, source_fingerprint,
          category, title, summary, urgency, start_at, due_at, action_url, actions_json
        FROM work_items
        {where_clause}
        ORDER BY
          CASE urgency
            WHEN 'critical' THEN 0
            WHEN 'high' THEN 1
            WHEN 'medium' THEN 2
            ELSE 3
          END ASC,
          COALESCE(due_at, start_at, updated_at) ASC
        {limit_clause}
        "#,
    );

    let param_refs: Vec<&dyn rusqlite::types::ToSql> = sql_params
        .iter()
        .map(|s| s as &dyn rusqlite::types::ToSql)
        .collect();
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("Failed to prepare work item query: {e}"))?;

    let rows = stmt
        .query_map(param_refs.as_slice(), |row| {
            let provider_text: String = row.get(1)?;
            let provider = ProviderKey::from_str(&provider_text).unwrap_or(ProviderKey::Google);
            let actions_json: String = row.get(11)?;
            let actions: Vec<WorkItemAction> =
                serde_json::from_str(&actions_json).unwrap_or_default();

            Ok(WorkItem {
                id: row.get(0)?,
                provider,
                provider_object_id: row.get(2)?,
                source_fingerprint: row.get(3)?,
                category: row.get(4)?,
                title: row.get(5)?,
                summary: row.get(6)?,
                urgency: row.get(7)?,
                start_at: row.get(8)?,
                due_at: row.get(9)?,
                action_url: row.get(10)?,
                actions,
            })
        })
        .map_err(|e| format!("Failed to read work items: {e}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to decode work items: {e}"))
}

pub fn upsert_provider_sync_state(state: &ProviderSyncState) -> Result<(), String> {
    let conn = open_connection()?;
    conn.execute(
        r#"
        INSERT INTO provider_sync_states (provider, status, cursor, last_synced_at, last_error)
        VALUES (?1, ?2, ?3, ?4, ?5)
        ON CONFLICT(provider) DO UPDATE SET
          status = excluded.status,
          cursor = excluded.cursor,
          last_synced_at = excluded.last_synced_at,
          last_error = excluded.last_error
        "#,
        params![
            state.provider.as_str(),
            state.status,
            state.cursor,
            state.last_synced_at,
            state.last_error
        ],
    )
    .map_err(|e| format!("Failed to upsert sync state: {e}"))?;
    Ok(())
}

pub fn clear_provider_data(provider: ProviderKey) -> Result<(), String> {
    clear_work_items_for_provider(provider)?;

    let conn = open_connection()?;

    conn.execute(
        "DELETE FROM provider_sync_states WHERE provider = ?1",
        params![provider.as_str()],
    )
    .map_err(|e| format!("Failed to clear provider sync state: {e}"))?;

    Ok(())
}

pub fn insert_meeting_capture_job(
    event_id: String,
    strategy: String,
) -> Result<MeetingCaptureJob, String> {
    let conn = open_connection()?;
    let now = Utc::now().to_rfc3339();
    let idempotency_key = format!("{}:{}", event_id, strategy);
    let job = MeetingCaptureJob {
        job_id: Uuid::new_v4().to_string(),
        event_id,
        strategy,
        status: "scheduled".to_string(),
        scheduled_at: now.clone(),
    };

    conn.execute(
        r#"
        INSERT INTO meeting_capture_jobs (
          job_id, event_id, strategy, status, scheduled_at,
          idempotency_key, next_attempt_at, updated_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?5, ?5)
        ON CONFLICT(idempotency_key) DO UPDATE SET
          status = 'scheduled',
          next_attempt_at = excluded.next_attempt_at,
          updated_at = excluded.updated_at,
          lock_owner = NULL,
          lock_expires_at = NULL
        "#,
        params![
            job.job_id,
            job.event_id,
            job.strategy,
            job.status,
            job.scheduled_at,
            idempotency_key
        ],
    )
    .map_err(|e| format!("Failed to insert meeting capture job: {e}"))?;

    Ok(job)
}

pub fn list_meeting_artifacts(conference_id: &str) -> Result<Vec<MeetingArtifact>, String> {
    let conn = open_connection()?;
    let mut stmt = conn
        .prepare(
            r#"
            SELECT artifact_id, conference_id, artifact_type, title, url, created_at
            FROM meeting_artifacts
            WHERE conference_id = ?1
            ORDER BY created_at DESC
            "#,
        )
        .map_err(|e| format!("Failed to prepare meeting artifacts query: {e}"))?;

    let rows = stmt
        .query_map(params![conference_id], |row| {
            Ok(MeetingArtifact {
                artifact_id: row.get(0)?,
                conference_id: row.get(1)?,
                artifact_type: row.get(2)?,
                title: row.get(3)?,
                url: row.get(4)?,
                created_at: row.get(5)?,
            })
        })
        .map_err(|e| format!("Failed to query meeting artifacts: {e}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to decode meeting artifacts: {e}"))
}

pub fn upsert_meeting_artifacts(artifacts: &[MeetingArtifact]) -> Result<usize, String> {
    if artifacts.is_empty() {
        return Ok(0);
    }

    let mut conn = open_connection()?;
    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed to start artifact transaction: {e}"))?;

    for artifact in artifacts {
        tx.execute(
            r#"
            INSERT INTO meeting_artifacts (
              artifact_id, conference_id, artifact_type, title, url, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(artifact_id) DO UPDATE SET
              conference_id = excluded.conference_id,
              artifact_type = excluded.artifact_type,
              title = excluded.title,
              url = excluded.url,
              created_at = excluded.created_at
            "#,
            params![
                artifact.artifact_id,
                artifact.conference_id,
                artifact.artifact_type,
                artifact.title,
                artifact.url,
                artifact.created_at
            ],
        )
        .map_err(|e| format!("Failed to upsert meeting artifact: {e}"))?;
    }

    tx.commit()
        .map_err(|e| format!("Failed to commit artifact transaction: {e}"))?;
    Ok(artifacts.len())
}

pub fn create_agent_session(title: String) -> Result<AgentSession, String> {
    let conn = open_connection()?;
    let now = Utc::now().to_rfc3339();
    let session = AgentSession {
        session_id: Uuid::new_v4().to_string(),
        title: if title.trim().is_empty() {
            "New agent session".to_string()
        } else {
            title.trim().to_string()
        },
        status: AgentSessionStatus::Active,
        created_at: now.clone(),
        updated_at: now,
        pinned: false,
    };

    conn.execute(
        r#"
        INSERT INTO agent_sessions (session_id, title, status, created_at, updated_at, pinned)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6)
        "#,
        params![
            session.session_id,
            session.title,
            session.status.as_str(),
            session.created_at,
            session.updated_at,
            if session.pinned { 1 } else { 0 }
        ],
    )
    .map_err(|e| format!("Failed to create agent session: {e}"))?;

    Ok(session)
}

pub fn list_agent_sessions() -> Result<Vec<AgentSession>, String> {
    let conn = open_connection()?;
    let mut stmt = conn
        .prepare(
            r#"
            SELECT session_id, title, status, created_at, updated_at, pinned
            FROM agent_sessions
            ORDER BY pinned DESC, updated_at DESC
            "#,
        )
        .map_err(|e| format!("Failed to prepare list sessions query: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            let status: String = row.get(2)?;
            let pinned: i64 = row.get(5)?;
            Ok(AgentSession {
                session_id: row.get(0)?,
                title: row.get(1)?,
                status: AgentSessionStatus::from_str(&status),
                created_at: row.get(3)?,
                updated_at: row.get(4)?,
                pinned: pinned > 0,
            })
        })
        .map_err(|e| format!("Failed to query agent sessions: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to decode agent sessions: {e}"))
}

pub fn set_agent_session_pinned(session_id: String, pinned: bool) -> Result<(), String> {
    let conn = open_connection()?;
    conn.execute(
        "UPDATE agent_sessions SET pinned = ?1, updated_at = ?2 WHERE session_id = ?3",
        params![
            if pinned { 1 } else { 0 },
            Utc::now().to_rfc3339(),
            session_id
        ],
    )
    .map_err(|e| format!("Failed to set session pinned state: {e}"))?;
    Ok(())
}

pub fn delete_agent_session(session_id: String) -> Result<(), String> {
    let mut conn = open_connection()?;
    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed to start delete session transaction: {e}"))?;

    tx.execute(
        "DELETE FROM agent_approvals WHERE tool_call_id IN (SELECT tool_call_id FROM agent_tool_calls WHERE session_id = ?1)",
        params![session_id],
    )
    .map_err(|e| format!("Failed to delete session approvals: {e}"))?;

    tx.execute(
        "DELETE FROM agent_tool_calls WHERE session_id = ?1",
        params![session_id],
    )
    .map_err(|e| format!("Failed to delete session tool calls: {e}"))?;

    tx.execute(
        "DELETE FROM agent_messages WHERE session_id = ?1",
        params![session_id],
    )
    .map_err(|e| format!("Failed to delete session messages: {e}"))?;

    tx.execute(
        "DELETE FROM audit_log WHERE session_id = ?1",
        params![session_id],
    )
    .map_err(|e| format!("Failed to delete session audit events: {e}"))?;

    tx.execute(
        "DELETE FROM agent_sessions WHERE session_id = ?1",
        params![session_id],
    )
    .map_err(|e| format!("Failed to delete agent session: {e}"))?;

    tx.commit()
        .map_err(|e| format!("Failed to commit delete session transaction: {e}"))?;
    Ok(())
}

pub fn add_agent_message(
    session_id: String,
    role: AgentMessageRole,
    content: String,
) -> Result<AgentMessage, String> {
    let conn = open_connection()?;
    let message = AgentMessage {
        message_id: Uuid::new_v4().to_string(),
        session_id: session_id.clone(),
        role,
        content,
        created_at: Utc::now().to_rfc3339(),
    };

    conn.execute(
        r#"
        INSERT INTO agent_messages (message_id, session_id, role, content, created_at)
        VALUES (?1, ?2, ?3, ?4, ?5)
        "#,
        params![
            message.message_id,
            message.session_id,
            message.role.as_str(),
            message.content,
            message.created_at
        ],
    )
    .map_err(|e| format!("Failed to add agent message: {e}"))?;

    conn.execute(
        "UPDATE agent_sessions SET updated_at = ?1 WHERE session_id = ?2",
        params![Utc::now().to_rfc3339(), session_id],
    )
    .map_err(|e| format!("Failed to update session timestamp: {e}"))?;

    Ok(message)
}

pub fn get_agent_messages(session_id: String) -> Result<Vec<AgentMessage>, String> {
    let conn = open_connection()?;
    let mut stmt = conn
        .prepare(
            r#"
            SELECT message_id, session_id, role, content, created_at
            FROM agent_messages
            WHERE session_id = ?1
            ORDER BY created_at ASC
            "#,
        )
        .map_err(|e| format!("Failed to prepare list messages query: {e}"))?;
    let rows = stmt
        .query_map(params![session_id], |row| {
            let role: String = row.get(2)?;
            Ok(AgentMessage {
                message_id: row.get(0)?,
                session_id: row.get(1)?,
                role: AgentMessageRole::from_str(&role),
                content: row.get(3)?,
                created_at: row.get(4)?,
            })
        })
        .map_err(|e| format!("Failed to query agent messages: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to decode agent messages: {e}"))
}

pub fn start_agent_tool_call(
    session_id: String,
    message_id: Option<String>,
    tool_name: String,
    input_json: String,
    status: ToolCallStatus,
) -> Result<AgentToolCall, String> {
    let conn = open_connection()?;
    let call = AgentToolCall {
        tool_call_id: Uuid::new_v4().to_string(),
        session_id,
        message_id,
        tool_name,
        input_json,
        result_json: None,
        status,
        started_at: Utc::now().to_rfc3339(),
        ended_at: None,
    };

    conn.execute(
        r#"
        INSERT INTO agent_tool_calls (
          tool_call_id, session_id, message_id, tool_name, input_json, result_json, status, started_at, ended_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        "#,
        params![
            call.tool_call_id,
            call.session_id,
            call.message_id,
            call.tool_name,
            call.input_json,
            call.result_json,
            call.status.as_str(),
            call.started_at,
            call.ended_at
        ],
    )
    .map_err(|e| format!("Failed to create agent tool call: {e}"))?;

    Ok(call)
}

pub fn finish_agent_tool_call(
    tool_call_id: String,
    status: ToolCallStatus,
    result_json: Option<String>,
) -> Result<(), String> {
    let conn = open_connection()?;
    let ended = match status {
        ToolCallStatus::Completed | ToolCallStatus::Failed | ToolCallStatus::Denied => {
            Some(Utc::now().to_rfc3339())
        }
        _ => None,
    };

    conn.execute(
        "UPDATE agent_tool_calls SET status = ?1, result_json = ?2, ended_at = COALESCE(?3, ended_at) WHERE tool_call_id = ?4",
        params![status.as_str(), result_json, ended, tool_call_id],
    )
    .map_err(|e| format!("Failed to finalize tool call: {e}"))?;
    Ok(())
}

pub fn list_agent_tool_calls(
    session_id: String,
    limit: Option<usize>,
) -> Result<Vec<AgentToolCall>, String> {
    let conn = open_connection()?;
    let limit = limit.unwrap_or(100).max(1) as i64;
    let mut stmt = conn
        .prepare(
            r#"
            SELECT tool_call_id, session_id, message_id, tool_name, input_json, result_json, status, started_at, ended_at
            FROM agent_tool_calls
            WHERE session_id = ?1
            ORDER BY started_at DESC
            LIMIT ?2
            "#,
        )
        .map_err(|e| format!("Failed to prepare list tool calls query: {e}"))?;
    let rows = stmt
        .query_map(params![session_id, limit], |row| {
            let status: String = row.get(6)?;
            Ok(AgentToolCall {
                tool_call_id: row.get(0)?,
                session_id: row.get(1)?,
                message_id: row.get(2)?,
                tool_name: row.get(3)?,
                input_json: row.get(4)?,
                result_json: row.get(5)?,
                status: ToolCallStatus::from_str(&status),
                started_at: row.get(7)?,
                ended_at: row.get(8)?,
            })
        })
        .map_err(|e| format!("Failed to query agent tool calls: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to decode agent tool calls: {e}"))
}

pub fn record_agent_approval(
    tool_call_id: String,
    required_level: ToolTrustLevel,
    decision: String,
    reason: Option<String>,
) -> Result<AgentApproval, String> {
    let conn = open_connection()?;
    let approval = AgentApproval {
        approval_id: Uuid::new_v4().to_string(),
        tool_call_id: tool_call_id.clone(),
        required_level,
        decision: decision.clone(),
        reason,
        decided_at: Utc::now().to_rfc3339(),
    };

    conn.execute(
        r#"
        INSERT INTO agent_approvals (approval_id, tool_call_id, required_level, decision, reason, decided_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6)
        "#,
        params![
            approval.approval_id,
            approval.tool_call_id,
            approval.required_level.as_str(),
            approval.decision,
            approval.reason,
            approval.decided_at
        ],
    )
    .map_err(|e| format!("Failed to record agent approval: {e}"))?;

    let status = match decision.as_str() {
        "approved" => ToolCallStatus::Approved,
        _ => ToolCallStatus::Denied,
    };
    finish_agent_tool_call(tool_call_id, status, None)?;

    Ok(approval)
}

pub fn append_audit_event(
    request_id: String,
    session_id: Option<String>,
    event_type: String,
    payload_json: String,
) -> Result<(), String> {
    let conn = open_connection()?;
    conn.execute(
        r#"
        INSERT INTO audit_log (audit_id, request_id, session_id, event_type, payload_json, created_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6)
        "#,
        params![
            Uuid::new_v4().to_string(),
            request_id,
            session_id,
            event_type,
            payload_json,
            Utc::now().to_rfc3339()
        ],
    )
    .map_err(|e| format!("Failed to append audit event: {e}"))?;
    Ok(())
}

pub fn claim_due_meeting_jobs(
    worker_id: &str,
    limit: usize,
) -> Result<Vec<MeetingCaptureJob>, String> {
    let conn = open_connection()?;
    let now = Utc::now().to_rfc3339();
    let mut stmt = conn
        .prepare(
            r#"
            SELECT job_id, event_id, strategy, status, scheduled_at
            FROM meeting_capture_jobs
            WHERE (
                status = 'scheduled'
                OR (status = 'failed' AND next_attempt_at IS NOT NULL AND next_attempt_at <= ?1)
            )
            AND (lock_expires_at IS NULL OR lock_expires_at < ?1)
            ORDER BY COALESCE(next_attempt_at, scheduled_at) ASC
            LIMIT ?2
            "#,
        )
        .map_err(|e| format!("Failed to prepare due jobs query: {e}"))?;

    let rows = stmt
        .query_map(params![now, limit as i64], |row| {
            Ok(MeetingCaptureJob {
                job_id: row.get(0)?,
                event_id: row.get(1)?,
                strategy: row.get(2)?,
                status: row.get(3)?,
                scheduled_at: row.get(4)?,
            })
        })
        .map_err(|e| format!("Failed to query due jobs: {e}"))?;

    let mut claimed = Vec::new();
    for row in rows {
        let job = row.map_err(|e| format!("Failed to decode due job: {e}"))?;
        let lock_expires = (Utc::now() + chrono::Duration::seconds(45)).to_rfc3339();
        let updated = conn
            .execute(
                r#"
                UPDATE meeting_capture_jobs
                SET status = 'running',
                    started_at = ?1,
                    lock_owner = ?2,
                    lock_expires_at = ?3,
                    updated_at = ?1
                WHERE job_id = ?4
                  AND (lock_expires_at IS NULL OR lock_expires_at < ?1)
                "#,
                params![Utc::now().to_rfc3339(), worker_id, lock_expires, job.job_id],
            )
            .map_err(|e| format!("Failed to claim meeting job: {e}"))?;
        if updated > 0 {
            claimed.push(job);
        }
    }

    Ok(claimed)
}

pub fn mark_meeting_job_completed(job_id: &str) -> Result<(), String> {
    let conn = open_connection()?;
    let now = Utc::now().to_rfc3339();
    conn.execute(
        r#"
        UPDATE meeting_capture_jobs
        SET status = 'completed',
            completed_at = ?1,
            updated_at = ?1,
            lock_owner = NULL,
            lock_expires_at = NULL,
            last_error = NULL
        WHERE job_id = ?2
        "#,
        params![now, job_id],
    )
    .map_err(|e| format!("Failed to mark meeting job completed: {e}"))?;
    Ok(())
}

pub fn mark_meeting_job_failed(job_id: &str, error: &str) -> Result<(), String> {
    let conn = open_connection()?;
    let now = Utc::now();
    let attempt_count: i64 = conn
        .query_row(
            "SELECT COALESCE(attempt_count, 0) + 1 FROM meeting_capture_jobs WHERE job_id = ?1",
            params![job_id],
            |row| row.get(0),
        )
        .map_err(|e| format!("Failed to read meeting retry count: {e}"))?;
    let max_attempts: i64 = conn
        .query_row(
            "SELECT COALESCE(max_attempts, 5) FROM meeting_capture_jobs WHERE job_id = ?1",
            params![job_id],
            |row| row.get(0),
        )
        .map_err(|e| format!("Failed to read meeting max attempts: {e}"))?;

    if attempt_count >= max_attempts {
        conn.execute(
            r#"
            UPDATE meeting_capture_jobs
            SET status = 'failed',
                attempt_count = ?1,
                last_error = ?2,
                updated_at = ?3,
                lock_owner = NULL,
                lock_expires_at = NULL
            WHERE job_id = ?4
            "#,
            params![attempt_count, error, now.to_rfc3339(), job_id],
        )
        .map_err(|e| format!("Failed to mark terminal meeting failure: {e}"))?;
        return Ok(());
    }

    let backoff_seconds = (2_i64.pow((attempt_count - 1) as u32)).min(300);
    let next_attempt = (now + chrono::Duration::seconds(backoff_seconds)).to_rfc3339();
    conn.execute(
        r#"
        UPDATE meeting_capture_jobs
        SET status = 'failed',
            attempt_count = ?1,
            last_error = ?2,
            next_attempt_at = ?3,
            updated_at = ?4,
            lock_owner = NULL,
            lock_expires_at = NULL
        WHERE job_id = ?5
        "#,
        params![attempt_count, error, next_attempt, now.to_rfc3339(), job_id],
    )
    .map_err(|e| format!("Failed to mark retryable meeting failure: {e}"))?;
    Ok(())
}
