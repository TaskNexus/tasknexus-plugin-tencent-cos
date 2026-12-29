use std::collections::{BTreeMap, HashSet};

use axum::http::{HeaderMap, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use chrono::DateTime;
use serde_json::{Map, Value, json};

use crate::signing::{
    MAX_TEXT_EDIT_BYTES, MULTIPART_PART_SIZE_BYTES, MULTIPART_THRESHOLD_BYTES,
    build_batch_delete_xml, build_complete_multipart_xml, build_cors_xml,
    build_cos_v5_authorization, compute_content_md5_base64, encode_cos_key, evaluate_cors_ready,
    extract_xml_blocks, extract_xml_tag, guess_content_type, join_relative_path,
    map_saz_to_maz_storage_class, normalize_relative_path, normalize_storage_class,
    parse_acl_grants_xml, parse_cors_rules_xml, parse_cos_error_xml, parse_object_versions_xml,
    parse_remote_buckets_xml, percent_encode,
};
use crate::tc3::{execute_cdn_refresh_remote, resolve_cdn_targets_for_bucket};
use crate::{
    CosAccountRow, CosBucketRow, CosPluginState, build_presigned_url_with_key,
    fetch_account_by_id,
};

#[derive(Debug, Clone, Default)]
pub struct PutObjectOptions {
    pub content_type: String,
    pub cache_control: String,
    pub acl: String,
    pub storage_class: String,
    pub metadata: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default)]
pub struct CopyObjectOptions {
    pub move_object: bool,
    pub metadata_directive: String,
    pub content_type: String,
    pub cache_control: String,
    pub content_disposition: String,
    pub content_encoding: String,
    pub storage_class: String,
    pub metadata: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateObjectMetaOptions {
    pub content_type: Option<String>,
    pub cache_control: Option<String>,
    pub content_disposition: Option<String>,
    pub content_encoding: Option<String>,
    pub storage_class: Option<String>,
    pub acl: Option<String>,
    pub metadata: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone)]
pub struct FileCenterImportParams {
    pub source_slug: String,
    pub source_path: String,
    pub target_prefix: String,
    pub target_key: String,
    pub acl: String,
    pub storage_class: String,
    pub cache_control: String,
    pub auto_purge_cdn: bool,
    pub operator_id: Option<i64>,
    pub source_channel: String,
    pub job_id: Option<i64>,
}

fn format_cos_http_error(
    status: reqwest::StatusCode,
    body_text: &str,
    action_label: &str,
) -> (StatusCode, String) {
    let raw_code = status.as_u16();
    let mapped_status = if (400..600).contains(&raw_code) {
        StatusCode::from_u16(raw_code).unwrap_or(StatusCode::BAD_GATEWAY)
    } else {
        StatusCode::BAD_GATEWAY
    };
    let (error_code, error_message) = parse_cos_error_xml(body_text);
    let detail = if !error_code.is_empty() {
        let message_text = if error_message.is_empty() {
            format!("HTTP {raw_code}")
        } else {
            error_message
        };
        format!("{action_label}失败（{error_code}）：{message_text}")
    } else if !body_text.trim().is_empty() {
        let snippet: String = body_text.trim().chars().take(300).collect();
        format!("{action_label}失败（HTTP {raw_code}）：{snippet}")
    } else {
        format!("{action_label}失败（HTTP {raw_code}）。")
    };
    (mapped_status, detail)
}

fn is_saz_on_maz_error(body_text: &str) -> bool {
    parse_cos_error_xml(body_text).0 == "SAZOperationNotSupportOnMAZBucket"
}

fn is_access_denied_error(status: reqwest::StatusCode, body_text: &str) -> bool {
    status == reqwest::StatusCode::FORBIDDEN || parse_cos_error_xml(body_text).0 == "AccessDenied"
}

pub async fn signed_cos_request_for_host(
    http_client: &reqwest::Client,
    secret_id: &str,
    secret_key: &str,
    host: &str,
    method: reqwest::Method,
    uri_pathname: &str,
    query_params: &BTreeMap<String, String>,
    extra_headers: &BTreeMap<String, String>,
    body: Option<Vec<u8>>,
) -> Result<reqwest::Response, (StatusCode, String)> {
    let mut signed_headers = BTreeMap::new();
    signed_headers.insert("host".to_string(), host.to_string());
    for (header_name, header_value) in extra_headers {
        let cleaned_name = header_name.trim().to_ascii_lowercase();
        let cleaned_value = header_value.trim();
        if !cleaned_name.is_empty() && !cleaned_value.is_empty() {
            signed_headers.insert(cleaned_name, cleaned_value.to_string());
        }
    }
    let (authorization, _, _, _, _) = build_cos_v5_authorization(
        secret_id,
        secret_key,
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
            .map(|(param_key, param_value)| {
                if param_value.is_empty() {
                    percent_encode(param_key)
                } else {
                    format!(
                        "{}={}",
                        percent_encode(param_key),
                        percent_encode(param_value)
                    )
                }
            })
            .collect::<Vec<_>>()
            .join("&");
        url.push('?');
        url.push_str(&query_string);
    }

    let mut request = http_client
        .request(method, &url)
        .header("Host", host)
        .header("Authorization", authorization);
    for (header_name, header_value) in extra_headers {
        if !header_name.trim().is_empty() && !header_value.trim().is_empty() {
            request = request.header(header_name.trim(), header_value.trim());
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

async fn resolve_bucket_credentials(
    state: &CosPluginState,
    bucket: &CosBucketRow,
) -> Result<(CosAccountRow, String), (StatusCode, String)> {
    let account = fetch_account_by_id(&state.pool, bucket.account_id).await?;
    let secret_key = resolve_account_secret_key(state, &account).await?;
    Ok((account, secret_key))
}

pub async fn resolve_account_secret_key(
    state: &CosPluginState,
    account: &CosAccountRow,
) -> Result<String, (StatusCode, String)> {
    if account.encrypted_secret_key.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("腾讯云账号「{}」未配置 SecretKey。", account.name),
        ));
    }
    let secret_key = state.decrypt_secret(&account.encrypted_secret_key).await?;
    if secret_key.trim().is_empty() {
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("腾讯云账号「{}」SecretKey 解密失败。", account.name),
        ));
    }
    Ok(secret_key)
}

pub async fn signed_cos_request(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    method: reqwest::Method,
    uri_pathname: &str,
    query_params: &BTreeMap<String, String>,
    extra_headers: &BTreeMap<String, String>,
    body: Option<Vec<u8>>,
) -> Result<reqwest::Response, (StatusCode, String)> {
    let (account, secret_key) = resolve_bucket_credentials(state, bucket).await?;
    let host = bucket.cos_host();
    signed_cos_request_for_host(
        &state.http_client,
        &account.secret_id,
        &secret_key,
        &host,
        method,
        uri_pathname,
        query_params,
        extra_headers,
        body,
    )
    .await
}

pub async fn list_remote_buckets_for_account(
    state: &CosPluginState,
    account: &CosAccountRow,
) -> Result<Vec<Value>, (StatusCode, String)> {
    let secret_key = resolve_account_secret_key(state, account).await?;
    let response = signed_cos_request_for_host(
        &state.http_client,
        &account.secret_id,
        &secret_key,
        "service.cos.myqcloud.com",
        reqwest::Method::GET,
        "/",
        &BTreeMap::new(),
        &BTreeMap::new(),
        None,
    )
    .await?;
    let status = response.status();
    let body_text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format_cos_http_error(
            status,
            &body_text,
            "拉取腾讯云存储桶列表",
        ));
    }
    Ok(parse_remote_buckets_xml(&body_text, &account.default_region))
}

