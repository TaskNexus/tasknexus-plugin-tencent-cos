use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{Duration as ChronoDuration, Utc};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::auth::{PLUGIN_ID, verify_internal_token};
use crate::{CosPluginState, error_response};

pub const CLEANUP_PROVIDER_TRANSFER_JOBS: &str = "transfer_jobs";
pub const CLEANUP_PROVIDER_AUDIT_LOGS: &str = "audit_logs";

const MIN_RETENTION_DAYS: i64 = 7;
const MAX_RETENTION_DAYS: i64 = 3650;
const DEFAULT_TRANSFER_JOBS_RETENTION_DAYS: i64 = 60;
const DEFAULT_AUDIT_LOGS_RETENTION_DAYS: i64 = 90;
const DEFAULT_BATCH_SIZE: usize = 500;
const DEFAULT_MAX_ITEMS: i64 = 5000;

pub fn cleanup_providers_metadata() -> Value {
    json!([
        {
            "key": CLEANUP_PROVIDER_TRANSFER_JOBS,
            "name_zh": "历史 COS 传输作业记录",
            "name_en": "Historical COS Transfer Jobs",
            "description_zh": "清理已终结（已完成/已失败）的历史批量传输、同步与 CDN 刷新作业记录。",
            "description_en": "Delete concluded COS transfer, sync, and CDN refresh job records past retention.",
            "default_enabled": true,
            "default_retention_days": DEFAULT_TRANSFER_JOBS_RETENTION_DAYS,
            "min_retention_days": MIN_RETENTION_DAYS,
            "max_retention_days": MAX_RETENTION_DAYS,
            "guard_note_zh": "排队中与执行中的传输作业不会被清理，且不会删除 COS 存储桶中的远端对象。",
            "guard_note_en": "Pending/running jobs and remote COS objects are never deleted."
        },
        {
            "key": CLEANUP_PROVIDER_AUDIT_LOGS,
            "name_zh": "COS 操作审计日志",
            "name_en": "COS Audit Logs",
            "description_zh": "清理超过保留天数的存储桶上传、编辑、删除与预签名审计日志。",
            "description_en": "Delete COS operation audit logs past retention.",
            "default_enabled": true,
            "default_retention_days": DEFAULT_AUDIT_LOGS_RETENTION_DAYS,
            "min_retention_days": MIN_RETENTION_DAYS,
            "max_retention_days": MAX_RETENTION_DAYS,
            "guard_note_zh": "仅清理历史审计记录，不影响账号凭证、存储桶配置与对象数据。",
            "guard_note_en": "Only deletes historical audit records; accounts, buckets, and objects remain untouched."
        }
    ])
}

fn clamp_retention_days(raw: Option<i64>, default_days: i64) -> i64 {
    raw.unwrap_or(default_days)
        .clamp(MIN_RETENTION_DAYS, MAX_RETENTION_DAYS)
}

async fn select_transfer_job_cleanup_ids(
    pool: &PgPool,
    retention_days: i64,
    max_items: i64,
) -> Result<Vec<i64>, (StatusCode, String)> {
    let cutoff = Utc::now() - ChronoDuration::days(retention_days);
    sqlx::query_scalar(
        "SELECT id::bigint
         FROM public.tencent_cos_costransferjob
         WHERE status IN ('succeeded', 'failed')
           AND COALESCE(finished_at, created_at) < $1
         ORDER BY COALESCE(finished_at, created_at) ASC, id ASC
         LIMIT $2",
    )
    .bind(cutoff)
    .bind(max_items.max(1))
    .fetch_all(pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("查询待清理 COS 传输作业失败：{error}"),
        )
    })
}

async fn select_audit_log_cleanup_ids(
    pool: &PgPool,
    retention_days: i64,
    max_items: i64,
) -> Result<Vec<i64>, (StatusCode, String)> {
    let cutoff = Utc::now() - ChronoDuration::days(retention_days);
    sqlx::query_scalar(
        "SELECT id::bigint
         FROM public.tencent_cos_cosauditlog
         WHERE created_at < $1
         ORDER BY created_at ASC, id ASC
         LIMIT $2",
    )
    .bind(cutoff)
    .bind(max_items.max(1))
    .fetch_all(pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("查询待清理 COS 审计日志失败：{error}"),
        )
    })
}

