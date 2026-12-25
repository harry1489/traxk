use anyhow::{Context, Result};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path as AxumPath, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path as FsPath, PathBuf},
    sync::{Arc, Mutex},
};
use uuid::Uuid;

const MAX_BODY_BYTES: usize = 100 * 1024 * 1024;
const COMMAND_KINDS: &[&str] = &[
    "location",
    "battery",
    "device_info",
    "wifi",
    "sensors",
    "vibrate",
    "tts",
    "camera_photo",
    "camera_video",
    "record_audio",
    "call_log",
    "file_list",
];
const DEFAULT_ALLOWED: &[&str] = &[
    "location",
    "battery",
    "device_info",
    "wifi",
    "sensors",
    "vibrate",
    "tts",
];

#[derive(Clone)]
struct AppState {
    db: Arc<Mutex<Connection>>,
    artifacts_dir: Arc<PathBuf>,
    enrollment_key: Arc<String>,
    admin_token_hash: Arc<String>,
}

struct Config {
    bind_addr: String,
    database_path: PathBuf,
    artifacts_dir: PathBuf,
    enrollment_key: String,
    admin_token: String,
}

impl Config {
    fn from_env() -> Self {
        Self {
            bind_addr: env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".to_string()),
            database_path: PathBuf::from(
                env::var("DATABASE_PATH").unwrap_or_else(|_| "data/device-manager.db".to_string()),
            ),
            artifacts_dir: PathBuf::from(
                env::var("ARTIFACT_DIR").unwrap_or_else(|_| "data/artifacts".to_string()),
            ),
            enrollment_key: env::var("ENROLLMENT_KEY").unwrap_or_default(),
            admin_token: env::var("ADMIN_TOKEN").unwrap_or_default(),
        }
    }
}

#[derive(Debug)]
struct Device {
    id: String,
    name: String,
    #[allow(dead_code)]
    token_hash: String,
    allowed_commands: String,
    settings: String,
    enabled: bool,
    created_at: String,
    last_seen_at: Option<String>,
}

impl Device {
    const COLUMNS: &'static str =
        "id, name, token_hash, allowed_commands, settings, enabled, created_at, last_seen_at";

    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            token_hash: row.get(2)?,
            allowed_commands: row.get(3)?,
            settings: row.get(4)?,
            enabled: row.get::<_, i64>(5)? != 0,
            created_at: row.get(6)?,
            last_seen_at: row.get(7)?,
        })
    }

    fn allowed(&self) -> Vec<String> {
        serde_json::from_str(&self.allowed_commands).unwrap_or_default()
    }

    fn public_json(&self) -> Value {
        json!({
            "id": &self.id,
            "name": &self.name,
            "allowed_commands": serde_json::from_str::<Value>(&self.allowed_commands).unwrap_or_else(|_| json!([])),
            "settings": serde_json::from_str::<Value>(&self.settings).unwrap_or_else(|_| json!({})),
            "enabled": self.enabled,
            "created_at": &self.created_at,
            "last_seen_at": &self.last_seen_at,
        })
    }
}

#[derive(Debug)]
struct Command {
    id: String,
    device_id: String,
    kind: String,
    payload: String,
    status: String,
    created_at: String,
    delivered_at: Option<String>,
    completed_at: Option<String>,
    result: Option<String>,
    error: Option<String>,
}

impl Command {
    const COLUMNS: &'static str = "id, device_id, kind, payload, status, created_at, delivered_at, completed_at, result, error";

    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            device_id: row.get(1)?,
            kind: row.get(2)?,
            payload: row.get(3)?,
            status: row.get(4)?,
            created_at: row.get(5)?,
            delivered_at: row.get(6)?,
            completed_at: row.get(7)?,
            result: row.get(8)?,
            error: row.get(9)?,
        })
    }

    fn public_json(&self) -> Value {
        json!({
            "id": &self.id,
            "device_id": &self.device_id,
            "kind": &self.kind,
            "payload": serde_json::from_str::<Value>(&self.payload).unwrap_or_else(|_| json!({})),
            "status": &self.status,
            "created_at": &self.created_at,
            "delivered_at": &self.delivered_at,
            "completed_at": &self.completed_at,
            "result": self
                .result
                .as_deref()
                .and_then(|value| serde_json::from_str::<Value>(value).ok()),
            "error": &self.error,
        })
    }
}

