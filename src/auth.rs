use std::collections::{HashMap, HashSet};

use axum::http::{HeaderMap, StatusCode};
use serde_json::Value;
use sqlx::{PgPool, Row};

use crate::signing::{normalize_relative_path, percent_decode};

pub const PLUGIN_ID: &str = "tencent_cos";
pub const PERMISSION_VIEW: &str = "tencent_cos.view";
pub const PERMISSION_WRITE: &str = "tencent_cos.write";
pub const PERMISSION_DELETE: &str = "tencent_cos.delete";
pub const PERMISSION_CDN_REFRESH: &str = "tencent_cos.cdn_refresh";
pub const PERMISSION_MANAGE: &str = "tencent_cos.manage";

#[derive(Debug, Clone)]
pub struct CallerContext {
    pub user_id: i64,
    pub username: String,
    pub platform_role: String,
    pub is_superuser: bool,
}

impl CallerContext {
    pub fn is_owner(&self) -> bool {
        self.is_superuser || self.platform_role.eq_ignore_ascii_case("OWNER")
    }
}

#[derive(Debug, Clone, Default)]
pub struct PluginActionRule {
    pub allowed_roles: HashSet<String>,
    pub allowed_user_ids: HashSet<i64>,
}

impl PluginActionRule {
    pub fn is_configured(&self) -> bool {
        !self.allowed_roles.is_empty() || !self.allowed_user_ids.is_empty()
    }
}

#[derive(Debug, Clone, Default)]
pub struct PluginAccessPolicy {
    pub allowed_roles: HashSet<String>,
    pub allowed_user_ids: HashSet<i64>,
    pub action_permissions: HashMap<String, PluginActionRule>,
}

#[derive(Debug, Clone, Default)]
pub struct ProjectCosBinding {
    pub default_bucket_id: Option<i64>,
    pub default_prefix: String,
    pub allowed_global_bucket_ids: Vec<i64>,
    pub default_cdn_refresh_enabled: bool,
}

pub fn constant_time_equals(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (left_byte, right_byte) in left.iter().zip(right.iter()) {
        diff |= left_byte ^ right_byte;
    }
    diff == 0
}

pub fn verify_internal_token(
    headers: &HeaderMap,
    expected_token: &str,
) -> Result<(), (StatusCode, String)> {
    let expected = expected_token.trim();
    if expected.is_empty() {
        return Err((
            StatusCode::UNAUTHORIZED,
            "未配置插件内部鉴权令牌，拒绝内部接口访问。".to_string(),
        ));
    }
    let provided = headers
        .get("x-tasknexus-plugin-token")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .unwrap_or("");
    if !constant_time_equals(provided.as_bytes(), expected.as_bytes()) {
        return Err((
            StatusCode::UNAUTHORIZED,
            "无效的插件内部鉴权令牌。".to_string(),
        ));
    }
    Ok(())
}

pub fn verify_proxy_token_if_configured(
    headers: &HeaderMap,
    expected_token: &str,
) -> Result<(), (StatusCode, String)> {
    if expected_token.trim().is_empty() {
        return Ok(());
    }
    verify_internal_token(headers, expected_token)
}

pub fn decode_caller_username(headers: &HeaderMap) -> String {
    headers
        .get("x-tasknexus-username")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .map(percent_decode)
        .unwrap_or_default()
}

