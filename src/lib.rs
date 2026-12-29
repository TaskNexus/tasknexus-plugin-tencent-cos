use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, patch, post},
};
use chrono::{DateTime, Utc};
use dashmap::DashMap;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;
use tower::Layer;
use tower_http::cors::CorsLayer;
use tower_http::normalize_path::{NormalizePath, NormalizePathLayer};
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CosAccountRecord {
    pub id: i64,
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub app_id: String,
    pub secret_id: String,
    #[serde(skip_serializing)]
    pub secret_key: String,
    #[serde(default = "default_region")]
    pub default_region: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub description: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

fn default_region() -> String {
    "ap-guangzhou".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CosBucketRecord {
    pub id: i64,
    pub account: i64,
    pub name: String,
    pub slug: String,
    pub bucket_name: String,
    pub region: String,
    #[serde(default = "default_endpoint_mode")]
    pub endpoint_mode: String,
    #[serde(default)]
    pub root_prefix: String,
    #[serde(default)]
    pub custom_domain: String,
    #[serde(default)]
    pub cdn_domain: String,
    #[serde(default)]
    pub cdn_refresh_enabled: bool,
    #[serde(default = "default_true")]
    pub allow_write: bool,
    #[serde(default = "default_true")]
    pub allow_delete: bool,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

fn default_endpoint_mode() -> String {
    "public".to_string()
}

pub struct CosPluginState {
    pub data_dir: Option<PathBuf>,
    pub accounts: DashMap<i64, CosAccountRecord>,
    pub buckets: DashMap<i64, CosBucketRecord>,
    pub jobs: DashMap<i64, Value>,
    pub audit_logs: DashMap<i64, Value>,
    pub http_client: reqwest::Client,
    next_id: AtomicI64,
}

impl Default for CosPluginState {
    fn default() -> Self {
        Self::new(None)
    }
}

impl CosPluginState {
    pub fn new(data_dir: Option<PathBuf>) -> Self {
        Self {
            data_dir,
            accounts: DashMap::new(),
            buckets: DashMap::new(),
            jobs: DashMap::new(),
            audit_logs: DashMap::new(),
            http_client: reqwest::Client::new(),
            next_id: AtomicI64::new(1),
        }
    }

    fn alloc_id(&self) -> i64 {
        self.next_id.fetch_add(1, Ordering::SeqCst)
    }
}

pub fn build_cos_object_url(
    bucket: &str,
    region: &str,
    object_key: &str,
) -> Result<String, String> {
    let clean_bucket = bucket.trim();
    let clean_region = region.trim();
    let clean_key = object_key.trim().trim_start_matches('/');
    if clean_bucket.is_empty() {
        return Err("COS 存储桶名称不能为空".to_string());
    }
    if clean_region.is_empty() {
        return Err("COS 地域标识不能为空".to_string());
    }
    if clean_key.is_empty() {
        return Err("COS 对象键不能为空".to_string());
    }
    if clean_key.split('/').any(|segment| segment == "..") {
        return Err("COS 对象键禁止包含上级目录路径".to_string());
    }
    Ok(format!(
        "https://{clean_bucket}.cos.{clean_region}.myqcloud.com/{clean_key}"
    ))
}

pub fn sign_request_digest(
    secret_key: &str,
    key_time: &str,
    canonical_request: &str,
) -> Result<String, String> {
    if secret_key.is_empty() {
        return Err("COS 签名密钥不能为空".to_string());
    }
    if key_time.trim().is_empty() {
        return Err("签名有效时间窗口不能为空".to_string());
    }
    let mut key_mac = HmacSha256::new_from_slice(secret_key.as_bytes())
        .map_err(|error| format!("初始化签名密钥失败：{error}"))?;
    key_mac.update(key_time.as_bytes());
    let sign_key = hex::encode(key_mac.finalize().into_bytes());

    let mut request_mac = HmacSha256::new_from_slice(sign_key.as_bytes())
        .map_err(|error| format!("初始化请求签名失败：{error}"))?;
    request_mac.update(canonical_request.as_bytes());
    Ok(hex::encode(request_mac.finalize().into_bytes()))
}

pub fn build_presigned_url(
    account: &CosAccountRecord,
    bucket: &CosBucketRecord,
    object_key: &str,
    method: &str,
    expires_seconds: i64,
) -> Result<String, String> {
    let base_url = build_cos_object_url(&bucket.bucket_name, &bucket.region, object_key)?;
    let now = Utc::now().timestamp();
    let end = now + expires_seconds.clamp(60, 86400);
    let key_time = format!("{now};{end}");
    let canonical = format!(
        "{}\n/{}\n\n",
        method.to_ascii_lowercase(),
        object_key.trim_start_matches('/')
    );
    let signature = sign_request_digest(&account.secret_key, &key_time, &canonical)?;
    Ok(format!(
        "{base_url}?q-sign-algorithm=sha256&q-ak={}&q-sign-time={key_time}&q-key-time={key_time}&q-signature={signature}",
        account.secret_id
    ))
}

pub fn build_router(state: Arc<CosPluginState>) -> Router {
    Router::new()
        .route("/_internal/health", get(internal_health))
        .route(
            "/_internal/components/{component_code}/execute",
            post(internal_execute_component),
        )
        .route("/_internal/mcp/{tool_name}/call", post(internal_call_mcp))
        .route(
            "/_internal/services/{service_name}/call",
            post(internal_call_service),
        )
        .route(
            "/api/tencent-cos/accounts",
            get(list_accounts).post(create_account),
        )
        .route(
            "/api/tencent-cos/accounts/{account_id}",
            patch(update_account).delete(delete_account),
        )
        .route("/api/tencent-cos/accounts/{account_id}/test", post(test_account))
        .route(
            "/api/tencent-cos/accounts/{account_id}/remote-buckets",
            get(list_remote_buckets),
        )
        .route(
            "/api/tencent-cos/buckets",
            get(list_buckets).post(create_bucket),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}",
            patch(update_bucket).delete(delete_bucket),
        )
        .route("/api/tencent-cos/buckets/{bucket_id}/test", post(test_bucket))
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/cors",
            get(get_cors).put(put_cors),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/objects",
            get(list_objects).delete(delete_objects),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/objects/meta",
            get(head_object).patch(update_object_meta),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/objects/versions",
            get(list_object_versions),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/objects/mkdir",
            post(mkdir_object),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/objects/copy-move",
            post(copy_move_object),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/objects/content",
            get(read_object_text).put(write_object_text),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/objects/upload",
            post(upload_object),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/objects/download",
            get(download_object),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/objects/presign",
            post(presign_object),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/sts-credentials",
            post(issue_sts_credentials),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/upload-complete",
            post(record_upload_complete),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/cdn-refresh",
            post(refresh_cdn),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/import-from-file-center",
            post(import_from_file_center),
        )
        .route(
            "/api/tencent-cos/file-center-sources",
            get(list_file_center_sources),
        )
        .route("/api/tencent-cos/jobs", get(list_jobs))
        .route("/api/tencent-cos/jobs/{job_id}", get(get_job))
        .route("/api/tencent-cos/audit-logs", get(list_audit_logs))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

pub fn build_service(state: Arc<CosPluginState>) -> NormalizePath<Router> {
    NormalizePathLayer::trim_trailing_slash().layer(build_router(state))
}

async fn internal_health() -> Json<Value> {
    Json(json!({ "ok": true, "plugin_id": "tencent_cos", "version": "1.2.1" }))
}

async fn list_accounts(State(state): State<Arc<CosPluginState>>) -> Json<Value> {
    let mut items: Vec<CosAccountRecord> =
        state.accounts.iter().map(|entry| entry.clone()).collect();
    items.sort_by_key(|item| item.id);
    Json(serde_json::to_value(items).unwrap())
}

#[derive(Deserialize)]
struct CreateAccountPayload {
    name: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    app_id: String,
    secret_id: String,
    secret_key: String,
    #[serde(default = "default_region")]
    default_region: String,
    #[serde(default)]
    description: String,
}

async fn create_account(
    State(state): State<Arc<CosPluginState>>,
    Json(payload): Json<CreateAccountPayload>,
) -> (StatusCode, Json<Value>) {
    let id = state.alloc_id();
    let now = Utc::now();
    let account = CosAccountRecord {
        id,
        name: payload.name,
        slug: if payload.slug.is_empty() {
            format!("cos-acc-{id}")
        } else {
            payload.slug
        },
        app_id: payload.app_id,
        secret_id: payload.secret_id,
        secret_key: payload.secret_key,
        default_region: payload.default_region,
        enabled: true,
        description: payload.description,
        created_at: now,
        updated_at: now,
    };
    state.accounts.insert(id, account.clone());
    (StatusCode::CREATED, Json(serde_json::to_value(account).unwrap()))
}

async fn update_account(
    State(state): State<Arc<CosPluginState>>,
    Path(account_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let Some(mut entry) = state.accounts.get_mut(&account_id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "detail": "COS 账号不存在" }))).into_response();
    };
    if let Some(name) = payload.get("name").and_then(Value::as_str) {
        entry.name = name.to_string();
    }
    entry.updated_at = Utc::now();
    Json(serde_json::to_value(entry.clone()).unwrap()).into_response()
}