pub async fn test_account_connection(
    state: &CosPluginState,
    account: &CosAccountRow,
) -> Result<Value, (StatusCode, String)> {
    let secret_key = resolve_account_secret_key(state, account).await?;
    let response = signed_cos_request_for_host(
        &state.http_client,
        &account.secret_id,
        &secret_key,
        "service.cos.myqcloud.com",
        reqwest::Method::GET,
        "/",
        &BTreeMap::new(),
        &BTreeMap::new(),
        None,
    )
    .await?;
    let status = response.status();
    let body_text = response.text().await.unwrap_or_default();
    if status.is_success() {
        let buckets = parse_remote_buckets_xml(&body_text, &account.default_region);
        return Ok(json!({
            "ok": true,
            "scoped_account": false,
            "bucket_count": buckets.len(),
            "message": format!("凭证校验通过，共发现 {} 个可访问存储桶。", buckets.len())
        }));
    }
    if !is_access_denied_error(status, &body_text) {
        return Err(format_cos_http_error(
            status,
            &body_text,
            "检测腾讯云账号连通性",
        ));
    }

    let linked_rows = sqlx::query(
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
         WHERE b.account_id = $1 AND b.enabled = TRUE
         ORDER BY b.id ASC
         LIMIT 5",
    )
    .bind(account.id)
    .fetch_all(&state.pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("查询账号关联存储桶失败：{error}"),
        )
    })?;

    if !linked_rows.is_empty() {
        let mut verified = Vec::new();
        let mut last_error: Option<(StatusCode, String)> = None;
        for row in linked_rows {
            if let Ok(bucket) = CosBucketRow::from_pg_row(&row) {
                match test_bucket_connection(state, &bucket).await {
                    Ok(_) => verified.push(bucket.bucket_name),
                    Err(error) => last_error = Some(error),
                }
            }
        }
        if !verified.is_empty() {
            return Ok(json!({
                "ok": true,
                "scoped_account": true,
                "bucket_count": verified.len(),
                "message": format!(
                    "最小权限子账号鉴权通过（无全局列举桶权限），已通过授权前缀验证存储桶：{}。",
                    verified.join(", ")
                )
            }));
        }
        if let Some(error) = last_error {
            return Err(error);
        }
    }

    Ok(json!({
        "ok": true,
        "scoped_account": true,
        "bucket_count": 0,
        "message": "SecretId / SecretKey 签名校验有效，但该子账号无全局 GetService（列举全部存储桶）权限。请直接点击「新增存储桶」，手动填写存储桶名称与授权根前缀后测试存储桶连通性。"
    }))
}

pub async fn inspect_bucket_cors(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    expected_origin: &str,
) -> Result<Value, (StatusCode, String)> {
    let mut query_params = BTreeMap::new();
    query_params.insert("cors".to_string(), String::new());
    let response = signed_cos_request(
        state,
        bucket,
        reqwest::Method::GET,
        "/",
        &query_params,
        &BTreeMap::new(),
        None,
    )
    .await?;
    let status = response.status();
    let body_text = response.text().await.unwrap_or_default();
    if status == reqwest::StatusCode::NOT_FOUND
        || parse_cos_error_xml(&body_text).0 == "NoSuchCORSConfiguration"
    {
        return Ok(json!({ "cors_ready": false, "status": "missing", "rules": [] }));
    }
    if is_access_denied_error(status, &body_text) {
        return Ok(json!({ "cors_ready": Value::Null, "status": "unknown", "rules": [] }));
    }
    if !status.is_success() {
        return Err(format_cos_http_error(
            status,
            &body_text,
            "查询存储桶 CORS 规则",
        ));
    }
    let rules = parse_cors_rules_xml(&body_text);
    let ready = evaluate_cors_ready(&rules, expected_origin);
    Ok(json!({
        "cors_ready": ready,
        "status": if ready { "ready" } else { "missing" },
        "rules": rules
    }))
}

pub async fn configure_bucket_cors(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    allowed_origins: &[String],
) -> Result<Value, (StatusCode, String)> {
    let origins: Vec<String> = allowed_origins
        .iter()
        .map(|origin| origin.trim().to_string())
        .filter(|origin| !origin.is_empty())
        .collect();
    let effective_origins = if origins.is_empty() {
        vec!["*".to_string()]
    } else {
        origins
    };
    let xml = build_cors_xml(&effective_origins);
    let md5_base64 = compute_content_md5_base64(xml.as_bytes());
    let mut query_params = BTreeMap::new();
    query_params.insert("cors".to_string(), String::new());
    let mut extra_headers = BTreeMap::new();
    extra_headers.insert("content-type".to_string(), "application/xml".to_string());
    extra_headers.insert("content-md5".to_string(), md5_base64);

    let response = signed_cos_request(
        state,
        bucket,
        reqwest::Method::PUT,
        "/",
        &query_params,
        &extra_headers,
        Some(xml.into_bytes()),
    )
    .await?;
    let status = response.status();
    let body_text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format_cos_http_error(
            status,
            &body_text,
            "配置存储桶 CORS 规则",
        ));
    }
    let expected = effective_origins.first().map(String::as_str).unwrap_or("*");
    inspect_bucket_cors(state, bucket, expected).await
}

pub async fn test_bucket_connection(
    state: &CosPluginState,
    bucket: &CosBucketRow,
) -> Result<Value, (StatusCode, String)> {
    let clean_root = normalize_relative_path(&bucket.root_prefix, true)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let scoped_prefix = bucket
        .full_key("", !clean_root.is_empty())
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let mut probe_mode = "prefix_list";
    if let Err(list_error) = list_bucket_objects(state, bucket, "", "", "", 1, false).await {
        let head_response = signed_cos_request(
            state,
            bucket,
            reqwest::Method::HEAD,
            "/",
            &BTreeMap::new(),
            &BTreeMap::new(),
            None,
        )
        .await;
        match head_response {
            Ok(response) if response.status().is_success() => {
                probe_mode = "head_bucket";
            }
            _ => {
                if list_error.0 == StatusCode::FORBIDDEN && clean_root.is_empty() {
                    return Err((
                        StatusCode::FORBIDDEN,
                        "存储桶访问被拒绝（AccessDenied）：如果该子账号仅拥有指定目录权限，请在存储桶配置中填写「挂载根前缀」后重试。".to_string(),
                    ));
                }
                return Err(list_error);
            }
        }
    }

    let cors_inspection = inspect_bucket_cors(state, bucket, "").await?;
    let prefix_hint = if scoped_prefix.is_empty() {
        String::new()
    } else {
        format!("（授权前缀：{scoped_prefix}）")
    };
    Ok(json!({
        "ok": true,
        "bucket_name": bucket.bucket_name,
        "region": bucket.region,
        "probe_mode": probe_mode,
        "cors_ready": cors_inspection["cors_ready"],
        "cors_status": cors_inspection["status"],
        "message": format!("存储桶 {}（{}）{}连通正常。", bucket.bucket_name, bucket.region, prefix_hint)
    }))
}