pub fn extract_required_user_id(headers: &HeaderMap) -> Result<i64, (StatusCode, String)> {
    headers
        .get("x-tasknexus-user-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.trim().parse::<i64>().ok())
        .filter(|user_id| *user_id > 0)
        .ok_or_else(|| (StatusCode::UNAUTHORIZED, "未认证或缺少用户身份凭证。".to_string()))
}

pub async fn resolve_authenticated_caller(
    pool: &PgPool,
    headers: &HeaderMap,
) -> Result<CallerContext, (StatusCode, String)> {
    let user_id = extract_required_user_id(headers)?;
    let header_username = decode_caller_username(headers);
    let row = sqlx::query(
        "SELECT id::bigint AS id,
                COALESCE(username, '') AS username,
                COALESCE(platform_role, 'REPORTER') AS platform_role,
                is_superuser,
                is_active
         FROM public.users_user
         WHERE id = $1
         LIMIT 1",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("查询用户身份失败：{error}"),
        )
    })?
    .ok_or_else(|| (StatusCode::UNAUTHORIZED, "用户不存在或凭证已失效。".to_string()))?;

    let is_active: bool = row.try_get("is_active").unwrap_or(false);
    if !is_active {
        return Err((StatusCode::UNAUTHORIZED, "当前用户已被禁用。".to_string()));
    }
    let db_username: String = row.try_get("username").unwrap_or_default();
    let username = if !header_username.is_empty() {
        header_username
    } else {
        db_username
    };

    Ok(CallerContext {
        user_id: row.try_get("id").unwrap_or(user_id),
        username,
        platform_role: row
            .try_get("platform_role")
            .unwrap_or_else(|_| "REPORTER".to_string()),
        is_superuser: row.try_get("is_superuser").unwrap_or(false),
    })
}

pub fn role_rank(role: &str) -> i32 {
    match role.trim().to_ascii_uppercase().as_str() {
        "REPORTER" => 0,
        "DEVELOPER" | "MEMBER" => 1,
        "MAINTAINER" | "ADMIN" => 2,
        "OWNER" | "SUPER_ADMIN" | "SUPERADMIN" => 3,
        _ => -1,
    }
}

pub fn default_required_role(action: &str) -> Option<&'static str> {
    match action {
        PERMISSION_VIEW => Some("REPORTER"),
        PERMISSION_WRITE => Some("DEVELOPER"),
        PERMISSION_DELETE => Some("MAINTAINER"),
        PERMISSION_CDN_REFRESH => Some("DEVELOPER"),
        PERMISSION_MANAGE => Some("OWNER"),
        _ => None,
    }
}

pub fn evaluate_cos_permission(
    caller: &CallerContext,
    effective_role: Option<&str>,
    action: &str,
    policy: &PluginAccessPolicy,
    permission_matrix: &HashMap<String, String>,
) -> Result<(), (StatusCode, String)> {
    if caller.is_owner() {
        return Ok(());
    }
    let role = effective_role
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| (StatusCode::FORBIDDEN, "您不是该项目的成员，无权访问。".to_string()))?;

    let plugin_restricted = !policy.allowed_roles.is_empty() || !policy.allowed_user_ids.is_empty();
    if plugin_restricted {
        let user_allowed = policy.allowed_user_ids.contains(&caller.user_id);
        let platform_role_upper = caller.platform_role.trim().to_ascii_uppercase();
        let role_allowed = policy.allowed_roles.contains(&platform_role_upper);
        if !user_allowed && !role_allowed {
            return Err((
                StatusCode::FORBIDDEN,
                format!("无权访问插件 {PLUGIN_ID}。"),
            ));
        }
    }

    if let Some(action_rule) = policy.action_permissions.get(action) {
        if action_rule.is_configured() {
            let role_upper = role.to_ascii_uppercase();
            if action_rule.allowed_user_ids.contains(&caller.user_id)
                || action_rule.allowed_roles.contains(&role_upper)
            {
                return Ok(());
            }
            return Err((
                StatusCode::FORBIDDEN,
                format!("无权执行操作：{action}。"),
            ));
        }
    }

    let required_role = permission_matrix
        .get(action)
        .map(String::as_str)
        .or_else(|| default_required_role(action))
        .ok_or_else(|| {
            (
                StatusCode::FORBIDDEN,
                format!("未知权限操作：{action}。"),
            )
        })?;

    if role_rank(role) >= role_rank(required_role) {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            format!("权限不足，执行操作 {action} 需要 {required_role} 及以上角色。"),
        ))
    }
}

fn parse_string_role_set(value: Option<&Value>) -> HashSet<String> {
    let mut roles = HashSet::new();
    if let Some(Value::Array(items)) = value {
        for item in items {
            if let Some(text) = item.as_str() {
                let normalized = text.trim().to_ascii_uppercase();
                if !normalized.is_empty() {
                    roles.insert(normalized);
                }
            }
        }
    }
    roles
}

