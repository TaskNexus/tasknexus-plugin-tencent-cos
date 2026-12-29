use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::signing::{encode_cos_key, ensure_https_prefix, normalize_relative_path, percent_encode};
use crate::{CosAccountRow, CosBucketRow};

type HmacSha256 = Hmac<Sha256>;

const TC3_CONTENT_TYPE: &str = "application/json; charset=utf-8";
const TC3_SIGNED_HEADERS: &str = "content-type;host;x-tc-action";
const STS_DEFAULT_HOST: &str = "sts.tencentcloudapi.com";
const STS_API_VERSION: &str = "2018-08-13";
const CDN_DEFAULT_HOST: &str = "cdn.tencentcloudapi.com";
const CDN_API_VERSION: &str = "2018-06-06";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tc3SignatureBundle {
    pub authorization: String,
    pub timestamp: i64,
    pub date: String,
    pub credential_scope: String,
    pub signature: String,
    pub canonical_request: String,
    pub string_to_sign: String,
}

fn hmac_sha256_bytes(key: &[u8], message: &[u8]) -> Result<Vec<u8>, String> {
    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|error| format!("初始化 TC3 HMAC-SHA256 失败：{error}"))?;
    mac.update(message);
    Ok(mac.finalize().into_bytes().to_vec())
}

pub fn sign_tc3_request(
    secret_id: &str,
    secret_key: &str,
    service: &str,
    host: &str,
    action: &str,
    payload: &str,
    timestamp: i64,
) -> Result<Tc3SignatureBundle, String> {
    if secret_id.trim().is_empty() || secret_key.trim().is_empty() {
        return Err("腾讯云 SecretId 或 SecretKey 不能为空。".to_string());
    }
    let utc_time = DateTime::from_timestamp(timestamp, 0)
        .ok_or_else(|| format!("非法的签名时间戳：{timestamp}"))?;
    let date = utc_time.format("%Y-%m-%d").to_string();
    let lowered_host = host.trim().to_ascii_lowercase();
    let lowered_action = action.trim().to_ascii_lowercase();

    let canonical_headers = format!(
        "content-type:{TC3_CONTENT_TYPE}\nhost:{lowered_host}\nx-tc-action:{lowered_action}\n"
    );
    let hashed_payload = hex::encode(Sha256::digest(payload.as_bytes()));
    let canonical_request = format!(
        "POST\n/\n\n{canonical_headers}\n{TC3_SIGNED_HEADERS}\n{hashed_payload}"
    );

    let credential_scope = format!("{date}/{service}/tc3_request");
    let hashed_canonical_request = hex::encode(Sha256::digest(canonical_request.as_bytes()));
    let string_to_sign = format!(
        "TC3-HMAC-SHA256\n{timestamp}\n{credential_scope}\n{hashed_canonical_request}"
    );

    let initial_key = format!("TC3{secret_key}");
    let secret_date = hmac_sha256_bytes(initial_key.as_bytes(), date.as_bytes())?;
    let secret_service = hmac_sha256_bytes(&secret_date, service.as_bytes())?;
    let secret_signing = hmac_sha256_bytes(&secret_service, b"tc3_request")?;
    let signature_bytes = hmac_sha256_bytes(&secret_signing, string_to_sign.as_bytes())?;
    let signature = hex::encode(signature_bytes);

    let authorization = format!(
        "TC3-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={TC3_SIGNED_HEADERS}, Signature={signature}",
        secret_id.trim()
    );

    Ok(Tc3SignatureBundle {
        authorization,
        timestamp,
        date,
        credential_scope,
        signature,
        canonical_request,
        string_to_sign,
    })
}