#[derive(Debug)]
struct Artifact {
    id: String,
    device_id: String,
    command_id: Option<String>,
    file_name: String,
    stored_name: String,
    mime_type: String,
    size: i64,
    created_at: String,
}

impl Artifact {
    const COLUMNS: &'static str =
        "id, device_id, command_id, file_name, stored_name, mime_type, size, created_at";

    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            device_id: row.get(1)?,
            command_id: row.get(2)?,
            file_name: row.get(3)?,
            stored_name: row.get(4)?,
            mime_type: row.get(5)?,
            size: row.get(6)?,
            created_at: row.get(7)?,
        })
    }

    fn public_json(&self) -> Value {
        json!({
            "id": &self.id,
            "device_id": &self.device_id,
            "command_id": &self.command_id,
            "file_name": &self.file_name,
            "stored_name": &self.stored_name,
            "mime_type": &self.mime_type,
            "size": self.size,
            "created_at": &self.created_at,
        })
    }
}

#[derive(Deserialize)]
struct EnrollRequest {
    name: String,
    allowed_commands: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct ResultRequest {
    status: String,
    result: Option<Value>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct LogRequest {
    level: String,
    message: String,
    command_id: Option<String>,
}

#[derive(Deserialize)]
struct CreateCommandRequest {
    device_id: String,
    kind: String,
    payload: Option<Value>,
}

#[derive(Deserialize)]
struct UpdateDeviceRequest {
    allowed_commands: Option<Vec<String>>,
    enabled: Option<bool>,
}

#[derive(Default, Deserialize)]
struct CommandQuery {
    device_id: Option<String>,
    status: Option<String>,
}

#[derive(Default, Deserialize)]
struct LogQuery {
    device_id: Option<String>,
    limit: Option<u32>,
}

fn now() -> String {
    Utc::now().to_rfc3339()
}

fn hash_token(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    hex::encode(hasher.finalize())
}

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

fn device_id_from_request(
    state: &AppState,
    headers: &HeaderMap,
) -> std::result::Result<String, Response> {
    let token = bearer_token(headers)
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "missing bearer token"))?;
    let token_hash = hash_token(token);
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    db.query_row(
        "SELECT id FROM devices WHERE token_hash = ?1 AND enabled = 1",
        [&token_hash],
        |row| row.get::<_, String>(0),
    )
    .map_err(|_| error(StatusCode::UNAUTHORIZED, "invalid or disabled device token"))
}

fn require_admin(state: &AppState, headers: &HeaderMap) -> std::result::Result<(), Response> {
    if state.admin_token_hash.is_empty() {
        return Err(error(
            StatusCode::SERVICE_UNAVAILABLE,
            "admin API is disabled; set ADMIN_TOKEN",
        ));
    }
    let token = bearer_token(headers)
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "missing bearer token"))?;
    if hash_token(token) != state.admin_token_hash.as_str() {
        return Err(error(StatusCode::UNAUTHORIZED, "invalid admin token"));
    }
    Ok(())
}

fn normalize_allowed_commands(
    values: Option<Vec<String>>,
) -> std::result::Result<Vec<String>, String> {
    let values = values.unwrap_or_else(|| {
        DEFAULT_ALLOWED
            .iter()
            .map(|value| (*value).to_string())
            .collect()
    });
    let mut unique = std::collections::HashSet::new();
    for kind in values {
        if !COMMAND_KINDS.contains(&kind.as_str()) {
            return Err(format!("unsupported command kind: {kind}"));
        }
        unique.insert(kind);
    }
    let mut result: Vec<String> = unique.into_iter().collect();
    result.sort();
    Ok(result)
}