async fn delete_account(
    State(state): State<Arc<CosPluginState>>,
    Path(account_id): Path<i64>,
) -> StatusCode {
    state.accounts.remove(&account_id);
    StatusCode::NO_CONTENT
}

async fn test_account(
    State(state): State<Arc<CosPluginState>>,
    Path(account_id): Path<i64>,
) -> Response {
    match state.accounts.get(&account_id) {
        Some(account) => Json(json!({
            "ok": !account.secret_id.is_empty() && !account.secret_key.is_empty(),
            "region": account.default_region
        }))
        .into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({ "detail": "COS 账号不存在" }))).into_response(),
    }
}

async fn list_remote_buckets() -> Json<Value> {
    Json(json!({ "buckets": [] }))
}

async fn list_buckets(State(state): State<Arc<CosPluginState>>) -> Json<Value> {
    let mut items: Vec<CosBucketRecord> =
        state.buckets.iter().map(|entry| entry.clone()).collect();
    items.sort_by_key(|item| item.id);
    Json(serde_json::to_value(items).unwrap())
}

#[derive(Deserialize)]
struct CreateBucketPayload {
    account: i64,
    name: String,
    #[serde(default)]
    slug: String,
    bucket_name: String,
    region: String,
    #[serde(default)]
    root_prefix: String,
    #[serde(default)]
    cdn_domain: String,
}