pub async fn send_tc3_json_request(
    http_client: &reqwest::Client,
    secret_id: &str,
    secret_key: &str,
    service: &str,
    host: &str,
    action: &str,
    version: &str,
    region: &str,
    payload: &Value,
) -> Result<Value, (StatusCode, String)> {
    let payload_text = serde_json::to_string(payload).map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("序列化腾讯云 API 请求体失败：{error}"),
        )
    })?;
    let clean_host = host
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/');
    let timestamp = Utc::now().timestamp();
    let signed = sign_tc3_request(
        secret_id,
        secret_key,
        service,
        clean_host,
        action,
        &payload_text,
        timestamp,
    )
    .map_err(|message| (StatusCode::BAD_REQUEST, message))?;

    let endpoint = format!("https://{clean_host}/");
    let mut request = http_client
        .post(&endpoint)
        .header("Host", clean_host)
        .header("Content-Type", TC3_CONTENT_TYPE)
        .header("Authorization", &signed.authorization)
        .header("X-TC-Action", action)
        .header("X-TC-Version", version)
        .header("X-TC-Timestamp", signed.timestamp.to_string())
        .body(payload_text);
    if !region.trim().is_empty() {
        request = request.header("X-TC-Region", region.trim());
    }

    let response = request.send().await.map_err(|error| {
        (
            StatusCode::BAD_GATEWAY,
            format!("请求腾讯云 {service} API（{action}）失败：{error}"),
        )
    })?;
    let status = response.status();
    let body_text = response.text().await.unwrap_or_default();
    let parsed: Value = serde_json::from_str(&body_text).map_err(|error| {
        (
            StatusCode::BAD_GATEWAY,
            format!("解析腾讯云 {service} API 响应失败（HTTP {status}）：{error}"),
        )
    })?;

    if let Some(api_error) = parsed
        .get("Response")
        .and_then(|response_node| response_node.get("Error"))
    {
        let error_code = api_error
            .get("Code")
            .and_then(Value::as_str)
            .unwrap_or("UnknownError");
        let error_message = api_error
            .get("Message")
            .and_then(Value::as_str)
            .unwrap_or("腾讯云接口返回错误");
        return Err((
            StatusCode::BAD_GATEWAY,
            format!("调用腾讯云 {service} 接口 {action} 失败（{error_code}）：{error_message}"),
        ));
    }
    if !status.is_success() {
        return Err((
            StatusCode::BAD_GATEWAY,
            format!("腾讯云 {service} 接口 {action} 返回异常（HTTP {status}）：{body_text}"),
        ));
    }

    Ok(parsed
        .get("Response")
        .cloned()
        .unwrap_or_else(|| json!({})))
}

pub fn build_scoped_sts_actions(
    requested_actions: &[String],
) -> Result<Vec<String>, (StatusCode, String)> {
    let mut actions = Vec::new();
    for raw_action in requested_actions {
        let normalized = raw_action.trim().to_ascii_lowercase();
        let preset: &[&str] = match normalized.as_str() {
            "read" => &[
                "name/cos:GetObject",
                "name/cos:HeadObject",
                "name/cos:GetBucket",
            ],
            "upload" => &[
                "name/cos:PutObject",
                "name/cos:PostObject",
                "name/cos:InitiateMultipartUpload",
                "name/cos:ListMultipartUploads",
                "name/cos:ListParts",
                "name/cos:UploadPart",
                "name/cos:CompleteMultipartUpload",
                "name/cos:AbortMultipartUpload",
                "name/cos:HeadObject",
            ],
            "delete" => &["name/cos:DeleteObject", "name/cos:DeleteMultipleObjects"],
            _ => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    format!("不支持的 STS 权限集合：{raw_action}"),
                ));
            }
        };
        for action in preset {
            if !actions.iter().any(|existing| existing == action) {
                actions.push((*action).to_string());
            }
        }
    }
    if actions.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "STS 权限集合不能为空。".to_string()));
    }
    Ok(actions)
}

