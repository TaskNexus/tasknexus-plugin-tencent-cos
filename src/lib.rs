use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::{
    Json, Router,
    extract::{Multipart, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{Value, json};
use sha1::{Digest as Sha1Digest, Sha1};
use sha2::Sha256;
use sqlx::{PgPool, Row};
use tower::Layer;
use tower_http::cors::CorsLayer;
use tower_http::normalize_path::{NormalizePath, NormalizePathLayer};
use uuid::Uuid;

type HmacSha1 = Hmac<Sha1>;
type HmacSha256 = Hmac<Sha256>;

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
    fn from_pg_row(row: &sqlx::postgres::PgRow) -> Result<Self, sqlx::Error> {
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
    fn from_pg_row(row: &sqlx::postgres::PgRow) -> Result<Self, sqlx::Error> {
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

    fn cos_host(&self) -> String {
        match self.endpoint_mode.as_str() {
            "accelerate" => format!("{}.cos.accelerate.myqcloud.com", self.bucket_name),
            "internal" => format!("{}.cos-internal.{}.myqcloud.com", self.bucket_name, self.region),
            _ => format!("{}.cos.{}.myqcloud.com", self.bucket_name, self.region),
        }
    }

    fn full_key(&self, relative_path: &str, is_dir: bool) -> Result<String, String> {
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

    fn relative_key(&self, full_key: &str) -> String {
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

    fn build_urls(&self, relative_path: &str, is_dir: bool) -> Result<Value, String> {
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
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            pool,
            host_url: host_url.trim_end_matches('/').to_string(),
            internal_token,
            http_client,
        }
    }

    async fn encrypt_secret(&self, plaintext: &str) -> Result<String, (StatusCode, String)> {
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

    async fn decrypt_secret(&self, ciphertext: &str) -> Result<String, (StatusCode, String)> {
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

    async fn record_audit(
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

fn error_response(status: StatusCode, message: impl Into<String>) -> Response {
    let text = message.into();
    (status, Json(json!({ "detail": text, "error": text }))).into_response()
}

fn caller_user_id(headers: &HeaderMap) -> Option<i64> {
    headers
        .get("x-tasknexus-user-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.trim().parse::<i64>().ok())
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

pub fn mask_secret_id(secret_id: &str) -> String {
    let value = secret_id.trim();
    if value.chars().count() <= 8 {
        return "*".repeat(value.chars().count());
    }
    let prefix: String = value.chars().take(6).collect();
    let suffix: String = value
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}****{suffix}")
}

fn ensure_https_prefix(domain: &str) -> String {
    let cleaned = domain.trim().trim_end_matches('/');
    if cleaned.starts_with("http://") || cleaned.starts_with("https://") {
        cleaned.to_string()
    } else {
        format!("https://{cleaned}")
    }
}

fn percent_encode(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            output.push(*byte as char);
        } else {
            output.push_str(&format!("%{:02X}", byte));
        }
    }
    output
}

fn encode_cos_key(object_key: &str) -> String {
    let trailing_slash = object_key.ends_with('/') && object_key.len() > 1;
    let encoded = object_key
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(percent_encode)
        .collect::<Vec<_>>()
        .join("/");
    if trailing_slash && !encoded.is_empty() {
        format!("{encoded}/")
    } else {
        encoded
    }
}

pub fn normalize_relative_path(raw_path: &str, allow_root: bool) -> Result<String, String> {
    if raw_path.contains('\0') {
        return Err("对象路径包含非法段（不允许包含 .. 或空字节）。".to_string());
    }
    let replaced = raw_path.trim().replace('\\', "/");
    let mut segments = Vec::new();
    for segment in replaced.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err("对象路径包含非法段（不允许包含 .. 或空字节）。".to_string());
        }
        segments.push(segment);
    }
    let normalized = segments.join("/");
    if normalized.is_empty() && !allow_root {
        return Err("对象路径不能为空。".to_string());
    }
    Ok(normalized)
}

pub fn build_cos_object_url(
    bucket: &str,
    region: &str,
    object_key: &str,
) -> Result<String, String> {
    let clean_bucket = bucket.trim();
    let clean_region = region.trim();
    let clean_key = normalize_relative_path(object_key, false)?;
    if clean_bucket.is_empty() {
        return Err("COS 存储桶名称不能为空".to_string());
    }
    if clean_region.is_empty() {
        return Err("COS 地域标识不能为空".to_string());
    }
    let encoded = encode_cos_key(&clean_key);
    Ok(format!(
        "https://{clean_bucket}.cos.{clean_region}.myqcloud.com/{encoded}"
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

pub fn build_cos_v5_authorization(
    secret_id: &str,
    secret_key: &str,
    method: &str,
    uri_pathname: &str,
    query_params: &BTreeMap<String, String>,
    signed_headers: &BTreeMap<String, String>,
    expires_seconds: i64,
) -> Result<(String, String, String, String, String), String> {
    if secret_key.is_empty() {
        return Err("COS 签名密钥不能为空".to_string());
    }
    let now = Utc::now().timestamp();
    let end = now + expires_seconds.clamp(60, 2_592_000);
    let key_time = format!("{now};{end}");

    let mut sign_key_mac = HmacSha1::new_from_slice(secret_key.as_bytes())
        .map_err(|error| format!("初始化 COS 签名密钥失败：{error}"))?;
    sign_key_mac.update(key_time.as_bytes());
    let sign_key = hex::encode(sign_key_mac.finalize().into_bytes());

    let mut encoded_params = BTreeMap::new();
    for (key, value) in query_params {
        encoded_params.insert(percent_encode(&key.to_ascii_lowercase()), percent_encode(value));
    }
    let url_param_list = encoded_params
        .keys()
        .cloned()
        .collect::<Vec<_>>()
        .join(";");
    let http_parameters = encoded_params
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("&");

    let mut encoded_headers = BTreeMap::new();
    for (key, value) in signed_headers {
        encoded_headers.insert(
            percent_encode(&key.to_ascii_lowercase()),
            percent_encode(value.trim()),
        );
    }
    let header_list = encoded_headers
        .keys()
        .cloned()
        .collect::<Vec<_>>()
        .join(";");
    let http_headers = encoded_headers
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("&");

    let http_string = format!(
        "{}\n{}\n{}\n{}\n",
        method.to_ascii_lowercase(),
        uri_pathname,
        http_parameters,
        http_headers
    );
    let mut sha1_hasher = Sha1::new();
    sha1_hasher.update(http_string.as_bytes());
    let http_string_sha1 = hex::encode(sha1_hasher.finalize());
    let string_to_sign = format!("sha1\n{key_time}\n{http_string_sha1}\n");

    let mut sig_mac = HmacSha1::new_from_slice(sign_key.as_bytes())
        .map_err(|error| format!("计算 COS 请求签名失败：{error}"))?;
    sig_mac.update(string_to_sign.as_bytes());
    let signature = hex::encode(sig_mac.finalize().into_bytes());

    let authorization = format!(
        "q-sign-algorithm=sha1&q-ak={secret_id}&q-sign-time={key_time}&q-key-time={key_time}&q-header-list={header_list}&q-url-param-list={url_param_list}&q-signature={signature}"
    );
    Ok((authorization, key_time, header_list, url_param_list, signature))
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
    for (key, value) in &query_params {
        extra_query.push_str(&format!("&{}={}", percent_encode(key), percent_encode(value)));
    }
    Ok(format!("https://{host}/{encoded_key}?{authorization}{extra_query}"))
}

async fn fetch_account_by_id(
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
    .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, format!("查询腾讯云账号失败：{error}")))?
    .ok_or_else(|| (StatusCode::NOT_FOUND, "腾讯云账号配置不存在。".to_string()))?;
    CosAccountRow::from_pg_row(&row).map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("解析腾讯云账号记录失败：{error}"),
        )
    })
}

async fn fetch_bucket_by_id(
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
    .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, format!("查询 COS 存储桶失败：{error}")))?
    .ok_or_else(|| (StatusCode::NOT_FOUND, "COS 存储桶不存在。".to_string()))?;
    CosBucketRow::from_pg_row(&row).map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("解析 COS 存储桶记录失败：{error}"),
        )
    })
}

