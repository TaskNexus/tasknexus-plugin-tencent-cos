pub mod auth;
pub mod cleanup;
pub mod cos;
pub mod internal;
pub mod signing;
pub mod tc3;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::DefaultBodyLimit;
use axum::{
    Json, Router,
    extract::{Multipart, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use futures_util::stream::try_unfold;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use tower::Layer;
use tower_http::cors::CorsLayer;
use tower_http::normalize_path::{NormalizePath, NormalizePathLayer};
use uuid::Uuid;

use crate::auth::{
    CallerContext, PERMISSION_CDN_REFRESH, PERMISSION_DELETE, PERMISSION_MANAGE, PERMISSION_VIEW,
    PERMISSION_WRITE, check_cos_permission, ensure_project_exists, get_user_accessible_project_ids,
    has_cos_permission, load_project_cos_binding, resolve_authenticated_caller,
    verify_proxy_token_if_configured,
};
use crate::cleanup::{
    internal_cleanup_preview, internal_cleanup_providers, internal_cleanup_run,
};
use crate::cos::{
    CopyObjectOptions, FileCenterImportParams, PutObjectOptions, UpdateObjectMetaOptions,
    call_host_file_center_service, configure_bucket_cors, copy_move_bucket_object,
    delete_bucket_objects, download_bucket_object_response, execute_file_center_import,
    head_bucket_object, inspect_bucket_cors, list_bucket_object_versions, list_bucket_objects,
    list_remote_buckets_for_account, mkdir_bucket_object, presign_bucket_object,
    put_bucket_object_bytes, read_bucket_object_text, resolve_account_secret_key,
    test_account_connection, test_bucket_connection, trigger_bucket_cdn_refresh,
    update_bucket_object_metadata, write_bucket_object_text,
};
use crate::internal::{
    internal_call_mcp, internal_call_service, internal_execute_component, internal_health,
    internal_hook, internal_manifest,
};
use crate::signing::{encode_cos_key, ensure_https_prefix, join_relative_path, percent_encode};
use crate::tc3::issue_sts_credentials_remote;

pub use crate::signing::{
    MAX_TEXT_EDIT_BYTES, MULTIPART_PART_SIZE_BYTES, MULTIPART_THRESHOLD_BYTES,
    build_batch_delete_xml, build_cors_xml, build_cos_host, build_cos_object_url,
    build_cos_v5_authorization, build_cos_v5_authorization_at, compute_content_md5_base64,
    guess_content_type, mask_secret_id, normalize_relative_path, percent_decode,
    sign_request_digest,
};
pub use crate::tc3::sign_tc3_request;

const UPLOAD_BODY_LIMIT_BYTES: usize = 512 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct CosAccountRow {
    pub id: i64,
    pub project_id: Option<i64>,
    pub project_name: String,
    pub name: String,
    pub slug: String,
    pub app_id: String,
    pub secret_id: String,
    pub encrypted_secret_key: String,
    pub default_region: String,
    pub sts_endpoint: String,
    pub enabled: bool,
    pub description: String,
    pub bucket_count: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl CosAccountRow {
    pub(crate) fn from_pg_row(row: &sqlx::postgres::PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            project_id: row.try_get("project_id")?,
            project_name: row.try_get("project_name")?,
            name: row.try_get("name")?,
            slug: row.try_get("slug")?,
            app_id: row.try_get("app_id")?,
            secret_id: row.try_get("secret_id")?,
            encrypted_secret_key: row.try_get("encrypted_secret_key")?,
            default_region: row.try_get("default_region")?,
            sts_endpoint: row.try_get("sts_endpoint")?,
            enabled: row.try_get("enabled")?,
            description: row.try_get("description")?,
            bucket_count: row.try_get("bucket_count")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }

    pub fn to_api_json(&self) -> Value {
        json!({
            "id": self.id,
            "project": self.project_id,
            "project_name": self.project_name,
            "scope": if self.project_id.is_some() { "project" } else { "global" },
            "name": self.name,
            "slug": self.slug,
            "app_id": self.app_id,
            "secret_id": self.secret_id,
            "secret_id_masked": mask_secret_id(&self.secret_id),
            "has_secret_key": !self.encrypted_secret_key.is_empty(),
            "default_region": self.default_region,
            "sts_endpoint": self.sts_endpoint,
            "enabled": self.enabled,
            "description": self.description,
            "bucket_count": self.bucket_count,
            "created_at": self.created_at,
            "updated_at": self.updated_at
        })
    }
}

#[derive(Debug, Clone)]
pub struct CosBucketRow {
    pub id: i64,
    pub project_id: Option<i64>,
    pub project_name: String,
    pub account_id: i64,
    pub account_name: String,
    pub account_project_id: Option<i64>,
    pub name: String,
    pub slug: String,
    pub bucket_name: String,
    pub region: String,
    pub endpoint_mode: String,
    pub root_prefix: String,
    pub custom_domain: String,
    pub cdn_domain: String,
    pub cdn_refresh_enabled: bool,
    pub default_acl: String,
    pub default_storage_class: String,
    pub default_cache_control: String,
    pub allow_write: bool,
    pub allow_delete: bool,
    pub enable_sts_direct_upload: bool,
    pub sts_max_duration_seconds: i32,
    pub is_default: bool,
    pub enabled: bool,
    pub description: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl CosBucketRow {
    pub(crate) fn from_pg_row(row: &sqlx::postgres::PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            project_id: row.try_get("project_id")?,
            project_name: row.try_get("project_name")?,
            account_id: row.try_get("account_id")?,
            account_name: row.try_get("account_name")?,
            account_project_id: row.try_get("account_project_id")?,
            name: row.try_get("name")?,
            slug: row.try_get("slug")?,
            bucket_name: row.try_get("bucket_name")?,
            region: row.try_get("region")?,
            endpoint_mode: row.try_get("endpoint_mode")?,
            root_prefix: row.try_get("root_prefix")?,
            custom_domain: row.try_get("custom_domain")?,
            cdn_domain: row.try_get("cdn_domain")?,
            cdn_refresh_enabled: row.try_get("cdn_refresh_enabled")?,
            default_acl: row.try_get("default_acl")?,
            default_storage_class: row.try_get("default_storage_class")?,
            default_cache_control: row.try_get("default_cache_control")?,
            allow_write: row.try_get("allow_write")?,
            allow_delete: row.try_get("allow_delete")?,
            enable_sts_direct_upload: row.try_get("enable_sts_direct_upload")?,
            sts_max_duration_seconds: row.try_get("sts_max_duration_seconds")?,
            is_default: row.try_get("is_default")?,
            enabled: row.try_get("enabled")?,
            description: row.try_get("description")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }

    pub fn to_api_json(&self) -> Value {
        json!({
            "id": self.id,
            "project": self.project_id,
            "project_name": self.project_name,
            "scope": if self.project_id.is_some() { "project" } else { "global" },
            "account": self.account_id,
            "account_name": self.account_name,
            "account_scope": if self.account_project_id.is_some() { "project" } else { "global" },
            "name": self.name,
            "slug": self.slug,
            "bucket_name": self.bucket_name,
            "region": self.region,
            "endpoint_mode": self.endpoint_mode,
            "root_prefix": self.root_prefix,
            "custom_domain": self.custom_domain,
            "cdn_domain": self.cdn_domain,
            "cdn_refresh_enabled": self.cdn_refresh_enabled,
            "default_acl": self.default_acl,
            "default_storage_class": self.default_storage_class,
            "default_cache_control": self.default_cache_control,
            "allow_write": self.allow_write,
            "allow_delete": self.allow_delete,
            "enable_sts_direct_upload": self.enable_sts_direct_upload,
            "sts_max_duration_seconds": self.sts_max_duration_seconds,
            "is_default": self.is_default,
            "enabled": self.enabled,
            "description": self.description,
            "created_at": self.created_at,
            "updated_at": self.updated_at
        })
    }

    pub fn cos_host(&self) -> String {
        build_cos_host(&self.bucket_name, &self.region, &self.endpoint_mode)
    }

    pub fn full_key(&self, relative_path: &str, is_dir: bool) -> Result<String, String> {
        let clean_root = normalize_relative_path(&self.root_prefix, true)?;
        let clean_relative = normalize_relative_path(relative_path, true)?;
        let combined = match (clean_root.is_empty(), clean_relative.is_empty()) {
            (true, true) => String::new(),
            (false, true) => clean_root,
            (true, false) => clean_relative,
            (false, false) => format!("{clean_root}/{clean_relative}"),
        };
        if is_dir && !combined.is_empty() {
            Ok(format!("{combined}/"))
        } else {
            Ok(combined)
        }
    }

    pub fn relative_key(&self, full_key: &str) -> String {
        let clean_root = normalize_relative_path(&self.root_prefix, true).unwrap_or_default();
        let trimmed = full_key.trim_start_matches('/');
        if clean_root.is_empty() {
            return trimmed.to_string();
        }
        let prefix = format!("{clean_root}/");
        if trimmed == clean_root {
            String::new()
        } else if let Some(rest) = trimmed.strip_prefix(&prefix) {
            rest.trim_start_matches('/').to_string()
        } else {
            trimmed.to_string()
        }
    }

    pub fn build_urls(&self, relative_path: &str, is_dir: bool) -> Result<Value, String> {
        let target_key = self.full_key(relative_path, is_dir)?;
        let encoded = encode_cos_key(&target_key);
        let origin_url = if !self.custom_domain.trim().is_empty() {
            let base = ensure_https_prefix(&self.custom_domain);
            if encoded.is_empty() {
                format!("{base}/")
            } else {
                format!("{base}/{encoded}")
            }
        } else {
            let base = format!("https://{}.cos.{}.myqcloud.com", self.bucket_name, self.region);
            if encoded.is_empty() {
                format!("{base}/")
            } else {
                format!("{base}/{encoded}")
            }
        };
        let cdn_url = if self.cdn_domain.trim().is_empty() {
            String::new()
        } else {
            let base = ensure_https_prefix(&self.cdn_domain);
            if encoded.is_empty() {
                format!("{base}/")
            } else {
                format!("{base}/{encoded}")
            }
        };
        let public_url = if cdn_url.is_empty() {
            origin_url.clone()
        } else {
            cdn_url.clone()
        };
        Ok(json!({
            "full_key": target_key,
            "cos_uri": format!("cos://{}/{}", self.bucket_name, target_key),
            "origin_url": origin_url,
            "cdn_url": cdn_url,
            "public_url": public_url
        }))
    }
}

pub struct CosPluginState {
    pub pool: PgPool,
    pub host_url: String,
    pub internal_token: String,
    pub http_client: reqwest::Client,
}

impl CosPluginState {
    pub fn new(pool: PgPool, host_url: String, internal_token: String) -> Self {
        let http_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(300))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            pool,
            host_url: host_url.trim_end_matches('/').to_string(),
            internal_token,
            http_client,
        }
    }

    pub(crate) async fn encrypt_secret(
        &self,
        plaintext: &str,
    ) -> Result<String, (StatusCode, String)> {
        if plaintext.is_empty() {
            return Ok(String::new());
        }
        if self.host_url.is_empty() {
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "未配置宿主服务地址 TASKNEXUS_HOST_URL，无法加密 SecretKey".to_string(),
            ));
        }
        let endpoint = format!("{}/_internal/host/crypto/encrypt", self.host_url);
        let mut request = self
            .http_client
            .post(&endpoint)
            .json(&json!({ "plaintext": plaintext }));
        if !self.internal_token.trim().is_empty() {
            request = request.header("x-tasknexus-plugin-token", self.internal_token.trim());
        }
        let response = request.send().await.map_err(|error| {
            (
                StatusCode::BAD_GATEWAY,
                format!("调用宿主加密接口失败：{error}"),
            )
        })?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err((
                StatusCode::BAD_GATEWAY,
                format!("宿主加密接口返回异常（HTTP {status}）：{body}"),
            ));
        }
        let body: Value = response.json().await.map_err(|error| {
            (
                StatusCode::BAD_GATEWAY,
                format!("解析宿主加密响应失败：{error}"),
            )
        })?;
        body.get("ciphertext")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| {
                (
                    StatusCode::BAD_GATEWAY,
                    "宿主加密接口响应缺少 ciphertext 字段".to_string(),
                )
            })
    }

    pub(crate) async fn decrypt_secret(
        &self,
        ciphertext: &str,
    ) -> Result<String, (StatusCode, String)> {
        if ciphertext.is_empty() {
            return Ok(String::new());
        }
        if self.host_url.is_empty() {
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "未配置宿主服务地址 TASKNEXUS_HOST_URL，无法解密 SecretKey".to_string(),
            ));
        }
        let endpoint = format!("{}/_internal/host/crypto/decrypt", self.host_url);
        let mut request = self
            .http_client
            .post(&endpoint)
            .json(&json!({ "ciphertext": ciphertext }));
        if !self.internal_token.trim().is_empty() {
            request = request.header("x-tasknexus-plugin-token", self.internal_token.trim());
        }
        let response = request.send().await.map_err(|error| {
            (
                StatusCode::BAD_GATEWAY,
                format!("调用宿主解密接口失败：{error}"),
            )
        })?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err((
                StatusCode::BAD_GATEWAY,
                format!("宿主解密接口返回异常（HTTP {status}）：{body}"),
            ));
        }
        let body: Value = response.json().await.map_err(|error| {
            (
                StatusCode::BAD_GATEWAY,
                format!("解析宿主解密响应失败：{error}"),
            )
        })?;
        body.get("plaintext")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| {
                (
                    StatusCode::BAD_GATEWAY,
                    "宿主解密接口响应缺少 plaintext 字段".to_string(),
                )
            })
    }

    pub(crate) async fn record_audit(
        &self,
        bucket: &CosBucketRow,
        operator_id: Option<i64>,
        source_channel: &str,
        action: &str,
        object_key: &str,
        target_key: &str,
        size_bytes: i64,
        succeeded: bool,
        error_message: &str,
        extra_json: Value,
    ) {
        let truncated_key: String = object_key.chars().take(1024).collect();
        let truncated_target: String = target_key.chars().take(1024).collect();
        let truncated_error: String = error_message.chars().take(2000).collect();
        let _ = sqlx::query(
            "INSERT INTO public.tencent_cos_cosauditlog
             (project_id, bucket_id, bucket_slug, operator_id, source_channel, action,
              object_key, target_key, size_bytes, succeeded, error_message, extra_json, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, NOW())",
        )
        .bind(bucket.project_id)
        .bind(bucket.id)
        .bind(&bucket.slug)
        .bind(operator_id)
        .bind(source_channel)
        .bind(action)
        .bind(&truncated_key)
        .bind(&truncated_target)
        .bind(size_bytes.max(0))
        .bind(succeeded)
        .bind(&truncated_error)
        .bind(extra_json)
        .execute(&self.pool)
        .await;
    }
}

pub(crate) fn error_response(status: StatusCode, message: impl Into<String>) -> Response {
    let text = message.into();
    (status, Json(json!({ "detail": text, "error": text }))).into_response()
}

fn format_user_display_name(first_name: &str, username: &str, empty_label: &str) -> String {
    let trimmed_first = first_name.trim();
    if !trimmed_first.is_empty() {
        return trimmed_first.to_string();
    }
    let trimmed_username = username.trim();
    if !trimmed_username.is_empty() {
        return trimmed_username.to_string();
    }
    empty_label.to_string()
}