pub fn extract_bucket_app_id(
    bucket_name: &str,
    account_app_id: &str,
) -> Result<String, (StatusCode, String)> {
    if let Some((_, suffix)) = bucket_name.trim().rsplit_once('-') {
        if !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit()) {
            return Ok(suffix.to_string());
        }
    }
    let clean_app_id = account_app_id.trim();
    if !clean_app_id.is_empty() {
        return Ok(clean_app_id.to_string());
    }
    Err((
        StatusCode::BAD_REQUEST,
        format!("无法从存储桶名称「{bucket_name}」提取腾讯云 AppId，请在账号配置中填写 AppId。"),
    ))
}

pub fn build_sts_policy_json(
    bucket_name: &str,
    region: &str,
    app_id: &str,
    allow_prefix: &str,
    allow_actions: &[String],
) -> Value {
    let clean_prefix = allow_prefix.trim_start_matches('/');
    let resource = format!(
        "qcs::cos:{}:uid/{}:{}/{}",
        region.trim(),
        app_id.trim(),
        bucket_name.trim(),
        clean_prefix
    );
    json!({
        "version": "2.0",
        "statement": [
            {
                "action": allow_actions,
                "effect": "allow",
                "resource": [resource]
            }
        ]
    })
}

pub fn normalize_sts_host(sts_endpoint: &str) -> String {
    let cleaned = sts_endpoint
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/');
    if cleaned.is_empty() {
        STS_DEFAULT_HOST.to_string()
    } else {
        cleaned.to_string()
    }
}

pub async fn issue_sts_credentials_remote(
    http_client: &reqwest::Client,
    account: &CosAccountRow,
    secret_key: &str,
    bucket: &CosBucketRow,
    prefix: &str,
    actions: &[String],
    duration_seconds: i64,
) -> Result<Value, (StatusCode, String)> {
    if !bucket.enable_sts_direct_upload {
        return Err((
            StatusCode::FORBIDDEN,
            format!("存储桶「{}」未开启 STS 临时凭证签发。", bucket.name),
        ));
    }
    let clean_prefix = normalize_relative_path(prefix, true)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let is_scoped_dir = !clean_prefix.is_empty() || !bucket.root_prefix.trim().is_empty();
    let scoped_prefix = bucket
        .full_key(&clean_prefix, is_scoped_dir)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let allow_prefix = if scoped_prefix.is_empty() {
        "*".to_string()
    } else {
        format!("{scoped_prefix}*")
    };
    let allow_actions = build_scoped_sts_actions(actions)?;
    let max_duration = i64::from(bucket.sts_max_duration_seconds.max(300));
    let capped_duration = duration_seconds.clamp(300, max_duration);
    let app_id = extract_bucket_app_id(&bucket.bucket_name, &account.app_id)?;
    let policy_json = build_sts_policy_json(
        &bucket.bucket_name,
        &bucket.region,
        &app_id,
        &allow_prefix,
        &allow_actions,
    );
    let policy_text = serde_json::to_string(&policy_json).map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("序列化 STS 权限策略失败：{error}"),
        )
    })?;
    let encoded_policy = percent_encode(&policy_text);
    let sts_host = normalize_sts_host(&account.sts_endpoint);
    let start_time = Utc::now().timestamp();
    let request_payload = json!({
        "Name": "tasknexus-cos",
        "Policy": encoded_policy,
        "DurationSeconds": capped_duration
    });
    let response_body = send_tc3_json_request(
        http_client,
        &account.secret_id,
        secret_key,
        "sts",
        &sts_host,
        "GetFederationToken",
        STS_API_VERSION,
        &bucket.region,
        &request_payload,
    )
    .await?;

    let credentials = response_body.get("Credentials").ok_or_else(|| {
        (
            StatusCode::BAD_GATEWAY,
            "腾讯云 STS 响应缺少 Credentials 字段。".to_string(),
        )
    })?;
    let temporary_secret_id = credentials
        .get("TmpSecretId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let temporary_secret_key = credentials
        .get("TmpSecretKey")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let session_token = credentials
        .get("Token")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if temporary_secret_id.is_empty() || temporary_secret_key.is_empty() || session_token.is_empty()
    {
        return Err((
            StatusCode::BAD_GATEWAY,
            "腾讯云 STS 返回的临时凭证不完整。".to_string(),
        ));
    }
    let expired_time = response_body
        .get("ExpiredTime")
        .and_then(Value::as_i64)
        .unwrap_or(start_time + capped_duration);

    Ok(json!({
        "tmp_secret_id": temporary_secret_id,
        "tmp_secret_key": temporary_secret_key,
        "session_token": session_token,
        "start_time": start_time,
        "expired_time": expired_time,
        "duration_seconds": capped_duration,
        "bucket_name": bucket.bucket_name,
        "region": bucket.region,
        "scoped_prefix": scoped_prefix,
        "allow_prefix": allow_prefix,
        "allow_actions": allow_actions
    }))
}