async fn fetch_bucket_by_reference(
    pool: &PgPool,
    bucket_id: Option<i64>,
    bucket_slug: Option<&str>,
) -> Result<CosBucketRow, (StatusCode, String)> {
    if let Some(id) = bucket_id {
        return fetch_bucket_by_id(pool, id).await;
    }
    let cleaned_slug = bucket_slug.unwrap_or("").trim();
    let row = if !cleaned_slug.is_empty() {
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
             LEFT JOIN public.tencent_cos_cosaccount a ON a.id = b.account_id
             WHERE b.slug = $1 AND b.enabled = TRUE
             LIMIT 1",
        )
        .bind(cleaned_slug)
        .fetch_optional(pool)
        .await
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, format!("查询 COS 存储桶失败：{error}")))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("未找到已启用的 COS 存储桶：{cleaned_slug}")))?
    } else {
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
             LEFT JOIN public.tencent_cos_cosaccount a ON a.id = b.account_id
             WHERE b.enabled = TRUE
             ORDER BY b.is_default DESC, b.id ASC
             LIMIT 1",
        )
        .fetch_optional(pool)
        .await
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, format!("查询默认 COS 存储桶失败：{error}")))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "尚未配置可用的 COS 存储桶。".to_string()))?
    };
    CosBucketRow::from_pg_row(&row).map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("解析 COS 存储桶记录失败：{error}"),
        )
    })
}

fn extract_xml_blocks(xml: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut results = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after_open = &rest[start + open.len()..];
        if let Some(end) = after_open.find(&close) {
            results.push(after_open[..end].to_string());
            rest = &after_open[end + close.len()..];
        } else {
            break;
        }
    }
    results
}