fn format_user_avatar_url(user_id: Option<i64>, avatar_file: &str) -> String {
    let Some(id) = user_id else {
        return String::new();
    };
    let trimmed = avatar_file.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let stem = std::path::Path::new(trimmed)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    let version = stem.rsplit('_').next().unwrap_or("");
    if version.is_empty() {
        format!("/api/auth/users/{id}/avatar/")
    } else {
        format!("/api/auth/users/{id}/avatar/?v={version}")
    }
}

pub fn build_presigned_url_with_key(
    secret_id: &str,
    secret_key: &str,
    bucket: &CosBucketRow,
    full_key: &str,
    method: &str,
    expires_seconds: i64,
    download_filename: &str,
) -> Result<String, String> {
    let host = bucket.cos_host();
    let encoded_key = encode_cos_key(full_key);
    let uri_pathname = format!("/{}", full_key.trim_start_matches('/'));
    let mut query_params = BTreeMap::new();
    if !download_filename.trim().is_empty() && method.eq_ignore_ascii_case("GET") {
        query_params.insert(
            "response-content-disposition".to_string(),
            format!("attachment; filename=\"{}\"", download_filename.trim()),
        );
    }
    let mut signed_headers = BTreeMap::new();
    signed_headers.insert("host".to_string(), host.clone());
    let (authorization, _, _, _, _) = build_cos_v5_authorization(
        secret_id,
        secret_key,
        method,
        &uri_pathname,
        &query_params,
        &signed_headers,
        expires_seconds,
    )?;
    let mut extra_query = String::new();
    for (param_key, param_value) in &query_params {
        extra_query.push_str(&format!(
            "&{}={}",
            percent_encode(param_key),
            percent_encode(param_value)
        ));
    }
    Ok(format!("https://{host}/{encoded_key}?{authorization}{extra_query}"))
}

async fn authenticate_http_request(
    state: &CosPluginState,
    headers: &HeaderMap,
) -> Result<CallerContext, (StatusCode, String)> {
    verify_proxy_token_if_configured(headers, &state.internal_token)?;
    resolve_authenticated_caller(&state.pool, headers).await
}

pub(crate) async fn fetch_account_by_id(
    pool: &PgPool,
    account_id: i64,
) -> Result<CosAccountRow, (StatusCode, String)> {
    let row = sqlx::query(
        "SELECT a.id::bigint AS id,
                a.project_id::bigint AS project_id,
                COALESCE(p.name, '') AS project_name,
                a.name, a.slug, a.app_id, a.secret_id, a.encrypted_secret_key,
                a.default_region, a.sts_endpoint, a.enabled, a.description,
                (SELECT COUNT(*)::bigint FROM public.tencent_cos_cosbucket b WHERE b.account_id = a.id) AS bucket_count,
                a.created_at, a.updated_at
         FROM public.tencent_cos_cosaccount a
         LEFT JOIN public.projects_project p ON p.id = a.project_id
         WHERE a.id = $1",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("查询腾讯云账号失败：{error}"),
        )
    })?
    .ok_or_else(|| (StatusCode::NOT_FOUND, "腾讯云账号配置不存在。".to_string()))?;
    CosAccountRow::from_pg_row(&row).map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("解析腾讯云账号记录失败：{error}"),
        )
    })
}

pub(crate) async fn fetch_bucket_by_id(
    pool: &PgPool,
    bucket_id: i64,
) -> Result<CosBucketRow, (StatusCode, String)> {
    let row = sqlx::query(
        "SELECT b.id::bigint AS id,
                b.project_id::bigint AS project_id,
                COALESCE(p.name, '') AS project_name,
                b.account_id::bigint AS account_id,
                COALESCE(a.name, '') AS account_name,
                a.project_id::bigint AS account_project_id,
                b.name, b.slug, b.bucket_name, b.region, b.endpoint_mode, b.root_prefix,
                b.custom_domain, b.cdn_domain, b.cdn_refresh_enabled, b.default_acl,
                b.default_storage_class, b.default_cache_control, b.allow_write, b.allow_delete,
                b.enable_sts_direct_upload, b.sts_max_duration_seconds, b.is_default, b.enabled,
                b.description, b.created_at, b.updated_at
         FROM public.tencent_cos_cosbucket b
         LEFT JOIN public.projects_project p ON p.id = b.project_id
         LEFT JOIN public.tencent_cos_cosaccount a ON a.id = b.account_id
         WHERE b.id = $1",
    )
    .bind(bucket_id)
    .fetch_optional(pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("查询 COS 存储桶失败：{error}"),
        )
    })?
    .ok_or_else(|| (StatusCode::NOT_FOUND, "存储桶配置不存在。".to_string()))?;
    CosBucketRow::from_pg_row(&row).map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("解析 COS 存储桶记录失败：{error}"),
        )
    })
}

async fn resolve_bucket_by_id_for_caller(
    pool: &PgPool,
    bucket_id: i64,
    caller: &CallerContext,
    action: &str,
) -> Result<CosBucketRow, (StatusCode, String)> {
    let bucket = fetch_bucket_by_id(pool, bucket_id).await?;
    check_cos_permission(pool, caller, action, bucket.project_id).await?;
    Ok(bucket)
}

const ENABLED_BUCKET_SELECT: &str = "SELECT b.id::bigint AS id,
        b.project_id::bigint AS project_id,
        COALESCE(p.name, '') AS project_name,
        b.account_id::bigint AS account_id,
        COALESCE(a.name, '') AS account_name,
        a.project_id::bigint AS account_project_id,
        b.name, b.slug, b.bucket_name, b.region, b.endpoint_mode, b.root_prefix,
        b.custom_domain, b.cdn_domain, b.cdn_refresh_enabled, b.default_acl,
        b.default_storage_class, b.default_cache_control, b.allow_write, b.allow_delete,
        b.enable_sts_direct_upload, b.sts_max_duration_seconds, b.is_default, b.enabled,
        b.description, b.created_at, b.updated_at
 FROM public.tencent_cos_cosbucket b
 INNER JOIN public.tencent_cos_cosaccount a ON a.id = b.account_id
 LEFT JOIN public.projects_project p ON p.id = b.project_id
 WHERE b.enabled = TRUE AND a.enabled = TRUE";

async fn fetch_optional_enabled_bucket(
    pool: &PgPool,
    condition_sql: &str,
    bind_text: Option<&str>,
    bind_i64: Option<i64>,
) -> Result<Option<CosBucketRow>, (StatusCode, String)> {
    let query_sql = format!("{ENABLED_BUCKET_SELECT} {condition_sql} LIMIT 1");
    let mut query = sqlx::query(&query_sql);
    if let Some(value) = bind_i64 {
        query = query.bind(value);
    }
    if let Some(value) = bind_text {
        query = query.bind(value);
    }
    let row = query.fetch_optional(pool).await.map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("查询已启用 COS 存储桶失败：{error}"),
        )
    })?;
    match row {
        Some(record) => CosBucketRow::from_pg_row(&record).map(Some).map_err(|error| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("解析 COS 存储桶记录失败：{error}"),
            )
        }),
        None => Ok(None),
    }
}

pub(crate) async fn resolve_enabled_bucket(
    pool: &PgPool,
    bucket_reference: &str,
    project_id: Option<i64>,
    caller: Option<&CallerContext>,
    action: &str,
) -> Result<CosBucketRow, (StatusCode, String)> {
    let reference = bucket_reference.trim();
    let mut resolved: Option<CosBucketRow> = None;

    if !reference.is_empty() {
        if let Ok(parsed_id) = reference.parse::<i64>() {
            resolved =
                fetch_optional_enabled_bucket(pool, "AND b.id = $1", None, Some(parsed_id)).await?;
        }
        if resolved.is_none() {
            if let Some(target_project_id) = project_id {
                resolved = fetch_optional_enabled_bucket(
                    pool,
                    "AND b.project_id = $1 AND b.slug = $2",
                    Some(reference),
                    Some(target_project_id),
                )
                .await?;
            }
        }
        if resolved.is_none() {
            resolved = fetch_optional_enabled_bucket(
                pool,
                "AND b.project_id IS NULL AND b.slug = $1",
                Some(reference),
                None,
            )
            .await?;
        }
        if resolved.is_none() {
            resolved = fetch_optional_enabled_bucket(
                pool,
                "AND b.bucket_name = $1",
                Some(reference),
                None,
            )
            .await?;
        }
    } else {
        if let Some(target_project_id) = project_id {
            let binding = load_project_cos_binding(pool, target_project_id).await?;
            if let Some(default_id) = binding.default_bucket_id {
                resolved =
                    fetch_optional_enabled_bucket(pool, "AND b.id = $1", None, Some(default_id))
                        .await?;
            }
            if resolved.is_none() {
                resolved = fetch_optional_enabled_bucket(
                    pool,
                    "AND b.project_id = $1 AND b.is_default = TRUE ORDER BY b.id ASC",
                    None,
                    Some(target_project_id),
                )
                .await?;
            }
            if resolved.is_none() {
                resolved = fetch_optional_enabled_bucket(
                    pool,
                    "AND b.project_id = $1 ORDER BY b.id ASC",
                    None,
                    Some(target_project_id),
                )
                .await?;
            }
        }
        if resolved.is_none() {
            resolved = fetch_optional_enabled_bucket(
                pool,
                "AND b.project_id IS NULL AND b.is_default = TRUE ORDER BY b.id ASC",
                None,
                None,
            )
            .await?;
        }
        if resolved.is_none() {
            resolved = fetch_optional_enabled_bucket(
                pool,
                "AND b.project_id IS NULL ORDER BY b.id ASC",
                None,
                None,
            )
            .await?;
        }
        if resolved.is_none() {
            resolved = fetch_optional_enabled_bucket(pool, "ORDER BY b.id ASC", None, None).await?;
        }
    }

    let bucket = resolved.ok_or_else(|| {
        if reference.is_empty() {
            (
                StatusCode::NOT_FOUND,
                "尚未配置可用的腾讯云 COS 存储桶，请先在腾讯云 COS 设置中添加。".to_string(),
            )
        } else {
            (
                StatusCode::NOT_FOUND,
                format!("存储桶不存在或未启用：{reference}"),
            )
        }
    })?;

    if let (Some(target_project_id), Some(bucket_project_id)) = (project_id, bucket.project_id) {
        if target_project_id != bucket_project_id {
            return Err((
                StatusCode::FORBIDDEN,
                "不允许跨项目访问其他项目的专属存储桶。".to_string(),
            ));
        }
    }
    if let Some(target_project_id) = project_id {
        if bucket.project_id.is_none() {
            let binding = load_project_cos_binding(pool, target_project_id).await?;
            if !binding.allowed_global_bucket_ids.is_empty()
                && !binding.allowed_global_bucket_ids.contains(&bucket.id)
            {
                return Err((
                    StatusCode::FORBIDDEN,
                    format!("当前项目未授权访问全局存储桶「{}」。", bucket.name),
                ));
            }
        }
    }
    if let Some(user) = caller {
        if !action.is_empty() {
            check_cos_permission(pool, user, action, bucket.project_id).await?;
        }
    }
    Ok(bucket)
}

pub(crate) async fn fetch_visible_buckets_for_caller(
    pool: &PgPool,
    caller: &CallerContext,
    project_id: Option<i64>,
    include_disabled: bool,
    scope_filter: &str,
) -> Result<Vec<CosBucketRow>, (StatusCode, String)> {
    let rows = if let Some(target_project_id) = project_id {
        ensure_project_exists(pool, target_project_id).await?;
        check_cos_permission(pool, caller, PERMISSION_VIEW, Some(target_project_id)).await?;
        let binding = load_project_cos_binding(pool, target_project_id).await?;
        let allowed_global_ids = binding.allowed_global_bucket_ids;
        let has_allowed_list = !allowed_global_ids.is_empty();
        sqlx::query(
            "SELECT b.id::bigint AS id,
                    b.project_id::bigint AS project_id,
                    COALESCE(p.name, '') AS project_name,
                    b.account_id::bigint AS account_id,
                    COALESCE(a.name, '') AS account_name,
                    a.project_id::bigint AS account_project_id,
                    b.name, b.slug, b.bucket_name, b.region, b.endpoint_mode, b.root_prefix,
                    b.custom_domain, b.cdn_domain, b.cdn_refresh_enabled, b.default_acl,
                    b.default_storage_class, b.default_cache_control, b.allow_write, b.allow_delete,
                    b.enable_sts_direct_upload, b.sts_max_duration_seconds, b.is_default, b.enabled,
                    b.description, b.created_at, b.updated_at
             FROM public.tencent_cos_cosbucket b
             LEFT JOIN public.projects_project p ON p.id = b.project_id
             INNER JOIN public.tencent_cos_cosaccount a ON a.id = b.account_id
             WHERE ($1::bool OR (b.enabled = TRUE AND a.enabled = TRUE))
               AND (
                   b.project_id = $2
                   OR (b.project_id IS NULL AND (NOT $3::bool OR b.id = ANY($4)))
               )
               AND ($5::text = '' OR ($5 = 'global' AND b.project_id IS NULL) OR ($5 = 'project' AND b.project_id IS NOT NULL))
             ORDER BY b.is_default DESC, b.project_id ASC NULLS LAST, b.name ASC, b.id ASC",
        )
        .bind(include_disabled)
        .bind(target_project_id)
        .bind(has_allowed_list)
        .bind(&allowed_global_ids)
        .bind(scope_filter)
        .fetch_all(pool)
        .await
    } else if has_cos_permission(pool, caller, PERMISSION_MANAGE, None).await? {
        sqlx::query(
            "SELECT b.id::bigint AS id,
                    b.project_id::bigint AS project_id,
                    COALESCE(p.name, '') AS project_name,
                    b.account_id::bigint AS account_id,
                    COALESCE(a.name, '') AS account_name,
                    a.project_id::bigint AS account_project_id,
                    b.name, b.slug, b.bucket_name, b.region, b.endpoint_mode, b.root_prefix,
                    b.custom_domain, b.cdn_domain, b.cdn_refresh_enabled, b.default_acl,
                    b.default_storage_class, b.default_cache_control, b.allow_write, b.allow_delete,
                    b.enable_sts_direct_upload, b.sts_max_duration_seconds, b.is_default, b.enabled,
                    b.description, b.created_at, b.updated_at
             FROM public.tencent_cos_cosbucket b
             LEFT JOIN public.projects_project p ON p.id = b.project_id
             INNER JOIN public.tencent_cos_cosaccount a ON a.id = b.account_id
             WHERE ($1::bool OR (b.enabled = TRUE AND a.enabled = TRUE))
               AND ($2::text = '' OR ($2 = 'global' AND b.project_id IS NULL) OR ($2 = 'project' AND b.project_id IS NOT NULL))
             ORDER BY b.is_default DESC, b.project_id ASC NULLS LAST, b.name ASC, b.id ASC",
        )
        .bind(include_disabled)
        .bind(scope_filter)
        .fetch_all(pool)
        .await
    } else {
        let project_ids = get_user_accessible_project_ids(pool, caller).await?;
        sqlx::query(
            "SELECT b.id::bigint AS id,
                    b.project_id::bigint AS project_id,
                    COALESCE(p.name, '') AS project_name,
                    b.account_id::bigint AS account_id,
                    COALESCE(a.name, '') AS account_name,
                    a.project_id::bigint AS account_project_id,
                    b.name, b.slug, b.bucket_name, b.region, b.endpoint_mode, b.root_prefix,
                    b.custom_domain, b.cdn_domain, b.cdn_refresh_enabled, b.default_acl,
                    b.default_storage_class, b.default_cache_control, b.allow_write, b.allow_delete,
                    b.enable_sts_direct_upload, b.sts_max_duration_seconds, b.is_default, b.enabled,
                    b.description, b.created_at, b.updated_at
             FROM public.tencent_cos_cosbucket b
             LEFT JOIN public.projects_project p ON p.id = b.project_id
             INNER JOIN public.tencent_cos_cosaccount a ON a.id = b.account_id
             WHERE ($1::bool OR (b.enabled = TRUE AND a.enabled = TRUE))
               AND (b.project_id IS NULL OR b.project_id = ANY($2))
               AND ($3::text = '' OR ($3 = 'global' AND b.project_id IS NULL) OR ($3 = 'project' AND b.project_id IS NOT NULL))
             ORDER BY b.is_default DESC, b.project_id ASC NULLS LAST, b.name ASC, b.id ASC",
        )
        .bind(include_disabled)
        .bind(&project_ids)
        .bind(scope_filter)
        .fetch_all(pool)
        .await
    }
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("查询 COS 存储桶列表失败：{error}"),
        )
    })?;

    let mut buckets = Vec::with_capacity(rows.len());
    for row in rows {
        let bucket = CosBucketRow::from_pg_row(&row).map_err(|error| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("解析 COS 存储桶列表失败：{error}"),
            )
        })?;
        buckets.push(bucket);
    }
    Ok(buckets)
}

