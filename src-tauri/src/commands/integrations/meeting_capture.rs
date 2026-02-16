use super::oauth::get_valid_provider_token;
use super::{sync, MeetingArtifact, MeetingCaptureJob, ProviderKey};
use chrono::Utc;
use reqwest::blocking::Client;
use reqwest::header::ACCEPT;
use serde::Deserialize;

const MEET_API_BASE: &str = "https://meet.googleapis.com/v2";
const MEET_ACCEPT: &str = "application/json";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MeetRecordingsResponse {
    #[serde(default)]
    recordings: Vec<MeetRecording>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MeetRecording {
    name: String,
    #[serde(default)]
    start_time: Option<String>,
    #[serde(default)]
    drive_destination: Option<MeetDriveDestination>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MeetDriveDestination {
    #[serde(default)]
    export_uri: Option<String>,
    #[serde(default)]
    file: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MeetTranscriptsResponse {
    #[serde(default)]
    transcripts: Vec<MeetTranscript>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MeetTranscript {
    name: String,
    #[serde(default)]
    start_time: Option<String>,
    #[serde(default)]
    docs_destination: Option<MeetDocsDestination>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MeetDocsDestination {
    #[serde(default)]
    export_uri: Option<String>,
    #[serde(default)]
    document: Option<String>,
}

fn http_client() -> Result<Client, String> {
    Client::builder()
        .user_agent("Autopilot/0.1 (Operations)")
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}"))
}

fn normalize_record_name(conference_id: &str) -> String {
    let trimmed = conference_id.trim();
    if trimmed.starts_with("conferenceRecords/") {
        trimmed.to_string()
    } else {
        format!("conferenceRecords/{trimmed}")
    }
}

fn recording_title(name: &str) -> String {
    let id = name.rsplit('/').next().unwrap_or(name);
    format!("Meeting recording {id}")
}

fn transcript_title(name: &str) -> String {
    let id = name.rsplit('/').next().unwrap_or(name);
    format!("Meeting transcript {id}")
}

fn to_google_drive_url(file_name: &str) -> Option<String> {
    file_name
        .strip_prefix("drive/files/")
        .map(|file_id| format!("https://drive.google.com/file/d/{file_id}/view"))
}

fn to_google_doc_url(doc_name: &str) -> Option<String> {
    doc_name
        .strip_prefix("documents/")
        .map(|doc_id| format!("https://docs.google.com/document/d/{doc_id}/edit"))
}

fn fetch_remote_artifacts(conference_id: &str) -> Result<Vec<MeetingArtifact>, String> {
    let token = get_valid_provider_token(ProviderKey::Google)?;
    let client = http_client()?;
    let record_name = normalize_record_name(conference_id);
    let now = Utc::now().to_rfc3339();
    let mut artifacts = Vec::new();

    let recordings_url = format!("{MEET_API_BASE}/{record_name}/recordings?pageSize=50");
    let recordings_response = client
        .get(recordings_url)
        .bearer_auth(&token.access_token)
        .header(ACCEPT, MEET_ACCEPT)
        .send()
        .map_err(|e| format!("Google Meet recordings request failed: {e}"))?;

    if !recordings_response.status().is_success() {
        return Err(format!(
            "Google Meet recordings request failed with status {}",
            recordings_response.status()
        ));
    }

    let recordings_payload = recordings_response
        .json::<MeetRecordingsResponse>()
        .map_err(|e| format!("Failed to decode Google Meet recordings response: {e}"))?;

    for recording in recordings_payload.recordings {
        let url = recording
            .drive_destination
            .as_ref()
            .and_then(|d| d.export_uri.clone())
            .or_else(|| {
                recording
                    .drive_destination
                    .as_ref()
                    .and_then(|d| d.file.as_deref())
                    .and_then(to_google_drive_url)
            });
        if let Some(url) = url {
            artifacts.push(MeetingArtifact {
                artifact_id: recording.name.clone(),
                conference_id: record_name.clone(),
                artifact_type: "recording".to_string(),
                title: recording_title(&recording.name),
                url,
                created_at: recording.start_time.unwrap_or_else(|| now.clone()),
            });
        }
    }

    let transcripts_url = format!("{MEET_API_BASE}/{record_name}/transcripts?pageSize=50");
    let transcripts_response = client
        .get(transcripts_url)
        .bearer_auth(&token.access_token)
        .header(ACCEPT, MEET_ACCEPT)
        .send()
        .map_err(|e| format!("Google Meet transcripts request failed: {e}"))?;

    if transcripts_response.status().is_success() {
        let transcripts_payload = transcripts_response
            .json::<MeetTranscriptsResponse>()
            .map_err(|e| format!("Failed to decode Google Meet transcripts response: {e}"))?;
        for transcript in transcripts_payload.transcripts {
            let url = transcript
                .docs_destination
                .as_ref()
                .and_then(|d| d.export_uri.clone())
                .or_else(|| {
                    transcript
                        .docs_destination
                        .as_ref()
                        .and_then(|d| d.document.as_deref())
                        .and_then(to_google_doc_url)
                });
            if let Some(url) = url {
                artifacts.push(MeetingArtifact {
                    artifact_id: transcript.name.clone(),
                    conference_id: record_name.clone(),
                    artifact_type: "transcript".to_string(),
                    title: transcript_title(&transcript.name),
                    url,
                    created_at: transcript.start_time.unwrap_or_else(|| now.clone()),
                });
            }
        }
    }

    Ok(artifacts)
}

pub fn schedule_capture(event_id: String, strategy: String) -> Result<MeetingCaptureJob, String> {
    sync::insert_meeting_capture_job(event_id, strategy)
}

pub fn get_artifacts(conference_id: String) -> Result<Vec<MeetingArtifact>, String> {
    let record_name = normalize_record_name(&conference_id);
    let cached = sync::list_meeting_artifacts(&record_name)?;
    match fetch_remote_artifacts(&record_name) {
        Ok(remote) => {
            if !remote.is_empty() {
                let _ = sync::upsert_meeting_artifacts(&remote)?;
            }
            let mut merged = cached;
            for artifact in remote {
                if !merged.iter().any(|a| a.artifact_id == artifact.artifact_id) {
                    merged.push(artifact);
                }
            }
            merged.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            Ok(merged)
        }
        Err(_err) if !cached.is_empty() => Ok(cached),
        Err(err) => Err(err),
    }
}

pub fn run_scheduler_tick(limit: usize) -> Result<usize, String> {
    let worker_id = format!("worker-{}", Utc::now().timestamp_millis());
    let jobs = sync::claim_due_meeting_jobs(&worker_id, limit)?;
    if jobs.is_empty() {
        return Ok(0);
    }

    let mut processed = 0;
    for job in jobs {
        let result = get_artifacts(job.event_id.clone());
        match result {
            Ok(_artifacts) => {
                sync::mark_meeting_job_completed(&job.job_id)?;
            }
            Err(err) => {
                sync::mark_meeting_job_failed(&job.job_id, &err)?;
            }
        }
        processed += 1;
    }

    Ok(processed)
}