pub async fn list_bucket_objects(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    prefix: &str,
    search: &str,
    continuation_token: &str,
    max_keys: usize,
    recursive: bool,
) -> Result<Value, (StatusCode, String)> {
    let clean_prefix = normalize_relative_path(prefix, true)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let clean_search = search.trim();
    let full_prefix = bucket
        .full_key(&clean_prefix, !clean_prefix.is_empty())
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let query_prefix = if !clean_search.is_empty() && !clean_search.contains('/') {
        format!("{full_prefix}{clean_search}")
    } else if !clean_search.is_empty() {
        bucket
            .full_key(clean_search, false)
            .map_err(|message| (StatusCode::BAD_REQUEST, message))?
    } else {
        full_prefix.clone()
    };

    let clamped_max_keys = max_keys.clamp(1, 1000);
    let mut query_params = BTreeMap::new();
    query_params.insert("list-type".to_string(), "2".to_string());
    query_params.insert("max-keys".to_string(), clamped_max_keys.to_string());
    if !recursive {
        query_params.insert("delimiter".to_string(), "/".to_string());
    }
    if !query_prefix.is_empty() {
        query_params.insert("prefix".to_string(), query_prefix);
    }
    if !continuation_token.trim().is_empty() {
        query_params.insert(
            "continuation-token".to_string(),
            continuation_token.trim().to_string(),
        );
    }

    let response = signed_cos_request(
        state,
        bucket,
        reqwest::Method::GET,
        "/",
        &query_params,
        &BTreeMap::new(),
        None,
    )
    .await?;
    let status = response.status();
    let xml = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format_cos_http_error(status, &xml, "列举存储桶对象"));
    }

    let mut entries = Vec::new();
    for block in extract_xml_blocks(&xml, "CommonPrefixes") {
        let raw_key = extract_xml_tag(&block, "Prefix");
        let relative = bucket
            .relative_key(&raw_key)
            .trim_end_matches('/')
            .to_string();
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
        let size = extract_xml_tag(&block, "Size").parse::<i64>().unwrap_or(0);
        let etag = extract_xml_tag(&block, "ETag").trim_matches('"').to_string();
        let storage_class = extract_xml_tag(&block, "StorageClass");
        let last_modified = extract_xml_tag(&block, "LastModified");
        let mtime_ms = DateTime::parse_from_rfc3339(&last_modified)
            .map(|parsed| parsed.timestamp_millis())
            .unwrap_or(0);
        let urls = bucket
            .build_urls(&relative, false)
            .unwrap_or_else(|_| json!({}));
        entries.push(json!({
            "name": name,
            "path": relative,
            "full_key": urls["full_key"],
            "is_dir": false,
            "size": size,
            "mtime_ms": mtime_ms,
            "storage_class": if storage_class.is_empty() { "STANDARD".to_string() } else { storage_class },
            "etag": etag,
            "content_type": guess_content_type(&name),
            "origin_url": urls["origin_url"],
            "cdn_url": urls["cdn_url"],
            "public_url": urls["public_url"],
            "cos_uri": urls["cos_uri"]
        }));
    }

    let is_truncated = extract_xml_tag(&xml, "IsTruncated").eq_ignore_ascii_case("true");
    let raw_next_token = extract_xml_tag(&xml, "NextContinuationToken");
    let next_token = if is_truncated {
        raw_next_token
    } else {
        String::new()
    };

    Ok(json!({
        "path": clean_prefix,
        "prefix": clean_prefix,
        "search": clean_search,
        "entries": entries,
        "is_truncated": is_truncated,
        "next_continuation_token": next_token
    }))
}