fn validate_relative_path(path: &str) -> std::result::Result<(), String> {
    if path.is_empty() || path.len() > 200 {
        return Err("path must be non-empty and at most 200 characters".to_string());
    }
    let candidate = FsPath::new(path);
    if candidate.is_absolute()
        || candidate
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err("path must be relative and cannot contain '..' or '.' components".to_string());
    }
    Ok(())
}

fn validate_payload(kind: &str, payload: &Value) -> std::result::Result<(), String> {
    let object = payload
        .as_object()
        .ok_or_else(|| "payload must be a JSON object".to_string())?;
    match kind {
        "tts" => {
            let text = object
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| "tts requires a non-empty string field 'text'".to_string())?;
            if text.is_empty() || text.len() > 4000 {
                return Err("tts text must contain 1..4000 characters".to_string());
            }
        }
        "record_audio" => {
            if let Some(seconds) = object.get("seconds") {
                let seconds = seconds
                    .as_u64()
                    .ok_or_else(|| "record_audio seconds must be an integer".to_string())?;
                if !(1..=300).contains(&seconds) {
                    return Err("record_audio seconds must be between 1 and 300".to_string());
                }
            }
        }
        "call_log" => {
            if let Some(limit) = object.get("limit") {
                let limit = limit
                    .as_u64()
                    .ok_or_else(|| "call_log limit must be an integer".to_string())?;
                if !(1..=100).contains(&limit) {
                    return Err("call_log limit must be between 1 and 100".to_string());
                }
            }
        }
        "file_list" => {
            if let Some(path) = object.get("path") {
                let path = path
                    .as_str()
                    .ok_or_else(|| "file_list path must be a string".to_string())?;
                // An empty path selects FILE_ROOT itself; non-empty paths must stay inside it.
                if !path.is_empty() {
                    validate_relative_path(path)?;
                }
            }
        }
        "location" => {
            if let Some(provider) = object.get("provider") {
                if !matches!(provider.as_str(), Some("gps" | "network" | "passive")) {
                    return Err("location provider must be gps, network, or passive".to_string());
                }
            }
        }
        "sensors" => {
            if let Some(count) = object.get("count") {
                let count = count
                    .as_u64()
                    .ok_or_else(|| "sensors count must be an integer".to_string())?;
                if !(1..=10).contains(&count) {
                    return Err("sensors count must be between 1 and 10".to_string());
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn sanitize_file_name(name: &str) -> std::result::Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 180 {
        return Err("file name must contain 1..180 characters".to_string());
    }
    if name.contains(['/', '\\', '\0']) || name.chars().any(char::is_control) {
        return Err("file name cannot contain paths or control characters".to_string());
    }
    if matches!(name, "." | "..") {
        return Err("invalid file name".to_string());
    }
    Ok(name.to_string())
}

fn find_device(db: &Connection, id: &str) -> Option<Device> {
    db.query_row(
        &format!("SELECT {} FROM devices WHERE id = ?1", Device::COLUMNS),
        [id],
        Device::from_row,
    )
    .optional()
    .ok()
    .flatten()
}

fn find_command(db: &Connection, id: &str) -> Option<Command> {
    db.query_row(
        &format!("SELECT {} FROM commands WHERE id = ?1", Command::COLUMNS),
        [id],
        Command::from_row,
    )
    .optional()
    .ok()
    .flatten()
}

fn find_artifact(db: &Connection, id: &str) -> Option<Artifact> {
    db.query_row(
        &format!("SELECT {} FROM artifacts WHERE id = ?1", Artifact::COLUMNS),
        [id],
        Artifact::from_row,
    )
    .optional()
    .ok()
    .flatten()
}

fn insert_log(
    db: &Connection,
    device_id: &str,
    command_id: Option<&str>,
    level: &str,
    message: &str,
) {
    let _ = db.execute(
        "INSERT INTO logs (device_id, command_id, level, message, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![device_id, command_id, level, message, now()],
    );
}

fn init_db(path: &FsPath) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let connection =
        Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
    connection.execute_batch(
        r#"
        PRAGMA journal_mode = WAL;
        PRAGMA foreign_keys = ON;
        PRAGMA busy_timeout = 5000;

        CREATE TABLE IF NOT EXISTS devices (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            token_hash TEXT NOT NULL UNIQUE,
            allowed_commands TEXT NOT NULL DEFAULT '[]',
            settings TEXT NOT NULL DEFAULT '{}',
            enabled INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL,
            last_seen_at TEXT
        );

        CREATE TABLE IF NOT EXISTS commands (
            id TEXT PRIMARY KEY,
            device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
            kind TEXT NOT NULL,
            payload TEXT NOT NULL DEFAULT '{}',
            status TEXT NOT NULL DEFAULT 'pending',
            created_at TEXT NOT NULL,
            delivered_at TEXT,
            completed_at TEXT,
            result TEXT,
            error TEXT
        );

        CREATE TABLE IF NOT EXISTS artifacts (
            id TEXT PRIMARY KEY,
            device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
            command_id TEXT REFERENCES commands(id) ON DELETE SET NULL,
            file_name TEXT NOT NULL,
            stored_name TEXT NOT NULL UNIQUE,
            mime_type TEXT NOT NULL,
            size INTEGER NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS logs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            device_id TEXT NOT NULL,
            command_id TEXT,
            level TEXT NOT NULL,
            message TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_commands_device_status ON commands(device_id, status, created_at);
        CREATE INDEX IF NOT EXISTS idx_artifacts_device ON artifacts(device_id, created_at);
        CREATE INDEX IF NOT EXISTS idx_logs_device_created ON logs(device_id, created_at);
        "#,
    )?;
    Ok(connection)
}

async fn health() -> Json<Value> {
    Json(json!({ "status": "ok", "time": now() }))
}

async fn enroll(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<EnrollRequest>,
) -> std::result::Result<(StatusCode, Json<Value>), Response> {
    if state.enrollment_key.is_empty() {
        return Err(error(
            StatusCode::SERVICE_UNAVAILABLE,
            "enrollment is disabled; set ENROLLMENT_KEY",
        ));
    }
    let provided_key = headers
        .get("x-enrollment-key")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "missing X-Enrollment-Key"))?;
    if provided_key != state.enrollment_key.as_str() {
        return Err(error(StatusCode::UNAUTHORIZED, "invalid enrollment key"));
    }
    let name = request.name.trim().to_string();
    if name.is_empty() || name.len() > 80 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "name must contain 1..80 characters",
        ));
    }
    let allowed = normalize_allowed_commands(request.allowed_commands)
        .map_err(|message| error(StatusCode::BAD_REQUEST, message))?;
    let device_id = Uuid::new_v4().to_string();
    let token = format!(
        "pdm_{}_{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    );
    let created_at = now();
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    db.execute(
        "INSERT INTO devices (id, name, token_hash, allowed_commands, settings, enabled, created_at) VALUES (?1, ?2, ?3, ?4, '{}', 1, ?5)",
        params![device_id, name, hash_token(&token), serde_json::to_string(&allowed).unwrap(), created_at],
    )
    .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, format!("could not enroll device: {err}")))?;
    insert_log(&db, &device_id, None, "info", "device enrolled");
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "device_id": device_id,
            "token": token,
            "allowed_commands": allowed,
            "note": "The device token is shown only once. Store it in the Termux client config."
        })),
    ))
}