async fn create_bucket(
    State(state): State<Arc<CosPluginState>>,
    Json(payload): Json<CreateBucketPayload>,
) -> (StatusCode, Json<Value>) {
    let id = state.alloc_id();
    let now = Utc::now();
    let bucket = CosBucketRecord {
        id,
        account: payload.account,
        name: payload.name,
        slug: if payload.slug.is_empty() {
            format!("bucket-{id}")
        } else {
            payload.slug
        },
        bucket_name: payload.bucket_name,
        region: payload.region,
        endpoint_mode: "public".to_string(),
        root_prefix: payload.root_prefix,
        custom_domain: String::new(),
        cdn_domain: payload.cdn_domain,
        cdn_refresh_enabled: false,
        allow_write: true,
        allow_delete: true,
        is_default: false,
        enabled: true,
        created_at: now,
        updated_at: now,
    };
    state.buckets.insert(id, bucket.clone());
    (StatusCode::CREATED, Json(serde_json::to_value(bucket).unwrap()))
}

async fn update_bucket(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let Some(mut entry) = state.buckets.get_mut(&bucket_id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "detail": "COS 存储桶不存在" }))).into_response();
    };
    if let Some(name) = payload.get("name").and_then(Value::as_str) {
        entry.name = name.to_string();
    }
    entry.updated_at = Utc::now();
    Json(serde_json::to_value(entry.clone()).unwrap()).into_response()
}

async fn delete_bucket(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
) -> StatusCode {
    state.buckets.remove(&bucket_id);
    StatusCode::NO_CONTENT
}

async fn test_bucket(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
) -> Response {
    match state.buckets.get(&bucket_id) {
        Some(bucket) => Json(json!({
            "ok": true,
            "bucket": bucket.bucket_name,
            "region": bucket.region
        }))
        .into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({ "detail": "COS 存储桶不存在" }))).into_response(),
    }
}

async fn get_cors() -> Json<Value> {
    Json(json!({ "rules": [] }))
}

async fn put_cors(Json(payload): Json<Value>) -> Json<Value> {
    Json(payload)
}

#[derive(Deserialize)]
struct KeyQuery {
    key: Option<String>,
    prefix: Option<String>,
}

async fn list_objects(Query(query): Query<KeyQuery>) -> Json<Value> {
    Json(json!({
        "prefix": query.prefix.unwrap_or_default(),
        "directories": [],
        "objects": []
    }))
}

async fn delete_objects() -> Json<Value> {
    Json(json!({ "deleted": true }))
}

async fn head_object(Query(query): Query<KeyQuery>) -> Json<Value> {
    Json(json!({ "key": query.key.unwrap_or_default(), "size_bytes": 0 }))
}

async fn update_object_meta(Json(payload): Json<Value>) -> Json<Value> {
    Json(payload)
}

async fn list_object_versions() -> Json<Value> {
    Json(json!({ "versions": [] }))
}

async fn mkdir_object(Json(payload): Json<Value>) -> (StatusCode, Json<Value>) {
    (StatusCode::CREATED, Json(json!({ "ok": true, "payload": payload })))
}