pub async fn head_bucket_object(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    relative_path: &str,
) -> Result<Value, (StatusCode, String)> {
    let clean_path = normalize_relative_path(relative_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let target_key = bucket
        .full_key(&clean_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let response = signed_cos_request(
        state,
        bucket,
        reqwest::Method::HEAD,
        &format!("/{target_key}"),
        &BTreeMap::new(),
        &BTreeMap::new(),
        None,
    )
    .await?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err((StatusCode::NOT_FOUND, "目标 COS 对象不存在。".to_string()));
    }
    if !status.is_success() {
        let body_text = response.text().await.unwrap_or_default();
        return Err(format_cos_http_error(status, &body_text, "查询对象元信息"));
    }

    let response_headers = response.headers();
    let header_text = |name: &str| -> String {
        response_headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string()
    };
    let size = header_text("content-length").parse::<i64>().unwrap_or(0);
    let etag = header_text("etag").trim_matches('"').to_string();
    let raw_content_type = header_text("content-type");
    let content_type = if raw_content_type.is_empty() {
        guess_content_type(&clean_path).to_string()
    } else {
        raw_content_type
    };
    let cache_control = header_text("cache-control");
    let content_disposition = header_text("content-disposition");
    let content_encoding = header_text("content-encoding");
    let raw_storage_class = header_text("x-cos-storage-class");
    let storage_class = if raw_storage_class.is_empty() {
        "STANDARD".to_string()
    } else {
        raw_storage_class
    };
    let version_id = header_text("x-cos-version-id");
    let last_modified = header_text("last-modified");

    let mut custom_metadata = Map::new();
    for (name, value) in response_headers {
        let lower = name.as_str().to_ascii_lowercase();
        if let Some(meta_key) = lower.strip_prefix("x-cos-meta-") {
            if let Ok(meta_value) = value.to_str() {
                custom_metadata.insert(meta_key.to_string(), Value::String(meta_value.to_string()));
            }
        }
    }

    let mut acl_params = BTreeMap::new();
    acl_params.insert("acl".to_string(), String::new());
    let acl_value = match signed_cos_request(
        state,
        bucket,
        reqwest::Method::GET,
        &format!("/{target_key}"),
        &acl_params,
        &BTreeMap::new(),
        None,
    )
    .await
    {
        Ok(acl_response) if acl_response.status().is_success() => {
            let acl_xml = acl_response.text().await.unwrap_or_default();
            parse_acl_grants_xml(&acl_xml)
        }
        _ => "default".to_string(),
    };

    let name = clean_path.rsplit('/').next().unwrap_or(&clean_path).to_string();
    let urls = bucket
        .build_urls(&clean_path, false)
        .unwrap_or_else(|_| json!({}));
    Ok(json!({
        "name": name,
        "path": clean_path,
        "full_key": target_key,
        "size": size,
        "etag": etag,
        "content_type": content_type,
        "cache_control": cache_control,
        "content_disposition": content_disposition,
        "content_encoding": content_encoding,
        "storage_class": storage_class,
        "version_id": version_id,
        "last_modified": last_modified,
        "acl": acl_value,
        "metadata": custom_metadata,
        "origin_url": urls["origin_url"],
        "cdn_url": urls["cdn_url"],
        "public_url": urls["public_url"],
        "cos_uri": urls["cos_uri"]
    }))
}

fn build_put_object_headers(
    bucket: &CosBucketRow,
    clean_path: &str,
    options: &PutObjectOptions,
) -> (BTreeMap<String, String>, String) {
    let resolved_content_type = if options.content_type.trim().is_empty() {
        guess_content_type(clean_path).to_string()
    } else {
        options.content_type.trim().to_string()
    };
    let resolved_acl = if options.acl.trim().is_empty() {
        bucket.default_acl.trim().to_string()
    } else {
        options.acl.trim().to_string()
    };
    let resolved_storage_class = {
        let requested = normalize_storage_class(&options.storage_class);
        if requested.is_empty() {
            normalize_storage_class(&bucket.default_storage_class)
        } else {
            requested
        }
    };
    let resolved_cache_control = if options.cache_control.trim().is_empty() {
        bucket.default_cache_control.trim().to_string()
    } else {
        options.cache_control.trim().to_string()
    };

    let mut headers = BTreeMap::new();
    headers.insert("content-type".to_string(), resolved_content_type.clone());
    if !resolved_storage_class.is_empty() {
        headers.insert("x-cos-storage-class".to_string(), resolved_storage_class);
    }
    if !resolved_cache_control.is_empty() {
        headers.insert("cache-control".to_string(), resolved_cache_control);
    }
    if !resolved_acl.is_empty() && resolved_acl != "default" {
        headers.insert("x-cos-acl".to_string(), resolved_acl);
    }
    for (meta_key, meta_value) in &options.metadata {
        let cleaned_key = meta_key.trim();
        if cleaned_key.is_empty() {
            continue;
        }
        let header_key = if cleaned_key.to_ascii_lowercase().starts_with("x-cos-meta-") {
            cleaned_key.to_ascii_lowercase()
        } else {
            format!("x-cos-meta-{}", cleaned_key.to_ascii_lowercase())
        };
        headers.insert(header_key, meta_value.clone());
    }
    (headers, resolved_content_type)
}

fn rewrite_storage_class_for_maz(headers: &mut BTreeMap<String, String>) -> bool {
    let Some(current_class) = headers.get("x-cos-storage-class").cloned() else {
        return false;
    };
    if let Some(mapped) = map_saz_to_maz_storage_class(&current_class) {
        headers.insert("x-cos-storage-class".to_string(), mapped.to_string());
    } else {
        headers.remove("x-cos-storage-class");
    }
    true
}

async fn put_bucket_object_multipart(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    target_key: &str,
    payload: &[u8],
    initial_headers: BTreeMap<String, String>,
) -> Result<String, (StatusCode, String)> {
    let uri_pathname = format!("/{target_key}");
    let mut init_params = BTreeMap::new();
    init_params.insert("uploads".to_string(), String::new());

    let mut headers = initial_headers;
    let init_response = signed_cos_request(
        state,
        bucket,
        reqwest::Method::POST,
        &uri_pathname,
        &init_params,
        &headers,
        None,
    )
    .await?;
    let init_status = init_response.status();
    let init_body = init_response.text().await.unwrap_or_default();
    let upload_id = if init_status.is_success() {
        extract_xml_tag(&init_body, "UploadId")
    } else if is_saz_on_maz_error(&init_body) && rewrite_storage_class_for_maz(&mut headers) {
        let retry_response = signed_cos_request(
            state,
            bucket,
            reqwest::Method::POST,
            &uri_pathname,
            &init_params,
            &headers,
            None,
        )
        .await?;
        let retry_status = retry_response.status();
        let retry_body = retry_response.text().await.unwrap_or_default();
        if !retry_status.is_success() {
            return Err(format_cos_http_error(
                retry_status,
                &retry_body,
                "初始化 COS 分片上传",
            ));
        }
        extract_xml_tag(&retry_body, "UploadId")
    } else {
        return Err(format_cos_http_error(
            init_status,
            &init_body,
            "初始化 COS 分片上传",
        ));
    };

    if upload_id.is_empty() {
        return Err((
            StatusCode::BAD_GATEWAY,
            "初始化 COS 分片上传失败：响应缺少 UploadId。".to_string(),
        ));
    }

    let mut completed_parts: Vec<(usize, String)> = Vec::new();
    for (part_index, chunk) in payload.chunks(MULTIPART_PART_SIZE_BYTES).enumerate() {
        let part_number = part_index + 1;
        let mut part_params = BTreeMap::new();
        part_params.insert("partNumber".to_string(), part_number.to_string());
        part_params.insert("uploadId".to_string(), upload_id.clone());

        let part_result = signed_cos_request(
            state,
            bucket,
            reqwest::Method::PUT,
            &uri_pathname,
            &part_params,
            &BTreeMap::new(),
            Some(chunk.to_vec()),
        )
        .await;
        match part_result {
            Ok(part_response) if part_response.status().is_success() => {
                let etag = part_response
                    .headers()
                    .get("etag")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("")
                    .trim_matches('"')
                    .to_string();
                completed_parts.push((part_number, etag));
            }
            Ok(part_response) => {
                let status = part_response.status();
                let body_text = part_response.text().await.unwrap_or_default();
                let mut abort_params = BTreeMap::new();
                abort_params.insert("uploadId".to_string(), upload_id.clone());
                let _ = signed_cos_request(
                    state,
                    bucket,
                    reqwest::Method::DELETE,
                    &uri_pathname,
                    &abort_params,
                    &BTreeMap::new(),
                    None,
                )
                .await;
                return Err(format_cos_http_error(
                    status,
                    &body_text,
                    "分片上传 COS 对象",
                ));
            }
            Err(error) => {
                let mut abort_params = BTreeMap::new();
                abort_params.insert("uploadId".to_string(), upload_id.clone());
                let _ = signed_cos_request(
                    state,
                    bucket,
                    reqwest::Method::DELETE,
                    &uri_pathname,
                    &abort_params,
                    &BTreeMap::new(),
                    None,
                )
                .await;
                return Err(error);
            }
        }
    }

    let complete_xml = build_complete_multipart_xml(&completed_parts);
    let mut complete_params = BTreeMap::new();
    complete_params.insert("uploadId".to_string(), upload_id);
    let mut complete_headers = BTreeMap::new();
    complete_headers.insert("content-type".to_string(), "application/xml".to_string());

    let complete_response = signed_cos_request(
        state,
        bucket,
        reqwest::Method::POST,
        &uri_pathname,
        &complete_params,
        &complete_headers,
        Some(complete_xml.into_bytes()),
    )
    .await?;
    let complete_status = complete_response.status();
    let complete_body = complete_response.text().await.unwrap_or_default();
    if !complete_status.is_success() {
        return Err(format_cos_http_error(
            complete_status,
            &complete_body,
            "完成 COS 分片上传",
        ));
    }
    Ok(extract_xml_tag(&complete_body, "ETag")
        .trim_matches('"')
        .to_string())
}

pub async fn put_bucket_object_bytes(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    relative_path: &str,
    payload: Vec<u8>,
    options: PutObjectOptions,
) -> Result<Value, (StatusCode, String)> {
    let clean_path = normalize_relative_path(relative_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let target_key = bucket
        .full_key(&clean_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let size_bytes = payload.len() as i64;
    let (mut headers, resolved_content_type) = build_put_object_headers(bucket, &clean_path, &options);

    let etag = if payload.len() > MULTIPART_THRESHOLD_BYTES {
        put_bucket_object_multipart(state, bucket, &target_key, &payload, headers).await?
    } else {
        let response = signed_cos_request(
            state,
            bucket,
            reqwest::Method::PUT,
            &format!("/{target_key}"),
            &BTreeMap::new(),
            &headers,
            Some(payload.clone()),
        )
        .await?;
        let status = response.status();
        if status.is_success() {
            response
                .headers()
                .get("etag")
                .and_then(|value| value.to_str().ok())
                .unwrap_or("")
                .trim_matches('"')
                .to_string()
        } else {
            let body_text = response.text().await.unwrap_or_default();
            if is_saz_on_maz_error(&body_text) && rewrite_storage_class_for_maz(&mut headers) {
                let retry_response = signed_cos_request(
                    state,
                    bucket,
                    reqwest::Method::PUT,
                    &format!("/{target_key}"),
                    &BTreeMap::new(),
                    &headers,
                    Some(payload),
                )
                .await?;
                let retry_status = retry_response.status();
                if !retry_status.is_success() {
                    let retry_body = retry_response.text().await.unwrap_or_default();
                    return Err(format_cos_http_error(
                        retry_status,
                        &retry_body,
                        "上传对象到 COS",
                    ));
                }
                retry_response
                    .headers()
                    .get("etag")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("")
                    .trim_matches('"')
                    .to_string()
            } else {
                return Err(format_cos_http_error(status, &body_text, "上传对象到 COS"));
            }
        }
    };

    let urls = bucket
        .build_urls(&clean_path, false)
        .unwrap_or_else(|_| json!({}));
    Ok(json!({
        "path": clean_path,
        "full_key": target_key,
        "etag": etag,
        "size_bytes": size_bytes,
        "content_type": resolved_content_type,
        "origin_url": urls["origin_url"],
        "cdn_url": urls["cdn_url"],
        "public_url": urls["public_url"],
        "cos_uri": urls["cos_uri"]
    }))
}

pub async fn download_bucket_object_response(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    relative_path: &str,
) -> Result<(String, reqwest::Response), (StatusCode, String)> {
    let clean_path = normalize_relative_path(relative_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let target_key = bucket
        .full_key(&clean_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let response = signed_cos_request(
        state,
        bucket,
        reqwest::Method::GET,
        &format!("/{target_key}"),
        &BTreeMap::new(),
        &BTreeMap::new(),
        None,
    )
    .await?;
    let status = response.status();
    if !status.is_success() {
        let body_text = response.text().await.unwrap_or_default();
        return Err(format_cos_http_error(status, &body_text, "下载 COS 对象"));
    }
    Ok((clean_path, response))
}

pub async fn read_bucket_object_bytes(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    relative_path: &str,
    max_bytes: Option<usize>,
) -> Result<(String, Vec<u8>, String, String), (StatusCode, String)> {
    let (clean_path, mut response) =
        download_bucket_object_response(state, bucket, relative_path).await?;
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
        .unwrap_or_else(|| guess_content_type(&clean_path).to_string());
    let etag = response
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .trim_matches('"')
        .to_string();

    if let Some(limit) = max_bytes {
        if let Some(declared_length) = response
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|text| text.parse::<usize>().ok())
        {
            if declared_length > limit {
                return Err((
                    StatusCode::PAYLOAD_TOO_LARGE,
                    format!(
                        "文件体积超过在线预览编辑上限（{} MB），请下载查看。",
                        limit / (1024 * 1024)
                    ),
                ));
            }
        }
    }

    let mut collected = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        (
            StatusCode::BAD_GATEWAY,
            format!("读取 COS 对象内容失败：{error}"),
        )
    })? {
        collected.extend_from_slice(&chunk);
        if let Some(limit) = max_bytes {
            if collected.len() > limit {
                return Err((
                    StatusCode::PAYLOAD_TOO_LARGE,
                    format!(
                        "文件体积超过在线预览编辑上限（{} MB），请下载查看。",
                        limit / (1024 * 1024)
                    ),
                ));
            }
        }
    }
    Ok((clean_path, collected, content_type, etag))
}

pub async fn read_bucket_object_text(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    relative_path: &str,
) -> Result<(String, String), (StatusCode, String)> {
    let (clean_path, raw_bytes, _, _) =
        read_bucket_object_bytes(state, bucket, relative_path, Some(MAX_TEXT_EDIT_BYTES)).await?;
    let text = String::from_utf8(raw_bytes).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "当前文件不是 UTF-8 文本格式，无法在线编辑。".to_string(),
        )
    })?;
    Ok((clean_path, text))
}