async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> std::result::Result<Json<Value>, Response> {
    let device_id = device_id_from_request(&state, &headers)?;
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    let device = find_device(&db, &device_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "device not found"))?;
    let _ = db.execute(
        "UPDATE devices SET last_seen_at = ?1 WHERE id = ?2",
        params![now(), device_id],
    );
    Ok(Json(device.public_json()))
}

async fn pending_commands(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> std::result::Result<Json<Value>, Response> {
    let device_id = device_id_from_request(&state, &headers)?;
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    let device = find_device(&db, &device_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "device not found"))?;
    let allowed = device.allowed();
    let _ = db.execute(
        "UPDATE devices SET last_seen_at = ?1 WHERE id = ?2",
        params![now(), device_id],
    );
    let commands = {
        let mut statement = db
            .prepare(&format!(
                "SELECT {} FROM commands WHERE device_id = ?1 AND status = 'pending' ORDER BY created_at LIMIT 50",
                Command::COLUMNS
            ))
            .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
        let rows = statement
            .query_map([&device_id], Command::from_row)
            .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?
    };
    let mut pending = Vec::new();
    for command in commands {
        if allowed.contains(&command.kind) {
            pending.push(command.public_json());
        } else {
            let message = format!(
                "command kind '{}' is not allowed by device policy",
                command.kind
            );
            let _ = db.execute(
                "UPDATE commands SET status = 'denied', completed_at = ?1, error = ?2 WHERE id = ?3",
                params![now(), message, command.id],
            );
            insert_log(&db, &device_id, Some(&command.id), "warn", &message);
        }
    }
    Ok(Json(Value::Array(pending)))
}