fn parse_user_id_set(value: Option<&Value>) -> HashSet<i64> {
    let mut user_ids = HashSet::new();
    if let Some(Value::Array(items)) = value {
        for item in items {
            if let Some(id) = item.as_i64() {
                user_ids.insert(id);
            } else if let Some(text) = item.as_str() {
                if let Ok(id) = text.trim().parse::<i64>() {
                    user_ids.insert(id);
                }
            }
        }
    }
    user_ids
}

pub async fn load_plugin_access_policy(
    pool: &PgPool,
) -> Result<PluginAccessPolicy, (StatusCode, String)> {
    let row = sqlx::query(
        "SELECT allowed_roles, allowed_user_ids, action_permissions
         FROM public.plugin_system_installedplugin
         WHERE plugin_id = $1
         LIMIT 1",
    )
    .bind(PLUGIN_ID)
    .fetch_optional(pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("读取插件访问策略失败：{error}"),
        )
    })?;

    let Some(record) = row else {
        return Ok(PluginAccessPolicy::default());
    };

    let raw_roles: Value = record
        .try_get("allowed_roles")
        .unwrap_or(Value::Array(Vec::new()));
    let raw_users: Value = record
        .try_get("allowed_user_ids")
        .unwrap_or(Value::Array(Vec::new()));
    let raw_actions: Value = record
        .try_get("action_permissions")
        .unwrap_or(Value::Object(serde_json::Map::new()));

    let mut action_permissions = HashMap::new();
    if let Value::Object(action_map) = raw_actions {
        for (action_key, rule_value) in action_map {
            let rule = PluginActionRule {
                allowed_roles: parse_string_role_set(rule_value.get("allowed_roles")),
                allowed_user_ids: parse_user_id_set(rule_value.get("allowed_user_ids")),
            };
            if rule.is_configured() {
                action_permissions.insert(action_key, rule);
            }
        }
    }

    Ok(PluginAccessPolicy {
        allowed_roles: parse_string_role_set(Some(&raw_roles)),
        allowed_user_ids: parse_user_id_set(Some(&raw_users)),
        action_permissions,
    })
}

pub async fn load_permission_matrix(
    pool: &PgPool,
) -> Result<HashMap<String, String>, (StatusCode, String)> {
    let row = sqlx::query(
        "SELECT config FROM public.platform_config_platformconfig ORDER BY id ASC LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("读取平台权限矩阵失败：{error}"),
        )
    })?;

    let mut matrix = HashMap::new();
    if let Some(record) = row {
        if let Ok(Value::Object(config)) = record.try_get::<Value, _>("config") {
            if let Some(Value::Object(raw_matrix)) = config.get("permission_matrix") {
                for (action_key, role_value) in raw_matrix {
                    if let Some(role_text) = role_value.as_str() {
                        let cleaned = role_text.trim();
                        if !cleaned.is_empty() {
                            matrix.insert(action_key.clone(), cleaned.to_string());
                        }
                    }
                }
            }
        }
    }
    Ok(matrix)
}

pub async fn ensure_project_exists(
    pool: &PgPool,
    project_id: i64,
) -> Result<(), (StatusCode, String)> {
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT id::bigint FROM public.projects_project WHERE id = $1 LIMIT 1")
            .bind(project_id)
            .fetch_optional(pool)
            .await
            .map_err(|error| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("查询项目信息失败：{error}"),
                )
            })?;
    if exists.is_none() {
        return Err((StatusCode::NOT_FOUND, format!("项目不存在：{project_id}")));
    }
    Ok(())
}

pub async fn resolve_effective_role(
    pool: &PgPool,
    caller: &CallerContext,
    project_id: Option<i64>,
) -> Result<Option<String>, (StatusCode, String)> {
    if caller.is_owner() {
        if let Some(target_project_id) = project_id {
            ensure_project_exists(pool, target_project_id).await?;
        }
        return Ok(Some("OWNER".to_string()));
    }
    let Some(target_project_id) = project_id else {
        return Ok(Some(caller.platform_role.clone()));
    };
    ensure_project_exists(pool, target_project_id).await?;
    let role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM public.projects_projectmember
         WHERE project_id = $1 AND user_id = $2
         LIMIT 1",
    )
    .bind(target_project_id)
    .bind(caller.user_id)
    .fetch_optional(pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("查询项目成员角色失败：{error}"),
        )
    })?;
    Ok(role)
}