pub async fn write_bucket_object_text(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    relative_path: &str,
    content: &str,
    content_type: &str,
) -> Result<Value, (StatusCode, String)> {
    let bytes = content.as_bytes().to_vec();
    if bytes.len() > MAX_TEXT_EDIT_BYTES {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "文本内容超过在线编辑上限（{} MB）。",
                MAX_TEXT_EDIT_BYTES / (1024 * 1024)
            ),
        ));
    }
    let resolved_content_type = if content_type.trim().is_empty() {
        guess_content_type(relative_path).to_string()
    } else {
        content_type.trim().to_string()
    };
    put_bucket_object_bytes(
        state,
        bucket,
        relative_path,
        bytes,
        PutObjectOptions {
            content_type: resolved_content_type,
            ..Default::default()
        },
    )
    .await
}

pub async fn mkdir_bucket_object(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    relative_path: &str,
) -> Result<Value, (StatusCode, String)> {
    let clean_path = normalize_relative_path(relative_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let target_key = bucket
        .full_key(&clean_path, true)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let response = signed_cos_request(
        state,
        bucket,
        reqwest::Method::PUT,
        &format!("/{target_key}"),
        &BTreeMap::new(),
        &BTreeMap::new(),
        Some(Vec::new()),
    )
    .await?;
    let status = response.status();
    if !status.is_success() {
        let body_text = response.text().await.unwrap_or_default();
        return Err(format_cos_http_error(status, &body_text, "创建目录"));
    }
    Ok(json!({ "path": clean_path, "full_key": target_key }))
}

pub async fn copy_move_bucket_object(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    source_path: &str,
    target_path: &str,
    options: CopyObjectOptions,
) -> Result<Value, (StatusCode, String)> {
    let clean_source = normalize_relative_path(source_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let clean_target = normalize_relative_path(target_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let source_key = bucket
        .full_key(&clean_source, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let target_key = bucket
        .full_key(&clean_target, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;

    let copy_source = format!(
        "{}.cos.{}.myqcloud.com/{}",
        bucket.bucket_name,
        bucket.region,
        encode_cos_key(&source_key)
    );
    let directive = if options.metadata_directive.trim().is_empty() {
        "Copy".to_string()
    } else {
        options.metadata_directive.trim().to_string()
    };

    let mut headers = BTreeMap::new();
    headers.insert("x-cos-copy-source".to_string(), copy_source);
    headers.insert("x-cos-metadata-directive".to_string(), directive.clone());
    let normalized_storage_class = normalize_storage_class(&options.storage_class);
    if !normalized_storage_class.is_empty() {
        headers.insert("x-cos-storage-class".to_string(), normalized_storage_class);
    }
    if directive == "Replaced" {
        if !options.content_type.trim().is_empty() {
            headers.insert("content-type".to_string(), options.content_type.trim().to_string());
        }
        if !options.cache_control.trim().is_empty() {
            headers.insert("cache-control".to_string(), options.cache_control.trim().to_string());
        }
        if !options.content_disposition.trim().is_empty() {
            headers.insert(
                "content-disposition".to_string(),
                options.content_disposition.trim().to_string(),
            );
        }
        if !options.content_encoding.trim().is_empty() {
            headers.insert(
                "content-encoding".to_string(),
                options.content_encoding.trim().to_string(),
            );
        }
        if let Some(metadata_map) = &options.metadata {
            for (meta_key, meta_value) in metadata_map {
                let cleaned_key = meta_key.trim();
                if cleaned_key.is_empty() {
                    continue;
                }
                let header_key = if cleaned_key.to_ascii_lowercase().starts_with("x-cos-meta-") {
                    cleaned_key.to_ascii_lowercase()
                } else {
                    format!("x-cos-meta-{}", cleaned_key.to_ascii_lowercase())
                };
                headers.insert(header_key, meta_value.clone());
            }
        }
    }

    let action_label = if options.move_object { "移动对象" } else { "复制对象" };
    let copy_response = signed_cos_request(
        state,
        bucket,
        reqwest::Method::PUT,
        &format!("/{target_key}"),
        &BTreeMap::new(),
        &headers,
        None,
    )
    .await?;
    let copy_status = copy_response.status();
    let copy_body = copy_response.text().await.unwrap_or_default();
    if !copy_status.is_success() {
        if is_saz_on_maz_error(&copy_body) && rewrite_storage_class_for_maz(&mut headers) {
            let retry_response = signed_cos_request(
                state,
                bucket,
                reqwest::Method::PUT,
                &format!("/{target_key}"),
                &BTreeMap::new(),
                &headers,
                None,
            )
            .await?;
            let retry_status = retry_response.status();
            let retry_body = retry_response.text().await.unwrap_or_default();
            if !retry_status.is_success() {
                return Err(format_cos_http_error(retry_status, &retry_body, action_label));
            }
        } else {
            return Err(format_cos_http_error(copy_status, &copy_body, action_label));
        }
    }

    if options.move_object && source_key != target_key {
        let delete_response = signed_cos_request(
            state,
            bucket,
            reqwest::Method::DELETE,
            &format!("/{source_key}"),
            &BTreeMap::new(),
            &BTreeMap::new(),
            None,
        )
        .await?;
        let delete_status = delete_response.status();
        if !delete_status.is_success() && delete_status != reqwest::StatusCode::NOT_FOUND {
            let delete_body = delete_response.text().await.unwrap_or_default();
            return Err(format_cos_http_error(delete_status, &delete_body, "删除原对象"));
        }
    }

    let urls = bucket
        .build_urls(&clean_target, false)
        .unwrap_or_else(|_| json!({}));
    Ok(json!({
        "source_path": clean_source,
        "target_path": clean_target,
        "full_key": target_key,
        "origin_url": urls["origin_url"],
        "cdn_url": urls["cdn_url"],
        "public_url": urls["public_url"]
    }))
}

pub async fn update_bucket_object_metadata(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    relative_path: &str,
    options: UpdateObjectMetaOptions,
) -> Result<Value, (StatusCode, String)> {
    let current = head_bucket_object(state, bucket, relative_path).await?;
    let need_replace = options.content_type.is_some()
        || options.cache_control.is_some()
        || options.content_disposition.is_some()
        || options.content_encoding.is_some()
        || options.storage_class.is_some()
        || options.metadata.is_some();

    if need_replace {
        let current_metadata = current
            .get("metadata")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .map(|(meta_key, meta_value)| {
                        (
                            meta_key.clone(),
                            meta_value.as_str().unwrap_or("").to_string(),
                        )
                    })
                    .collect::<BTreeMap<_, _>>()
            })
            .unwrap_or_default();
        copy_move_bucket_object(
            state,
            bucket,
            relative_path,
            relative_path,
            CopyObjectOptions {
                move_object: false,
                metadata_directive: "Replaced".to_string(),
                content_type: options.content_type.unwrap_or_else(|| {
                    current["content_type"].as_str().unwrap_or("").to_string()
                }),
                cache_control: options.cache_control.unwrap_or_else(|| {
                    current["cache_control"].as_str().unwrap_or("").to_string()
                }),
                content_disposition: options.content_disposition.unwrap_or_else(|| {
                    current["content_disposition"]
                        .as_str()
                        .unwrap_or("")
                        .to_string()
                }),
                content_encoding: options.content_encoding.unwrap_or_else(|| {
                    current["content_encoding"]
                        .as_str()
                        .unwrap_or("")
                        .to_string()
                }),
                storage_class: options.storage_class.unwrap_or_else(|| {
                    current["storage_class"].as_str().unwrap_or("").to_string()
                }),
                metadata: Some(options.metadata.unwrap_or(current_metadata)),
            },
        )
        .await?;
    }

    if let Some(acl_value) = options.acl.as_deref() {
        let trimmed_acl = acl_value.trim();
        if matches!(trimmed_acl, "default" | "private" | "public-read") {
            let clean_path = normalize_relative_path(relative_path, false)
                .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
            let target_key = bucket
                .full_key(&clean_path, false)
                .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
            let mut acl_params = BTreeMap::new();
            acl_params.insert("acl".to_string(), String::new());
            let mut acl_headers = BTreeMap::new();
            acl_headers.insert("x-cos-acl".to_string(), trimmed_acl.to_string());
            let acl_response = signed_cos_request(
                state,
                bucket,
                reqwest::Method::PUT,
                &format!("/{target_key}"),
                &acl_params,
                &acl_headers,
                None,
            )
            .await?;
            let acl_status = acl_response.status();
            if !acl_status.is_success() {
                let body_text = acl_response.text().await.unwrap_or_default();
                return Err(format_cos_http_error(
                    acl_status,
                    &body_text,
                    "更新对象访问权限 ACL",
                ));
            }
        }
    }

    head_bucket_object(state, bucket, relative_path).await
}

pub async fn list_bucket_object_versions(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    relative_path: &str,
) -> Result<Vec<Value>, (StatusCode, String)> {
    let clean_path = normalize_relative_path(relative_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let target_key = bucket
        .full_key(&clean_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let mut query_params = BTreeMap::new();
    query_params.insert("versions".to_string(), String::new());
    query_params.insert("prefix".to_string(), target_key.clone());
    query_params.insert("max-keys".to_string(), "50".to_string());

    let response = signed_cos_request(
        state,
        bucket,
        reqwest::Method::GET,
        "/",
        &query_params,
        &BTreeMap::new(),
        None,
    )
    .await?;
    let status = response.status();
    let xml = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format_cos_http_error(status, &xml, "查询对象历史版本"));
    }
    Ok(parse_object_versions_xml(&xml, &target_key))
}

async fn list_all_keys_under_prefix(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    prefix_key: &str,
) -> Result<Vec<String>, (StatusCode, String)> {
    let mut keys = Vec::new();
    let mut continuation_token = String::new();
    loop {
        let mut query_params = BTreeMap::new();
        query_params.insert("list-type".to_string(), "2".to_string());
        query_params.insert("max-keys".to_string(), "500".to_string());
        if !prefix_key.is_empty() {
            query_params.insert("prefix".to_string(), prefix_key.to_string());
        }
        if !continuation_token.is_empty() {
            query_params.insert(
                "continuation-token".to_string(),
                continuation_token.clone(),
            );
        }
        let response = signed_cos_request(
            state,
            bucket,
            reqwest::Method::GET,
            "/",
            &query_params,
            &BTreeMap::new(),
            None,
        )
        .await?;
        let status = response.status();
        let xml = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format_cos_http_error(status, &xml, "列举待删除 COS 对象"));
        }
        for block in extract_xml_blocks(&xml, "Contents") {
            let object_key = extract_xml_tag(&block, "Key");
            if !object_key.is_empty() {
                keys.push(object_key);
            }
        }
        let is_truncated = extract_xml_tag(&xml, "IsTruncated").eq_ignore_ascii_case("true");
        let next_token = extract_xml_tag(&xml, "NextContinuationToken");
        if !is_truncated || next_token.is_empty() {
            break;
        }
        continuation_token = next_token;
    }
    Ok(keys)
}

pub async fn delete_bucket_objects(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    relative_paths: &[String],
    recursive_dir: bool,
) -> Result<Value, (StatusCode, String)> {
    let mut keys_to_delete = Vec::new();
    for raw_path in relative_paths {
        let is_dir_hint = raw_path.ends_with('/');
        let clean_path = normalize_relative_path(raw_path, false)
            .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
        if recursive_dir || is_dir_hint {
            let prefix_key = bucket
                .full_key(&clean_path, true)
                .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
            let nested_keys = list_all_keys_under_prefix(state, bucket, &prefix_key).await?;
            keys_to_delete.extend(nested_keys);
            keys_to_delete.push(prefix_key);
        } else {
            let target_key = bucket
                .full_key(&clean_path, false)
                .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
            keys_to_delete.push(target_key);
        }
    }

    let mut seen = HashSet::new();
    let mut unique_keys = Vec::new();
    for key in keys_to_delete {
        if seen.insert(key.clone()) {
            unique_keys.push(key);
        }
    }

    let mut deleted_keys = Vec::new();
    let mut query_params = BTreeMap::new();
    query_params.insert("delete".to_string(), String::new());

    for batch in unique_keys.chunks(1000) {
        let xml = build_batch_delete_xml(batch);
        let md5_base64 = compute_content_md5_base64(xml.as_bytes());
        let mut extra_headers = BTreeMap::new();
        extra_headers.insert("content-type".to_string(), "application/xml".to_string());
        extra_headers.insert("content-md5".to_string(), md5_base64);

        let response = signed_cos_request(
            state,
            bucket,
            reqwest::Method::POST,
            "/",
            &query_params,
            &extra_headers,
            Some(xml.into_bytes()),
        )
        .await?;
        let status = response.status();
        let body_text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format_cos_http_error(
                status,
                &body_text,
                "批量删除 COS 对象",
            ));
        }
        let errors = extract_xml_blocks(&body_text, "Error");
        if !errors.is_empty() {
            let first_code = extract_xml_tag(&errors[0], "Code");
            let first_message = extract_xml_tag(&errors[0], "Message");
            return Err((
                StatusCode::BAD_GATEWAY,
                format!("批量删除 COS 对象部分失败（{first_code}）：{first_message}"),
            ));
        }
        deleted_keys.extend(batch.iter().cloned());
    }

    Ok(json!({
        "deleted_count": deleted_keys.len(),
        "deleted_keys": deleted_keys
    }))
}