async fn command_result(
    State(state): State<AppState>,
    AxumPath(command_id): AxumPath<String>,
    headers: HeaderMap,
    Json(request): Json<ResultRequest>,
) -> std::result::Result<Json<Value>, Response> {
    let device_id = device_id_from_request(&state, &headers)?;
    if !matches!(
        request.status.as_str(),
        "completed" | "failed" | "denied" | "cancelled"
    ) {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "invalid command result status",
        ));
    }
    let result = request.result.unwrap_or_else(|| json!({})).to_string();
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    let command = find_command(&db, &command_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "command not found"))?;
    if command.device_id != device_id {
        return Err(error(
            StatusCode::FORBIDDEN,
            "command belongs to another device",
        ));
    }
    db.execute(
        "UPDATE commands SET status = ?1, result = ?2, error = ?3, completed_at = ?4 WHERE id = ?5",
        params![request.status, result, request.error, now(), command_id],
    )
    .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    insert_log(
        &db,
        &device_id,
        Some(&command_id),
        if request.status == "completed" {
            "info"
        } else {
            "warn"
        },
        &format!(
            "command {} finished with status {}",
            command.kind, request.status
        ),
    );
    let updated = find_command(&db, &command_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "command not found"))?;
    Ok(Json(updated.public_json()))
}

async fn create_log(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<LogRequest>,
) -> std::result::Result<StatusCode, Response> {
    let device_id = device_id_from_request(&state, &headers)?;
    if !matches!(request.level.as_str(), "debug" | "info" | "warn" | "error") {
        return Err(error(StatusCode::BAD_REQUEST, "invalid log level"));
    }
    let message = request.message.trim();
    if message.is_empty() || message.len() > 4000 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "log message must contain 1..4000 characters",
        ));
    }
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    db.execute(
        "INSERT INTO logs (device_id, command_id, level, message, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![device_id, request.command_id, request.level, message, now()],
    )
    .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    Ok(StatusCode::CREATED)
}