async fn delete_ids_in_batches(
    pool: &PgPool,
    table_name: &str,
    candidate_ids: &[i64],
    batch_size: usize,
) -> Result<i64, (StatusCode, String)> {
    let step = batch_size.max(1);
    let mut deleted_total = 0i64;
    let statement = format!("DELETE FROM {table_name} WHERE id = ANY($1)");
    for chunk in candidate_ids.chunks(step) {
        let mut transaction = pool.begin().await.map_err(|error| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("开启清理事务失败：{error}"),
            )
        })?;
        let execution = sqlx::query(&statement)
            .bind(chunk)
            .execute(&mut *transaction)
            .await
            .map_err(|error| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("批量删除历史记录失败：{error}"),
                )
            })?;
        transaction.commit().await.map_err(|error| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("提交清理事务失败：{error}"),
            )
        })?;
        deleted_total += execution.rows_affected() as i64;
    }
    Ok(deleted_total)
}

async fn preview_single_provider(
    pool: &PgPool,
    provider_key: &str,
    retention_days: Option<i64>,
    max_items: i64,
) -> Result<(i64, i64), (StatusCode, String)> {
    match provider_key {
        CLEANUP_PROVIDER_TRANSFER_JOBS => {
            let days = clamp_retention_days(retention_days, DEFAULT_TRANSFER_JOBS_RETENTION_DAYS);
            let ids = select_transfer_job_cleanup_ids(pool, days, max_items).await?;
            Ok((ids.len() as i64, days))
        }
        CLEANUP_PROVIDER_AUDIT_LOGS => {
            let days = clamp_retention_days(retention_days, DEFAULT_AUDIT_LOGS_RETENTION_DAYS);
            let ids = select_audit_log_cleanup_ids(pool, days, max_items).await?;
            Ok((ids.len() as i64, days))
        }
        other => Err((
            StatusCode::NOT_FOUND,
            format!("未知腾讯云 COS 数据清理提供器：{other}"),
        )),
    }
}

async fn execute_single_provider(
    pool: &PgPool,
    provider_key: &str,
    retention_days: Option<i64>,
    batch_size: usize,
    max_items: i64,
) -> Result<(i64, i64), (StatusCode, String)> {
    match provider_key {
        CLEANUP_PROVIDER_TRANSFER_JOBS => {
            let days = clamp_retention_days(retention_days, DEFAULT_TRANSFER_JOBS_RETENTION_DAYS);
            let ids = select_transfer_job_cleanup_ids(pool, days, max_items).await?;
            let deleted = delete_ids_in_batches(
                pool,
                "public.tencent_cos_costransferjob",
                &ids,
                batch_size,
            )
            .await?;
            Ok((deleted, days))
        }
        CLEANUP_PROVIDER_AUDIT_LOGS => {
            let days = clamp_retention_days(retention_days, DEFAULT_AUDIT_LOGS_RETENTION_DAYS);
            let ids = select_audit_log_cleanup_ids(pool, days, max_items).await?;
            let deleted = delete_ids_in_batches(
                pool,
                "public.tencent_cos_cosauditlog",
                &ids,
                batch_size,
            )
            .await?;
            Ok((deleted, days))
        }
        other => Err((
            StatusCode::NOT_FOUND,
            format!("未知腾讯云 COS 数据清理提供器：{other}"),
        )),
    }
}