pub async fn presign_bucket_object(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    relative_path: &str,
    method: &str,
    expires_seconds: i64,
    download_filename: &str,
) -> Result<Value, (StatusCode, String)> {
    let (account, secret_key) = resolve_bucket_credentials(state, bucket).await?;
    let clean_path = normalize_relative_path(relative_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let full_key = bucket
        .full_key(&clean_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let normalized_method = method.trim().to_ascii_uppercase();
    if !matches!(normalized_method.as_str(), "GET" | "PUT" | "HEAD") {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("不支持的预签名 HTTP 方法：{method}"),
        ));
    }
    let clamped_expires = expires_seconds.clamp(60, 2_592_000);
    let signed_url = build_presigned_url_with_key(
        &account.secret_id,
        &secret_key,
        bucket,
        &full_key,
        &normalized_method,
        clamped_expires,
        download_filename,
    )
    .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let urls = bucket
        .build_urls(&clean_path, false)
        .unwrap_or_else(|_| json!({}));
    Ok(json!({
        "path": clean_path,
        "full_key": full_key,
        "method": normalized_method,
        "expires_seconds": clamped_expires,
        "signed_url": signed_url,
        "origin_url": urls["origin_url"],
        "cdn_url": urls["cdn_url"]
    }))
}

pub async fn trigger_bucket_cdn_refresh(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    mode: &str,
    targets: &[String],
    flush_type: &str,
    operator_id: Option<i64>,
    source_channel: &str,
) -> Result<Value, (StatusCode, String)> {
    if !bucket.cdn_refresh_enabled {
        return Err((
            StatusCode::FORBIDDEN,
            format!("存储桶「{}」未启用 CDN 刷新能力。", bucket.name),
        ));
    }
    let resolved_targets = resolve_cdn_targets_for_bucket(bucket, targets, mode)?;
    let (account, secret_key) = resolve_bucket_credentials(state, bucket).await?;
    let joined_targets = resolved_targets.join(",");
    match execute_cdn_refresh_remote(
        &state.http_client,
        &account,
        &secret_key,
        mode,
        &resolved_targets,
        flush_type,
    )
    .await
    {
        Ok(result) => {
            state
                .record_audit(
                    bucket,
                    operator_id,
                    source_channel,
                    "cdn_refresh",
                    &joined_targets,
                    "",
                    0,
                    true,
                    "",
                    json!({
                        "mode": result["mode"],
                        "task_id": result["task_id"],
                        "target_count": result["target_count"]
                    }),
                )
                .await;
            Ok(result)
        }
        Err((status, message)) => {
            state
                .record_audit(
                    bucket,
                    operator_id,
                    source_channel,
                    "cdn_refresh",
                    &joined_targets,
                    "",
                    0,
                    false,
                    &message,
                    json!({
                        "mode": mode,
                        "targets": resolved_targets
                    }),
                )
                .await;
            Err((status, message))
        }
    }
}

