use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::{Value, json};
use sqlx::Row;

use crate::auth::{
    PERMISSION_CDN_REFRESH, PERMISSION_VIEW, PERMISSION_WRITE, ensure_project_exists,
    resolve_authenticated_caller, verify_internal_token,
};
use crate::cos::{
    CopyObjectOptions, FileCenterImportParams, PutObjectOptions, copy_move_bucket_object,
    delete_bucket_objects, execute_file_center_import, head_bucket_object, list_bucket_objects,
    presign_bucket_object, put_bucket_object_bytes, read_bucket_object_bytes,
    read_bucket_object_text, resolve_account_secret_key, save_bytes_to_file_center,
    trigger_bucket_cdn_refresh, write_bucket_object_text,
};
use crate::signing::{join_relative_path, normalize_relative_path};
use crate::tc3::issue_sts_credentials_remote;
use crate::{
    CosPluginState, error_response, fetch_account_by_id, fetch_visible_buckets_for_caller,
    resolve_enabled_bucket,
};

pub async fn internal_health() -> Json<Value> {
    Json(json!({
        "ok": true,
        "plugin_id": "tencent_cos",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

pub async fn internal_manifest(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
) -> Response {
    if let Err((status, message)) = verify_internal_token(&headers, &state.internal_token) {
        return error_response(status, message);
    }
    let manifest: Value = serde_json::from_str(include_str!("../plugin.json"))
        .unwrap_or_else(|_| json!({ "id": "tencent_cos" }));
    Json(manifest).into_response()
}

pub async fn internal_hook(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
) -> Response {
    if let Err((status, message)) = verify_internal_token(&headers, &state.internal_token) {
        return error_response(status, message);
    }
    Json(json!({ "ok": true })).into_response()
}

fn value_as_trimmed_string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.trim().to_string(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}

fn value_as_optional_i64(value: Option<&Value>) -> Option<i64> {
    match value {
        Some(Value::Number(number)) => number.as_i64(),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                trimmed.parse::<i64>().ok()
            }
        }
        _ => None,
    }
}

fn value_as_bool(value: Option<&Value>, default_value: bool) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::String(text)) => {
            let lowered = text.trim().to_ascii_lowercase();
            if lowered.is_empty() {
                default_value
            } else {
                matches!(lowered.as_str(), "1" | "true" | "yes" | "on")
            }
        }
        Some(Value::Number(number)) => number.as_i64().unwrap_or(0) != 0,
        _ => default_value,
    }
}

fn parse_string_targets(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| {
                let text = value_as_trimmed_string(Some(item));
                if text.is_empty() { None } else { Some(text) }
            })
            .collect(),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Vec::new();
            }
            if trimmed.starts_with('[') {
                if let Ok(Value::Array(parsed)) = serde_json::from_str::<Value>(trimmed) {
                    return parsed
                        .iter()
                        .filter_map(|item| {
                            let item_text = value_as_trimmed_string(Some(item));
                            if item_text.is_empty() {
                                None
                            } else {
                                Some(item_text)
                            }
                        })
                        .collect();
                }
            }
            trimmed
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect()
        }
        _ => Vec::new(),
    }
}

fn parse_metadata_map(value: Option<&Value>) -> BTreeMap<String, String> {
    let mut metadata = BTreeMap::new();
    if let Some(Value::Object(entries)) = value {
        for (entry_key, entry_value) in entries {
            let cleaned_key = entry_key.trim();
            if cleaned_key.is_empty() {
                continue;
            }
            metadata.insert(
                cleaned_key.to_string(),
                value_as_trimmed_string(Some(entry_value)),
            );
        }
    }
    metadata
}

fn extract_bucket_reference(payload: &Value) -> String {
    for key in ["bucket", "bucket_slug", "bucket_id"] {
        let text = value_as_trimmed_string(payload.get(key));
        if !text.is_empty() {
            return text;
        }
    }
    String::new()
}

fn extract_object_path(payload: &Value) -> String {
    for key in ["object_path", "path", "key", "object_key"] {
        let text = value_as_trimmed_string(payload.get(key));
        if !text.is_empty() {
            return text;
        }
    }
    String::new()
}