fn provider_rule_enabled(rules: Option<&Value>, provider_key: &str) -> bool {
    rules
        .and_then(|map| map.get(provider_key))
        .and_then(|entry| entry.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

fn provider_rule_retention(rules: Option<&Value>, provider_key: &str) -> Option<i64> {
    rules
        .and_then(|map| map.get(provider_key))
        .and_then(|entry| entry.get("retention_days"))
        .and_then(Value::as_i64)
}

pub async fn internal_cleanup_providers(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
) -> Response {
    if let Err((status, message)) = verify_internal_token(&headers, &state.internal_token) {
        return error_response(status, message);
    }
    Json(json!({
        "plugin_id": PLUGIN_ID,
        "providers": cleanup_providers_metadata()
    }))
    .into_response()
}

pub async fn internal_cleanup_preview(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    if let Err((status, message)) = verify_internal_token(&headers, &state.internal_token) {
        return error_response(status, message);
    }
    let max_items = payload
        .get("max_items")
        .and_then(Value::as_i64)
        .unwrap_or(DEFAULT_MAX_ITEMS)
        .max(1);
    let single_provider = payload
        .get("provider")
        .or_else(|| payload.get("key"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());

    if let Some(provider_key) = single_provider {
        let retention_days = payload.get("retention_days").and_then(Value::as_i64);
        return match preview_single_provider(&state.pool, provider_key, retention_days, max_items)
            .await
        {
            Ok((deleted_count, effective_days)) => Json(json!({
                "provider": provider_key,
                "retention_days": effective_days,
                "deleted_count": deleted_count,
                "freed_bytes": 0,
                "skipped_count": 0
            }))
            .into_response(),
            Err((status, message)) => error_response(status, message),
        };
    }

    let rules = payload.get("rules");
    let mut categories = serde_json::Map::new();
    let mut total_estimated_count = 0i64;
    for provider_key in [CLEANUP_PROVIDER_TRANSFER_JOBS, CLEANUP_PROVIDER_AUDIT_LOGS] {
        if !provider_rule_enabled(rules, provider_key) {
            categories.insert(
                provider_key.to_string(),
                json!({ "deleted_count": 0, "freed_bytes": 0, "skipped_count": 0, "enabled": false }),
            );
            continue;
        }
        let retention_days = provider_rule_retention(rules, provider_key);
        match preview_single_provider(&state.pool, provider_key, retention_days, max_items).await {
            Ok((count, effective_days)) => {
                total_estimated_count += count;
                categories.insert(
                    provider_key.to_string(),
                    json!({
                        "deleted_count": count,
                        "freed_bytes": 0,
                        "skipped_count": 0,
                        "retention_days": effective_days,
                        "enabled": true
                    }),
                );
            }
            Err((status, message)) => return error_response(status, message),
        }
    }
    Json(json!({
        "plugin_id": PLUGIN_ID,
        "categories": categories,
        "total_estimated_count": total_estimated_count
    }))
    .into_response()
}

pub async fn internal_cleanup_run(
    State(state): State<Arc<CosPluginState>>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    if let Err((status, message)) = verify_internal_token(&headers, &state.internal_token) {
        return error_response(status, message);
    }
    let batch_size = payload
        .get("batch_size")
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .unwrap_or(DEFAULT_BATCH_SIZE)
        .max(1);
    let max_items = payload
        .get("max_items")
        .and_then(Value::as_i64)
        .unwrap_or(DEFAULT_MAX_ITEMS)
        .max(1);
    let single_provider = payload
        .get("provider")
        .or_else(|| payload.get("key"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());

    if let Some(provider_key) = single_provider {
        let retention_days = payload.get("retention_days").and_then(Value::as_i64);
        return match execute_single_provider(
            &state.pool,
            provider_key,
            retention_days,
            batch_size,
            max_items,
        )
        .await
        {
            Ok((deleted_count, effective_days)) => Json(json!({
                "provider": provider_key,
                "retention_days": effective_days,
                "deleted_count": deleted_count,
                "freed_bytes": 0,
                "skipped_count": 0
            }))
            .into_response(),
            Err((status, message)) => error_response(status, message),
        };
    }

    let rules = payload.get("rules");
    let mut summary = serde_json::Map::new();
    let mut total_deleted_count = 0i64;
    for provider_key in [CLEANUP_PROVIDER_TRANSFER_JOBS, CLEANUP_PROVIDER_AUDIT_LOGS] {
        if !provider_rule_enabled(rules, provider_key) {
            summary.insert(
                provider_key.to_string(),
                json!({ "deleted_count": 0, "freed_bytes": 0, "skipped_count": 0, "enabled": false }),
            );
            continue;
        }
        let retention_days = provider_rule_retention(rules, provider_key);
        match execute_single_provider(
            &state.pool,
            provider_key,
            retention_days,
            batch_size,
            max_items,
        )
        .await
        {
            Ok((deleted_count, effective_days)) => {
                total_deleted_count += deleted_count;
                summary.insert(
                    provider_key.to_string(),
                    json!({
                        "deleted_count": deleted_count,
                        "freed_bytes": 0,
                        "skipped_count": 0,
                        "retention_days": effective_days,
                        "enabled": true
                    }),
                );
            }
            Err((status, message)) => return error_response(status, message),
        }
    }
    Json(json!({
        "plugin_id": PLUGIN_ID,
        "status": "SUCCEEDED",
        "total_deleted_count": total_deleted_count,
        "summary": summary
    }))
    .into_response()
}