pub async fn call_host_file_center_service(
    state: &CosPluginState,
    method: &str,
    payload: Value,
    forward_headers: Option<&HeaderMap>,
) -> Result<Value, (StatusCode, String)> {
    if state.host_url.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "未配置宿主服务地址 TASKNEXUS_HOST_URL，无法调用文件中心插件。".to_string(),
        ));
    }
    let endpoint = format!(
        "{}/_internal/host/services/file_center.storage/call",
        state.host_url
    );
    let mut request = state
        .http_client
        .post(&endpoint)
        .json(&json!({ "method": method, "payload": payload }));
    if !state.internal_token.trim().is_empty() {
        request = request.header("x-tasknexus-plugin-token", state.internal_token.trim());
    }
    if let Some(headers) = forward_headers {
        for header_name in [
            "x-tasknexus-user-id",
            "x-tasknexus-username",
            "x-tasknexus-role",
        ] {
            if let Some(header_value) = headers.get(header_name).and_then(|value| value.to_str().ok())
            {
                request = request.header(header_name, header_value);
            }
        }
    }
    let response = request.send().await.map_err(|error| {
        (
            StatusCode::BAD_GATEWAY,
            format!("调用文件中心跨插件服务（{method}）失败：{error}"),
        )
    })?;
    let status = response.status();
    let body_text = response.text().await.unwrap_or_default();
    let parsed: Value = serde_json::from_str(&body_text).unwrap_or_else(|_| json!({ "detail": body_text }));
    if !status.is_success() {
        let detail = parsed
            .get("detail")
            .or_else(|| parsed.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("未检测到已启用的文件中心（file_center）插件，无法执行内网文件中心联动。");
        let mapped_status = StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
        return Err((mapped_status, detail.to_string()));
    }
    Ok(parsed)
}