pub fn build_router(state: Arc<CosPluginState>) -> Router {
    Router::new()
        .route("/_internal/health", get(internal_health))
        .route("/_internal/manifest", get(internal_manifest))
        .route("/_internal/hooks/{hook_name}", post(internal_hook))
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
            "/_internal/cleanup/providers",
            get(internal_cleanup_providers),
        )
        .route(
            "/_internal/cleanup/preview",
            post(internal_cleanup_preview),
        )
        .route("/_internal/cleanup/run", post(internal_cleanup_run))
        .route(
            "/api/tencent-cos/accounts",
            get(list_accounts).post(create_account),
        )
        .route(
            "/api/tencent-cos/accounts/{account_id}",
            get(get_account)
                .put(update_account)
                .patch(update_account)
                .delete(delete_account),
        )
        .route(
            "/api/tencent-cos/accounts/{account_id}/test",
            post(test_account),
        )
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
            get(get_bucket)
                .put(update_bucket)
                .patch(update_bucket)
                .delete(delete_bucket),
        )
        .route(
            "/api/tencent-cos/buckets/{bucket_id}/test",
            post(test_bucket),
        )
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
            post(upload_object).layer(DefaultBodyLimit::max(UPLOAD_BODY_LIMIT_BYTES)),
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

#[derive(Deserialize, Default)]
struct ScopeListQuery {
    project_id: Option<i64>,
    include_disabled: Option<String>,
    scope: Option<String>,
}

async fn list_accounts(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Query(query): Query<ScopeListQuery>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let include_disabled = matches!(
        query
            .include_disabled
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "1" | "true"
    );
    let scope_filter = query.scope.as_deref().unwrap_or("").trim();

    let rows = if let Some(target_project_id) = query.project_id {
        if let Err((status, message)) = ensure_project_exists(&state.pool, target_project_id).await {
            return error_response(status, message);
        }
        if let Err((status, message)) =
            check_cos_permission(&state.pool, &caller, PERMISSION_VIEW, Some(target_project_id))
                .await
        {
            return error_response(status, message);
        }
        sqlx::query(
            "SELECT a.id::bigint AS id,
                    a.project_id::bigint AS project_id,
                    COALESCE(p.name, '') AS project_name,
                    a.name, a.slug, a.app_id, a.secret_id, a.encrypted_secret_key,
                    a.default_region, a.sts_endpoint, a.enabled, a.description,
                    (SELECT COUNT(*)::bigint FROM public.tencent_cos_cosbucket b WHERE b.account_id = a.id) AS bucket_count,
                    a.created_at, a.updated_at
             FROM public.tencent_cos_cosaccount a
             LEFT JOIN public.projects_project p ON p.id = a.project_id
             WHERE ($1::bool OR a.enabled = TRUE)
               AND (a.project_id IS NULL OR a.project_id = $2)
               AND ($3::text = '' OR ($3 = 'global' AND a.project_id IS NULL) OR ($3 = 'project' AND a.project_id IS NOT NULL))
             ORDER BY a.project_id ASC NULLS LAST, a.name ASC, a.id ASC",
        )
        .bind(include_disabled)
        .bind(target_project_id)
        .bind(scope_filter)
        .fetch_all(&state.pool)
        .await
    } else {
        let is_manager = match has_cos_permission(&state.pool, &caller, PERMISSION_MANAGE, None).await {
            Ok(flag) => flag,
            Err((status, message)) => return error_response(status, message),
        };
        if is_manager {
            sqlx::query(
                "SELECT a.id::bigint AS id,
                        a.project_id::bigint AS project_id,
                        COALESCE(p.name, '') AS project_name,
                        a.name, a.slug, a.app_id, a.secret_id, a.encrypted_secret_key,
                        a.default_region, a.sts_endpoint, a.enabled, a.description,
                        (SELECT COUNT(*)::bigint FROM public.tencent_cos_cosbucket b WHERE b.account_id = a.id) AS bucket_count,
                        a.created_at, a.updated_at
                 FROM public.tencent_cos_cosaccount a
                 LEFT JOIN public.projects_project p ON p.id = a.project_id
                 WHERE ($1::bool OR a.enabled = TRUE)
                   AND ($2::text = '' OR ($2 = 'global' AND a.project_id IS NULL) OR ($2 = 'project' AND a.project_id IS NOT NULL))
                 ORDER BY a.project_id ASC NULLS LAST, a.name ASC, a.id ASC",
            )
            .bind(include_disabled)
            .bind(scope_filter)
            .fetch_all(&state.pool)
            .await
        } else {
            let project_ids = match get_user_accessible_project_ids(&state.pool, &caller).await {
                Ok(ids) => ids,
                Err((status, message)) => return error_response(status, message),
            };
            sqlx::query(
                "SELECT a.id::bigint AS id,
                        a.project_id::bigint AS project_id,
                        COALESCE(p.name, '') AS project_name,
                        a.name, a.slug, a.app_id, a.secret_id, a.encrypted_secret_key,
                        a.default_region, a.sts_endpoint, a.enabled, a.description,
                        (SELECT COUNT(*)::bigint FROM public.tencent_cos_cosbucket b WHERE b.account_id = a.id) AS bucket_count,
                        a.created_at, a.updated_at
                 FROM public.tencent_cos_cosaccount a
                 LEFT JOIN public.projects_project p ON p.id = a.project_id
                 WHERE ($1::bool OR a.enabled = TRUE)
                   AND (a.project_id IS NULL OR a.project_id = ANY($2))
                   AND ($3::text = '' OR ($3 = 'global' AND a.project_id IS NULL) OR ($3 = 'project' AND a.project_id IS NOT NULL))
                 ORDER BY a.project_id ASC NULLS LAST, a.name ASC, a.id ASC",
            )
            .bind(include_disabled)
            .bind(&project_ids)
            .bind(scope_filter)
            .fetch_all(&state.pool)
            .await
        }
    };

    let rows = match rows {
        Ok(items) => items,
        Err(error) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("查询腾讯云账号列表失败：{error}"),
            );
        }
    };
    let mut results = Vec::with_capacity(rows.len());
    for row in rows {
        match CosAccountRow::from_pg_row(&row) {
            Ok(account) => results.push(account.to_api_json()),
            Err(error) => {
                return error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("解析腾讯云账号列表失败：{error}"),
                );
            }
        }
    }
    Json(Value::Array(results)).into_response()
}

async fn get_account(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(account_id): Path<i64>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let account = match fetch_account_by_id(&state.pool, account_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    if let Err((status, message)) =
        check_cos_permission(&state.pool, &caller, PERMISSION_VIEW, account.project_id).await
    {
        return error_response(status, message);
    }
    Json(account.to_api_json()).into_response()
}

#[derive(Deserialize)]
struct CreateAccountPayload {
    project: Option<i64>,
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
    sts_endpoint: String,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    description: String,
}

fn default_region() -> String {
    "ap-guangzhou".to_string()
}

fn default_true() -> bool {
    true
}

async fn ensure_account_slug_unique(
    pool: &PgPool,
    project_id: Option<i64>,
    slug: &str,
    exclude_account_id: Option<i64>,
) -> Result<(), (StatusCode, String)> {
    let duplicate: Option<i64> = sqlx::query_scalar(
        "SELECT id::bigint
         FROM public.tencent_cos_cosaccount
         WHERE project_id IS NOT DISTINCT FROM $1
           AND slug = $2
           AND ($3::bigint IS NULL OR id <> $3)
         LIMIT 1",
    )
    .bind(project_id)
    .bind(slug)
    .bind(exclude_account_id)
    .fetch_optional(pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("校验腾讯云账号标识唯一性失败：{error}"),
        )
    })?;
    if duplicate.is_some() {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("同一作用域下已存在标识为 {slug} 的腾讯云账号。"),
        ));
    }
    Ok(())
}

async fn create_account(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Json(payload): Json<CreateAccountPayload>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    if let Some(target_project_id) = payload.project {
        if let Err((status, message)) = ensure_project_exists(&state.pool, target_project_id).await {
            return error_response(status, message);
        }
    }
    if let Err((status, message)) =
        check_cos_permission(&state.pool, &caller, PERMISSION_MANAGE, payload.project).await
    {
        return error_response(status, message);
    }
    if payload.secret_key.trim().is_empty() {
        return error_response(
            StatusCode::BAD_REQUEST,
            "新建腾讯云账号时必须提供 SecretKey。",
        );
    }
    let slug = if payload.slug.trim().is_empty() {
        format!("cos-acc-{}", Uuid::now_v7().simple())
    } else {
        payload.slug.trim().to_string()
    };
    if let Err((status, message)) =
        ensure_account_slug_unique(&state.pool, payload.project, &slug, None).await
    {
        return error_response(status, message);
    }
    let encrypted_secret_key = match state.encrypt_secret(payload.secret_key.trim()).await {
        Ok(value) => value,
        Err((status, message)) => return error_response(status, message),
    };
    let inserted_id: i64 = match sqlx::query_scalar(
        "INSERT INTO public.tencent_cos_cosaccount
         (project_id, name, slug, app_id, secret_id, encrypted_secret_key, default_region,
          sts_endpoint, enabled, description, created_by_id, created_at, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, NOW(), NOW())
         RETURNING id::bigint",
    )
    .bind(payload.project)
    .bind(payload.name.trim())
    .bind(&slug)
    .bind(payload.app_id.trim())
    .bind(payload.secret_id.trim())
    .bind(&encrypted_secret_key)
    .bind(payload.default_region.trim())
    .bind(payload.sts_endpoint.trim())
    .bind(payload.enabled)
    .bind(&payload.description)
    .bind(caller.user_id)
    .fetch_one(&state.pool)
    .await
    {
        Ok(id) => id,
        Err(error) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                format!("创建腾讯云账号失败：{error}"),
            );
        }
    };
    match fetch_account_by_id(&state.pool, inserted_id).await {
        Ok(account) => (StatusCode::CREATED, Json(account.to_api_json())).into_response(),
        Err((status, message)) => error_response(status, message),
    }
}

async fn update_account(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(account_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let existing = match fetch_account_by_id(&state.pool, account_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    if let Err((status, message)) =
        check_cos_permission(&state.pool, &caller, PERMISSION_MANAGE, existing.project_id).await
    {
        return error_response(status, message);
    }
    let name = payload
        .get("name")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.name);
    let slug = payload
        .get("slug")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.slug);
    if let Err((status, message)) =
        ensure_account_slug_unique(&state.pool, existing.project_id, &slug, Some(account_id)).await
    {
        return error_response(status, message);
    }
    let app_id = payload
        .get("app_id")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.app_id);
    let secret_id = payload
        .get("secret_id")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.secret_id);
    let encrypted_secret_key = match payload.get("secret_key").and_then(Value::as_str) {
        Some(raw_secret) if !raw_secret.trim().is_empty() => {
            match state.encrypt_secret(raw_secret.trim()).await {
                Ok(value) => value,
                Err((status, message)) => return error_response(status, message),
            }
        }
        _ => existing.encrypted_secret_key,
    };
    let default_region = payload
        .get("default_region")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.default_region);
    let sts_endpoint = payload
        .get("sts_endpoint")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.sts_endpoint);
    let enabled = payload
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(existing.enabled);
    let description = payload
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or(existing.description);
    if let Err(error) = sqlx::query(
        "UPDATE public.tencent_cos_cosaccount
         SET name = $2, slug = $3, app_id = $4, secret_id = $5, encrypted_secret_key = $6,
             default_region = $7, sts_endpoint = $8, enabled = $9, description = $10,
             updated_at = NOW()
         WHERE id = $1",
    )
    .bind(account_id)
    .bind(&name)
    .bind(&slug)
    .bind(&app_id)
    .bind(&secret_id)
    .bind(&encrypted_secret_key)
    .bind(&default_region)
    .bind(&sts_endpoint)
    .bind(enabled)
    .bind(&description)
    .execute(&state.pool)
    .await
    {
        return error_response(
            StatusCode::BAD_REQUEST,
            format!("更新腾讯云账号失败：{error}"),
        );
    }
    match fetch_account_by_id(&state.pool, account_id).await {
        Ok(account) => Json(account.to_api_json()).into_response(),
        Err((status, message)) => error_response(status, message),
    }
}