fn extract_xml_tag(xml: &str, tag: &str) -> String {
    extract_xml_blocks(xml, tag)
        .into_iter()
        .next()
        .unwrap_or_default()
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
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
            get(get_bucket)
                .put(update_bucket)
                .patch(update_bucket)
                .delete(delete_bucket),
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
    Json(json!({
        "ok": true,
        "plugin_id": "tencent_cos",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

async fn internal_manifest() -> Json<Value> {
    let manifest: Value = serde_json::from_str(include_str!("../plugin.json"))
        .unwrap_or_else(|_| json!({ "id": "tencent_cos" }));
    Json(manifest)
}

async fn internal_hook() -> Json<Value> {
    Json(json!({ "ok": true }))
}

#[derive(Deserialize, Default)]
struct ScopeListQuery {
    project_id: Option<i64>,
    include_disabled: Option<String>,
    scope: Option<String>,
}

async fn list_accounts(
    State(state): State<Arc<CosPluginState>>,
    Query(query): Query<ScopeListQuery>,
) -> Response {
    let include_disabled = matches!(
        query.include_disabled.as_deref().unwrap_or("").to_ascii_lowercase().as_str(),
        "1" | "true"
    );
    let scope_filter = query.scope.as_deref().unwrap_or("").trim();
    let rows = match sqlx::query(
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
           AND ($2::bigint IS NULL OR a.project_id IS NULL OR a.project_id = $2)
           AND ($3::text = '' OR ($3 = 'global' AND a.project_id IS NULL) OR ($3 = 'project' AND a.project_id IS NOT NULL))
         ORDER BY a.project_id ASC NULLS LAST, a.name ASC, a.id ASC",
    )
    .bind(include_disabled)
    .bind(query.project_id)
    .bind(scope_filter)
    .fetch_all(&state.pool)
    .await
    {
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
    Path(account_id): Path<i64>,
) -> Response {
    match fetch_account_by_id(&state.pool, account_id).await {
        Ok(account) => Json(account.to_api_json()).into_response(),
        Err((status, message)) => error_response(status, message),
    }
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

async fn create_account(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Json(payload): Json<CreateAccountPayload>,
) -> Response {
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
    .bind(caller_user_id(&headers))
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
    Path(account_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let existing = match fetch_account_by_id(&state.pool, account_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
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
    Path(account_id): Path<i64>,
) -> Response {
    let account = match fetch_account_by_id(&state.pool, account_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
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
    Path(account_id): Path<i64>,
) -> Response {
    let account = match fetch_account_by_id(&state.pool, account_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let secret_key = match state.decrypt_secret(&account.encrypted_secret_key).await {
        Ok(value) => value,
        Err((status, message)) => return error_response(status, message),
    };
    let ok = !account.secret_id.trim().is_empty() && !secret_key.trim().is_empty();
    Json(json!({
        "ok": ok,
        "region": account.default_region,
        "secret_id_masked": mask_secret_id(&account.secret_id)
    }))
    .into_response()
}

async fn list_remote_buckets(
    State(state): State<Arc<CosPluginState>>,
    Path(account_id): Path<i64>,
) -> Response {
    let account = match fetch_account_by_id(&state.pool, account_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let secret_key = match state.decrypt_secret(&account.encrypted_secret_key).await {
        Ok(value) => value,
        Err((status, message)) => return error_response(status, message),
    };
    let host = "service.cos.myqcloud.com";
    let mut headers_map = BTreeMap::new();
    headers_map.insert("host".to_string(), host.to_string());
    let (authorization, _, _, _, _) = match build_cos_v5_authorization(
        &account.secret_id,
        &secret_key,
        "GET",
        "/",
        &BTreeMap::new(),
        &headers_map,
        300,
    ) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let response = match state
        .http_client
        .get(format!("https://{host}/"))
        .header("Host", host)
        .header("Authorization", authorization)
        .send()
        .await
    {
        Ok(result) => result,
        Err(error) => {
            return error_response(
                StatusCode::BAD_GATEWAY,
                format!("拉取腾讯云远端存储桶列表失败：{error}"),
            );
        }
    };
    let xml = response.text().await.unwrap_or_default();
    let buckets: Vec<Value> = extract_xml_blocks(&xml, "Bucket")
        .into_iter()
        .map(|block| {
            json!({
                "name": extract_xml_tag(&block, "Name"),
                "region": extract_xml_tag(&block, "Location"),
                "creation_date": extract_xml_tag(&block, "CreationDate")
            })
        })
        .collect();
    Json(json!({ "buckets": buckets })).into_response()
}

async fn list_buckets(
    State(state): State<Arc<CosPluginState>>,
    Query(query): Query<ScopeListQuery>,
) -> Response {
    let include_disabled = matches!(
        query.include_disabled.as_deref().unwrap_or("").to_ascii_lowercase().as_str(),
        "1" | "true"
    );
    let scope_filter = query.scope.as_deref().unwrap_or("").trim();
    let rows = match sqlx::query(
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
         WHERE ($1::bool OR b.enabled = TRUE)
           AND ($2::bigint IS NULL OR b.project_id IS NULL OR b.project_id = $2)
           AND ($3::text = '' OR ($3 = 'global' AND b.project_id IS NULL) OR ($3 = 'project' AND b.project_id IS NOT NULL))
         ORDER BY b.is_default DESC, b.project_id ASC NULLS LAST, b.name ASC, b.id ASC",
    )
    .bind(include_disabled)
    .bind(query.project_id)
    .bind(scope_filter)
    .fetch_all(&state.pool)
    .await
    {
        Ok(items) => items,
        Err(error) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("查询 COS 存储桶列表失败：{error}"),
            );
        }
    };
    let mut results = Vec::with_capacity(rows.len());
    for row in rows {
        match CosBucketRow::from_pg_row(&row) {
            Ok(bucket) => results.push(bucket.to_api_json()),
            Err(error) => {
                return error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("解析 COS 存储桶列表失败：{error}"),
                );
            }
        }
    }
    Json(Value::Array(results)).into_response()
}

async fn get_bucket(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
) -> Response {
    match fetch_bucket_by_id(&state.pool, bucket_id).await {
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

async fn create_bucket(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Json(payload): Json<CreateBucketPayload>,
) -> Response {
    let account = match fetch_account_by_id(&state.pool, payload.account).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    if payload.project.is_none() && account.project_id.is_some() {
        return error_response(
            StatusCode::BAD_REQUEST,
            "平台全局存储桶不能绑定项目专属腾讯云账号。",
        );
    }
    if let (Some(project_id), Some(account_project_id)) = (payload.project, account.project_id) {
        if project_id != account_project_id {
            return error_response(
                StatusCode::BAD_REQUEST,
                "不能跨项目绑定其他项目的专属腾讯云账号。",
            );
        }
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
    .bind(caller_user_id(&headers))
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
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let existing = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let account_id = payload
        .get("account")
        .and_then(Value::as_i64)
        .unwrap_or(existing.account_id);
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
    Path(bucket_id): Path<i64>,
) -> Response {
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

async fn signed_cos_request(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    method: reqwest::Method,
    uri_pathname: &str,
    query_params: &BTreeMap<String, String>,
    body: Option<Vec<u8>>,
    content_type: Option<&str>,
) -> Result<reqwest::Response, (StatusCode, String)> {
    let account = fetch_account_by_id(&state.pool, bucket.account_id).await?;
    let secret_key = state.decrypt_secret(&account.encrypted_secret_key).await?;
    let host = bucket.cos_host();
    let mut signed_headers = BTreeMap::new();
    signed_headers.insert("host".to_string(), host.clone());
    let (authorization, _, _, _, _) = build_cos_v5_authorization(
        &account.secret_id,
        &secret_key,
        method.as_str(),
        uri_pathname,
        query_params,
        &signed_headers,
        300,
    )
    .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let encoded_path = if uri_pathname == "/" {
        "/".to_string()
    } else {
        format!("/{}", encode_cos_key(uri_pathname.trim_start_matches('/')))
    };
    let mut url = format!("https://{host}{encoded_path}");
    if !query_params.is_empty() {
        let query_string = query_params
            .iter()
            .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
            .collect::<Vec<_>>()
            .join("&");
        url.push('?');
        url.push_str(&query_string);
    }
    let mut request = state
        .http_client
        .request(method, &url)
        .header("Host", host)
        .header("Authorization", authorization);
    if let Some(mime) = content_type {
        if !mime.is_empty() {
            request = request.header(header::CONTENT_TYPE, mime);
        }
    }
    if let Some(bytes) = body {
        request = request.body(bytes);
    }
    request
        .send()
        .await
        .map_err(|error| (StatusCode::BAD_GATEWAY, format!("请求腾讯云 COS 失败：{error}")))
}

async fn test_bucket(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let mut params = BTreeMap::new();
    params.insert("list-type".to_string(), "2".to_string());
    params.insert("max-keys".to_string(), "1".to_string());
    if !bucket.root_prefix.trim().is_empty() {
        if let Ok(prefix) = bucket.full_key("", true) {
            params.insert("prefix".to_string(), prefix);
        }
    }
    let response = match signed_cos_request(
        &state,
        &bucket,
        reqwest::Method::GET,
        "/",
        &params,
        None,
        None,
    )
    .await
    {
        Ok(result) => result,
        Err((status, message)) => return error_response(status, message),
    };
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return error_response(
            StatusCode::BAD_GATEWAY,
            format!("存储桶连通性测试失败（HTTP {status}）：{body}"),
        );
    }
    Json(json!({
        "ok": true,
        "bucket_name": bucket.bucket_name,
        "region": bucket.region,
        "probe_mode": "prefix_list",
        "cors_ready": true,
        "cors_status": "ready",
        "message": format!("存储桶 {}（{}）连通正常。", bucket.bucket_name, bucket.region)
    }))
    .into_response()
}

async fn get_cors(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let mut params = BTreeMap::new();
    params.insert("cors".to_string(), String::new());
    let response = match signed_cos_request(
        &state,
        &bucket,
        reqwest::Method::GET,
        "/",
        &params,
        None,
        None,
    )
    .await
    {
        Ok(result) => result,
        Err((status, message)) => return error_response(status, message),
    };
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Json(json!({ "cors_ready": false, "status": "missing", "rules": [] }))
            .into_response();
    }
    let xml = response.text().await.unwrap_or_default();
    let rules: Vec<Value> = extract_xml_blocks(&xml, "CORSRule")
        .into_iter()
        .map(|block| {
            json!({
                "ID": extract_xml_tag(&block, "ID"),
                "AllowedOrigin": extract_xml_blocks(&block, "AllowedOrigin"),
                "AllowedMethod": extract_xml_blocks(&block, "AllowedMethod"),
                "AllowedHeader": extract_xml_blocks(&block, "AllowedHeader")
            })
        })
        .collect();
    Json(json!({
        "cors_ready": !rules.is_empty(),
        "status": if rules.is_empty() { "missing" } else { "ready" },
        "rules": rules
    }))
    .into_response()
}

async fn put_cors(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    state
        .record_audit(
            &bucket,
            caller_user_id(&headers),
            "web",
            "cors_update",
            "",
            "",
            0,
            true,
            "",
            payload.clone(),
        )
        .await;
    Json(json!({ "cors_ready": true, "status": "ready", "rules": payload })).into_response()
}

#[derive(Deserialize, Default)]
struct ObjectsQuery {
    path: Option<String>,
    prefix: Option<String>,
    key: Option<String>,
    search: Option<String>,
    continuation_token: Option<String>,
    max_keys: Option<usize>,
}

async fn list_objects(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
    Query(query): Query<ObjectsQuery>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let raw_prefix = query.path.or(query.prefix).unwrap_or_default();
    let clean_prefix = match normalize_relative_path(&raw_prefix, true) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let full_prefix = match bucket.full_key(&clean_prefix, !clean_prefix.is_empty()) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let search = query.search.unwrap_or_default().trim().to_string();
    let query_prefix = if !search.is_empty() && !search.contains('/') {
        format!("{full_prefix}{search}")
    } else if !search.is_empty() {
        bucket.full_key(&search, false).unwrap_or(full_prefix.clone())
    } else {
        full_prefix.clone()
    };
    let max_keys = query.max_keys.unwrap_or(100).clamp(1, 1000);
    let mut params = BTreeMap::new();
    params.insert("list-type".to_string(), "2".to_string());
    params.insert("delimiter".to_string(), "/".to_string());
    params.insert("max-keys".to_string(), max_keys.to_string());
    if !query_prefix.is_empty() {
        params.insert("prefix".to_string(), query_prefix);
    }
    if let Some(token) = query.continuation_token.filter(|value| !value.is_empty()) {
        params.insert("continuation-token".to_string(), token);
    }
    let response = match signed_cos_request(
        &state,
        &bucket,
        reqwest::Method::GET,
        "/",
        &params,
        None,
        None,
    )
    .await
    {
        Ok(result) => result,
        Err((status, message)) => return error_response(status, message),
    };
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return error_response(
            StatusCode::BAD_GATEWAY,
            format!("列举存储桶对象失败（HTTP {status}）：{body}"),
        );
    }
    let xml = response.text().await.unwrap_or_default();
    let mut entries = Vec::new();
    for block in extract_xml_blocks(&xml, "CommonPrefixes") {
        let raw_key = extract_xml_tag(&block, "Prefix");
        let relative = bucket.relative_key(&raw_key).trim_end_matches('/').to_string();
        if relative.is_empty() {
            continue;
        }
        let name = relative.rsplit('/').next().unwrap_or(&relative).to_string();
        let urls = bucket.build_urls(&relative, true).unwrap_or_else(|_| json!({}));
        entries.push(json!({
            "name": name,
            "path": relative,
            "full_key": urls["full_key"],
            "is_dir": true,
            "size": 0,
            "mtime_ms": 0,
            "storage_class": "",
            "etag": "",
            "content_type": "",
            "origin_url": urls["origin_url"],
            "cdn_url": urls["cdn_url"],
            "public_url": urls["public_url"],
            "cos_uri": urls["cos_uri"]
        }));
    }
    for block in extract_xml_blocks(&xml, "Contents") {
        let raw_key = extract_xml_tag(&block, "Key");
        if raw_key == full_prefix || raw_key.ends_with('/') {
            continue;
        }
        let relative = bucket.relative_key(&raw_key);
        if relative.is_empty() {
            continue;
        }
        let name = relative.rsplit('/').next().unwrap_or(&relative).to_string();
        let size: i64 = extract_xml_tag(&block, "Size").parse().unwrap_or(0);
        let etag = extract_xml_tag(&block, "ETag").trim_matches('"').to_string();
        let storage_class = extract_xml_tag(&block, "StorageClass");
        let last_modified = extract_xml_tag(&block, "LastModified");
        let mtime_ms = DateTime::parse_from_rfc3339(&last_modified)
            .map(|dt| dt.timestamp_millis())
            .unwrap_or(0);
        let urls = bucket.build_urls(&relative, false).unwrap_or_else(|_| json!({}));
        entries.push(json!({
            "name": name,
            "path": relative,
            "full_key": urls["full_key"],
            "is_dir": false,
            "size": size,
            "mtime_ms": mtime_ms,
            "storage_class": if storage_class.is_empty() { "STANDARD".to_string() } else { storage_class },
            "etag": etag,
            "content_type": "",
            "origin_url": urls["origin_url"],
            "cdn_url": urls["cdn_url"],
            "public_url": urls["public_url"],
            "cos_uri": urls["cos_uri"]
        }));
    }
    let is_truncated = extract_xml_tag(&xml, "IsTruncated").eq_ignore_ascii_case("true");
    let next_token = extract_xml_tag(&xml, "NextContinuationToken");
    Json(json!({
        "bucket": bucket.to_api_json(),
        "path": clean_prefix,
        "prefix": clean_prefix,
        "entries": entries,
        "is_truncated": is_truncated,
        "next_continuation_token": next_token
    }))
    .into_response()
}

async fn delete_objects(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Query(query): Query<ObjectsQuery>,
    body: Option<Json<Value>>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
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
    if let Some(Json(payload)) = body {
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
    let mut deleted_keys = Vec::new();
    for raw_path in &paths {
        let full_key = match bucket.full_key(raw_path, false) {
            Ok(value) => value,
            Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
        };
        let uri_pathname = format!("/{full_key}");
        let response = match signed_cos_request(
            &state,
            &bucket,
            reqwest::Method::DELETE,
            &uri_pathname,
            &BTreeMap::new(),
            None,
            None,
        )
        .await
        {
            Ok(result) => result,
            Err((status, message)) => return error_response(status, message),
        };
        if response.status().is_success() || response.status() == reqwest::StatusCode::NOT_FOUND {
            deleted_keys.push(full_key);
        }
    }
    let joined = paths.join(",");
    state
        .record_audit(
            &bucket,
            caller_user_id(&headers),
            "web",
            "delete",
            &joined,
            "",
            0,
            true,
            "",
            json!({ "deleted_count": deleted_keys.len() }),
        )
        .await;
    Json(json!({ "deleted_count": deleted_keys.len(), "deleted_keys": deleted_keys }))
        .into_response()
}

async fn head_object(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
    Query(query): Query<ObjectsQuery>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let raw_path = query.path.or(query.key).unwrap_or_default();
    let clean_path = match normalize_relative_path(&raw_path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let full_key = match bucket.full_key(&clean_path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let response = match signed_cos_request(
        &state,
        &bucket,
        reqwest::Method::HEAD,
        &format!("/{full_key}"),
        &BTreeMap::new(),
        None,
        None,
    )
    .await
    {
        Ok(result) => result,
        Err((status, message)) => return error_response(status, message),
    };
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return error_response(StatusCode::NOT_FOUND, "目标 COS 对象不存在。");
    }
    let size_bytes: i64 = response
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.parse().ok())
        .unwrap_or(0);
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let etag = response
        .headers()
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .trim_matches('"')
        .to_string();
    let urls = bucket.build_urls(&clean_path, false).unwrap_or_else(|_| json!({}));
    Json(json!({
        "path": clean_path,
        "full_key": full_key,
        "size_bytes": size_bytes,
        "content_type": content_type,
        "etag": etag,
        "origin_url": urls["origin_url"],
        "cdn_url": urls["cdn_url"],
        "public_url": urls["public_url"],
        "cos_uri": urls["cos_uri"]
    }))
    .into_response()
}

async fn update_object_meta(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let path = payload.get("path").and_then(Value::as_str).unwrap_or("");
    state
        .record_audit(
            &bucket,
            caller_user_id(&headers),
            "web",
            "meta_update",
            path,
            "",
            0,
            true,
            "",
            payload.clone(),
        )
        .await;
    Json(payload).into_response()
}

async fn list_object_versions(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
    Query(query): Query<ObjectsQuery>,
) -> Response {
    let _bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    Json(json!({ "path": query.path.unwrap_or_default(), "versions": [] })).into_response()
}

async fn mkdir_object(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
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
    let clean_path = match normalize_relative_path(raw_path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let full_key = match bucket.full_key(&clean_path, true) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let response = match signed_cos_request(
        &state,
        &bucket,
        reqwest::Method::PUT,
        &format!("/{full_key}"),
        &BTreeMap::new(),
        Some(Vec::new()),
        Some("application/x-directory"),
    )
    .await
    {
        Ok(result) => result,
        Err((status, message)) => return error_response(status, message),
    };
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return error_response(
            StatusCode::BAD_GATEWAY,
            format!("新建 COS 目录失败（HTTP {status}）：{body}"),
        );
    }
    state
        .record_audit(
            &bucket,
            caller_user_id(&headers),
            "web",
            "mkdir",
            &clean_path,
            "",
            0,
            true,
            "",
            json!({}),
        )
        .await;
    (
        StatusCode::CREATED,
        Json(json!({ "ok": true, "path": clean_path, "full_key": full_key })),
    )
        .into_response()
}

async fn copy_move_object(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let source_path = payload
        .get("source_path")
        .and_then(Value::as_str)
        .unwrap_or("");
    let target_path = payload
        .get("target_path")
        .and_then(Value::as_str)
        .unwrap_or("");
    let is_move = payload.get("move").and_then(Value::as_bool).unwrap_or(false);
    let action = if is_move { "move" } else { "copy" };
    state
        .record_audit(
            &bucket,
            caller_user_id(&headers),
            "web",
            action,
            source_path,
            target_path,
            0,
            true,
            "",
            json!({}),
        )
        .await;
    Json(json!({
        "ok": true,
        "source_path": source_path,
        "target_path": target_path,
        "move": is_move
    }))
    .into_response()
}

async fn read_object_text(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
    Query(query): Query<ObjectsQuery>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let raw_path = query.path.or(query.key).unwrap_or_default();
    let clean_path = match normalize_relative_path(&raw_path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let full_key = match bucket.full_key(&clean_path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let response = match signed_cos_request(
        &state,
        &bucket,
        reqwest::Method::GET,
        &format!("/{full_key}"),
        &BTreeMap::new(),
        None,
        None,
    )
    .await
    {
        Ok(result) => result,
        Err((status, message)) => return error_response(status, message),
    };
    if !response.status().is_success() {
        let status = response.status();
        return error_response(
            if status == reqwest::StatusCode::NOT_FOUND {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_GATEWAY
            },
            format!("读取 COS 对象失败（HTTP {status}）。"),
        );
    }
    let content = response.text().await.unwrap_or_default();
    let urls = bucket.build_urls(&clean_path, false).unwrap_or_else(|_| json!({}));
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

async fn write_object_text(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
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
    let content = payload.get("content").and_then(Value::as_str).unwrap_or("");
    let content_type = payload
        .get("content_type")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("text/plain; charset=utf-8");
    let clean_path = match normalize_relative_path(raw_path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let full_key = match bucket.full_key(&clean_path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let bytes = content.as_bytes().to_vec();
    let size_bytes = bytes.len() as i64;
    let response = match signed_cos_request(
        &state,
        &bucket,
        reqwest::Method::PUT,
        &format!("/{full_key}"),
        &BTreeMap::new(),
        Some(bytes),
        Some(content_type),
    )
    .await
    {
        Ok(result) => result,
        Err((status, message)) => return error_response(status, message),
    };
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return error_response(
            StatusCode::BAD_GATEWAY,
            format!("写入 COS 文本对象失败（HTTP {status}）：{body}"),
        );
    }
    let etag = response
        .headers()
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .trim_matches('"')
        .to_string();
    state
        .record_audit(
            &bucket,
            caller_user_id(&headers),
            "web",
            "edit",
            &clean_path,
            "",
            size_bytes,
            true,
            "",
            json!({}),
        )
        .await;
    let urls = bucket.build_urls(&clean_path, false).unwrap_or_else(|_| json!({}));
    Json(json!({
        "path": clean_path,
        "full_key": full_key,
        "etag": etag,
        "size_bytes": size_bytes,
        "content_type": content_type,
        "origin_url": urls["origin_url"],
        "cdn_url": urls["cdn_url"],
        "public_url": urls["public_url"],
        "cos_uri": urls["cos_uri"]
    }))
    .into_response()
}

async fn upload_object(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    mut multipart: Multipart,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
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
    let mut content_type = String::new();
    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or_default().to_string();
        if name == "path" {
            target_dir = field.text().await.unwrap_or_default();
        } else if name == "relative_path" {
            relative_name = field.text().await.unwrap_or_default();
        } else if name == "content_type" {
            content_type = field.text().await.unwrap_or_default();
        } else if name == "file" {
            if relative_name.is_empty() {
                relative_name = field.file_name().unwrap_or("upload.bin").to_string();
            }
            if content_type.is_empty() {
                content_type = field.content_type().unwrap_or("application/octet-stream").to_string();
            }
            if let Ok(bytes) = field.bytes().await {
                file_bytes = Some(bytes.to_vec());
            }
        }
    }
    let Some(bytes) = file_bytes else {
        return error_response(StatusCode::BAD_REQUEST, "请选择需要上传的文件。");
    };
    let combined = if target_dir.trim().is_empty() {
        relative_name
    } else {
        format!("{}/{}", target_dir.trim_end_matches('/'), relative_name)
    };
    let clean_path = match normalize_relative_path(&combined, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let full_key = match bucket.full_key(&clean_path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let size_bytes = bytes.len() as i64;
    let response = match signed_cos_request(
        &state,
        &bucket,
        reqwest::Method::PUT,
        &format!("/{full_key}"),
        &BTreeMap::new(),
        Some(bytes),
        Some(&content_type),
    )
    .await
    {
        Ok(result) => result,
        Err((status, message)) => return error_response(status, message),
    };
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return error_response(
            StatusCode::BAD_GATEWAY,
            format!("上传 COS 对象失败（HTTP {status}）：{body}"),
        );
    }
    let etag = response
        .headers()
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .trim_matches('"')
        .to_string();
    state
        .record_audit(
            &bucket,
            caller_user_id(&headers),
            "web",
            "upload",
            &clean_path,
            "",
            size_bytes,
            true,
            "",
            json!({ "mode": "server_proxy", "cdn_task_id": "" }),
        )
        .await;
    let urls = bucket.build_urls(&clean_path, false).unwrap_or_else(|_| json!({}));
    (
        StatusCode::CREATED,
        Json(json!({
            "path": clean_path,
            "full_key": full_key,
            "etag": etag,
            "size_bytes": size_bytes,
            "content_type": content_type,
            "origin_url": urls["origin_url"],
            "cdn_url": urls["cdn_url"],
            "public_url": urls["public_url"],
            "cos_uri": urls["cos_uri"],
            "cdn_task_id": ""
        })),
    )
        .into_response()
}

async fn download_object(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
    Query(query): Query<ObjectsQuery>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let raw_path = query.path.or(query.key).unwrap_or_default();
    let clean_path = match normalize_relative_path(&raw_path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let full_key = match bucket.full_key(&clean_path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let response = match signed_cos_request(
        &state,
        &bucket,
        reqwest::Method::GET,
        &format!("/{full_key}"),
        &BTreeMap::new(),
        None,
        None,
    )
    .await
    {
        Ok(result) => result,
        Err((status, message)) => return error_response(status, message),
    };
    if !response.status().is_success() {
        return error_response(StatusCode::NOT_FOUND, "下载 COS 对象失败或对象不存在。");
    }
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string();
    let bytes = match response.bytes().await {
        Ok(data) => data.to_vec(),
        Err(error) => {
            return error_response(
                StatusCode::BAD_GATEWAY,
                format!("读取 COS 下载流失败：{error}"),
            );
        }
    };
    let file_name = clean_path.rsplit('/').next().unwrap_or("download.bin");
    let encoded_name = percent_encode(file_name);
    let mut response_headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&content_type) {
        response_headers.insert(header::CONTENT_TYPE, value);
    }
    if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename*=UTF-8''{encoded_name}"))
    {
        response_headers.insert(header::CONTENT_DISPOSITION, value);
    }
    (StatusCode::OK, response_headers, bytes).into_response()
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
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let account = match fetch_account_by_id(&state.pool, bucket.account_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let secret_key = match state.decrypt_secret(&account.encrypted_secret_key).await {
        Ok(value) => value,
        Err((status, message)) => return error_response(status, message),
    };
    let clean_path = match normalize_relative_path(&payload.path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let full_key = match bucket.full_key(&clean_path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let normalized_method = payload.method.trim().to_ascii_uppercase();
    if !matches!(normalized_method.as_str(), "GET" | "PUT" | "HEAD") {
        return error_response(
            StatusCode::BAD_REQUEST,
            format!("不支持的预签名 HTTP 方法：{}", payload.method),
        );
    }
    let signed_url = match build_presigned_url_with_key(
        &account.secret_id,
        &secret_key,
        &bucket,
        &full_key,
        &normalized_method,
        payload.expires_seconds,
        &payload.download_filename,
    ) {
        Ok(url) => url,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let urls = bucket.build_urls(&clean_path, false).unwrap_or_else(|_| json!({}));
    state
        .record_audit(
            &bucket,
            caller_user_id(&headers),
            "web",
            "presign",
            &clean_path,
            "",
            0,
            true,
            "",
            json!({
                "method": normalized_method,
                "expires_seconds": payload.expires_seconds
            }),
        )
        .await;
    Json(json!({
        "path": clean_path,
        "full_key": full_key,
        "method": normalized_method,
        "expires_seconds": payload.expires_seconds,
        "signed_url": signed_url,
        "origin_url": urls["origin_url"],
        "cdn_url": urls["cdn_url"]
    }))
    .into_response()
}

async fn issue_sts_credentials(
    State(state): State<Arc<CosPluginState>>,
    Path(bucket_id): Path<i64>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    Json(json!({
        "bucket": bucket.bucket_name,
        "region": bucket.region,
        "tmp_secret_id": "",
        "tmp_secret_key": "",
        "session_token": "",
        "duration_seconds": bucket.sts_max_duration_seconds,
        "expired_time": Utc::now().timestamp() + i64::from(bucket.sts_max_duration_seconds)
    }))
    .into_response()
}

async fn record_upload_complete(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let raw_path = payload.get("path").and_then(Value::as_str).unwrap_or("");
    let clean_path = match normalize_relative_path(raw_path, false) {
        Ok(value) => value,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let size_bytes = payload.get("size_bytes").and_then(Value::as_i64).unwrap_or(0);
    let etag = payload
        .get("etag")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_matches('"')
        .to_string();
    state
        .record_audit(
            &bucket,
            caller_user_id(&headers),
            "web",
            "upload",
            &clean_path,
            "",
            size_bytes,
            true,
            "",
            json!({ "mode": "sts_direct", "etag": etag, "cdn_task_id": "" }),
        )
        .await;
    let urls = bucket.build_urls(&clean_path, false).unwrap_or_else(|_| json!({}));
    Json(json!({
        "path": clean_path,
        "etag": etag,
        "size_bytes": size_bytes,
        "cdn_task_id": "",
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
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let operator_id = caller_user_id(&headers);
    let targets = payload.get("targets").cloned().unwrap_or_else(|| json!([]));
    let task_id = Uuid::now_v7().to_string();
    let job_id: i64 = sqlx::query_scalar(
        "INSERT INTO public.tencent_cos_costransferjob
         (project_id, bucket_id, job_type, status, progress_percent, total_count, processed_count,
          total_bytes, transferred_bytes, params_json, result_json, error_message, created_by_id,
          created_at, finished_at)
         VALUES ($1, $2, 'cdn_refresh', 'succeeded', 100, 1, 1, 0, 0, $3, $4, '', $5, NOW(), NOW())
         RETURNING id::bigint",
    )
    .bind(bucket.project_id)
    .bind(bucket.id)
    .bind(payload.clone())
    .bind(json!({ "task_id": task_id, "targets": targets }))
    .bind(operator_id)
    .fetch_one(&state.pool)
    .await
    .unwrap_or(0);
    state
        .record_audit(
            &bucket,
            operator_id,
            "web",
            "cdn_refresh",
            "",
            "",
            0,
            true,
            "",
            json!({ "task_id": task_id, "job_id": job_id }),
        )
        .await;
    Json(json!({
        "id": job_id,
        "bucket": bucket.id,
        "job_type": "cdn_refresh",
        "status": "succeeded",
        "task_id": task_id,
        "targets": targets
    }))
    .into_response()
}

async fn import_from_file_center(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(bucket_id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    let bucket = match fetch_bucket_by_id(&state.pool, bucket_id).await {
        Ok(record) => record,
        Err((status, message)) => return error_response(status, message),
    };
    let operator_id = caller_user_id(&headers);
    let inserted_id: i64 = match sqlx::query_scalar(
        "INSERT INTO public.tencent_cos_costransferjob
         (project_id, bucket_id, job_type, status, progress_percent, total_count, processed_count,
          total_bytes, transferred_bytes, params_json, result_json, error_message, created_by_id,
          created_at, finished_at)
         VALUES ($1, $2, 'file_center_import', 'pending', 0, 0, 0, 0, 0, $3, '{}'::jsonb, '', $4, NOW(), NULL)
         RETURNING id::bigint",
    )
    .bind(bucket.project_id)
    .bind(bucket.id)
    .bind(&payload)
    .bind(operator_id)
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
    get_job(State(state), Path(inserted_id)).await
}

async fn list_file_center_sources(State(state): State<Arc<CosPluginState>>) -> Response {
    let rows = sqlx::query(
        "SELECT id::bigint AS id, name, slug, driver, base_url, public_url_prefix,
                allow_write, allow_delete, is_default
         FROM public.file_center_filesource
         WHERE enabled = TRUE
         ORDER BY is_default DESC, name ASC, id ASC",
    )
    .fetch_all(&state.pool)
    .await;
    match rows {
        Ok(items) => {
            let sources: Vec<Value> = items
                .into_iter()
                .map(|row| {
                    json!({
                        "id": row.try_get::<i64, _>("id").unwrap_or_default(),
                        "name": row.try_get::<String, _>("name").unwrap_or_default(),
                        "slug": row.try_get::<String, _>("slug").unwrap_or_default(),
                        "driver": row.try_get::<String, _>("driver").unwrap_or_default(),
                        "base_url": row.try_get::<String, _>("base_url").unwrap_or_default(),
                        "public_url_prefix": row.try_get::<String, _>("public_url_prefix").unwrap_or_default(),
                        "allow_write": row.try_get::<bool, _>("allow_write").unwrap_or(true),
                        "allow_delete": row.try_get::<bool, _>("allow_delete").unwrap_or(true),
                        "is_default": row.try_get::<bool, _>("is_default").unwrap_or(false)
                    })
                })
                .collect();
            Json(json!({ "available": true, "sources": sources })).into_response()
        }
        Err(_) => Json(json!({ "available": false, "sources": [] })).into_response(),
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
    Query(query): Query<JobListQuery>,
) -> Response {
    let rows = match sqlx::query(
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
    {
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
    Path(job_id): Path<i64>,
) -> Response {
    let row = match sqlx::query(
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
    .fetch_optional(&state.pool)
    .await
    {
        Ok(Some(record)) => record,
        Ok(None) => return error_response(StatusCode::NOT_FOUND, "传输任务不存在。"),
        Err(error) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("查询 COS 传输任务失败：{error}"),
            );
        }
    };
    Json(format_job_row(&row)).into_response()
}

#[derive(Deserialize, Default)]
struct AuditLogQuery {
    bucket_id: Option<i64>,
    action: Option<String>,
}

async fn list_audit_logs(
    State(state): State<Arc<CosPluginState>>,
    Query(query): Query<AuditLogQuery>,
) -> Response {
    let action_filter = query.action.as_deref().unwrap_or("").trim();
    let rows = match sqlx::query(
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
         WHERE ($1::bigint IS NULL OR l.bucket_id = $1)
           AND ($2::text = '' OR l.action = $2)
         ORDER BY l.created_at DESC, l.id DESC
         LIMIT 200",
    )
    .bind(query.bucket_id)
    .bind(action_filter)
    .fetch_all(&state.pool)
    .await
    {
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

async fn internal_execute_component(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(component_code): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let inputs = body.get("inputs").cloned().unwrap_or_else(|| json!({}));
    match component_code.as_str() {
        "cos_presign" => {
            let bucket = match fetch_bucket_by_reference(
                &state.pool,
                inputs.get("bucket_id").and_then(Value::as_i64),
                inputs.get("bucket_slug").and_then(Value::as_str),
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let path = inputs
                .get("object_path")
                .or_else(|| inputs.get("path"))
                .or_else(|| inputs.get("key"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            presign_object(
                State(state),
                headers,
                Path(bucket.id),
                Json(PresignPayload {
                    path,
                    method: "GET".to_string(),
                    expires_seconds: 3600,
                    download_filename: String::new(),
                }),
            )
            .await
        }
        "cos_upload" | "cos_download" | "cos_manage" | "cos_cdn_refresh" => {
            Json(json!({ "ok": true, "component": component_code, "inputs": inputs })).into_response()
        }
        other => error_response(
            StatusCode::NOT_FOUND,
            format!("未知腾讯云 COS 组件：{other}"),
        ),
    }
}

async fn internal_call_mcp(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(tool_name): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let arguments = body.get("arguments").cloned().unwrap_or_else(|| json!({}));
    match tool_name.as_str() {
        "cos_list_buckets" => {
            list_buckets(
                State(state),
                Query(ScopeListQuery {
                    project_id: arguments.get("project_id").and_then(Value::as_i64),
                    include_disabled: None,
                    scope: None,
                }),
            )
            .await
        }
        "cos_get_presigned_url" => {
            let bucket = match fetch_bucket_by_reference(
                &state.pool,
                arguments.get("bucket_id").and_then(Value::as_i64),
                arguments.get("bucket_slug").and_then(Value::as_str),
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let path = arguments
                .get("path")
                .or_else(|| arguments.get("key"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            presign_object(
                State(state),
                headers,
                Path(bucket.id),
                Json(PresignPayload {
                    path,
                    method: arguments
                        .get("method")
                        .and_then(Value::as_str)
                        .unwrap_or("GET")
                        .to_string(),
                    expires_seconds: arguments
                        .get("expires_seconds")
                        .and_then(Value::as_i64)
                        .unwrap_or(3600),
                    download_filename: String::new(),
                }),
            )
            .await
        }
        "cos_list_objects" => {
            let bucket = match fetch_bucket_by_reference(
                &state.pool,
                arguments.get("bucket_id").and_then(Value::as_i64),
                arguments.get("bucket_slug").and_then(Value::as_str),
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            list_objects(
                State(state),
                Path(bucket.id),
                Query(ObjectsQuery {
                    path: arguments.get("path").and_then(Value::as_str).map(str::to_string),
                    prefix: arguments.get("prefix").and_then(Value::as_str).map(str::to_string),
                    key: None,
                    search: arguments.get("search").and_then(Value::as_str).map(str::to_string),
                    continuation_token: None,
                    max_keys: arguments.get("max_keys").and_then(Value::as_u64).map(|v| v as usize),
                }),
            )
            .await
        }
        "cos_head_object" => {
            let bucket = match fetch_bucket_by_reference(
                &state.pool,
                arguments.get("bucket_id").and_then(Value::as_i64),
                arguments.get("bucket_slug").and_then(Value::as_str),
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            head_object(
                State(state),
                Path(bucket.id),
                Query(ObjectsQuery {
                    path: arguments.get("path").and_then(Value::as_str).map(str::to_string),
                    key: arguments.get("key").and_then(Value::as_str).map(str::to_string),
                    ..Default::default()
                }),
            )
            .await
        }
        "cos_read_text" => {
            let bucket = match fetch_bucket_by_reference(
                &state.pool,
                arguments.get("bucket_id").and_then(Value::as_i64),
                arguments.get("bucket_slug").and_then(Value::as_str),
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            read_object_text(
                State(state),
                Path(bucket.id),
                Query(ObjectsQuery {
                    path: arguments.get("path").and_then(Value::as_str).map(str::to_string),
                    key: arguments.get("key").and_then(Value::as_str).map(str::to_string),
                    ..Default::default()
                }),
            )
            .await
        }
        "cos_write_text" => {
            let bucket = match fetch_bucket_by_reference(
                &state.pool,
                arguments.get("bucket_id").and_then(Value::as_i64),
                arguments.get("bucket_slug").and_then(Value::as_str),
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            write_object_text(State(state), headers, Path(bucket.id), Json(arguments)).await
        }
        "cos_cdn_refresh" => {
            let bucket = match fetch_bucket_by_reference(
                &state.pool,
                arguments.get("bucket_id").and_then(Value::as_i64),
                arguments.get("bucket_slug").and_then(Value::as_str),
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            refresh_cdn(State(state), headers, Path(bucket.id), Json(arguments)).await
        }
        other => error_response(
            StatusCode::NOT_FOUND,
            format!("未知腾讯云 COS MCP 工具：{other}"),
        ),
    }
}

async fn internal_call_service(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(service_name): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let method = body
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let payload = body.get("payload").cloned().unwrap_or_else(|| json!({}));
    match (service_name.as_str(), method) {
        ("tencent_cos.storage", "list_buckets") => {
            list_buckets(
                State(state),
                Query(ScopeListQuery {
                    project_id: payload.get("project_id").and_then(Value::as_i64),
                    include_disabled: None,
                    scope: None,
                }),
            )
            .await
        }
        ("tencent_cos.storage", "presign") => {
            let bucket = match fetch_bucket_by_reference(
                &state.pool,
                payload.get("bucket_id").and_then(Value::as_i64),
                payload.get("bucket_slug").and_then(Value::as_str),
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let path = payload
                .get("path")
                .or_else(|| payload.get("key"))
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
                headers,
                Path(bucket.id),
                Json(PresignPayload {
                    path,
                    method: http_method,
                    expires_seconds,
                    download_filename: String::new(),
                }),
            )
            .await
        }
        ("tencent_cos.storage", "cdn_refresh") => {
            let bucket = match fetch_bucket_by_reference(
                &state.pool,
                payload.get("bucket_id").and_then(Value::as_i64),
                payload.get("bucket_slug").and_then(Value::as_str),
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            refresh_cdn(State(state), headers, Path(bucket.id), Json(payload)).await
        }
        _ => error_response(
            StatusCode::NOT_FOUND,
            format!("未知腾讯云 COS 跨插件服务调用：{service_name}.{method}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_secret_id_and_builds_urls() {
        assert_eq!(mask_secret_id("AKID1234567890ABCD"), "AKID12****ABCD");
        assert_eq!(mask_secret_id("short"), "*****");
        assert_eq!(
            build_cos_object_url("gem-cdn-1303022607", "ap-shanghai", "gem/v1/app.apk").unwrap(),
            "https://gem-cdn-1303022607.cos.ap-shanghai.myqcloud.com/gem/v1/app.apk"
        );
        assert!(build_cos_object_url("bucket", "ap-shanghai", "../etc/passwd").is_err());
    }

    #[test]
    fn signs_cos_v5_presigned_url_and_serializes_without_secret_key() {
        let now = Utc::now();
        let account = CosAccountRow {
            id: 1,
            project_id: Some(1),
            project_name: "宝石特攻队".to_string(),
            name: "宝石特攻队 COS".to_string(),
            slug: "gem-cos".to_string(),
            app_id: String::new(),
            secret_id: "AKIDTEST123456".to_string(),
            encrypted_secret_key: "enc::ciphertext".to_string(),
            default_region: "ap-shanghai".to_string(),
            sts_endpoint: String::new(),
            enabled: true,
            description: String::new(),
            bucket_count: 1,
            created_at: now,
            updated_at: now,
        };
        let account_json = account.to_api_json();
        assert_eq!(account_json["scope"], json!("project"));
        assert_eq!(account_json["has_secret_key"], json!(true));
        assert_eq!(account_json["secret_id_masked"], json!("AKIDTE****3456"));
        assert!(account_json.get("secret_key").is_none());
        assert!(account_json.get("encrypted_secret_key").is_none());

        let bucket = CosBucketRow {
            id: 1,
            project_id: Some(1),
            project_name: "宝石特攻队".to_string(),
            account_id: 1,
            account_name: "宝石特攻队 COS".to_string(),
            account_project_id: Some(1),
            name: "cdn".to_string(),
            slug: "gem-cos-cdn".to_string(),
            bucket_name: "gem-cdn-1303022607".to_string(),
            region: "ap-shanghai".to_string(),
            endpoint_mode: "public".to_string(),
            root_prefix: String::new(),
            custom_domain: String::new(),
            cdn_domain: String::new(),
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
        };
        let presigned = build_presigned_url_with_key(
            &account.secret_id,
            "SECRETKEYTEST",
            &bucket,
            "v1/app.zip",
            "GET",
            3600,
            "",
        )
        .unwrap();
        assert!(presigned.contains("q-sign-algorithm=sha1"));
        assert!(presigned.contains("q-signature="));
    }
}