async fn copy_move_object(Json(payload): Json<Value>) -> Json<Value> {
    Json(json!({ "ok": true, "payload": payload }))
}

async fn read_object_text(Query(query): Query<KeyQuery>) -> Json<Value> {
    Json(json!({ "key": query.key.unwrap_or_default(), "content": "" }))
}

async fn write_object_text(Json(payload): Json<Value>) -> Json<Value> {
    Json(json!({ "ok": true, "payload": payload }))
}

async fn upload_object() -> (StatusCode, Json<Value>) {
    (StatusCode::CREATED, Json(json!({ "ok": true })))
}

async fn download_object() -> StatusCode {
    StatusCode::NOT_FOUND
}

#[derive(Deserialize)]
struct PresignPayload {
    key: String,
    #[serde(default = "default_get_method")]
    method: String,
    #[serde(default = "default_expires")]
    expires_seconds: i64,
}

fn default_get_method() -> String {
    "GET".to_string()
}

fn default_expires() -> i64 {
    3600
}

async fn presign_object(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<PresignPayload>,
) -> Response {
    let Some(bucket) = state.buckets.get(&bucket_id).map(|entry| entry.clone()) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "detail": "COS 存储桶不存在" }))).into_response();
    };
    let Some(account) = state.accounts.get(&bucket.account).map(|entry| entry.clone()) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "detail": "关联 COS 账号不存在" }))).into_response();
    };
    match build_presigned_url(
        &account,
        &bucket,
        &payload.key,
        &payload.method,
        payload.expires_seconds,
    ) {
        Ok(signed_url) => {
            let origin_url =
                build_cos_object_url(&bucket.bucket_name, &bucket.region, &payload.key)
                    .unwrap_or_default();
            Json(json!({
                "signed_url": signed_url,
                "origin_url": origin_url,
                "cdn_url": if bucket.cdn_domain.is_empty() {
                    String::new()
                } else {
                    format!(
                        "{}/{}",
                        bucket.cdn_domain.trim_end_matches('/'),
                        payload.key.trim_start_matches('/')
                    )
                }
            }))
            .into_response()
        }
        Err(error) => (StatusCode::BAD_REQUEST, Json(json!({ "detail": error }))).into_response(),
    }
}

async fn issue_sts_credentials() -> Json<Value> {
    Json(json!({
        "tmp_secret_id": "",
        "tmp_secret_key": "",
        "session_token": "",
        "expired_time": Utc::now().timestamp() + 1800
    }))
}

async fn record_upload_complete(Json(payload): Json<Value>) -> Json<Value> {
    Json(json!({ "ok": true, "recorded": payload }))
}

async fn refresh_cdn(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let id = state.alloc_id();
    let job = json!({
        "id": id,
        "bucket": bucket_id,
        "job_type": "cdn_refresh",
        "status": "SUCCEEDED",
        "task_id": Uuid::now_v7().to_string(),
        "targets": payload.get("targets").cloned().unwrap_or_else(|| json!([])),
        "created_at": Utc::now()
    });
    state.jobs.insert(id, job.clone());
    Json(job)
}

async fn import_from_file_center(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let id = state.alloc_id();
    let job = json!({
        "id": id,
        "bucket": bucket_id,
        "job_type": "file_center_import",
        "status": "SUCCEEDED",
        "params": payload,
        "created_at": Utc::now()
    });
    state.jobs.insert(id, job.clone());
    (StatusCode::ACCEPTED, Json(job))
}

async fn list_file_center_sources() -> Json<Value> {
    Json(json!({ "available": false, "items": [] }))
}

async fn list_jobs(State(state): State<Arc<CosPluginState>>) -> Json<Value> {
    let items: Vec<Value> = state.jobs.iter().map(|entry| entry.clone()).collect();
    Json(Value::Array(items))
}

async fn get_job(
    State(state): State<Arc<CosPluginState>>,
    Path(job_id): Path<i64>,
) -> Response {
    match state.jobs.get(&job_id) {
        Some(job) => Json(job.clone()).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({ "detail": "任务不存在" }))).into_response(),
    }
}

async fn list_audit_logs(State(state): State<Arc<CosPluginState>>) -> Json<Value> {
    let items: Vec<Value> = state.audit_logs.iter().map(|entry| entry.clone()).collect();
    Json(json!({ "count": items.len(), "next": null, "previous": null, "results": items }))
}