async fn delete_account(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(account_id): Path<i64>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let account = match fetch_account_by_id(&state.pool, account_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    if let Err((status, message)) =
        check_cos_permission(&state.pool, &caller, PERMISSION_MANAGE, account.project_id).await
    {
        return error_response(status, message);
    }
    if account.bucket_count > 0 {
        return error_response(
            StatusCode::CONFLICT,
            "该腾讯云账号下仍有关联存储桶，请先解绑或删除关联存储桶。",
        );
    }
    if let Err(error) = sqlx::query("DELETE FROM public.tencent_cos_cosaccount WHERE id = $1")
        .bind(account_id)
        .execute(&state.pool)
        .await
    {
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("删除腾讯云账号失败：{error}"),
        );
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn test_account(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(account_id): Path<i64>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let account = match fetch_account_by_id(&state.pool, account_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    if let Err((status, message)) =
        check_cos_permission(&state.pool, &caller, PERMISSION_MANAGE, account.project_id).await
    {
        return error_response(status, message);
    }
    match test_account_connection(&state, &account).await {
        Ok(result) => Json(result).into_response(),
        Err((status, message)) => error_response(status, message),
    }
}

async fn list_remote_buckets(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(account_id): Path<i64>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let account = match fetch_account_by_id(&state.pool, account_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    if let Err((status, message)) =
        check_cos_permission(&state.pool, &caller, PERMISSION_MANAGE, account.project_id).await
    {
        return error_response(status, message);
    }
    match list_remote_buckets_for_account(&state, &account).await {
        Ok(buckets) => Json(json!({ "buckets": buckets })).into_response(),
        Err((status, message)) => error_response(status, message),
    }
}

async fn list_buckets(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Query(query): Query<ScopeListQuery>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let include_disabled = matches!(
        query
            .include_disabled
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "1" | "true"
    );
    let scope_filter = query.scope.as_deref().unwrap_or("").trim();
    match fetch_visible_buckets_for_caller(
        &state.pool,
        &caller,
        query.project_id,
        include_disabled,
        scope_filter,
    )
    .await
    {
        Ok(buckets) => {
            let payload: Vec<Value> = buckets.into_iter().map(|bucket| bucket.to_api_json()).collect();
            Json(Value::Array(payload)).into_response()
        }
        Err((status, message)) => error_response(status, message),
    }
}

async fn get_bucket(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_VIEW).await {
        Ok(bucket) => Json(bucket.to_api_json()).into_response(),
        Err((status, message)) => error_response(status, message),
    }
}

#[derive(Deserialize)]
struct CreateBucketPayload {
    project: Option<i64>,
    account: i64,
    name: String,
    #[serde(default)]
    slug: String,
    bucket_name: String,
    #[serde(default = "default_region")]
    region: String,
    #[serde(default = "default_endpoint_mode")]
    endpoint_mode: String,
    #[serde(default)]
    root_prefix: String,
    #[serde(default)]
    custom_domain: String,
    #[serde(default)]
    cdn_domain: String,
    #[serde(default = "default_true")]
    cdn_refresh_enabled: bool,
    #[serde(default = "default_acl")]
    default_acl: String,
    #[serde(default)]
    default_storage_class: String,
    #[serde(default)]
    default_cache_control: String,
    #[serde(default = "default_true")]
    allow_write: bool,
    #[serde(default = "default_true")]
    allow_delete: bool,
    #[serde(default = "default_true")]
    enable_sts_direct_upload: bool,
    #[serde(default = "default_sts_duration")]
    sts_max_duration_seconds: i32,
    #[serde(default)]
    is_default: bool,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    description: String,
}

fn default_endpoint_mode() -> String {
    "public".to_string()
}

fn default_acl() -> String {
    "default".to_string()
}

fn default_sts_duration() -> i32 {
    1800
}

fn validate_bucket_account_scope(
    bucket_project_id: Option<i64>,
    account_project_id: Option<i64>,
) -> Result<(), (StatusCode, String)> {
    if bucket_project_id.is_none() && account_project_id.is_some() {
        return Err((
            StatusCode::BAD_REQUEST,
            "平台全局存储桶不能绑定项目专属腾讯云账号。".to_string(),
        ));
    }
    if let (Some(project_id), Some(account_project)) = (bucket_project_id, account_project_id) {
        if project_id != account_project {
            return Err((
                StatusCode::BAD_REQUEST,
                "不能跨项目绑定其他项目的专属腾讯云账号。".to_string(),
            ));
        }
    }
    Ok(())
}

async fn ensure_bucket_slug_unique(
    pool: &PgPool,
    project_id: Option<i64>,
    slug: &str,
    exclude_bucket_id: Option<i64>,
) -> Result<(), (StatusCode, String)> {
    let duplicate: Option<i64> = sqlx::query_scalar(
        "SELECT id::bigint
         FROM public.tencent_cos_cosbucket
         WHERE project_id IS NOT DISTINCT FROM $1
           AND slug = $2
           AND ($3::bigint IS NULL OR id <> $3)
         LIMIT 1",
    )
    .bind(project_id)
    .bind(slug)
    .bind(exclude_bucket_id)
    .fetch_optional(pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("校验 COS 存储桶标识唯一性失败：{error}"),
        )
    })?;
    if duplicate.is_some() {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("同一作用域下已存在标识为 {slug} 的存储桶。"),
        ));
    }
    Ok(())
}

async fn create_bucket(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Json(payload): Json<CreateBucketPayload>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    if let Some(target_project_id) = payload.project {
        if let Err((status, message)) = ensure_project_exists(&state.pool, target_project_id).await {
            return error_response(status, message);
        }
    }
    if let Err((status, message)) =
        check_cos_permission(&state.pool, &caller, PERMISSION_MANAGE, payload.project).await
    {
        return error_response(status, message);
    }
    let account = match fetch_account_by_id(&state.pool, payload.account).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    if let Err((status, message)) = validate_bucket_account_scope(payload.project, account.project_id)
    {
        return error_response(status, message);
    }
    let clean_prefix = match normalize_relative_path(&payload.root_prefix, true) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let slug = if payload.slug.trim().is_empty() {
        format!("bucket-{}", Uuid::now_v7().simple())
    } else {
        payload.slug.trim().to_string()
    };
    if let Err((status, message)) =
        ensure_bucket_slug_unique(&state.pool, payload.project, &slug, None).await
    {
        return error_response(status, message);
    }
    if payload.is_default {
        let _ = sqlx::query(
            "UPDATE public.tencent_cos_cosbucket
             SET is_default = FALSE
             WHERE is_default = TRUE AND project_id IS NOT DISTINCT FROM $1",
        )
        .bind(payload.project)
        .execute(&state.pool)
        .await;
    }
    let inserted_id: i64 = match sqlx::query_scalar(
        "INSERT INTO public.tencent_cos_cosbucket
         (project_id, account_id, name, slug, bucket_name, region, endpoint_mode, root_prefix,
          custom_domain, cdn_domain, cdn_refresh_enabled, default_acl, default_storage_class,
          default_cache_control, allow_write, allow_delete, enable_sts_direct_upload,
          sts_max_duration_seconds, is_default, enabled, description, created_by_id,
          created_at, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17,
                 $18, $19, $20, $21, $22, NOW(), NOW())
         RETURNING id::bigint",
    )
    .bind(payload.project)
    .bind(payload.account)
    .bind(payload.name.trim())
    .bind(&slug)
    .bind(payload.bucket_name.trim())
    .bind(payload.region.trim())
    .bind(payload.endpoint_mode.trim())
    .bind(&clean_prefix)
    .bind(payload.custom_domain.trim())
    .bind(payload.cdn_domain.trim())
    .bind(payload.cdn_refresh_enabled)
    .bind(payload.default_acl.trim())
    .bind(payload.default_storage_class.trim())
    .bind(payload.default_cache_control.trim())
    .bind(payload.allow_write)
    .bind(payload.allow_delete)
    .bind(payload.enable_sts_direct_upload)
    .bind(payload.sts_max_duration_seconds)
    .bind(payload.is_default)
    .bind(payload.enabled)
    .bind(&payload.description)
    .bind(caller.user_id)
    .fetch_one(&state.pool)
    .await
    {
        Ok(id) => id,
        Err(error) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                format!("创建 COS 存储桶失败：{error}"),
            );
        }
    };
    match fetch_bucket_by_id(&state.pool, inserted_id).await {
        Ok(bucket) => (StatusCode::CREATED, Json(bucket.to_api_json())).into_response(),
        Err((status, message)) => error_response(status, message),
    }
}

async fn update_bucket(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let existing =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_MANAGE)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    let account_id = payload
        .get("account")
        .and_then(Value::as_i64)
        .unwrap_or(existing.account_id);
    if account_id != existing.account_id {
        let account = match fetch_account_by_id(&state.pool, account_id).await {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
        if let Err((status, message)) =
            validate_bucket_account_scope(existing.project_id, account.project_id)
        {
            return error_response(status, message);
        }
    }
    let name = payload
        .get("name")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.name);
    let slug = payload
        .get("slug")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.slug);
    if let Err((status, message)) =
        ensure_bucket_slug_unique(&state.pool, existing.project_id, &slug, Some(bucket_id)).await
    {
        return error_response(status, message);
    }
    let bucket_name = payload
        .get("bucket_name")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.bucket_name);
    let region = payload
        .get("region")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.region);
    let endpoint_mode = payload
        .get("endpoint_mode")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.endpoint_mode);
    let root_prefix = match payload.get("root_prefix").and_then(Value::as_str) {
        Some(raw) => match normalize_relative_path(raw, true) {
            Ok(value) => value,
            Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
        },
        None => existing.root_prefix,
    };
    let custom_domain = payload
        .get("custom_domain")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.custom_domain);
    let cdn_domain = payload
        .get("cdn_domain")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.cdn_domain);
    let cdn_refresh_enabled = payload
        .get("cdn_refresh_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(existing.cdn_refresh_enabled);
    let default_acl = payload
        .get("default_acl")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.default_acl);
    let default_storage_class = payload
        .get("default_storage_class")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.default_storage_class);
    let default_cache_control = payload
        .get("default_cache_control")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.default_cache_control);
    let allow_write = payload
        .get("allow_write")
        .and_then(Value::as_bool)
        .unwrap_or(existing.allow_write);
    let allow_delete = payload
        .get("allow_delete")
        .and_then(Value::as_bool)
        .unwrap_or(existing.allow_delete);
    let enable_sts_direct_upload = payload
        .get("enable_sts_direct_upload")
        .and_then(Value::as_bool)
        .unwrap_or(existing.enable_sts_direct_upload);
    let sts_max_duration_seconds = payload
        .get("sts_max_duration_seconds")
        .and_then(Value::as_i64)
        .map(|value| value as i32)
        .unwrap_or(existing.sts_max_duration_seconds);
    let is_default = payload
        .get("is_default")
        .and_then(Value::as_bool)
        .unwrap_or(existing.is_default);
    let enabled = payload
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(existing.enabled);
    let description = payload
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or(existing.description);

    if is_default {
        let _ = sqlx::query(
            "UPDATE public.tencent_cos_cosbucket
             SET is_default = FALSE
             WHERE is_default = TRUE AND id <> $1 AND project_id IS NOT DISTINCT FROM $2",
        )
        .bind(bucket_id)
        .bind(existing.project_id)
        .execute(&state.pool)
        .await;
    }

    if let Err(error) = sqlx::query(
        "UPDATE public.tencent_cos_cosbucket
         SET account_id = $2, name = $3, slug = $4, bucket_name = $5, region = $6,
             endpoint_mode = $7, root_prefix = $8, custom_domain = $9, cdn_domain = $10,
             cdn_refresh_enabled = $11, default_acl = $12, default_storage_class = $13,
             default_cache_control = $14, allow_write = $15, allow_delete = $16,
             enable_sts_direct_upload = $17, sts_max_duration_seconds = $18, is_default = $19,
             enabled = $20, description = $21, updated_at = NOW()
         WHERE id = $1",
    )
    .bind(bucket_id)
    .bind(account_id)
    .bind(&name)
    .bind(&slug)
    .bind(&bucket_name)
    .bind(&region)
    .bind(&endpoint_mode)
    .bind(&root_prefix)
    .bind(&custom_domain)
    .bind(&cdn_domain)
    .bind(cdn_refresh_enabled)
    .bind(&default_acl)
    .bind(&default_storage_class)
    .bind(&default_cache_control)
    .bind(allow_write)
    .bind(allow_delete)
    .bind(enable_sts_direct_upload)
    .bind(sts_max_duration_seconds)
    .bind(is_default)
    .bind(enabled)
    .bind(&description)
    .execute(&state.pool)
    .await
    {
        return error_response(
            StatusCode::BAD_REQUEST,
            format!("更新 COS 存储桶失败：{error}"),
        );
    }
    match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(bucket) => Json(bucket.to_api_json()).into_response(),
        Err((status, message)) => error_response(status, message),
    }
}

async fn delete_bucket(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    if let Err((status, message)) =
        resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_MANAGE).await
    {
        return error_response(status, message);
    }
    if let Err(error) = sqlx::query("DELETE FROM public.tencent_cos_cosbucket WHERE id = $1")
        .bind(bucket_id)
        .execute(&state.pool)
        .await
    {
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("删除 COS 存储桶失败：{error}"),
        );
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn test_bucket(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_VIEW)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    match test_bucket_connection(&state, &bucket).await {
        Ok(result) => Json(result).into_response(),
        Err((status, message)) => error_response(status, message),
    }
}

#[derive(Deserialize, Default)]
struct CorsQuery {
    origin: Option<String>,
}

async fn get_cors(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Query(query): Query<CorsQuery>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_VIEW)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    let expected_origin = query
        .origin
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            headers
                .get(header::ORIGIN)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
        })
        .unwrap_or_default();
    match inspect_bucket_cors(&state, &bucket, &expected_origin).await {
        Ok(result) => Json(result).into_response(),
        Err((status, message)) => error_response(status, message),
    }
}

async fn put_cors(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_MANAGE)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    let allowed_origins: Vec<String> = payload
        .get("allowed_origins")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|origin| origin.trim().to_string())
                .filter(|origin| !origin.is_empty())
                .collect()
        })
        .filter(|items: &Vec<String>| !items.is_empty())
        .unwrap_or_else(|| vec!["*".to_string()]);
    match configure_bucket_cors(&state, &bucket, &allowed_origins).await {
        Ok(result) => {
            state
                .record_audit(
                    &bucket,
                    Some(caller.user_id),
                    "web",
                    "cors_update",
                    "",
                    "",
                    0,
                    true,
                    "",
                    json!({ "allowed_origins": allowed_origins }),
                )
                .await;
            Json(result).into_response()
        }
        Err((status, message)) => error_response(status, message),
    }
}

#[derive(Deserialize, Default)]
struct ObjectsQuery {
    path: Option<String>,
    prefix: Option<String>,
    key: Option<String>,
    search: Option<String>,
    continuation_token: Option<String>,
    max_keys: Option<usize>,
    recursive: Option<String>,
}

async fn list_objects(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Query(query): Query<ObjectsQuery>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_VIEW)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    let raw_prefix = query.path.or(query.prefix).unwrap_or_default();
    let search = query.search.unwrap_or_default();
    let token = query.continuation_token.unwrap_or_default();
    let max_keys = query.max_keys.unwrap_or(100);
    match list_bucket_objects(&state, &bucket, &raw_prefix, &search, &token, max_keys, false).await
    {
        Ok(mut listing) => {
            if let Some(object) = listing.as_object_mut() {
                object.insert("bucket".to_string(), bucket.to_api_json());
            }
            Json(listing).into_response()
        }
        Err((status, message)) => error_response(status, message),
    }
}