pub fn resolve_cdn_targets_for_bucket(
    bucket: &CosBucketRow,
    raw_targets: &[String],
    mode: &str,
) -> Result<Vec<String>, (StatusCode, String)> {
    let mut resolved = Vec::new();
    for raw_target in raw_targets {
        let text = raw_target.trim();
        if text.is_empty() {
            continue;
        }
        let mut target_url = if text.starts_with("http://") || text.starts_with("https://") {
            text.to_string()
        } else {
            if bucket.cdn_domain.trim().is_empty() {
                return Err((
                    StatusCode::BAD_REQUEST,
                    format!(
                        "存储桶「{}」未绑定 CDN 加速域名，请提供完整 URL 或先配置 CDN 域名。",
                        bucket.name
                    ),
                ));
            }
            let is_dir = mode == "path";
            let full_key = bucket
                .full_key(text, is_dir)
                .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
            let base = ensure_https_prefix(&bucket.cdn_domain);
            let encoded = encode_cos_key(&full_key);
            if encoded.is_empty() {
                format!("{base}/")
            } else {
                format!("{base}/{encoded}")
            }
        };
        if mode == "path" && !target_url.ends_with('/') {
            target_url.push('/');
        }
        if !resolved.iter().any(|existing| existing == &target_url) {
            resolved.push(target_url);
        }
    }
    Ok(resolved)
}

pub async fn execute_cdn_refresh_remote(
    http_client: &reqwest::Client,
    account: &CosAccountRow,
    secret_key: &str,
    mode: &str,
    targets: &[String],
    flush_type: &str,
) -> Result<Value, (StatusCode, String)> {
    let cleaned_targets: Vec<String> = targets
        .iter()
        .map(|target| target.trim().to_string())
        .filter(|target| !target.is_empty())
        .collect();
    if cleaned_targets.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "请至少提供一个需要刷新或预热的 URL/目录地址。".to_string(),
        ));
    }
    let normalized_mode = mode.trim().to_ascii_lowercase();
    let (action, request_payload) = match normalized_mode.as_str() {
        "url" => ("PurgeUrlsCache", json!({ "Urls": cleaned_targets })),
        "path" => {
            let effective_flush_type = match flush_type.trim() {
                "delete" => "delete",
                _ => "flush",
            };
            (
                "PurgePathCache",
                json!({
                    "Paths": cleaned_targets,
                    "FlushType": effective_flush_type
                }),
            )
        }
        "push" => ("PushUrlsCache", json!({ "Urls": cleaned_targets })),
        _ => {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("不支持的 CDN 操作模式：{mode}（仅支持 url / path / push）。"),
            ));
        }
    };

    let response_body = send_tc3_json_request(
        http_client,
        &account.secret_id,
        secret_key,
        "cdn",
        CDN_DEFAULT_HOST,
        action,
        CDN_API_VERSION,
        "",
        &request_payload,
    )
    .await?;

    let task_id = response_body
        .get("TaskId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let request_id = response_body
        .get("RequestId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    Ok(json!({
        "mode": normalized_mode,
        "task_id": task_id,
        "request_id": request_id,
        "target_count": cleaned_targets.len(),
        "targets": cleaned_targets
    }))
}