async fn resolve_component_execution_context(
    state: &CosPluginState,
    context: &Value,
    headers: &HeaderMap,
) -> Result<(Option<i64>, Option<i64>), (StatusCode, String)> {
    let mut project_id = value_as_optional_i64(
        context
            .get("tn_project_id")
            .or_else(|| context.get("project_id")),
    );
    let mut operator_id = headers
        .get("x-tasknexus-user-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.trim().parse::<i64>().ok());

    if let Some(task_id) = value_as_optional_i64(
        context
            .get("tn_task_id")
            .or_else(|| context.get("task_id")),
    ) {
        if let Ok(Some(row)) = sqlx::query(
            "SELECT w.project_id::bigint AS project_id, t.created_by_id::bigint AS created_by_id
             FROM public.tasks_taskinstance t
             LEFT JOIN public.workflows_workflowdefinition w ON w.id = t.workflow_id
             WHERE t.id = $1
             LIMIT 1",
        )
        .bind(task_id)
        .fetch_optional(&state.pool)
        .await
        {
            if project_id.is_none() {
                project_id = row.try_get("project_id").ok().flatten();
            }
            if operator_id.is_none() {
                operator_id = row.try_get("created_by_id").ok().flatten();
            }
        }
    }

    if let Some(target_project_id) = project_id {
        ensure_project_exists(&state.pool, target_project_id).await?;
    }
    Ok((project_id, operator_id))
}

pub async fn internal_execute_component(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(component_code): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Err((status, message)) = verify_internal_token(&headers, &state.internal_token) {
        return error_response(status, message);
    }
    let inputs = body.get("inputs").cloned().unwrap_or_else(|| json!({}));
    let context = body.get("context").cloned().unwrap_or_else(|| json!({}));
    let (project_id, operator_id) =
        match resolve_component_execution_context(&state, &context, &headers).await {
            Ok(resolved) => resolved,
            Err((status, message)) => return error_response(status, message),
        };

    match component_code.as_str() {
        "cos_upload" => {
            let bucket_ref = extract_bucket_reference(&inputs);
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            if !bucket.allow_write {
                return error_response(
                    StatusCode::FORBIDDEN,
                    format!("存储桶「{}」未开放写入权限。", bucket.name),
                );
            }
            let source_type = {
                let raw = value_as_trimmed_string(inputs.get("source_type"));
                if raw.is_empty() {
                    "file_center".to_string()
                } else {
                    raw
                }
            };
            let raw_target = value_as_trimmed_string(inputs.get("target_path"));
            let acl = value_as_trimmed_string(inputs.get("acl"));
            let storage_class = value_as_trimmed_string(inputs.get("storage_class"));
            let content_type = value_as_trimmed_string(inputs.get("content_type"));
            let cache_control = value_as_trimmed_string(inputs.get("cache_control"));
            let auto_purge_cdn = value_as_bool(inputs.get("auto_purge_cdn"), false);
            let cdn_mode = {
                let raw = value_as_trimmed_string(inputs.get("cdn_refresh_mode"));
                if raw.is_empty() {
                    "url".to_string()
                } else {
                    raw
                }
            };

            let upload_result = match source_type.as_str() {
                "file_center" => {
                    let source_slug = value_as_trimmed_string(inputs.get("file_center_source"));
                    let source_path = value_as_trimmed_string(inputs.get("source_path"));
                    let is_dir_target = raw_target.ends_with('/') || raw_target.is_empty();
                    execute_file_center_import(
                        &state,
                        &bucket,
                        FileCenterImportParams {
                            source_slug,
                            source_path,
                            target_prefix: if is_dir_target {
                                raw_target.clone()
                            } else {
                                String::new()
                            },
                            target_key: if is_dir_target {
                                String::new()
                            } else {
                                raw_target.clone()
                            },
                            acl,
                            storage_class,
                            cache_control,
                            auto_purge_cdn: false,
                            operator_id,
                            source_channel: "workflow".to_string(),
                            job_id: None,
                        },
                        Some(&headers),
                    )
                    .await
                }
                "http_url" => {
                    let source_url = value_as_trimmed_string(inputs.get("source_path"));
                    if !source_url.starts_with("http://") && !source_url.starts_with("https://") {
                        return error_response(
                            StatusCode::BAD_REQUEST,
                            "HTTP 来源地址必须以 http:// 或 https:// 开头。",
                        );
                    }
                    let fetch_response = match state
                        .http_client
                        .get(&source_url)
                        .header("User-Agent", "TaskNexus-TencentCOS/1.0")
                        .send()
                        .await
                    {
                        Ok(response) if response.status().is_success() => response,
                        Ok(response) => {
                            return error_response(
                                StatusCode::BAD_GATEWAY,
                                format!("下载 HTTP 源文件失败（HTTP {}）。", response.status()),
                            );
                        }
                        Err(error) => {
                            return error_response(
                                StatusCode::BAD_GATEWAY,
                                format!("下载 HTTP 源文件失败：{error}"),
                            );
                        }
                    };
                    let payload = match fetch_response.bytes().await {
                        Ok(bytes) => bytes.to_vec(),
                        Err(error) => {
                            return error_response(
                                StatusCode::BAD_GATEWAY,
                                format!("读取 HTTP 源文件流失败：{error}"),
                            );
                        }
                    };
                    let byte_count = payload.len() as i64;
                    let file_name = source_url
                        .split('?')
                        .next()
                        .unwrap_or("")
                        .trim_end_matches('/')
                        .rsplit('/')
                        .next()
                        .filter(|segment| !segment.is_empty())
                        .unwrap_or("artifact.bin");
                    let resolved_target = if raw_target.ends_with('/') || raw_target.is_empty() {
                        match join_relative_path(&raw_target, file_name) {
                            Ok(path) => path,
                            Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
                        }
                    } else {
                        match normalize_relative_path(&raw_target, false) {
                            Ok(path) => path,
                            Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
                        }
                    };
                    let outcome = put_bucket_object_bytes(
                        &state,
                        &bucket,
                        &resolved_target,
                        payload,
                        PutObjectOptions {
                            content_type,
                            cache_control,
                            acl,
                            storage_class,
                            metadata: BTreeMap::new(),
                        },
                    )
                    .await;
                    if let Ok(ref uploaded) = outcome {
                        state
                            .record_audit(
                                &bucket,
                                operator_id,
                                "workflow",
                                "upload",
                                uploaded["path"].as_str().unwrap_or(&resolved_target),
                                "",
                                byte_count,
                                true,
                                "",
                                json!({ "source_type": "http_url", "source_url": source_url }),
                            )
                            .await;
                    }
                    outcome
                }
                "inline_text" => {
                    let inline_content = inputs
                        .get("inline_content")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let resolved_target = match normalize_relative_path(&raw_target, false) {
                        Ok(path) => path,
                        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
                    };
                    let payload = inline_content.as_bytes().to_vec();
                    let byte_count = payload.len() as i64;
                    let outcome = put_bucket_object_bytes(
                        &state,
                        &bucket,
                        &resolved_target,
                        payload,
                        PutObjectOptions {
                            content_type,
                            cache_control,
                            acl,
                            storage_class,
                            metadata: BTreeMap::new(),
                        },
                    )
                    .await;
                    if let Ok(ref uploaded) = outcome {
                        state
                            .record_audit(
                                &bucket,
                                operator_id,
                                "workflow",
                                "upload",
                                uploaded["path"].as_str().unwrap_or(&resolved_target),
                                "",
                                byte_count,
                                true,
                                "",
                                json!({ "source_type": "inline_text" }),
                            )
                            .await;
                    }
                    outcome
                }
                other => {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        format!("不支持的上传来源类型：{other}"),
                    );
                }
            };

            let result = match upload_result {
                Ok(value) => value,
                Err((status, message)) => return error_response(status, message),
            };
            let uploaded_path = result["path"].as_str().unwrap_or("").to_string();
            let mut cdn_task_id = String::new();
            if auto_purge_cdn && !bucket.cdn_domain.trim().is_empty() && bucket.cdn_refresh_enabled
            {
                let refresh_target = if cdn_mode == "path" && uploaded_path.contains('/') {
                    uploaded_path
                        .rsplit_once('/')
                        .map(|(parent, _)| parent.to_string())
                        .unwrap_or_else(|| uploaded_path.clone())
                } else {
                    uploaded_path.clone()
                };
                match trigger_bucket_cdn_refresh(
                    &state,
                    &bucket,
                    &cdn_mode,
                    std::slice::from_ref(&refresh_target),
                    "flush",
                    operator_id,
                    "workflow",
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

            Json(json!({
                "outputs": {
                    "bucket": bucket.slug,
                    "key": uploaded_path,
                    "cos_uri": result["cos_uri"],
                    "origin_url": result["origin_url"],
                    "cdn_url": result["cdn_url"],
                    "etag": result["etag"],
                    "size_bytes": result["size_bytes"],
                    "cdn_task_id": cdn_task_id
                }
            }))
            .into_response()
        }
        "cos_download" => {
            let bucket_ref = extract_bucket_reference(&inputs);
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let object_path = extract_object_path(&inputs);
            let clean_path = match normalize_relative_path(&object_path, false) {
                Ok(path) => path,
                Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
            };
            let output_mode = {
                let raw = value_as_trimmed_string(inputs.get("output_mode"));
                if raw.is_empty() {
                    "text".to_string()
                } else {
                    raw
                }
            };

            match output_mode.as_str() {
                "text" => match read_bucket_object_text(&state, &bucket, &clean_path).await {
                    Ok((_, text)) => {
                        let urls = bucket
                            .build_urls(&clean_path, false)
                            .unwrap_or_else(|_| json!({}));
                        Json(json!({
                            "outputs": {
                                "saved_path": "",
                                "text_content": text,
                                "size_bytes": text.len() as i64,
                                "public_url": urls["public_url"]
                            }
                        }))
                        .into_response()
                    }
                    Err((status, message)) => error_response(status, message),
                },
                "file_center" => {
                    let (_, bytes, _, _) =
                        match read_bucket_object_bytes(&state, &bucket, &clean_path, None).await {
                            Ok(loaded) => loaded,
                            Err((status, message)) => return error_response(status, message),
                        };
                    let source_slug = value_as_trimmed_string(inputs.get("file_center_source"));
                    let target_path = {
                        let raw = value_as_trimmed_string(inputs.get("target_path"));
                        if raw.is_empty() {
                            clean_path.clone()
                        } else {
                            raw
                        }
                    };
                    match save_bytes_to_file_center(
                        &state,
                        &source_slug,
                        &target_path,
                        &bytes,
                        Some(&headers),
                    )
                    .await
                    {
                        Ok(saved) => Json(json!({
                            "outputs": {
                                "saved_path": saved["relative_path"],
                                "text_content": "",
                                "size_bytes": saved["size_bytes"],
                                "public_url": saved["public_url"]
                            }
                        }))
                        .into_response(),
                        Err((status, message)) => error_response(status, message),
                    }
                }
                other => error_response(
                    StatusCode::BAD_REQUEST,
                    format!("不支持的下载输出模式：{other}"),
                ),
            }
        }
        "cos_manage" => {
            let bucket_ref = extract_bucket_reference(&inputs);
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let operation = {
                let raw = value_as_trimmed_string(inputs.get("operation")).to_ascii_lowercase();
                if raw.is_empty() {
                    "list".to_string()
                } else {
                    raw
                }
            };
            let source_path = value_as_trimmed_string(inputs.get("source_path"));
            let target_path = value_as_trimmed_string(inputs.get("target_path"));
            let recursive = value_as_bool(inputs.get("recursive"), false);

            match operation.as_str() {
                "list" => {
                    match list_bucket_objects(&state, &bucket, &source_path, "", "", 200, recursive)
                        .await
                    {
                        Ok(listing) => {
                            let paths: Vec<String> = listing
                                .get("entries")
                                .and_then(Value::as_array)
                                .map(|entries| {
                                    entries
                                        .iter()
                                        .filter_map(|entry| {
                                            entry.get("path").and_then(Value::as_str).map(str::to_string)
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                            let count = paths.len();
                            Json(json!({
                                "outputs": {
                                    "affected_count": count,
                                    "items": paths,
                                    "summary": format!("共列举到 {count} 个对象/目录。")
                                }
                            }))
                            .into_response()
                        }
                        Err((status, message)) => error_response(status, message),
                    }
                }
                "copy" | "move" => {
                    if !bucket.allow_write {
                        return error_response(
                            StatusCode::FORBIDDEN,
                            format!("存储桶「{}」未开放写入权限。", bucket.name),
                        );
                    }
                    let is_move = operation == "move";
                    if is_move && !bucket.allow_delete {
                        return error_response(
                            StatusCode::FORBIDDEN,
                            format!("存储桶「{}」未开放删除权限。", bucket.name),
                        );
                    }
                    match copy_move_bucket_object(
                        &state,
                        &bucket,
                        &source_path,
                        &target_path,
                        CopyObjectOptions {
                            move_object: is_move,
                            ..Default::default()
                        },
                    )
                    .await
                    {
                        Ok(result) => {
                            let resolved_source = result["source_path"].as_str().unwrap_or("");
                            let resolved_target = result["target_path"].as_str().unwrap_or("");
                            state
                                .record_audit(
                                    &bucket,
                                    operator_id,
                                    "workflow",
                                    if is_move { "move" } else { "copy" },
                                    resolved_source,
                                    resolved_target,
                                    0,
                                    true,
                                    "",
                                    json!({}),
                                )
                                .await;
                            Json(json!({
                                "outputs": {
                                    "affected_count": 1,
                                    "items": [resolved_target],
                                    "summary": format!("已将 {resolved_source} 处理至 {resolved_target}。")
                                }
                            }))
                            .into_response()
                        }
                        Err((status, message)) => error_response(status, message),
                    }
                }
                "delete" => {
                    if !bucket.allow_delete {
                        return error_response(
                            StatusCode::FORBIDDEN,
                            format!("存储桶「{}」未开放删除权限。", bucket.name),
                        );
                    }
                    let targets = parse_string_targets(inputs.get("source_path"));
                    if targets.is_empty() {
                        return error_response(
                            StatusCode::BAD_REQUEST,
                            "请指定至少一个待删除的对象路径。",
                        );
                    }
                    match delete_bucket_objects(&state, &bucket, &targets, recursive).await {
                        Ok(result) => {
                            let deleted_count = result["deleted_count"].as_i64().unwrap_or(0);
                            state
                                .record_audit(
                                    &bucket,
                                    operator_id,
                                    "workflow",
                                    "delete",
                                    &targets.join(","),
                                    "",
                                    0,
                                    true,
                                    "",
                                    json!({ "deleted_count": deleted_count }),
                                )
                                .await;
                            Json(json!({
                                "outputs": {
                                    "affected_count": deleted_count,
                                    "items": result["deleted_keys"],
                                    "summary": format!("已删除 {deleted_count} 个对象。")
                                }
                            }))
                            .into_response()
                        }
                        Err((status, message)) => error_response(status, message),
                    }
                }
                other => error_response(
                    StatusCode::BAD_REQUEST,
                    format!("不支持的对象管理操作：{other}"),
                ),
            }
        }
        "cos_presign" => {
            let bucket_ref = extract_bucket_reference(&inputs);
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let object_path = extract_object_path(&inputs);
            let method = {
                let raw = value_as_trimmed_string(inputs.get("method"));
                if raw.is_empty() {
                    "GET".to_string()
                } else {
                    raw
                }
            };
            let expires_seconds = value_as_optional_i64(inputs.get("expires_seconds")).unwrap_or(3600);
            let download_filename = value_as_trimmed_string(inputs.get("download_filename"));
            match presign_bucket_object(
                &state,
                &bucket,
                &object_path,
                &method,
                expires_seconds,
                &download_filename,
            )
            .await
            {
                Ok(result) => {
                    state
                        .record_audit(
                            &bucket,
                            operator_id,
                            "workflow",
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
                    Json(json!({
                        "outputs": {
                            "signed_url": result["signed_url"],
                            "origin_url": result["origin_url"],
                            "cdn_url": result["cdn_url"]
                        }
                    }))
                    .into_response()
                }
                Err((status, message)) => error_response(status, message),
            }
        }
        "cos_cdn_refresh" => {
            let bucket_ref = extract_bucket_reference(&inputs);
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let mode = {
                let raw = value_as_trimmed_string(inputs.get("mode"));
                if raw.is_empty() {
                    "url".to_string()
                } else {
                    raw
                }
            };
            let targets = parse_string_targets(inputs.get("targets"));
            let flush_type = {
                let raw = value_as_trimmed_string(inputs.get("flush_type"));
                if raw.is_empty() {
                    "flush".to_string()
                } else {
                    raw
                }
            };
            match trigger_bucket_cdn_refresh(
                &state,
                &bucket,
                &mode,
                &targets,
                &flush_type,
                operator_id,
                "workflow",
            )
            .await
            {
                Ok(result) => Json(json!({
                    "outputs": {
                        "task_id": result["task_id"],
                        "request_id": result["request_id"],
                        "target_count": result["target_count"]
                    }
                }))
                .into_response(),
                Err((status, message)) => error_response(status, message),
            }
        }
        other => error_response(
            StatusCode::NOT_FOUND,
            format!("未知腾讯云 COS 组件：{other}"),
        ),
    }
}

pub async fn internal_call_mcp(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(tool_name): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Err((status, message)) = verify_internal_token(&headers, &state.internal_token) {
        return error_response(status, message);
    }
    let caller = match resolve_authenticated_caller(&state.pool, &headers).await {
        Ok(user) => user,
        Err((status, message)) => return error_response(status, message),
    };
    let arguments = body.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let project_id = value_as_optional_i64(arguments.get("project_id"));
    if let Some(target_project_id) = project_id {
        if let Err((status, message)) = ensure_project_exists(&state.pool, target_project_id).await {
            return error_response(status, message);
        }
    }

    match tool_name.as_str() {
        "cos_list_buckets" => {
            let buckets = match fetch_visible_buckets_for_caller(
                &state.pool,
                &caller,
                project_id,
                false,
                "",
            )
            .await
            {
                Ok(items) => items,
                Err((status, message)) => return error_response(status, message),
            };
            let summarized: Vec<Value> = buckets
                .into_iter()
                .take(100)
                .map(|bucket| {
                    json!({
                        "id": bucket.id,
                        "name": bucket.name,
                        "slug": bucket.slug,
                        "bucket_name": bucket.bucket_name,
                        "region": bucket.region,
                        "scope": if bucket.project_id.is_some() { "project" } else { "global" },
                        "project_id": bucket.project_id,
                        "root_prefix": bucket.root_prefix,
                        "cdn_domain": bucket.cdn_domain,
                        "allow_write": bucket.allow_write,
                        "allow_delete": bucket.allow_delete
                    })
                })
                .collect();
            Json(json!({ "buckets": summarized })).into_response()
        }
        "cos_list_objects" => {
            let bucket_ref = extract_bucket_reference(&arguments);
            let bucket = match resolve_enabled_bucket(
                &state.pool,
                &bucket_ref,
                project_id,
                Some(&caller),
                PERMISSION_VIEW,
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let prefix = value_as_trimmed_string(
                arguments.get("prefix").or_else(|| arguments.get("path")),
            );
            let search = value_as_trimmed_string(arguments.get("search"));
            let continuation_token = value_as_trimmed_string(arguments.get("continuation_token"));
            let max_keys = value_as_optional_i64(arguments.get("max_keys"))
                .unwrap_or(100)
                .clamp(1, 200) as usize;
            match list_bucket_objects(
                &state,
                &bucket,
                &prefix,
                &search,
                &continuation_token,
                max_keys,
                false,
            )
            .await
            {
                Ok(mut listing) => {
                    if let Some(object) = listing.as_object_mut() {
                        object.insert("bucket".to_string(), Value::String(bucket.slug));
                        object.insert(
                            "bucket_name".to_string(),
                            Value::String(bucket.bucket_name),
                        );
                    }
                    Json(listing).into_response()
                }
                Err((status, message)) => error_response(status, message),
            }
        }
        "cos_head_object" => {
            let bucket_ref = extract_bucket_reference(&arguments);
            let bucket = match resolve_enabled_bucket(
                &state.pool,
                &bucket_ref,
                project_id,
                Some(&caller),
                PERMISSION_VIEW,
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let path = extract_object_path(&arguments);
            match head_bucket_object(&state, &bucket, &path).await {
                Ok(mut info) => {
                    if let Some(object) = info.as_object_mut() {
                        object.insert("bucket".to_string(), Value::String(bucket.slug));
                    }
                    Json(info).into_response()
                }
                Err((status, message)) => error_response(status, message),
            }
        }
        "cos_read_text" => {
            let bucket_ref = extract_bucket_reference(&arguments);
            let bucket = match resolve_enabled_bucket(
                &state.pool,
                &bucket_ref,
                project_id,
                Some(&caller),
                PERMISSION_VIEW,
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let path = extract_object_path(&arguments);
            match read_bucket_object_text(&state, &bucket, &path).await {
                Ok((clean_path, content)) => {
                    let urls = bucket
                        .build_urls(&clean_path, false)
                        .unwrap_or_else(|_| json!({}));
                    Json(json!({
                        "bucket": bucket.slug,
                        "path": clean_path,
                        "public_url": urls["public_url"],
                        "cdn_url": urls["cdn_url"],
                        "content": content
                    }))
                    .into_response()
                }
                Err((status, message)) => error_response(status, message),
            }
        }
        "cos_get_presigned_url" => {
            let bucket_ref = extract_bucket_reference(&arguments);
            let bucket = match resolve_enabled_bucket(
                &state.pool,
                &bucket_ref,
                project_id,
                Some(&caller),
                PERMISSION_VIEW,
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let path = extract_object_path(&arguments);
            let expires_seconds =
                value_as_optional_i64(arguments.get("expires_seconds")).unwrap_or(3600);
            let download_filename = value_as_trimmed_string(arguments.get("download_filename"));
            match presign_bucket_object(
                &state,
                &bucket,
                &path,
                "GET",
                expires_seconds,
                &download_filename,
            )
            .await
            {
                Ok(mut result) => {
                    state
                        .record_audit(
                            &bucket,
                            Some(caller.user_id),
                            "mcp",
                            "presign",
                            result["path"].as_str().unwrap_or(""),
                            "",
                            0,
                            true,
                            "",
                            json!({ "expires_seconds": expires_seconds }),
                        )
                        .await;
                    if let Some(object) = result.as_object_mut() {
                        object.insert("bucket".to_string(), Value::String(bucket.slug));
                    }
                    Json(result).into_response()
                }
                Err((status, message)) => error_response(status, message),
            }
        }
        "cos_write_text" => {
            let bucket_ref = extract_bucket_reference(&arguments);
            let bucket = match resolve_enabled_bucket(
                &state.pool,
                &bucket_ref,
                project_id,
                Some(&caller),
                PERMISSION_WRITE,
            )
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
            let path = extract_object_path(&arguments);
            let content = arguments
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("");
            let content_type = value_as_trimmed_string(arguments.get("content_type"));
            match write_bucket_object_text(&state, &bucket, &path, content, &content_type).await {
                Ok(mut result) => {
                    state
                        .record_audit(
                            &bucket,
                            Some(caller.user_id),
                            "mcp",
                            "edit",
                            result["path"].as_str().unwrap_or(""),
                            "",
                            result["size_bytes"].as_i64().unwrap_or(0),
                            true,
                            "",
                            json!({}),
                        )
                        .await;
                    if let Some(object) = result.as_object_mut() {
                        object.insert("bucket".to_string(), Value::String(bucket.slug));
                    }
                    Json(result).into_response()
                }
                Err((status, message)) => error_response(status, message),
            }
        }
        "cos_cdn_refresh" => {
            let bucket_ref = extract_bucket_reference(&arguments);
            let bucket = match resolve_enabled_bucket(
                &state.pool,
                &bucket_ref,
                project_id,
                Some(&caller),
                PERMISSION_CDN_REFRESH,
            )
            .await
            {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let targets = parse_string_targets(arguments.get("targets"));
            let mode = {
                let raw = value_as_trimmed_string(arguments.get("mode"));
                if raw.is_empty() {
                    "url".to_string()
                } else {
                    raw
                }
            };
            let flush_type = {
                let raw = value_as_trimmed_string(arguments.get("flush_type"));
                if raw.is_empty() {
                    "flush".to_string()
                } else {
                    raw
                }
            };
            match trigger_bucket_cdn_refresh(
                &state,
                &bucket,
                &mode,
                &targets,
                &flush_type,
                Some(caller.user_id),
                "mcp",
            )
            .await
            {
                Ok(result) => Json(result).into_response(),
                Err((status, message)) => error_response(status, message),
            }
        }
        other => error_response(
            StatusCode::NOT_FOUND,
            format!("未知腾讯云 COS MCP 工具：{other}"),
        ),
    }
}

fn decode_service_payload_bytes(payload: &Value) -> Result<Vec<u8>, (StatusCode, String)> {
    if let Some(encoded) = payload
        .get("payload_base64")
        .or_else(|| payload.get("content_base64"))
        .or_else(|| payload.get("bytes_base64"))
        .and_then(Value::as_str)
    {
        return BASE64_STANDARD.decode(encoded.trim()).map_err(|error| {
            (
                StatusCode::BAD_REQUEST,
                format!("解析 Base64 二进制内容失败：{error}"),
            )
        });
    }
    if let Some(text) = payload
        .get("payload")
        .or_else(|| payload.get("content"))
        .and_then(Value::as_str)
    {
        return Ok(text.as_bytes().to_vec());
    }
    if let Some(bytes_array) = payload.get("payload").and_then(Value::as_array) {
        let mut bytes = Vec::with_capacity(bytes_array.len());
        for item in bytes_array {
            let value = item.as_u64().ok_or_else(|| {
                (
                    StatusCode::BAD_REQUEST,
                    "字节数组包含非法元素。".to_string(),
                )
            })?;
            if value > 255 {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "字节数组元素超出 0..255 范围。".to_string(),
                ));
            }
            bytes.push(value as u8);
        }
        return Ok(bytes);
    }
    Err((
        StatusCode::BAD_REQUEST,
        "缺少待上传的数据内容（payload_base64 / content_base64 / payload）。".to_string(),
    ))
}

pub fn supported_storage_service_methods() -> &'static [&'static str] {
    &[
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
    ]
}

pub async fn internal_call_service(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Path(service_name): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Err((status, message)) = verify_internal_token(&headers, &state.internal_token) {
        return error_response(status, message);
    }
    if service_name != "tencent_cos.storage" {
        return error_response(
            StatusCode::NOT_FOUND,
            format!("未知腾讯云 COS 跨插件服务：{service_name}"),
        );
    }
    let method = body
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let payload = body.get("payload").cloned().unwrap_or_else(|| json!({}));
    let project_id = value_as_optional_i64(payload.get("project_id"));
    if let Some(target_project_id) = project_id {
        if let Err((status, message)) = ensure_project_exists(&state.pool, target_project_id).await {
            return error_response(status, message);
        }
    }
    let bucket_ref = extract_bucket_reference(&payload);

    match method {
        "list_buckets" => {
            let rows = match sqlx::query(
                "SELECT b.id::bigint AS id,
                        b.project_id::bigint AS project_id,
                        b.name, b.slug, b.bucket_name, b.region, b.root_prefix,
                        b.cdn_domain, b.allow_write, b.allow_delete, b.is_default
                 FROM public.tencent_cos_cosbucket b
                 INNER JOIN public.tencent_cos_cosaccount a ON a.id = b.account_id
                 WHERE b.enabled = TRUE
                   AND a.enabled = TRUE
                   AND ($1::bigint IS NULL OR b.project_id IS NULL OR b.project_id = $1)
                 ORDER BY b.is_default DESC, b.project_id ASC NULLS LAST, b.name ASC, b.id ASC",
            )
            .bind(project_id)
            .fetch_all(&state.pool)
            .await
            {
                Ok(items) => items,
                Err(error) => {
                    return error_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!("查询可用 COS 存储桶失败：{error}"),
                    );
                }
            };
            let buckets: Vec<Value> = rows
                .into_iter()
                .map(|row| {
                    json!({
                        "id": row.try_get::<i64, _>("id").unwrap_or_default(),
                        "name": row.try_get::<String, _>("name").unwrap_or_default(),
                        "slug": row.try_get::<String, _>("slug").unwrap_or_default(),
                        "bucket_name": row.try_get::<String, _>("bucket_name").unwrap_or_default(),
                        "region": row.try_get::<String, _>("region").unwrap_or_default(),
                        "project_id": row.try_get::<Option<i64>, _>("project_id").ok().flatten(),
                        "root_prefix": row.try_get::<String, _>("root_prefix").unwrap_or_default(),
                        "cdn_domain": row.try_get::<String, _>("cdn_domain").unwrap_or_default(),
                        "allow_write": row.try_get::<bool, _>("allow_write").unwrap_or(true),
                        "allow_delete": row.try_get::<bool, _>("allow_delete").unwrap_or(true),
                        "is_default": row.try_get::<bool, _>("is_default").unwrap_or(false)
                    })
                })
                .collect();
            Json(Value::Array(buckets)).into_response()
        }
        "resolve_bucket" => {
            match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(bucket) => Json(bucket.to_api_json()).into_response(),
                Err((status, message)) => error_response(status, message),
            }
        }
        "put_bytes" | "upload_bytes" | "put_stream" => {
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            if !bucket.allow_write {
                return error_response(
                    StatusCode::FORBIDDEN,
                    format!("存储桶「{}」未开放写入权限。", bucket.name),
                );
            }
            let key = extract_object_path(&payload);
            let bytes = match decode_service_payload_bytes(&payload) {
                Ok(data) => data,
                Err((status, message)) => return error_response(status, message),
            };
            let byte_count = bytes.len() as i64;
            match put_bucket_object_bytes(
                &state,
                &bucket,
                &key,
                bytes,
                PutObjectOptions {
                    content_type: value_as_trimmed_string(payload.get("content_type")),
                    cache_control: value_as_trimmed_string(payload.get("cache_control")),
                    acl: value_as_trimmed_string(payload.get("acl")),
                    storage_class: value_as_trimmed_string(payload.get("storage_class")),
                    metadata: parse_metadata_map(payload.get("metadata")),
                },
            )
            .await
            {
                Ok(result) => {
                    state
                        .record_audit(
                            &bucket,
                            None,
                            "service",
                            "upload",
                            result["path"].as_str().unwrap_or(""),
                            "",
                            byte_count,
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
        "put_file_path" => {
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            if !bucket.allow_write {
                return error_response(
                    StatusCode::FORBIDDEN,
                    format!("存储桶「{}」未开放写入权限。", bucket.name),
                );
            }
            let key = extract_object_path(&payload);
            let local_path = value_as_trimmed_string(payload.get("local_path"));
            if local_path.is_empty() {
                return error_response(StatusCode::BAD_REQUEST, "本地文件路径 local_path 不能为空。");
            }
            let bytes = match tokio::fs::read(&local_path).await {
                Ok(data) => data,
                Err(error) => {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        format!("读取本地文件 {local_path} 失败：{error}"),
                    );
                }
            };
            let byte_count = bytes.len() as i64;
            match put_bucket_object_bytes(
                &state,
                &bucket,
                &key,
                bytes,
                PutObjectOptions {
                    content_type: value_as_trimmed_string(payload.get("content_type")),
                    cache_control: value_as_trimmed_string(payload.get("cache_control")),
                    acl: value_as_trimmed_string(payload.get("acl")),
                    storage_class: value_as_trimmed_string(payload.get("storage_class")),
                    metadata: parse_metadata_map(payload.get("metadata")),
                },
            )
            .await
            {
                Ok(result) => {
                    state
                        .record_audit(
                            &bucket,
                            None,
                            "service",
                            "upload",
                            result["path"].as_str().unwrap_or(""),
                            "",
                            byte_count,
                            true,
                            "",
                            json!({ "local_path": local_path }),
                        )
                        .await;
                    Json(result).into_response()
                }
                Err((status, message)) => error_response(status, message),
            }
        }
        "get_bytes" | "download_bytes" | "open_stream" => {
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let key = extract_object_path(&payload);
            match read_bucket_object_bytes(&state, &bucket, &key, None).await {
                Ok((clean_path, bytes, content_type, etag)) => {
                    let file_name = clean_path.rsplit('/').next().unwrap_or(&clean_path);
                    Json(json!({
                        "bucket": bucket.slug,
                        "key": clean_path,
                        "file_name": file_name,
                        "content_type": content_type,
                        "content_length": bytes.len() as i64,
                        "size_bytes": bytes.len() as i64,
                        "etag": etag,
                        "content_base64": BASE64_STANDARD.encode(&bytes)
                    }))
                    .into_response()
                }
                Err((status, message)) => error_response(status, message),
            }
        }
        "read_text" => {
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let key = extract_object_path(&payload);
            match read_bucket_object_text(&state, &bucket, &key).await {
                Ok((clean_path, content)) => {
                    let urls = bucket
                        .build_urls(&clean_path, false)
                        .unwrap_or_else(|_| json!({}));
                    Json(json!({
                        "bucket": bucket.slug,
                        "path": clean_path,
                        "content": content,
                        "public_url": urls["public_url"],
                        "cdn_url": urls["cdn_url"]
                    }))
                    .into_response()
                }
                Err((status, message)) => error_response(status, message),
            }
        }
        "write_text" => {
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            if !bucket.allow_write {
                return error_response(
                    StatusCode::FORBIDDEN,
                    format!("存储桶「{}」未开放写入权限。", bucket.name),
                );
            }
            let key = extract_object_path(&payload);
            let content = payload
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("");
            let content_type = value_as_trimmed_string(payload.get("content_type"));
            match write_bucket_object_text(&state, &bucket, &key, content, &content_type).await {
                Ok(result) => {
                    state
                        .record_audit(
                            &bucket,
                            None,
                            "service",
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
        "head_object" => {
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let key = extract_object_path(&payload);
            match head_bucket_object(&state, &bucket, &key).await {
                Ok(info) => Json(info).into_response(),
                Err((status, message)) => error_response(status, message),
            }
        }
        "list_objects" => {
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let prefix = value_as_trimmed_string(
                payload.get("prefix").or_else(|| payload.get("path")),
            );
            let search = value_as_trimmed_string(payload.get("search"));
            let continuation_token = value_as_trimmed_string(payload.get("continuation_token"));
            let max_keys = value_as_optional_i64(payload.get("max_keys"))
                .unwrap_or(100)
                .clamp(1, 1000) as usize;
            let recursive = value_as_bool(payload.get("recursive"), false);
            match list_bucket_objects(
                &state,
                &bucket,
                &prefix,
                &search,
                &continuation_token,
                max_keys,
                recursive,
            )
            .await
            {
                Ok(listing) => Json(listing).into_response(),
                Err((status, message)) => error_response(status, message),
            }
        }
        "delete_object" | "delete_prefix" => {
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            if !bucket.allow_delete {
                return error_response(
                    StatusCode::FORBIDDEN,
                    format!("存储桶「{}」未开放删除权限。", bucket.name),
                );
            }
            let mut targets = parse_string_targets(
                payload.get("paths").or_else(|| payload.get("keys")),
            );
            if targets.is_empty() {
                let single = value_as_trimmed_string(
                    payload
                        .get("key")
                        .or_else(|| payload.get("path"))
                        .or_else(|| payload.get("prefix")),
                );
                if !single.is_empty() {
                    targets.push(single);
                }
            }
            if targets.is_empty() {
                return error_response(
                    StatusCode::BAD_REQUEST,
                    "请指定至少一个待删除的对象路径或前缀。",
                );
            }
            let recursive =
                method == "delete_prefix" || value_as_bool(payload.get("recursive"), false);
            match delete_bucket_objects(&state, &bucket, &targets, recursive).await {
                Ok(result) => Json(result).into_response(),
                Err((status, message)) => error_response(status, message),
            }
        }
        "copy_object" => {
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            if !bucket.allow_write {
                return error_response(
                    StatusCode::FORBIDDEN,
                    format!("存储桶「{}」未开放写入权限。", bucket.name),
                );
            }
            let is_move = value_as_bool(payload.get("move"), false);
            if is_move && !bucket.allow_delete {
                return error_response(
                    StatusCode::FORBIDDEN,
                    format!("存储桶「{}」未开放删除权限，无法移动对象。", bucket.name),
                );
            }
            let source_key = value_as_trimmed_string(
                payload
                    .get("source_key")
                    .or_else(|| payload.get("source_path")),
            );
            let target_key = value_as_trimmed_string(
                payload
                    .get("target_key")
                    .or_else(|| payload.get("target_path")),
            );
            match copy_move_bucket_object(
                &state,
                &bucket,
                &source_key,
                &target_key,
                CopyObjectOptions {
                    move_object: is_move,
                    ..Default::default()
                },
            )
            .await
            {
                Ok(result) => Json(result).into_response(),
                Err((status, message)) => error_response(status, message),
            }
        }
        "get_presigned_url" | "presign" => {
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let key = extract_object_path(&payload);
            let http_method = {
                let raw = value_as_trimmed_string(payload.get("method"));
                if raw.is_empty() {
                    "GET".to_string()
                } else {
                    raw
                }
            };
            let expires_seconds =
                value_as_optional_i64(payload.get("expires_seconds")).unwrap_or(3600);
            let download_filename = value_as_trimmed_string(payload.get("download_filename"));
            match presign_bucket_object(
                &state,
                &bucket,
                &key,
                &http_method,
                expires_seconds,
                &download_filename,
            )
            .await
            {
                Ok(result) => Json(result).into_response(),
                Err((status, message)) => error_response(status, message),
            }
        }
        "get_public_url" => {
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let key = extract_object_path(&payload);
            let prefer_cdn = value_as_bool(payload.get("prefer_cdn"), true);
            match bucket.build_urls(&key, false) {
                Ok(urls) => {
                    let cdn_url = urls["cdn_url"].as_str().unwrap_or("");
                    let origin_url = urls["origin_url"].as_str().unwrap_or("");
                    let selected = if prefer_cdn && !cdn_url.is_empty() {
                        cdn_url
                    } else {
                        origin_url
                    };
                    Json(json!({
                        "url": selected,
                        "origin_url": origin_url,
                        "cdn_url": cdn_url,
                        "public_url": urls["public_url"]
                    }))
                    .into_response()
                }
                Err(message) => error_response(StatusCode::BAD_REQUEST, message),
            }
        }
        "issue_sts_token" | "get_sts_credentials" => {
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let account = match fetch_account_by_id(&state.pool, bucket.account_id).await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let secret_key = match resolve_account_secret_key(&state, &account).await {
                Ok(value) => value,
                Err((status, message)) => return error_response(status, message),
            };
            let prefix = value_as_trimmed_string(payload.get("prefix"));
            let actions = {
                let parsed = parse_string_targets(payload.get("actions"));
                if parsed.is_empty() {
                    vec!["upload".to_string()]
                } else {
                    parsed
                }
            };
            let duration_seconds =
                value_as_optional_i64(payload.get("duration_seconds")).unwrap_or(900);
            match issue_sts_credentials_remote(
                &state.http_client,
                &account,
                &secret_key,
                &bucket,
                &prefix,
                &actions,
                duration_seconds,
            )
            .await
            {
                Ok(credentials) => Json(credentials).into_response(),
                Err((status, message)) => error_response(status, message),
            }
        }
        "purge_cdn" | "cdn_refresh" => {
            let bucket = match resolve_enabled_bucket(&state.pool, &bucket_ref, project_id, None, "").await {
                Ok(record) => record,
                Err((status, message)) => return error_response(status, message),
            };
            let targets = parse_string_targets(payload.get("targets"));
            let mode = {
                let raw = value_as_trimmed_string(payload.get("mode"));
                if raw.is_empty() {
                    "url".to_string()
                } else {
                    raw
                }
            };
            let flush_type = {
                let raw = value_as_trimmed_string(payload.get("flush_type"));
                if raw.is_empty() {
                    "flush".to_string()
                } else {
                    raw
                }
            };
            match trigger_bucket_cdn_refresh(
                &state,
                &bucket,
                &mode,
                &targets,
                &flush_type,
                None,
                "service",
            )
            .await
            {
                Ok(result) => Json(result).into_response(),
                Err((status, message)) => error_response(status, message),
            }
        }
        other => error_response(
            StatusCode::NOT_FOUND,
            format!("未知腾讯云 COS 跨插件服务调用：{service_name}.{other}"),
        ),
    }
}