pub async fn check_cos_permission(
    pool: &PgPool,
    caller: &CallerContext,
    action: &str,
    project_id: Option<i64>,
) -> Result<(), (StatusCode, String)> {
    let effective_role = resolve_effective_role(pool, caller, project_id).await?;
    if caller.is_owner() {
        return Ok(());
    }
    let policy = load_plugin_access_policy(pool).await?;
    let matrix = load_permission_matrix(pool).await?;
    evaluate_cos_permission(caller, effective_role.as_deref(), action, &policy, &matrix)
}

pub async fn has_cos_permission(
    pool: &PgPool,
    caller: &CallerContext,
    action: &str,
    project_id: Option<i64>,
) -> Result<bool, (StatusCode, String)> {
    match check_cos_permission(pool, caller, action, project_id).await {
        Ok(()) => Ok(true),
        Err((StatusCode::FORBIDDEN, _)) => Ok(false),
        Err(other) => Err(other),
    }
}

pub async fn get_user_accessible_project_ids(
    pool: &PgPool,
    caller: &CallerContext,
) -> Result<Vec<i64>, (StatusCode, String)> {
    if caller.is_owner() {
        return sqlx::query_scalar("SELECT id::bigint FROM public.projects_project")
            .fetch_all(pool)
            .await
            .map_err(|error| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("查询项目列表失败：{error}"),
                )
            });
    }
    sqlx::query_scalar(
        "SELECT project_id::bigint FROM public.projects_projectmember WHERE user_id = $1",
    )
    .bind(caller.user_id)
    .fetch_all(pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("查询用户所属项目列表失败：{error}"),
        )
    })
}

pub fn parse_project_cos_binding(config: &Value) -> ProjectCosBinding {
    let default_bucket_id = config.get("default_bucket_id").and_then(|value| {
        value.as_i64().or_else(|| {
            value
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .and_then(|text| text.parse::<i64>().ok())
        })
    });
    let default_prefix = config
        .get("default_prefix")
        .and_then(Value::as_str)
        .and_then(|raw| normalize_relative_path(raw, true).ok())
        .unwrap_or_default();
    let mut allowed_global_bucket_ids = Vec::new();
    if let Some(Value::Array(items)) = config.get("allowed_global_bucket_ids") {
        for item in items {
            let parsed_id = item.as_i64().or_else(|| {
                item.as_str()
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .and_then(|text| text.parse::<i64>().ok())
            });
            if let Some(bucket_id) = parsed_id {
                if !allowed_global_bucket_ids.contains(&bucket_id) {
                    allowed_global_bucket_ids.push(bucket_id);
                }
            }
        }
    }
    let default_cdn_refresh_enabled = config
        .get("default_cdn_refresh_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    ProjectCosBinding {
        default_bucket_id,
        default_prefix,
        allowed_global_bucket_ids,
        default_cdn_refresh_enabled,
    }
}

pub async fn load_project_cos_binding(
    pool: &PgPool,
    project_id: i64,
) -> Result<ProjectCosBinding, (StatusCode, String)> {
    let row = sqlx::query(
        "SELECT config FROM public.projects_projectpluginconfig
         WHERE project_id = $1 AND plugin_id = $2
         LIMIT 1",
    )
    .bind(project_id)
    .bind(PLUGIN_ID)
    .fetch_optional(pool)
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("查询项目 COS 插件绑定配置失败：{error}"),
        )
    })?;
    match row {
        Some(record) => {
            let config: Value = record
                .try_get("config")
                .unwrap_or_else(|_| Value::Object(serde_json::Map::new()));
            Ok(parse_project_cos_binding(&config))
        }
        None => Ok(ProjectCosBinding {
            default_bucket_id: None,
            default_prefix: String::new(),
            allowed_global_bucket_ids: Vec::new(),
            default_cdn_refresh_enabled: true,
        }),
    }
}