async fn delete_objects(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Query(query): Query<ObjectsQuery>,
    body: Option<Json<Value>>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_DELETE)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    if !bucket.allow_delete {
        return error_response(
            StatusCode::FORBIDDEN,
            format!("存储桶「{}」未开放删除权限。", bucket.name),
        );
    }

    let mut paths = Vec::new();
    let mut recursive = matches!(
        query
            .recursive
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "1" | "true"
    );
    if let Some(Json(payload)) = body {
        if let Some(flag) = payload.get("recursive").and_then(Value::as_bool) {
            recursive = flag;
        }
        if let Some(array) = payload.get("paths").and_then(Value::as_array) {
            for item in array {
                if let Some(text) = item.as_str() {
                    if !text.trim().is_empty() {
                        paths.push(text.trim().to_string());
                    }
                }
            }
        } else if let Some(single) = payload.get("path").and_then(Value::as_str) {
            if !single.trim().is_empty() {
                paths.push(single.trim().to_string());
            }
        }
    }
    if paths.is_empty() {
        if let Some(single) = query.path.or(query.key) {
            if !single.trim().is_empty() {
                paths.push(single.trim().to_string());
            }
        }
    }
    if paths.is_empty() {
        return error_response(StatusCode::BAD_REQUEST, "请指定至少一个待删除的对象路径。");
    }

    match delete_bucket_objects(&state, &bucket, &paths, recursive).await {
        Ok(result) => {
            let deleted_count = result["deleted_count"].as_i64().unwrap_or(0);
            state
                .record_audit(
                    &bucket,
                    Some(caller.user_id),
                    "web",
                    "delete",
                    &paths.join(","),
                    "",
                    0,
                    true,
                    "",
                    json!({ "deleted_count": deleted_count, "recursive": recursive }),
                )
                .await;
            Json(result).into_response()
        }
        Err((status, message)) => error_response(status, message),
    }
}

async fn head_object(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Query(query): Query<ObjectsQuery>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_VIEW)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    let raw_path = query.path.or(query.key).unwrap_or_default();
    match head_bucket_object(&state, &bucket, &raw_path).await {
        Ok(meta) => Json(meta).into_response(),
        Err((status, message)) => error_response(status, message),
    }
}

async fn update_object_meta(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_WRITE)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    if !bucket.allow_write {
        return error_response(
            StatusCode::FORBIDDEN,
            format!("存储桶「{}」未开放写入权限。", bucket.name),
        );
    }
    let path = payload.get("path").and_then(Value::as_str).unwrap_or("");
    let metadata = payload.get("metadata").and_then(Value::as_object).map(|map| {
        map.iter()
            .map(|(meta_key, meta_value)| {
                (
                    meta_key.clone(),
                    meta_value
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| meta_value.to_string()),
                )
            })
            .collect::<BTreeMap<_, _>>()
    });
    let options = UpdateObjectMetaOptions {
        content_type: payload
            .get("content_type")
            .and_then(Value::as_str)
            .map(str::to_string),
        cache_control: payload
            .get("cache_control")
            .and_then(Value::as_str)
            .map(str::to_string),
        content_disposition: payload
            .get("content_disposition")
            .and_then(Value::as_str)
            .map(str::to_string),
        content_encoding: payload
            .get("content_encoding")
            .and_then(Value::as_str)
            .map(str::to_string),
        storage_class: payload
            .get("storage_class")
            .and_then(Value::as_str)
            .map(str::to_string),
        acl: payload.get("acl").and_then(Value::as_str).map(str::to_string),
        metadata,
    };
    match update_bucket_object_metadata(&state, &bucket, path, options).await {
        Ok(result) => {
            state
                .record_audit(
                    &bucket,
                    Some(caller.user_id),
                    "web",
                    "meta_update",
                    result["path"].as_str().unwrap_or(path),
                    "",
                    0,
                    true,
                    "",
                    json!({
                        "acl": result["acl"],
                        "storage_class": result["storage_class"]
                    }),
                )
                .await;
            Json(result).into_response()
        }
        Err((status, message)) => error_response(status, message),
    }
}

async fn list_object_versions(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Query(query): Query<ObjectsQuery>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_VIEW)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    let raw_path = query.path.or(query.key).unwrap_or_default();
    match list_bucket_object_versions(&state, &bucket, &raw_path).await {
        Ok(versions) => Json(json!({ "path": raw_path, "versions": versions })).into_response(),
        Err((status, message)) => error_response(status, message),
    }
}

async fn mkdir_object(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_WRITE)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    if !bucket.allow_write {
        return error_response(
            StatusCode::FORBIDDEN,
            format!("存储桶「{}」未开放写入权限。", bucket.name),
        );
    }
    let raw_path = payload.get("path").and_then(Value::as_str).unwrap_or("");
    match mkdir_bucket_object(&state, &bucket, raw_path).await {
        Ok(result) => {
            state
                .record_audit(
                    &bucket,
                    Some(caller.user_id),
                    "web",
                    "mkdir",
                    result["path"].as_str().unwrap_or(""),
                    "",
                    0,
                    true,
                    "",
                    json!({}),
                )
                .await;
            (StatusCode::CREATED, Json(result)).into_response()
        }
        Err((status, message)) => error_response(status, message),
    }
}

async fn copy_move_object(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_WRITE)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    if !bucket.allow_write {
        return error_response(
            StatusCode::FORBIDDEN,
            format!("存储桶「{}」未开放写入权限。", bucket.name),
        );
    }
    let source_path = payload
        .get("source_path")
        .and_then(Value::as_str)
        .unwrap_or("");
    let target_path = payload
        .get("target_path")
        .and_then(Value::as_str)
        .unwrap_or("");
    let is_move = payload.get("move").and_then(Value::as_bool).unwrap_or(false);
    if is_move && !bucket.allow_delete {
        return error_response(
            StatusCode::FORBIDDEN,
            format!("存储桶「{}」未开放删除权限，无法移动对象。", bucket.name),
        );
    }
    match copy_move_bucket_object(
        &state,
        &bucket,
        source_path,
        target_path,
        CopyObjectOptions {
            move_object: is_move,
            ..Default::default()
        },
    )
    .await
    {
        Ok(result) => {
            state
                .record_audit(
                    &bucket,
                    Some(caller.user_id),
                    "web",
                    if is_move { "move" } else { "copy" },
                    result["source_path"].as_str().unwrap_or(""),
                    result["target_path"].as_str().unwrap_or(""),
                    0,
                    true,
                    "",
                    json!({}),
                )
                .await;
            Json(result).into_response()
        }
        Err((status, message)) => error_response(status, message),
    }
}

async fn read_object_text(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Query(query): Query<ObjectsQuery>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_VIEW)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    let raw_path = query.path.or(query.key).unwrap_or_default();
    match read_bucket_object_text(&state, &bucket, &raw_path).await {
        Ok((clean_path, content)) => {
            let urls = bucket
                .build_urls(&clean_path, false)
                .unwrap_or_else(|_| json!({}));
            Json(json!({
                "path": clean_path,
                "content": content,
                "full_key": urls["full_key"],
                "cos_uri": urls["cos_uri"],
                "origin_url": urls["origin_url"],
                "cdn_url": urls["cdn_url"],
                "public_url": urls["public_url"]
            }))
            .into_response()
        }
        Err((status, message)) => error_response(status, message),
    }
}

async fn write_object_text(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_WRITE)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    if !bucket.allow_write {
        return error_response(
            StatusCode::FORBIDDEN,
            format!("存储桶「{}」未开放写入权限。", bucket.name),
        );
    }
    let raw_path = payload
        .get("path")
        .or_else(|| payload.get("key"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let content = payload
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("");
    let content_type = payload
        .get("content_type")
        .and_then(Value::as_str)
        .unwrap_or("");
    match write_bucket_object_text(&state, &bucket, raw_path, content, content_type).await {
        Ok(result) => {
            state
                .record_audit(
                    &bucket,
                    Some(caller.user_id),
                    "web",
                    "edit",
                    result["path"].as_str().unwrap_or(""),
                    "",
                    result["size_bytes"].as_i64().unwrap_or(0),
                    true,
                    "",
                    json!({}),
                )
                .await;
            Json(result).into_response()
        }
        Err((status, message)) => error_response(status, message),
    }
}

async fn upload_object(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    mut multipart: Multipart,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_WRITE)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    if !bucket.allow_write {
        return error_response(
            StatusCode::FORBIDDEN,
            format!("存储桶「{}」未开放写入权限。", bucket.name),
        );
    }

    let mut target_dir = String::new();
    let mut relative_name = String::new();
    let mut file_bytes: Option<Vec<u8>> = None;
    let mut file_part_content_type = String::new();
    let mut explicit_content_type = String::new();
    let mut acl = String::new();
    let mut storage_class = String::new();
    let mut cache_control = String::new();
    let mut auto_purge_cdn = false;

    while let Ok(Some(field)) = multipart.next_field().await {
        let field_name = field.name().unwrap_or_default().to_string();
        match field_name.as_str() {
            "path" => target_dir = field.text().await.unwrap_or_default(),
            "relative_path" => relative_name = field.text().await.unwrap_or_default(),
            "content_type" => explicit_content_type = field.text().await.unwrap_or_default(),
            "acl" => acl = field.text().await.unwrap_or_default(),
            "storage_class" => storage_class = field.text().await.unwrap_or_default(),
            "cache_control" => cache_control = field.text().await.unwrap_or_default(),
            "auto_purge_cdn" => {
                let raw = field.text().await.unwrap_or_default();
                auto_purge_cdn = matches!(raw.trim().to_ascii_lowercase().as_str(), "1" | "true");
            }
            "file" => {
                if relative_name.trim().is_empty() {
                    relative_name = field.file_name().unwrap_or("upload.bin").to_string();
                }
                if let Some(part_type) = field.content_type() {
                    file_part_content_type = part_type.to_string();
                }
                match field.bytes().await {
                    Ok(bytes) => file_bytes = Some(bytes.to_vec()),
                    Err(error) => {
                        return error_response(
                            StatusCode::BAD_REQUEST,
                            format!("读取上传文件内容失败：{error}"),
                        );
                    }
                }
            }
            _ => {}
        }
    }

    let Some(bytes) = file_bytes else {
        return error_response(StatusCode::BAD_REQUEST, "请选择需要上传的文件。");
    };
    let target_path = match join_relative_path(&target_dir, &relative_name) {
        Ok(path) => path,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let content_type = if !explicit_content_type.trim().is_empty() {
        explicit_content_type
    } else {
        let guessed = guess_content_type(&target_path);
        if guessed != "application/octet-stream" {
            guessed.to_string()
        } else if !file_part_content_type.trim().is_empty() {
            file_part_content_type
        } else {
            guessed.to_string()
        }
    };
    let size_bytes = bytes.len() as i64;
    if auto_purge_cdn && !bucket.cdn_domain.trim().is_empty() && bucket.cdn_refresh_enabled {
        if let Err((status, message)) = check_cos_permission(
            &state.pool,
            &caller,
            PERMISSION_CDN_REFRESH,
            bucket.project_id,
        )
        .await
        {
            return error_response(status, message);
        }
    }

    let mut result = match put_bucket_object_bytes(
        &state,
        &bucket,
        &target_path,
        bytes,
        PutObjectOptions {
            content_type,
            cache_control,
            acl,
            storage_class,
            metadata: BTreeMap::new(),
        },
    )
    .await
    {
        Ok(uploaded) => uploaded,
        Err((status, message)) => return error_response(status, message),
    };

    let uploaded_path = result["path"].as_str().unwrap_or(&target_path).to_string();
    let mut cdn_task_id = String::new();
    if auto_purge_cdn && !bucket.cdn_domain.trim().is_empty() && bucket.cdn_refresh_enabled {
        match trigger_bucket_cdn_refresh(
            &state,
            &bucket,
            "url",
            std::slice::from_ref(&uploaded_path),
            "flush",
            Some(caller.user_id),
            "web",
        )
        .await
        {
            Ok(cdn_response) => {
                cdn_task_id = cdn_response["task_id"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
            }
            Err((status, message)) => return error_response(status, message),
        }
    }

    state
        .record_audit(
            &bucket,
            Some(caller.user_id),
            "web",
            "upload",
            &uploaded_path,
            "",
            size_bytes,
            true,
            "",
            json!({ "mode": "server_proxy", "cdn_task_id": cdn_task_id }),
        )
        .await;
    if let Some(object) = result.as_object_mut() {
        object.insert("cdn_task_id".to_string(), Value::String(cdn_task_id));
    }
    (StatusCode::CREATED, Json(result)).into_response()
}

async fn download_object(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Query(query): Query<ObjectsQuery>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_VIEW)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    let raw_path = query.path.or(query.key).unwrap_or_default();
    let (clean_path, upstream_response) =
        match download_bucket_object_response(&state, &bucket, &raw_path).await {
            Ok(result) => result,
            Err((status, message)) => return error_response(status, message),
        };

    let content_type = upstream_response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
        .unwrap_or_else(|| guess_content_type(&clean_path).to_string());
    let content_length = upstream_response
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);

    let file_name = clean_path.rsplit('/').next().unwrap_or("download.bin");
    let encoded_name = percent_encode(file_name);
    let mut response_headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&content_type) {
        response_headers.insert(header::CONTENT_TYPE, value);
    }
    if let Some(length_text) = content_length {
        if let Ok(value) = HeaderValue::from_str(&length_text) {
            response_headers.insert(header::CONTENT_LENGTH, value);
        }
    }
    if let Ok(value) =
        HeaderValue::from_str(&format!("attachment; filename*=UTF-8''{encoded_name}"))
    {
        response_headers.insert(header::CONTENT_DISPOSITION, value);
    }

    let body_stream = try_unfold(upstream_response, |mut response| async move {
        match response.chunk().await {
            Ok(Some(chunk)) => Ok(Some((chunk, response))),
            Ok(None) => Ok(None),
            Err(error) => Err(std::io::Error::other(error)),
        }
    });
    (StatusCode::OK, response_headers, Body::from_stream(body_stream)).into_response()
}

#[derive(Deserialize)]
struct PresignPayload {
    #[serde(alias = "key")]
    path: String,
    #[serde(default = "default_get_method")]
    method: String,
    #[serde(default = "default_expires")]
    expires_seconds: i64,
    #[serde(default)]
    download_filename: String,
}

fn default_get_method() -> String {
    "GET".to_string()
}

fn default_expires() -> i64 {
    3600
}