async fn upload_artifact(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<(StatusCode, Json<Value>), Response> {
    let device_id = device_id_from_request(&state, &headers)?;
    let file_name = headers
        .get("x-file-name")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| error(StatusCode::BAD_REQUEST, "missing X-File-Name header"))?;
    let file_name =
        sanitize_file_name(file_name).map_err(|message| error(StatusCode::BAD_REQUEST, message))?;
    let mime_type = headers
        .get("x-mime-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string();
    if mime_type.len() > 200 || mime_type.chars().any(char::is_control) {
        return Err(error(StatusCode::BAD_REQUEST, "invalid MIME type"));
    }
    let command_id = headers
        .get("x-command-id")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let artifact_id = Uuid::new_v4().to_string();
    let extension = FsPath::new(&file_name)
        .extension()
        .and_then(|value| value.to_str())
        .filter(|value| {
            value.len() <= 10
                && value
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric())
        })
        .map(|value| format!(".{value}"))
        .unwrap_or_default();
    let stored_name = format!("{artifact_id}{extension}");
    let created_at = now();
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    if let Some(command_id) = &command_id {
        let belongs_to_device: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM commands WHERE id = ?1 AND device_id = ?2)",
                params![command_id, device_id],
                |row| row.get(0),
            )
            .unwrap_or(false);
        if !belongs_to_device {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "command not found for this device",
            ));
        }
    }
    fs::create_dir_all(state.artifacts_dir.as_ref())
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    let destination = state.artifacts_dir.join(&stored_name);
    fs::write(&destination, &body)
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    let insert_result = db.execute(
        "INSERT INTO artifacts (id, device_id, command_id, file_name, stored_name, mime_type, size, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![artifact_id, device_id, command_id, file_name, stored_name, mime_type, body.len() as i64, created_at],
    );
    if let Err(err) = insert_result {
        let _ = fs::remove_file(destination);
        return Err(error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()));
    }
    insert_log(
        &db,
        &device_id,
        command_id.as_deref(),
        "info",
        "artifact uploaded",
    );
    let artifact = find_artifact(&db, &artifact_id)
        .ok_or_else(|| error(StatusCode::INTERNAL_SERVER_ERROR, "artifact was not saved"))?;
    Ok((StatusCode::CREATED, Json(artifact.public_json())))
}

async fn admin_devices(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> std::result::Result<Json<Value>, Response> {
    require_admin(&state, &headers)?;
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    let mut statement = db
        .prepare(&format!(
            "SELECT {} FROM devices ORDER BY created_at",
            Device::COLUMNS
        ))
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    let devices = statement
        .query_map([], Device::from_row)
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?
        .iter()
        .map(Device::public_json)
        .collect::<Vec<_>>();
    Ok(Json(Value::Array(devices)))
}

async fn admin_update_device(
    State(state): State<AppState>,
    AxumPath(device_id): AxumPath<String>,
    headers: HeaderMap,
    Json(request): Json<UpdateDeviceRequest>,
) -> std::result::Result<Json<Value>, Response> {
    require_admin(&state, &headers)?;
    let allowed = request
        .allowed_commands
        .map(|values| normalize_allowed_commands(Some(values)))
        .transpose()
        .map_err(|message| error(StatusCode::BAD_REQUEST, message))?;
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    let device = find_device(&db, &device_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "device not found"))?;
    let new_allowed = allowed.unwrap_or_else(|| device.allowed());
    let enabled = request.enabled.unwrap_or(device.enabled);
    db.execute(
        "UPDATE devices SET allowed_commands = ?1, enabled = ?2 WHERE id = ?3",
        params![
            serde_json::to_string(&new_allowed).unwrap(),
            enabled,
            device_id
        ],
    )
    .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    insert_log(
        &db,
        &device_id,
        None,
        "info",
        "device policy updated by administrator",
    );
    let updated = find_device(&db, &device_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "device not found"))?;
    Ok(Json(updated.public_json()))
}

async fn admin_create_command(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<CreateCommandRequest>,
) -> std::result::Result<(StatusCode, Json<Value>), Response> {
    require_admin(&state, &headers)?;
    if !COMMAND_KINDS.contains(&request.kind.as_str()) {
        return Err(error(StatusCode::BAD_REQUEST, "unsupported command kind"));
    }
    let payload = request.payload.unwrap_or_else(|| json!({}));
    validate_payload(&request.kind, &payload)
        .map_err(|message| error(StatusCode::BAD_REQUEST, message))?;
    let command_id = Uuid::new_v4().to_string();
    let created_at = now();
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    let device = find_device(&db, &request.device_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "device not found"))?;
    if !device.enabled {
        return Err(error(StatusCode::BAD_REQUEST, "device is disabled"));
    }
    if !device.allowed().contains(&request.kind) {
        return Err(error(
            StatusCode::BAD_REQUEST,
            format!(
                "command kind '{}' is not allowed by device policy",
                request.kind
            ),
        ));
    }
    db.execute(
        "INSERT INTO commands (id, device_id, kind, payload, status, created_at) VALUES (?1, ?2, ?3, ?4, 'pending', ?5)",
        params![command_id, request.device_id, request.kind, payload.to_string(), created_at],
    )
    .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    insert_log(
        &db,
        &request.device_id,
        Some(&command_id),
        "info",
        "command queued by administrator",
    );
    let command = find_command(&db, &command_id)
        .ok_or_else(|| error(StatusCode::INTERNAL_SERVER_ERROR, "command was not saved"))?;
    Ok((StatusCode::CREATED, Json(command.public_json())))
}