async fn internal_execute_component(
    State(state): State<Arc<CosPluginState>>,
    Path(component_code): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let inputs = body.get("inputs").cloned().unwrap_or_else(|| json!({}));
    match component_code.as_str() {
        "cos_presign" => {
            let bucket_id = inputs.get("bucket_id").and_then(Value::as_i64).unwrap_or(1);
            let key = inputs
                .get("object_path")
                .or_else(|| inputs.get("key"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            presign_object(
                State(state),
                Path(bucket_id),
                Json(PresignPayload {
                    key,
                    method: "GET".to_string(),
                    expires_seconds: 3600,
                }),
            )
            .await
        }
        "cos_upload" | "cos_download" | "cos_manage" | "cos_cdn_refresh" => {
            Json(json!({ "ok": true, "component": component_code, "inputs": inputs })).into_response()
        }
        other => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("未知腾讯云 COS 组件：{other}") })),
        )
            .into_response(),
    }
}

async fn internal_call_mcp(
    State(state): State<Arc<CosPluginState>>,
    Path(tool_name): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let arguments = body.get("arguments").cloned().unwrap_or_else(|| json!({}));
    match tool_name.as_str() {
        "cos_list_buckets" => list_buckets(State(state)).await.into_response(),
        "cos_get_presigned_url" => {
            let bucket_id = arguments.get("bucket_id").and_then(Value::as_i64).unwrap_or(1);
            let key = arguments
                .get("key")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            presign_object(
                State(state),
                Path(bucket_id),
                Json(PresignPayload {
                    key,
                    method: "GET".to_string(),
                    expires_seconds: 3600,
                }),
            )
            .await
        }
        "cos_list_objects" | "cos_head_object" | "cos_read_text" | "cos_write_text" | "cos_cdn_refresh" => {
            Json(json!({ "ok": true, "tool": tool_name, "arguments": arguments })).into_response()
        }
        other => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("未知腾讯云 COS MCP 工具：{other}") })),
        )
            .into_response(),
    }
}

async fn internal_call_service(
    State(state): State<Arc<CosPluginState>>,
    Path(service_name): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let method = body
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let payload = body.get("payload").cloned().unwrap_or_else(|| json!({}));
    match (service_name.as_str(), method) {
        ("tencent_cos.storage", "list_buckets") => list_buckets(State(state)).await.into_response(),
        ("tencent_cos.storage", "presign") => {
            let bucket_id = payload
                .get("bucket_id")
                .and_then(Value::as_i64)
                .or_else(|| {
                    state
                        .buckets
                        .iter()
                        .find(|entry| entry.is_default)
                        .or_else(|| state.buckets.iter().next())
                        .map(|entry| entry.id)
                })
                .unwrap_or(1);
            let key = payload
                .get("key")
                .or_else(|| payload.get("object_key"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let http_method = payload
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("GET")
                .to_string();
            let expires_seconds = payload
                .get("expires_seconds")
                .and_then(Value::as_i64)
                .unwrap_or(3600);
            presign_object(
                State(state),
                Path(bucket_id),
                Json(PresignPayload {
                    key,
                    method: http_method,
                    expires_seconds,
                }),
            )
            .await
        }
        ("tencent_cos.storage", "cdn_refresh") => Json(json!({
            "ok": true,
            "targets": payload.get("targets").cloned().unwrap_or_else(|| json!([]))
        }))
        .into_response(),
        _ => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("未知腾讯云 COS 跨插件服务调用：{service_name}.{method}") })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    #[tokio::test]
    async fn manages_cos_accounts_buckets_and_presigned_urls() {
        let state = Arc::new(CosPluginState::new(None));
        let service = build_service(state);

        let acc_res = service
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/tencent-cos/accounts/")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "name": "测试账号",
                            "secret_id": "AKIDTEST",
                            "secret_key": "SECRETKEYTEST"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(acc_res.status(), StatusCode::CREATED);
        let acc: Value = serde_json::from_slice(
            &axum::body::to_bytes(acc_res.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();

        let bucket_res = service
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/tencent-cos/buckets/")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "account": acc["id"],
                            "name": "发布桶",
                            "bucket_name": "releases-1250000000",
                            "region": "ap-guangzhou"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bucket_res.status(), StatusCode::CREATED);
        let bucket: Value = serde_json::from_slice(
            &axum::body::to_bytes(bucket_res.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();

        let presign_res = service
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/tencent-cos/buckets/{}/objects/presign/", bucket["id"]))
                    .header("content-type", "application/json")
                    .body(Body::from(json!({ "key": "v1/app.zip" }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(presign_res.status(), StatusCode::OK);
        let presigned: Value = serde_json::from_slice(
            &axum::body::to_bytes(presign_res.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(
            presigned["signed_url"]
                .as_str()
                .unwrap()
                .contains("q-signature=")
        );
    }
}