async fn presign_object(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<PresignPayload>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let normalized_method = payload.method.trim().to_ascii_uppercase();
    let required_permission = if normalized_method == "PUT" {
        PERMISSION_WRITE
    } else {
        PERMISSION_VIEW
    };
    let bucket = match resolve_bucket_by_id_for_caller(
        &state.pool,
        bucket_id,
        &caller,
        required_permission,
    )
    .await
    {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    match presign_bucket_object(
        &state,
        &bucket,
        &payload.path,
        &normalized_method,
        payload.expires_seconds,
        &payload.download_filename,
    )
    .await
    {
        Ok(result) => {
            state
                .record_audit(
                    &bucket,
                    Some(caller.user_id),
                    "web",
                    "presign",
                    result["path"].as_str().unwrap_or(""),
                    "",
                    0,
                    true,
                    "",
                    json!({
                        "method": result["method"],
                        "expires_seconds": result["expires_seconds"]
                    }),
                )
                .await;
            Json(result).into_response()
        }
        Err((status, message)) => error_response(status, message),
    }
}

async fn issue_sts_credentials(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    body: Option<Json<Value>>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let payload = body.map(|Json(value)| value).unwrap_or_else(|| json!({}));
    let actions: Vec<String> = payload
        .get("actions")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|item| item.trim().to_ascii_lowercase())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .filter(|items: &Vec<String>| !items.is_empty())
        .unwrap_or_else(|| vec!["upload".to_string()]);

    let required_permission = if actions.iter().any(|action| action == "delete") {
        PERMISSION_DELETE
    } else if actions.iter().any(|action| action == "upload") {
        PERMISSION_WRITE
    } else {
        PERMISSION_VIEW
    };

    let bucket = match resolve_bucket_by_id_for_caller(
        &state.pool,
        bucket_id,
        &caller,
        required_permission,
    )
    .await
    {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    if actions.iter().any(|action| action == "upload") && !bucket.allow_write {
        return error_response(
            StatusCode::FORBIDDEN,
            format!("存储桶「{}」未开放写入权限。", bucket.name),
        );
    }
    if actions.iter().any(|action| action == "delete") && !bucket.allow_delete {
        return error_response(
            StatusCode::FORBIDDEN,
            format!("存储桶「{}」未开放删除权限。", bucket.name),
        );
    }
    let account = match fetch_account_by_id(&state.pool, bucket.account_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let secret_key = match resolve_account_secret_key(&state, &account).await {
        Ok(value) => value,
        Err((status, message)) => return error_response(status, message),
    };
    let prefix = payload
        .get("prefix")
        .and_then(Value::as_str)
        .unwrap_or("");
    let duration_seconds = payload
        .get("duration_seconds")
        .and_then(Value::as_i64)
        .unwrap_or(900);

    match issue_sts_credentials_remote(
        &state.http_client,
        &account,
        &secret_key,
        &bucket,
        prefix,
        &actions,
        duration_seconds,
    )
    .await
    {
        Ok(result) => {
            state
                .record_audit(
                    &bucket,
                    Some(caller.user_id),
                    "sts",
                    "sts_issue",
                    result["allow_prefix"].as_str().unwrap_or(""),
                    "",
                    0,
                    true,
                    "",
                    json!({
                        "actions": actions,
                        "duration_seconds": result["duration_seconds"]
                    }),
                )
                .await;
            Json(result).into_response()
        }
        Err((status, message)) => error_response(status, message),
    }
}

async fn record_upload_complete(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_WRITE)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    let raw_path = payload.get("path").and_then(Value::as_str).unwrap_or("");
    let clean_path = match normalize_relative_path(raw_path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let size_bytes = payload
        .get("size_bytes")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let etag = payload
        .get("etag")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_matches('"')
        .to_string();
    let auto_purge_cdn = payload
        .get("auto_purge_cdn")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut cdn_task_id = String::new();
    if auto_purge_cdn && !bucket.cdn_domain.trim().is_empty() && bucket.cdn_refresh_enabled {
        if let Err((status, message)) = check_cos_permission(
            &state.pool,
            &caller,
            PERMISSION_CDN_REFRESH,
            bucket.project_id,
        )
        .await
        {
            return error_response(status, message);
        }
        match trigger_bucket_cdn_refresh(
            &state,
            &bucket,
            "url",
            std::slice::from_ref(&clean_path),
            "flush",
            Some(caller.user_id),
            "web",
        )
        .await
        {
            Ok(cdn_response) => {
                cdn_task_id = cdn_response["task_id"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
            }
            Err((status, message)) => return error_response(status, message),
        }
    }

    state
        .record_audit(
            &bucket,
            Some(caller.user_id),
            "web",
            "upload",
            &clean_path,
            "",
            size_bytes,
            true,
            "",
            json!({ "mode": "sts_direct", "etag": etag, "cdn_task_id": cdn_task_id }),
        )
        .await;
    let urls = bucket
        .build_urls(&clean_path, false)
        .unwrap_or_else(|_| json!({}));
    Json(json!({
        "path": clean_path,
        "etag": etag,
        "size_bytes": size_bytes,
        "cdn_task_id": cdn_task_id,
        "full_key": urls["full_key"],
        "cos_uri": urls["cos_uri"],
        "origin_url": urls["origin_url"],
        "cdn_url": urls["cdn_url"],
        "public_url": urls["public_url"]
    }))
    .into_response()
}

async fn refresh_cdn(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket = match resolve_bucket_by_id_for_caller(
        &state.pool,
        bucket_id,
        &caller,
        PERMISSION_CDN_REFRESH,
    )
    .await
    {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let mode = payload
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("url");
    let flush_type = payload
        .get("flush_type")
        .and_then(Value::as_str)
        .unwrap_or("flush");
    let targets: Vec<String> = match payload.get("targets") {
        Some(Value::String(text)) => text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    };
    match trigger_bucket_cdn_refresh(
        &state,
        &bucket,
        mode,
        &targets,
        flush_type,
        Some(caller.user_id),
        "web",
    )
    .await
    {
        Ok(result) => Json(result).into_response(),
        Err((status, message)) => error_response(status, message),
    }
}

async fn fetch_job_json_by_id(
    pool: &PgPool,
    job_id: i64,
) -> Result<(Option<i64>, Value), (StatusCode, String)> {
    let row = sqlx::query(
        "SELECT j.id::bigint AS id,
                j.project_id::bigint AS project_id,
                j.bucket_id::bigint AS bucket_id,
                COALESCE(b.slug, '') AS bucket_slug,
                COALESCE(b.name, '') AS bucket_name,
                j.job_type, j.status, j.progress_percent, j.total_count, j.processed_count,
                j.total_bytes::bigint AS total_bytes,
                j.transferred_bytes::bigint AS transferred_bytes,
                j.params_json, j.result_json, j.error_message,
                j.created_by_id::bigint AS created_by_id,
                COALESCE(u.first_name, '') AS operator_first_name,
                COALESCE(u.username, '') AS operator_username,
                COALESCE(u.avatar_file, '') AS operator_avatar_file,
                j.created_at, j.finished_at
         FROM public.tencent_cos_costransferjob j
         LEFT JOIN public.tencent_cos_cosbucket b ON b.id = j.bucket_id
         LEFT JOIN public.users_user u ON u.id = j.created_by_id
         WHERE j.id = $1",
    )
    .bind(job_id)
    .fetch_optional(pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("查询 COS 传输任务失败：{error}"),
        )
    })?
    .ok_or_else(|| (StatusCode::NOT_FOUND, "传输任务不存在。".to_string()))?;
    let project_id: Option<i64> = row.try_get("project_id").ok().flatten();
    Ok((project_id, format_job_row(&row)))
}

async fn import_from_file_center(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let bucket =
        match resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_WRITE)
            .await
        {
            Ok(record) => record,
            Err((status, message)) => return error_response(status, message),
        };
    if !bucket.allow_write {
        return error_response(
            StatusCode::FORBIDDEN,
            format!("存储桶「{}」未开放写入权限。", bucket.name),
        );
    }

    let source_slug = payload
        .get("source_slug")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let source_path = payload
        .get("source_path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let target_prefix = payload
        .get("target_prefix")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let target_key = payload
        .get("target_key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let acl = payload
        .get("acl")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let storage_class = payload
        .get("storage_class")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let cache_control = payload
        .get("cache_control")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let auto_purge_cdn = payload
        .get("auto_purge_cdn")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let run_async = payload
        .get("async")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    if auto_purge_cdn && !bucket.cdn_domain.trim().is_empty() && bucket.cdn_refresh_enabled {
        if let Err((status, message)) = check_cos_permission(
            &state.pool,
            &caller,
            PERMISSION_CDN_REFRESH,
            bucket.project_id,
        )
        .await
        {
            return error_response(status, message);
        }
    }

    let params_json = json!({
        "source_slug": source_slug,
        "source_path": source_path,
        "target_prefix": target_prefix,
        "target_key": target_key,
        "acl": acl,
        "storage_class": storage_class,
        "cache_control": cache_control,
        "auto_purge_cdn": auto_purge_cdn
    });

    let job_id: i64 = match sqlx::query_scalar(
        "INSERT INTO public.tencent_cos_costransferjob
         (project_id, bucket_id, job_type, status, progress_percent, total_count, processed_count,
          total_bytes, transferred_bytes, params_json, result_json, error_message, created_by_id,
          created_at, finished_at)
         VALUES ($1, $2, 'file_center_import', 'pending', 0, 0, 0, 0, 0, $3, '{}'::jsonb, '', $4, NOW(), NULL)
         RETURNING id::bigint",
    )
    .bind(bucket.project_id)
    .bind(bucket.id)
    .bind(&params_json)
    .bind(caller.user_id)
    .fetch_one(&state.pool)
    .await
    {
        Ok(id) => id,
        Err(error) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("创建文件中心导入任务失败：{error}"),
            );
        }
    };

    let import_params = FileCenterImportParams {
        source_slug,
        source_path,
        target_prefix,
        target_key,
        acl,
        storage_class,
        cache_control,
        auto_purge_cdn,
        operator_id: Some(caller.user_id),
        source_channel: "web".to_string(),
        job_id: Some(job_id),
    };

    if run_async {
        let initial_job = match fetch_job_json_by_id(&state.pool, job_id).await {
            Ok((_, job_json)) => job_json,
            Err((status, message)) => return error_response(status, message),
        };
        let background_state = Arc::clone(&state);
        let background_bucket = bucket.clone();
        let background_headers = headers.clone();
        tokio::spawn(async move {
            let _ = execute_file_center_import(
                &background_state,
                &background_bucket,
                import_params,
                Some(&background_headers),
            )
            .await;
        });
        return (StatusCode::ACCEPTED, Json(initial_job)).into_response();
    }

    if let Err((status, message)) =
        execute_file_center_import(&state, &bucket, import_params, Some(&headers)).await
    {
        return error_response(status, message);
    }
    match fetch_job_json_by_id(&state.pool, job_id).await {
        Ok((_, job_json)) => (StatusCode::CREATED, Json(job_json)).into_response(),
        Err((status, message)) => error_response(status, message),
    }
}

async fn list_file_center_sources(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
) -> Response {
    if let Err((status, message)) = authenticate_http_request(&state, &headers).await {
        return error_response(status, message);
    }
    match call_host_file_center_service(&state, "list_sources", json!({}), Some(&headers)).await {
        Ok(Value::Array(sources)) => {
            Json(json!({ "available": true, "sources": sources })).into_response()
        }
        Ok(Value::Object(map)) => {
            let sources = map
                .get("sources")
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new()));
            Json(json!({ "available": true, "sources": sources })).into_response()
        }
        _ => Json(json!({ "available": false, "sources": [] })).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct JobListQuery {
    bucket_id: Option<i64>,
}

fn format_job_row(row: &sqlx::postgres::PgRow) -> Value {
    let created_by_id: Option<i64> = row.try_get("created_by_id").ok().flatten();
    let first_name: String = row.try_get("operator_first_name").unwrap_or_default();
    let username: String = row.try_get("operator_username").unwrap_or_default();
    let avatar_file: String = row.try_get("operator_avatar_file").unwrap_or_default();
    let operator_name = if created_by_id.is_some() {
        format_user_display_name(&first_name, &username, "")
    } else {
        String::new()
    };
    json!({
        "id": row.try_get::<i64, _>("id").unwrap_or_default(),
        "project": row.try_get::<Option<i64>, _>("project_id").ok().flatten(),
        "bucket": row.try_get::<Option<i64>, _>("bucket_id").ok().flatten(),
        "bucket_slug": row.try_get::<String, _>("bucket_slug").unwrap_or_default(),
        "bucket_name": row.try_get::<String, _>("bucket_name").unwrap_or_default(),
        "job_type": row.try_get::<String, _>("job_type").unwrap_or_default(),
        "status": row.try_get::<String, _>("status").unwrap_or_default(),
        "progress_percent": row.try_get::<i16, _>("progress_percent").unwrap_or(0),
        "total_count": row.try_get::<i32, _>("total_count").unwrap_or(0),
        "processed_count": row.try_get::<i32, _>("processed_count").unwrap_or(0),
        "total_bytes": row.try_get::<i64, _>("total_bytes").unwrap_or(0),
        "transferred_bytes": row.try_get::<i64, _>("transferred_bytes").unwrap_or(0),
        "params_json": row.try_get::<Value, _>("params_json").unwrap_or_else(|_| json!({})),
        "result_json": row.try_get::<Value, _>("result_json").unwrap_or_else(|_| json!({})),
        "error_message": row.try_get::<String, _>("error_message").unwrap_or_default(),
        "operator_name": operator_name,
        "operator_avatar_url": format_user_avatar_url(created_by_id, &avatar_file),
        "created_at": row.try_get::<DateTime<Utc>, _>("created_at").ok(),
        "finished_at": row.try_get::<Option<DateTime<Utc>>, _>("finished_at").ok().flatten()
    })
}

async fn list_jobs(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Query(query): Query<JobListQuery>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    if let Some(bucket_id) = query.bucket_id {
        if let Err((status, message)) =
            resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_VIEW).await
        {
            return error_response(status, message);
        }
    }
    let is_manager = match has_cos_permission(&state.pool, &caller, PERMISSION_MANAGE, None).await {
        Ok(flag) => flag,
        Err((status, message)) => return error_response(status, message),
    };
    let rows = if is_manager {
        sqlx::query(
            "SELECT j.id::bigint AS id,
                    j.project_id::bigint AS project_id,
                    j.bucket_id::bigint AS bucket_id,
                    COALESCE(b.slug, '') AS bucket_slug,
                    COALESCE(b.name, '') AS bucket_name,
                    j.job_type, j.status, j.progress_percent, j.total_count, j.processed_count,
                    j.total_bytes::bigint AS total_bytes,
                    j.transferred_bytes::bigint AS transferred_bytes,
                    j.params_json, j.result_json, j.error_message,
                    j.created_by_id::bigint AS created_by_id,
                    COALESCE(u.first_name, '') AS operator_first_name,
                    COALESCE(u.username, '') AS operator_username,
                    COALESCE(u.avatar_file, '') AS operator_avatar_file,
                    j.created_at, j.finished_at
             FROM public.tencent_cos_costransferjob j
             LEFT JOIN public.tencent_cos_cosbucket b ON b.id = j.bucket_id
             LEFT JOIN public.users_user u ON u.id = j.created_by_id
             WHERE ($1::bigint IS NULL OR j.bucket_id = $1)
             ORDER BY j.created_at DESC, j.id DESC
             LIMIT 100",
        )
        .bind(query.bucket_id)
        .fetch_all(&state.pool)
        .await
    } else {
        let project_ids = match get_user_accessible_project_ids(&state.pool, &caller).await {
            Ok(ids) => ids,
            Err((status, message)) => return error_response(status, message),
        };
        sqlx::query(
            "SELECT j.id::bigint AS id,
                    j.project_id::bigint AS project_id,
                    j.bucket_id::bigint AS bucket_id,
                    COALESCE(b.slug, '') AS bucket_slug,
                    COALESCE(b.name, '') AS bucket_name,
                    j.job_type, j.status, j.progress_percent, j.total_count, j.processed_count,
                    j.total_bytes::bigint AS total_bytes,
                    j.transferred_bytes::bigint AS transferred_bytes,
                    j.params_json, j.result_json, j.error_message,
                    j.created_by_id::bigint AS created_by_id,
                    COALESCE(u.first_name, '') AS operator_first_name,
                    COALESCE(u.username, '') AS operator_username,
                    COALESCE(u.avatar_file, '') AS operator_avatar_file,
                    j.created_at, j.finished_at
             FROM public.tencent_cos_costransferjob j
             LEFT JOIN public.tencent_cos_cosbucket b ON b.id = j.bucket_id
             LEFT JOIN public.users_user u ON u.id = j.created_by_id
             WHERE ($1::bigint IS NULL OR j.bucket_id = $1)
               AND (j.project_id IS NULL OR j.project_id = ANY($2))
             ORDER BY j.created_at DESC, j.id DESC
             LIMIT 100",
        )
        .bind(query.bucket_id)
        .bind(&project_ids)
        .fetch_all(&state.pool)
        .await
    };

    let rows = match rows {
        Ok(items) => items,
        Err(error) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("查询 COS 传输任务列表失败：{error}"),
            );
        }
    };
    let items: Vec<Value> = rows.iter().map(format_job_row).collect();
    Json(Value::Array(items)).into_response()
}