async fn admin_list_commands(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<CommandQuery>,
) -> std::result::Result<Json<Value>, Response> {
    require_admin(&state, &headers)?;
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    let mut statement = db
        .prepare(&format!(
            "SELECT {} FROM commands ORDER BY created_at DESC LIMIT 500",
            Command::COLUMNS
        ))
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    let commands = statement
        .query_map([], Command::from_row)
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?
        .into_iter()
        .filter(|command| {
            query
                .device_id
                .as_ref()
                .map_or(true, |id| id == &command.device_id)
        })
        .filter(|command| {
            query
                .status
                .as_ref()
                .map_or(true, |status| status == &command.status)
        })
        .map(|command| command.public_json())
        .collect::<Vec<_>>();
    Ok(Json(Value::Array(commands)))
}

async fn admin_cancel_command(
    State(state): State<AppState>,
    AxumPath(command_id): AxumPath<String>,
    headers: HeaderMap,
) -> std::result::Result<Json<Value>, Response> {
    require_admin(&state, &headers)?;
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    let command = find_command(&db, &command_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "command not found"))?;
    if matches!(command.status.as_str(), "pending" | "delivered") {
        db.execute(
            "UPDATE commands SET status = 'cancelled', completed_at = ?1 WHERE id = ?2",
            params![now(), command_id],
        )
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    }
    let updated = find_command(&db, &command_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "command not found"))?;
    Ok(Json(updated.public_json()))
}

async fn admin_artifacts(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> std::result::Result<Json<Value>, Response> {
    require_admin(&state, &headers)?;
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    let mut statement = db
        .prepare(&format!(
            "SELECT {} FROM artifacts ORDER BY created_at DESC LIMIT 500",
            Artifact::COLUMNS
        ))
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    let artifacts = statement
        .query_map([], Artifact::from_row)
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?
        .iter()
        .map(Artifact::public_json)
        .collect::<Vec<_>>();
    Ok(Json(Value::Array(artifacts)))
}

async fn admin_download_artifact(
    State(state): State<AppState>,
    AxumPath(artifact_id): AxumPath<String>,
    headers: HeaderMap,
) -> std::result::Result<Response, Response> {
    require_admin(&state, &headers)?;
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    let artifact = find_artifact(&db, &artifact_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "artifact not found"))?;
    drop(db);
    let path = state.artifacts_dir.join(&artifact.stored_name);
    let bytes =
        fs::read(&path).map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    let content_type = HeaderValue::from_str(&artifact.mime_type)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    let disposition = HeaderValue::from_str(&format!(
        "attachment; filename=\"{}\"",
        artifact.stored_name
    ))
    .unwrap_or_else(|_| HeaderValue::from_static("attachment"));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_DISPOSITION, disposition)
        .body(axum::body::Body::from(bytes))
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
}