pub async fn read_bytes_from_file_center(
    state: &CosPluginState,
    source_slug: &str,
    relative_path: &str,
    forward_headers: Option<&HeaderMap>,
) -> Result<(String, Vec<u8>), (StatusCode, String)> {
    let resolved_slug_response = call_host_file_center_service(
        state,
        "resolve_source_slug",
        json!({ "source_slug": source_slug }),
        forward_headers,
    )
    .await?;
    let resolved_slug = resolved_slug_response
        .get("source_slug")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(source_slug)
        .to_string();

    if let Ok(read_response) = call_host_file_center_service(
        state,
        "read_bytes",
        json!({ "source_slug": resolved_slug, "path": relative_path }),
        forward_headers,
    )
    .await
    {
        if let Some(encoded) = read_response
            .get("content_base64")
            .or_else(|| read_response.get("bytes_base64"))
            .or_else(|| read_response.get("data_base64"))
            .and_then(Value::as_str)
        {
            let decoded = BASE64_STANDARD.decode(encoded.trim()).map_err(|error| {
                (
                    StatusCode::BAD_GATEWAY,
                    format!("解码文件中心返回的 Base64 字节流失败：{error}"),
                )
            })?;
            return Ok((resolved_slug, decoded));
        }
        if let Some(text) = read_response.get("content").and_then(Value::as_str) {
            return Ok((resolved_slug, text.as_bytes().to_vec()));
        }
    }

    let url_response = call_host_file_center_service(
        state,
        "get_url",
        json!({ "source_slug": resolved_slug, "path": relative_path }),
        forward_headers,
    )
    .await?;
    let download_url = url_response
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| value.starts_with("http://") || value.starts_with("https://"))
        .ok_or_else(|| {
            (
                StatusCode::BAD_GATEWAY,
                "文件中心未返回有效的内网下载地址，无法拉取源文件。".to_string(),
            )
        })?;
    let download_response = state
        .http_client
        .get(download_url)
        .send()
        .await
        .map_err(|error| {
            (
                StatusCode::BAD_GATEWAY,
                format!("从文件中心拉取文件失败：{error}"),
            )
        })?;
    if !download_response.status().is_success() {
        return Err((
            StatusCode::BAD_GATEWAY,
            format!(
                "从文件中心拉取文件失败（HTTP {}）。",
                download_response.status()
            ),
        ));
    }
    let bytes = download_response.bytes().await.map_err(|error| {
        (
            StatusCode::BAD_GATEWAY,
            format!("读取文件中心文件流失败：{error}"),
        )
    })?;
    Ok((resolved_slug, bytes.to_vec()))
}

pub async fn save_bytes_to_file_center(
    state: &CosPluginState,
    source_slug: &str,
    target_path: &str,
    payload: &[u8],
    forward_headers: Option<&HeaderMap>,
) -> Result<Value, (StatusCode, String)> {
    let encoded = BASE64_STANDARD.encode(payload);
    if let Ok(saved) = call_host_file_center_service(
        state,
        "save_bytes",
        json!({
            "source_slug": source_slug,
            "path": target_path,
            "relative_path": target_path,
            "content_base64": encoded
        }),
        forward_headers,
    )
    .await
    {
        return Ok(saved);
    }

    let text_content = std::str::from_utf8(payload).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "当前文件中心插件服务暂不支持二进制 save_bytes 写入。".to_string(),
        )
    })?;
    let write_response = call_host_file_center_service(
        state,
        "write_text",
        json!({
            "source_slug": source_slug,
            "path": target_path,
            "content": text_content
        }),
        forward_headers,
    )
    .await?;
    let url_response = call_host_file_center_service(
        state,
        "get_url",
        json!({
            "source_slug": source_slug,
            "path": target_path
        }),
        forward_headers,
    )
    .await
    .unwrap_or_else(|_| json!({}));
    let saved_path = write_response
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or(target_path);
    let public_url = url_response
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("");
    Ok(json!({
        "relative_path": saved_path,
        "size_bytes": payload.len() as i64,
        "public_url": public_url
    }))
}

pub async fn execute_file_center_import(
    state: &CosPluginState,
    bucket: &CosBucketRow,
    params: FileCenterImportParams,
    forward_headers: Option<&HeaderMap>,
) -> Result<Value, (StatusCode, String)> {
    if !bucket.allow_write {
        return Err((
            StatusCode::FORBIDDEN,
            format!("存储桶「{}」未开放写入权限。", bucket.name),
        ));
    }
    let clean_source = normalize_relative_path(&params.source_path, false)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let file_name = clean_source.rsplit('/').next().unwrap_or(&clean_source);
    let resolved_target = if !params.target_key.trim().is_empty() {
        normalize_relative_path(&params.target_key, false)
            .map_err(|message| (StatusCode::BAD_REQUEST, message))?
    } else {
        join_relative_path(&params.target_prefix, file_name)
            .map_err(|message| (StatusCode::BAD_REQUEST, message))?
    };

    if let Some(job_id) = params.job_id {
        let _ = sqlx::query(
            "UPDATE public.tencent_cos_costransferjob
             SET status = 'running', total_count = 1, progress_percent = 10
             WHERE id = $1",
        )
        .bind(job_id)
        .execute(&state.pool)
        .await;
    }

    let outcome: Result<(String, Value, i64), (StatusCode, String)> = async {
        let (resolved_source_slug, payload) = read_bytes_from_file_center(
            state,
            &params.source_slug,
            &clean_source,
            forward_headers,
        )
        .await?;
        let byte_count = payload.len() as i64;
        let upload_result = put_bucket_object_bytes(
            state,
            bucket,
            &resolved_target,
            payload,
            PutObjectOptions {
                content_type: String::new(),
                cache_control: params.cache_control.clone(),
                acl: params.acl.clone(),
                storage_class: params.storage_class.clone(),
                metadata: BTreeMap::new(),
            },
        )
        .await?;

        let mut cdn_task_id = String::new();
        if params.auto_purge_cdn
            && !bucket.cdn_domain.trim().is_empty()
            && bucket.cdn_refresh_enabled
        {
            let cdn_response = trigger_bucket_cdn_refresh(
                state,
                bucket,
                "url",
                std::slice::from_ref(&resolved_target),
                "flush",
                params.operator_id,
                &params.source_channel,
            )
            .await?;
            cdn_task_id = cdn_response
                .get("task_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
        }

        let mut summary = upload_result;
        if let Some(summary_object) = summary.as_object_mut() {
            summary_object.insert(
                "source_slug".to_string(),
                Value::String(resolved_source_slug.clone()),
            );
            summary_object.insert(
                "source_path".to_string(),
                Value::String(clean_source.clone()),
            );
            summary_object.insert("cdn_task_id".to_string(), Value::String(cdn_task_id));
        }
        Ok((resolved_source_slug, summary, byte_count))
    }
    .await;

    match outcome {
        Ok((resolved_source_slug, summary, byte_count)) => {
            let cdn_task_id = summary
                .get("cdn_task_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            state
                .record_audit(
                    bucket,
                    params.operator_id,
                    &params.source_channel,
                    "import_file_center",
                    &resolved_target,
                    &format!("{resolved_source_slug}:{clean_source}"),
                    byte_count,
                    true,
                    "",
                    json!({ "cdn_task_id": cdn_task_id }),
                )
                .await;
            if let Some(job_id) = params.job_id {
                let _ = sqlx::query(
                    "UPDATE public.tencent_cos_costransferjob
                     SET status = 'succeeded',
                         processed_count = 1,
                         total_bytes = $2,
                         transferred_bytes = $2,
                         progress_percent = 100,
                         result_json = $3,
                         error_message = '',
                         finished_at = NOW()
                     WHERE id = $1",
                )
                .bind(job_id)
                .bind(byte_count)
                .bind(&summary)
                .execute(&state.pool)
                .await;
            }
            Ok(summary)
        }
        Err((status, message)) => {
            state
                .record_audit(
                    bucket,
                    params.operator_id,
                    &params.source_channel,
                    "import_file_center",
                    &resolved_target,
                    &format!("{}:{clean_source}", params.source_slug),
                    0,
                    false,
                    &message,
                    json!({}),
                )
                .await;
            if let Some(job_id) = params.job_id {
                let truncated_error: String = message.chars().take(2000).collect();
                let _ = sqlx::query(
                    "UPDATE public.tencent_cos_costransferjob
                     SET status = 'failed',
                         error_message = $2,
                         finished_at = NOW()
                     WHERE id = $1",
                )
                .bind(job_id)
                .bind(&truncated_error)
                .execute(&state.pool)
                .await;
            }
            Err((status, message))
        }
    }
}