async fn get_job(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(job_id): Path<i64>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let (project_id, job_json) = match fetch_job_json_by_id(&state.pool, job_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    if let Err((status, message)) =
        check_cos_permission(&state.pool, &caller, PERMISSION_VIEW, project_id).await
    {
        return error_response(status, message);
    }
    Json(job_json).into_response()
}

#[derive(Deserialize, Default)]
struct AuditLogQuery {
    bucket_id: Option<i64>,
    action: Option<String>,
}

async fn list_audit_logs(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Query(query): Query<AuditLogQuery>,
) -> Response {
    let caller = match authenticate_http_request(&state, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let action_filter = query.action.as_deref().unwrap_or("").trim();

    let rows = if let Some(bucket_id) = query.bucket_id {
        if let Err((status, message)) =
            resolve_bucket_by_id_for_caller(&state.pool, bucket_id, &caller, PERMISSION_VIEW).await
        {
            return error_response(status, message);
        }
        sqlx::query(
            "SELECT l.id::bigint AS id,
                    l.project_id::bigint AS project_id,
                    l.bucket_id::bigint AS bucket_id,
                    l.bucket_slug,
                    l.operator_id::bigint AS operator_id,
                    COALESCE(u.first_name, '') AS operator_first_name,
                    COALESCE(u.username, '') AS operator_username,
                    COALESCE(u.avatar_file, '') AS operator_avatar_file,
                    l.source_channel, l.action, l.object_key, l.target_key,
                    l.size_bytes::bigint AS size_bytes,
                    l.succeeded, l.error_message, l.extra_json, l.created_at
             FROM public.tencent_cos_cosauditlog l
             LEFT JOIN public.users_user u ON u.id = l.operator_id
             WHERE l.bucket_id = $1
               AND ($2::text = '' OR l.action = $2)
             ORDER BY l.created_at DESC, l.id DESC
             LIMIT 200",
        )
        .bind(bucket_id)
        .bind(action_filter)
        .fetch_all(&state.pool)
        .await
    } else {
        let is_manager =
            match has_cos_permission(&state.pool, &caller, PERMISSION_MANAGE, None).await {
                Ok(flag) => flag,
                Err((status, message)) => return error_response(status, message),
            };
        if is_manager {
            sqlx::query(
                "SELECT l.id::bigint AS id,
                        l.project_id::bigint AS project_id,
                        l.bucket_id::bigint AS bucket_id,
                        l.bucket_slug,
                        l.operator_id::bigint AS operator_id,
                        COALESCE(u.first_name, '') AS operator_first_name,
                        COALESCE(u.username, '') AS operator_username,
                        COALESCE(u.avatar_file, '') AS operator_avatar_file,
                        l.source_channel, l.action, l.object_key, l.target_key,
                        l.size_bytes::bigint AS size_bytes,
                        l.succeeded, l.error_message, l.extra_json, l.created_at
                 FROM public.tencent_cos_cosauditlog l
                 LEFT JOIN public.users_user u ON u.id = l.operator_id
                 WHERE ($1::text = '' OR l.action = $1)
                 ORDER BY l.created_at DESC, l.id DESC
                 LIMIT 200",
            )
            .bind(action_filter)
            .fetch_all(&state.pool)
            .await
        } else {
            let project_ids = match get_user_accessible_project_ids(&state.pool, &caller).await {
                Ok(ids) => ids,
                Err((status, message)) => return error_response(status, message),
            };
            sqlx::query(
                "SELECT l.id::bigint AS id,
                        l.project_id::bigint AS project_id,
                        l.bucket_id::bigint AS bucket_id,
                        l.bucket_slug,
                        l.operator_id::bigint AS operator_id,
                        COALESCE(u.first_name, '') AS operator_first_name,
                        COALESCE(u.username, '') AS operator_username,
                        COALESCE(u.avatar_file, '') AS operator_avatar_file,
                        l.source_channel, l.action, l.object_key, l.target_key,
                        l.size_bytes::bigint AS size_bytes,
                        l.succeeded, l.error_message, l.extra_json, l.created_at
                 FROM public.tencent_cos_cosauditlog l
                 LEFT JOIN public.users_user u ON u.id = l.operator_id
                 WHERE (l.project_id IS NULL OR l.project_id = ANY($1))
                   AND ($2::text = '' OR l.action = $2)
                 ORDER BY l.created_at DESC, l.id DESC
                 LIMIT 200",
            )
            .bind(&project_ids)
            .bind(action_filter)
            .fetch_all(&state.pool)
            .await
        }
    };

    let rows = match rows {
        Ok(items) => items,
        Err(error) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("查询 COS 审计日志失败：{error}"),
            );
        }
    };
    let items: Vec<Value> = rows
        .into_iter()
        .map(|row| {
            let operator_id: Option<i64> = row.try_get("operator_id").ok().flatten();
            let first_name: String = row.try_get("operator_first_name").unwrap_or_default();
            let username: String = row.try_get("operator_username").unwrap_or_default();
            let avatar_file: String = row.try_get("operator_avatar_file").unwrap_or_default();
            let operator_name = if operator_id.is_some() {
                format_user_display_name(&first_name, &username, "系统")
            } else {
                "系统".to_string()
            };
            json!({
                "id": row.try_get::<i64, _>("id").unwrap_or_default(),
                "project": row.try_get::<Option<i64>, _>("project_id").ok().flatten(),
                "bucket": row.try_get::<Option<i64>, _>("bucket_id").ok().flatten(),
                "bucket_slug": row.try_get::<String, _>("bucket_slug").unwrap_or_default(),
                "operator": operator_id,
                "operator_name": operator_name,
                "operator_avatar_url": format_user_avatar_url(operator_id, &avatar_file),
                "source_channel": row.try_get::<String, _>("source_channel").unwrap_or_default(),
                "action": row.try_get::<String, _>("action").unwrap_or_default(),
                "object_key": row.try_get::<String, _>("object_key").unwrap_or_default(),
                "target_key": row.try_get::<String, _>("target_key").unwrap_or_default(),
                "size_bytes": row.try_get::<i64, _>("size_bytes").unwrap_or(0),
                "succeeded": row.try_get::<bool, _>("succeeded").unwrap_or(true),
                "error_message": row.try_get::<String, _>("error_message").unwrap_or_default(),
                "extra_json": row.try_get::<Value, _>("extra_json").unwrap_or_else(|_| json!({})),
                "created_at": row.try_get::<DateTime<Utc>, _>("created_at").ok()
            })
        })
        .collect();
    Json(Value::Array(items)).into_response()
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use axum::http::Request;
    use sqlx::postgres::PgPoolOptions;
    use tower::ServiceExt;

    use super::*;
    use crate::auth::{
        PluginAccessPolicy, PluginActionRule, decode_caller_username, evaluate_cos_permission,
        extract_required_user_id, parse_project_cos_binding, verify_internal_token,
    };
    use crate::internal::supported_storage_service_methods;
    use crate::signing::{
        evaluate_cors_ready, map_saz_to_maz_storage_class, parse_acl_grants_xml,
        parse_cors_rules_xml, parse_cos_error_xml, parse_object_versions_xml,
        parse_remote_buckets_xml,
    };
    use crate::tc3::{
        build_scoped_sts_actions, build_sts_policy_json, extract_bucket_app_id, normalize_sts_host,
        resolve_cdn_targets_for_bucket,
    };

    fn sample_bucket(endpoint_mode: &str) -> CosBucketRow {
        let now = Utc::now();
        CosBucketRow {
            id: 7,
            project_id: Some(1),
            project_name: "演示项目".to_string(),
            account_id: 2,
            account_name: "演示账号".to_string(),
            account_project_id: Some(1),
            name: "发布桶".to_string(),
            slug: "gem-cos-cdn".to_string(),
            bucket_name: "gem-cdn-1303022607".to_string(),
            region: "ap-shanghai".to_string(),
            endpoint_mode: endpoint_mode.to_string(),
            root_prefix: "gem".to_string(),
            custom_domain: String::new(),
            cdn_domain: "https://cdn.example.com".to_string(),
            cdn_refresh_enabled: true,
            default_acl: "default".to_string(),
            default_storage_class: "STANDARD".to_string(),
            default_cache_control: String::new(),
            allow_write: true,
            allow_delete: true,
            enable_sts_direct_upload: true,
            sts_max_duration_seconds: 1800,
            is_default: true,
            enabled: true,
            description: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    fn lazy_test_state(internal_token: &str) -> Arc<CosPluginState> {
        let pool = PgPoolOptions::new()
            .connect_lazy("postgres://test:test@127.0.0.1:5432/test")
            .unwrap();
        Arc::new(CosPluginState::new(
            pool,
            String::new(),
            internal_token.to_string(),
        ))
    }

    #[test]
    fn verifies_tc3_hmac_sha256_signing_vector() {
        let payload = r#"{"Limit":1,"Filters":[{"Values":["未命名"],"Name":"instance-name"}]}"#;
        let bundle = sign_tc3_request(
            "TEST_TC3_SECRET_ID",
            "TEST_TC3_SECRET_KEY",
            "cvm",
            "cvm.tencentcloudapi.com",
            "DescribeInstances",
            payload,
            1_551_113_065,
        )
        .unwrap();

        assert_eq!(bundle.date, "2019-02-25");
        assert_eq!(bundle.credential_scope, "2019-02-25/cvm/tc3_request");
        assert!(bundle.canonical_request.starts_with(
            "POST\n/\n\ncontent-type:application/json; charset=utf-8\nhost:cvm.tencentcloudapi.com\nx-tc-action:describeinstances\n\ncontent-type;host;x-tc-action\n"
        ));
        assert!(bundle
            .string_to_sign
            .starts_with("TC3-HMAC-SHA256\n1551113065\n2019-02-25/cvm/tc3_request\n"));
        assert_eq!(
            bundle.signature,
            "0a685bc730dc876904da13d9a5eb08f60e424769b727cf3529149ec3751e066a"
        );
        assert_eq!(
            bundle.authorization,
            "TC3-HMAC-SHA256 Credential=TEST_TC3_SECRET_ID/2019-02-25/cvm/tc3_request, SignedHeaders=content-type;host;x-tc-action, Signature=0a685bc730dc876904da13d9a5eb08f60e424769b727cf3529149ec3751e066a"
        );

        let sts_bundle = sign_tc3_request(
            "TEST_TC3_SECRET_ID",
            "TEST_TC3_SECRET_KEY",
            "sts",
            "sts.tencentcloudapi.com",
            "GetFederationToken",
            "{}",
            1_551_113_065,
        )
        .unwrap();
        assert_eq!(
            sts_bundle.signature,
            "ccfd76093b83c6be523bd6cb76b3bc6f8b8c53bb3da4be3e7a2e962111d4d70b"
        );
        assert_eq!(sts_bundle.credential_scope, "2019-02-25/sts/tc3_request");

        let cdn_bundle = sign_tc3_request(
            "TEST_TC3_SECRET_ID",
            "TEST_TC3_SECRET_KEY",
            "cdn",
            "cdn.tencentcloudapi.com",
            "PurgeUrlsCache",
            r#"{"Urls":["https://cdn.example.com/a.txt"]}"#,
            1_700_000_000,
        )
        .unwrap();
        assert_eq!(
            cdn_bundle.signature,
            "ef77d4dbae6ec1263763bb7ee778b165ffeae62865dfbd7f87d6c4e1ce71ab06"
        );
        assert!(sign_tc3_request("", "key", "sts", "sts.tencentcloudapi.com", "A", "{}", 1).is_err());
    }

    #[test]
    fn verifies_sts_policy_actions_and_cdn_target_resolution() {
        let upload_actions = build_scoped_sts_actions(&["upload".to_string()]).unwrap();
        assert!(upload_actions.contains(&"name/cos:PutObject".to_string()));
        assert!(upload_actions.contains(&"name/cos:UploadPart".to_string()));
        assert!(build_scoped_sts_actions(&["invalid".to_string()]).is_err());

        assert_eq!(
            extract_bucket_app_id("gem-cdn-1303022607", "").unwrap(),
            "1303022607"
        );
        assert_eq!(
            extract_bucket_app_id("custom-bucket", "1258000000").unwrap(),
            "1258000000"
        );
        assert!(extract_bucket_app_id("custom-bucket", "").is_err());

        let policy = build_sts_policy_json(
            "gem-cdn-1303022607",
            "ap-shanghai",
            "1303022607",
            "gem/apk/*",
            &upload_actions,
        );
        assert_eq!(policy["version"], json!("2.0"));
        assert_eq!(
            policy["statement"][0]["resource"][0],
            json!("qcs::cos:ap-shanghai:uid/1303022607:gem-cdn-1303022607/gem/apk/*")
        );

        assert_eq!(normalize_sts_host(""), "sts.tencentcloudapi.com");
        assert_eq!(
            normalize_sts_host("https://sts.internal.tencentcloudapi.com/"),
            "sts.internal.tencentcloudapi.com"
        );

        let bucket = sample_bucket("public");
        let resolved_urls = resolve_cdn_targets_for_bucket(
            &bucket,
            &[
                "apk/v1.apk".to_string(),
                "https://cdn.example.com/custom/a.txt".to_string(),
            ],
            "url",
        )
        .unwrap();
        assert_eq!(
            resolved_urls,
            vec![
                "https://cdn.example.com/gem/apk/v1.apk",
                "https://cdn.example.com/custom/a.txt"
            ]
        );
        let resolved_paths =
            resolve_cdn_targets_for_bucket(&bucket, &["apk/prod".to_string()], "path").unwrap();
        assert_eq!(resolved_paths, vec!["https://cdn.example.com/gem/apk/prod/"]);
    }

    #[test]
    fn verifies_cos_v5_signing_and_endpoint_hostnames() {
        assert_eq!(
            sample_bucket("public").cos_host(),
            "gem-cdn-1303022607.cos.ap-shanghai.myqcloud.com"
        );
        assert_eq!(
            sample_bucket("internal").cos_host(),
            "gem-cdn-1303022607.cos-internal.ap-shanghai.tencentcos.cn"
        );
        assert_eq!(
            sample_bucket("accelerate").cos_host(),
            "gem-cdn-1303022607.cos.accelerate.myqcloud.com"
        );

        let mut query_params = BTreeMap::new();
        query_params.insert("list-type".to_string(), "2".to_string());
        query_params.insert("prefix".to_string(), "gem/".to_string());
        let mut headers = BTreeMap::new();
        headers.insert(
            "Host".to_string(),
            "gem-cdn-1303022607.cos.ap-shanghai.myqcloud.com".to_string(),
        );
        let (authorization, key_time, header_list, param_list, signature) =
            build_cos_v5_authorization_at(
                "TEST_COS_KEY_ID",
                "TEST_COS_SECRET",
                "GET",
                "/",
                &query_params,
                &headers,
                1_700_000_000,
                300,
            )
            .unwrap();
        assert_eq!(key_time, "1700000000;1700000300");
        assert_eq!(header_list, "host");
        assert_eq!(param_list, "list-type;prefix");
        assert_eq!(signature, "6e1b5b06a22a11f484783e2027d68b14fc2db022");
        assert!(authorization.contains("q-sign-algorithm=sha1"));
        assert!(authorization.contains("q-url-param-list=list-type;prefix"));
        assert!(authorization.contains("q-signature=6e1b5b06a22a11f484783e2027d68b14fc2db022"));

        let bucket = sample_bucket("public");
        let presigned = build_presigned_url_with_key(
            "TEST_COS_KEY_ID",
            "TEST_COS_SECRET",
            &bucket,
            "gem/v1/app.zip",
            "GET",
            3600,
            "release.zip",
        )
        .unwrap();
        assert!(presigned.contains("q-sign-algorithm=sha1"));
        assert!(presigned.contains("response-content-disposition="));
    }

    #[test]
    fn verifies_batch_delete_xml_md5_and_xml_parsers() {
        assert_eq!(
            compute_content_md5_base64(b""),
            "1B2M2Y8AsgTpgAmY7PhCfg=="
        );
        assert_eq!(
            compute_content_md5_base64(b"hello"),
            "XUFAKrxLKna5cZ2REBfFkg=="
        );

        let keys = vec!["dir/a&b.txt".to_string(), "dir/<tag>.bin".to_string()];
        let delete_xml = build_batch_delete_xml(&keys);
        assert_eq!(
            delete_xml,
            "<Delete><Quiet>true</Quiet><Object><Key>dir/a&amp;b.txt</Key></Object><Object><Key>dir/&lt;tag&gt;.bin</Key></Object></Delete>"
        );
        assert_eq!(compute_content_md5_base64(delete_xml.as_bytes()).len(), 24);
        assert_eq!(
            crate::signing::unescape_xml("&amp;lt;tag&amp;gt;"),
            "&lt;tag&gt;"
        );
        assert_eq!(
            crate::signing::build_complete_multipart_xml(&[
                (1, "etag-1".to_string()),
                (2, "\"etag-2\"".to_string())
            ]),
            "<CompleteMultipartUpload><Part><PartNumber>1</PartNumber><ETag>&quot;etag-1&quot;</ETag></Part><Part><PartNumber>2</PartNumber><ETag>&quot;etag-2&quot;</ETag></Part></CompleteMultipartUpload>"
        );
        assert_eq!(
            guess_content_type("release/app.apk"),
            "application/vnd.android.package-archive"
        );
        assert_eq!(
            guess_content_type("config/manifest.json"),
            "application/json; charset=utf-8"
        );

        let cors_xml = build_cors_xml(&["https://console.example.com".to_string()]);
        let rules = parse_cors_rules_xml(&cors_xml);
        assert_eq!(rules.len(), 1);
        assert!(evaluate_cors_ready(&rules, "https://console.example.com"));
        assert!(!evaluate_cors_ready(&rules, "https://other.example.com"));

        let acl_xml = r#"<AccessControlPolicy><AccessControlList><Grant><Grantee><URI>http://cam.qcloud.com/groups/global/AllUsers</URI></Grantee><Permission>READ</Permission></Grant></AccessControlList></AccessControlPolicy>"#;
        assert_eq!(parse_acl_grants_xml(acl_xml), "public-read");

        let error_xml = r#"<Error><Code>SAZOperationNotSupportOnMAZBucket</Code><Message>MAZ required</Message></Error>"#;
        assert_eq!(
            parse_cos_error_xml(error_xml),
            (
                "SAZOperationNotSupportOnMAZBucket".to_string(),
                "MAZ required".to_string()
            )
        );
        assert_eq!(
            map_saz_to_maz_storage_class("STANDARD"),
            Some("MAZ_STANDARD")
        );
        assert_eq!(
            map_saz_to_maz_storage_class("STANDARD_IA"),
            Some("MAZ_STANDARD_IA")
        );
        assert_eq!(
            map_saz_to_maz_storage_class("INTELLIGENT_TIERING"),
            Some("MAZ_INTELLIGENT_TIERING")
        );
        assert_eq!(map_saz_to_maz_storage_class("ARCHIVE"), None);
    }

    #[test]
    fn verifies_remote_bucket_and_version_dto_fields() {
        let remote_xml = r#"<ListAllMyBucketsResult><Buckets><Bucket><Name>gem-cdn-1303022607</Name><Location>ap-shanghai</Location><CreationDate>2025-01-01T00:00:00Z</CreationDate></Bucket></Buckets></ListAllMyBucketsResult>"#;
        let parsed_buckets = parse_remote_buckets_xml(remote_xml, "ap-guangzhou");
        assert_eq!(parsed_buckets.len(), 1);
        assert_eq!(parsed_buckets[0]["bucket_name"], json!("gem-cdn-1303022607"));
        assert!(parsed_buckets[0].get("name").is_none());
        assert_eq!(parsed_buckets[0]["region"], json!("ap-shanghai"));
        assert_eq!(
            parsed_buckets[0]["creation_date"],
            json!("2025-01-01T00:00:00Z")
        );

        let versions_xml = r#"<ListVersionsResult><Version><Key>gem/v1.txt</Key><VersionId>ver-001</VersionId><IsLatest>true</IsLatest><LastModified>2025-02-01T10:00:00.000Z</LastModified><ETag>"abc123"</ETag><Size>512</Size><StorageClass>STANDARD</StorageClass></Version><Version><Key>gem/other.txt</Key><VersionId>ver-999</VersionId><IsLatest>true</IsLatest><Size>10</Size></Version></ListVersionsResult>"#;
        let versions = parse_object_versions_xml(versions_xml, "gem/v1.txt");
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0]["version_id"], json!("ver-001"));
        assert_eq!(versions[0]["is_latest"], json!(true));
        assert_eq!(versions[0]["size"], json!(512));
        assert_eq!(versions[0]["etag"], json!("abc123"));
        assert_eq!(versions[0]["storage_class"], json!("STANDARD"));
        assert!(versions[0]["mtime_ms"].as_i64().unwrap_or(0) > 0);
    }

    #[test]
    fn masks_secret_id_and_blocks_path_traversal() {
        assert_eq!(mask_secret_id("AKID1234567890ABCD"), "AKID12****ABCD");
        assert_eq!(mask_secret_id("short"), "*****");
        assert_eq!(
            build_cos_object_url("gem-cdn-1303022607", "ap-shanghai", "gem/v1/app.apk").unwrap(),
            "https://gem-cdn-1303022607.cos.ap-shanghai.myqcloud.com/gem/v1/app.apk"
        );
        assert!(build_cos_object_url("bucket", "ap-shanghai", "../etc/passwd").is_err());
        assert!(normalize_relative_path("a/\0evil", false).is_err());
    }

    #[test]
    fn verifies_auth_headers_percent_decoding_and_rbac_matrix() {
        let mut headers = HeaderMap::new();
        assert!(extract_required_user_id(&headers).is_err());
        assert!(verify_internal_token(&headers, "").is_err());
        assert!(verify_internal_token(&headers, "secret-token").is_err());

        headers.insert(
            "x-tasknexus-plugin-token",
            HeaderValue::from_static("wrong-token"),
        );
        assert!(verify_internal_token(&headers, "secret-token").is_err());
        headers.insert(
            "x-tasknexus-plugin-token",
            HeaderValue::from_static("secret-token"),
        );
        assert!(verify_internal_token(&headers, "secret-token").is_ok());

        headers.insert("x-tasknexus-user-id", HeaderValue::from_static("42"));
        headers.insert(
            "x-tasknexus-username",
            HeaderValue::from_static("%E6%9E%97%E7%BA%AF%E6%9D%B0"),
        );
        assert_eq!(extract_required_user_id(&headers).unwrap(), 42);
        assert_eq!(decode_caller_username(&headers), "林纯杰");

        let reporter = CallerContext {
            user_id: 10,
            username: "reporter".to_string(),
            platform_role: "REPORTER".to_string(),
            is_superuser: false,
        };
        let developer = CallerContext {
            user_id: 11,
            username: "developer".to_string(),
            platform_role: "DEVELOPER".to_string(),
            is_superuser: false,
        };
        let maintainer = CallerContext {
            user_id: 12,
            username: "maintainer".to_string(),
            platform_role: "MAINTAINER".to_string(),
            is_superuser: false,
        };
        let owner = CallerContext {
            user_id: 1,
            username: "owner".to_string(),
            platform_role: "OWNER".to_string(),
            is_superuser: false,
        };
        let empty_policy = PluginAccessPolicy::default();
        let empty_matrix = HashMap::new();

        assert!(evaluate_cos_permission(&reporter, None, PERMISSION_VIEW, &empty_policy, &empty_matrix).is_err());
        assert!(evaluate_cos_permission(&reporter, Some("REPORTER"), PERMISSION_VIEW, &empty_policy, &empty_matrix).is_ok());
        assert!(evaluate_cos_permission(&reporter, Some("REPORTER"), PERMISSION_WRITE, &empty_policy, &empty_matrix).is_err());
        assert!(evaluate_cos_permission(&developer, Some("DEVELOPER"), PERMISSION_WRITE, &empty_policy, &empty_matrix).is_ok());
        assert!(evaluate_cos_permission(&developer, Some("DEVELOPER"), PERMISSION_CDN_REFRESH, &empty_policy, &empty_matrix).is_ok());
        assert!(evaluate_cos_permission(&developer, Some("DEVELOPER"), PERMISSION_DELETE, &empty_policy, &empty_matrix).is_err());
        assert!(evaluate_cos_permission(&maintainer, Some("MAINTAINER"), PERMISSION_DELETE, &empty_policy, &empty_matrix).is_ok());
        assert!(evaluate_cos_permission(&maintainer, Some("MAINTAINER"), PERMISSION_MANAGE, &empty_policy, &empty_matrix).is_err());
        assert!(evaluate_cos_permission(&owner, None, PERMISSION_MANAGE, &empty_policy, &empty_matrix).is_ok());

        let mut action_permissions = HashMap::new();
        action_permissions.insert(
            PERMISSION_DELETE.to_string(),
            PluginActionRule {
                allowed_roles: HashSet::new(),
                allowed_user_ids: [11i64].into_iter().collect(),
            },
        );
        let override_policy = PluginAccessPolicy {
            allowed_roles: HashSet::new(),
            allowed_user_ids: HashSet::new(),
            action_permissions,
        };
        assert!(evaluate_cos_permission(&developer, Some("DEVELOPER"), PERMISSION_DELETE, &override_policy, &empty_matrix).is_ok());
        assert!(evaluate_cos_permission(&maintainer, Some("MAINTAINER"), PERMISSION_DELETE, &override_policy, &empty_matrix).is_err());

        let binding = parse_project_cos_binding(&json!({
            "default_bucket_id": 5,
            "default_prefix": "/gem/release/",
            "allowed_global_bucket_ids": [1, "2", 1],
            "default_cdn_refresh_enabled": false
        }));
        assert_eq!(binding.default_bucket_id, Some(5));
        assert_eq!(binding.default_prefix, "gem/release");
        assert_eq!(binding.allowed_global_bucket_ids, vec![1, 2]);
        assert!(!binding.default_cdn_refresh_enabled);
    }

    #[test]
    fn verifies_manifest_and_storage_service_methods() {
        let methods = supported_storage_service_methods();
        for required_method in [
            "list_buckets",
            "put_bytes",
            "put_file_path",
            "put_stream",
            "get_bytes",
            "open_stream",
            "head_object",
            "list_objects",
            "delete_object",
            "copy_object",
            "get_presigned_url",
            "get_public_url",
            "issue_sts_token",
            "purge_cdn",
            "read_text",
            "write_text",
            "upload_bytes",
            "download_bytes",
            "delete_prefix",
            "get_sts_credentials",
            "resolve_bucket",
            "presign",
            "cdn_refresh",
        ] {
            assert!(
                methods.contains(&required_method),
                "缺少跨插件服务方法：{required_method}"
            );
        }

        let manifest: Value = serde_json::from_str(include_str!("../plugin.json")).unwrap();
        assert_eq!(manifest["id"], json!("tencent_cos"));
        assert_eq!(manifest["permissions"].as_object().unwrap().len(), 5);
        assert_eq!(manifest["permission_groups"].as_array().unwrap().len(), 1);
        assert_eq!(manifest["components"].as_array().unwrap().len(), 5);
        assert_eq!(manifest["mcp_tools"].as_array().unwrap().len(), 7);
        assert_eq!(manifest["cleanup_providers"].as_array().unwrap().len(), 2);
        assert_eq!(manifest["services"], json!(["tencent_cos.storage"]));

        for tool in manifest["mcp_tools"].as_array().unwrap() {
            assert!(
                tool["input_schema"]["properties"].is_object(),
                "MCP 工具缺少 properties：{}",
                tool["name"]
            );
        }
        let write_tool = manifest["mcp_tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "cos_write_text")
            .unwrap();
        assert!(write_tool["input_schema"]["properties"].get("path").is_some());
        assert_eq!(
            write_tool["input_schema"]["required"],
            json!(["path", "content"])
        );
    }

    #[tokio::test]
    async fn verifies_router_fail_closed_auth_and_internal_token_enforcement() {
        let state = lazy_test_state("internal-test-token");
        let router = build_router(state);

        let health_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/_internal/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(health_response.status(), StatusCode::OK);

        let unauth_manifest = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/_internal/manifest")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth_manifest.status(), StatusCode::UNAUTHORIZED);

        let auth_manifest = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/_internal/manifest")
                    .header("x-tasknexus-plugin-token", "internal-test-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auth_manifest.status(), StatusCode::OK);

        let unauth_cleanup = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/_internal/cleanup/providers")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth_cleanup.status(), StatusCode::UNAUTHORIZED);

        let auth_cleanup = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/_internal/cleanup/providers")
                    .header("x-tasknexus-plugin-token", "internal-test-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auth_cleanup.status(), StatusCode::OK);

        let unauth_http = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/tencent-cos/buckets")
                    .header("x-tasknexus-plugin-token", "internal-test-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth_http.status(), StatusCode::UNAUTHORIZED);

        let unauth_mcp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/_internal/mcp/cos_list_buckets/call")
                    .header("x-tasknexus-plugin-token", "internal-test-token")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"arguments":{}}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth_mcp.status(), StatusCode::UNAUTHORIZED);

        let unknown_service_method = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/_internal/services/tencent_cos.storage/call")
                    .header("x-tasknexus-plugin-token", "internal-test-token")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"method":"unknown_method","payload":{}}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unknown_service_method.status(), StatusCode::NOT_FOUND);
    }
}