async fn admin_logs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<LogQuery>,
) -> std::result::Result<Json<Value>, Response> {
    require_admin(&state, &headers)?;
    let db = state.db.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database lock unavailable",
        )
    })?;
    let limit = query.limit.unwrap_or(100).clamp(1, 500) as usize;
    let mut statement = db
        .prepare("SELECT device_id, command_id, level, message, created_at FROM logs ORDER BY id DESC LIMIT 500")
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    let logs = statement
        .query_map([], |row| {
            Ok(json!({
                "device_id": row.get::<_, String>(0)?,
                "command_id": row.get::<_, Option<String>>(1)?,
                "level": row.get::<_, String>(2)?,
                "message": row.get::<_, String>(3)?,
                "created_at": row.get::<_, String>(4)?,
            }))
        })
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|err| error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?
        .into_iter()
        .filter(|entry| {
            query.device_id.as_ref().map_or(true, |id| {
                id == entry["device_id"].as_str().unwrap_or_default()
            })
        })
        .take(limit)
        .collect::<Vec<_>>();
    Ok(Json(Value::Array(logs)))
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    let config = Config::from_env();
    fs::create_dir_all(&config.artifacts_dir).with_context(|| "creating artifact directory")?;
    let connection = init_db(&config.database_path)?;
    let state = AppState {
        db: Arc::new(Mutex::new(connection)),
        artifacts_dir: Arc::new(config.artifacts_dir),
        enrollment_key: Arc::new(config.enrollment_key),
        admin_token_hash: Arc::new(if config.admin_token.is_empty() {
            String::new()
        } else {
            hash_token(&config.admin_token)
        }),
    };
    let app = Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/enroll", post(enroll))
        .route("/api/v1/me", get(me))
        .route("/api/v1/commands/pending", get(pending_commands))
        .route("/api/v1/commands/{id}/result", post(command_result))
        .route("/api/v1/logs", post(create_log))
        .route("/api/v1/artifacts", post(upload_artifact))
        .route("/api/v1/admin/devices", get(admin_devices))
        .route("/api/v1/admin/devices/{id}", patch(admin_update_device))
        .route(
            "/api/v1/admin/commands",
            post(admin_create_command).get(admin_list_commands),
        )
        .route(
            "/api/v1/admin/commands/{id}/cancel",
            post(admin_cancel_command),
        )
        .route("/api/v1/admin/artifacts", get(admin_artifacts))
        .route(
            "/api/v1/admin/artifacts/{id}/download",
            get(admin_download_artifact),
        )
        .route("/api/v1/admin/logs", get(admin_logs))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(&config.bind_addr)
        .await
        .with_context(|| format!("binding {}", config.bind_addr))?;
    tracing::info!("personal-device-manager listening on {}", config.bind_addr);
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_hash_is_stable_and_not_plaintext() {
        let hash = hash_token("secret");
        assert_eq!(hash, hash_token("secret"));
        assert_ne!(hash, "secret");
        assert_eq!(hash.len(), 64);
    }

    #[test]
    fn tts_payload_requires_text() {
        assert!(validate_payload("tts", &json!({"text": "hello"})).is_ok());
        assert!(validate_payload("tts", &json!({})).is_err());
        assert!(validate_payload("tts", &json!({"text": ""})).is_err());
    }

    #[test]
    fn sensitive_payload_limits_are_enforced() {
        assert!(validate_payload("record_audio", &json!({"seconds": 10})).is_ok());
        assert!(validate_payload("record_audio", &json!({"seconds": 301})).is_err());
        assert!(validate_payload("call_log", &json!({"limit": 0})).is_err());
    }

    #[test]
    fn file_paths_cannot_escape() {
        assert!(validate_relative_path("photos/image.jpg").is_ok());
        assert!(validate_relative_path("../secret").is_err());
        assert!(validate_relative_path("/sdcard/secret").is_err());
        assert!(sanitize_file_name("../secret").is_err());
        assert!(sanitize_file_name("photo.jpg").is_ok());
        assert!(validate_payload("file_list", &json!({"path": ""})).is_ok());
        assert!(validate_payload("file_list", &json!({"path": "../secret"})).is_err());
    }

    #[test]
    fn default_policy_excludes_sensitive_commands() {
        let allowed = normalize_allowed_commands(None).unwrap();
        assert!(allowed.contains(&"location".to_string()));
        assert!(!allowed.contains(&"camera_photo".to_string()));
        assert!(!allowed.contains(&"record_audio".to_string()));
        assert!(!allowed.contains(&"call_log".to_string()));
    }
}
