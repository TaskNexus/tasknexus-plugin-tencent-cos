use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use sqlx::PgPool;

use crate::auth::{PERMISSION_MANAGE, check_cos_permission};
use crate::{
    CosPluginState, authenticate_http_request, error_response, fetch_account_by_id,
    resolve_bucket_by_id_for_caller,
};

const FK_POLICY_SQL: &str = r#"
DO $$
DECLARE
    fk_record RECORD;
BEGIN
    FOR fk_record IN
        SELECT
            ns.nspname AS schema_name,
            cls.relname AS table_name,
            c.conname AS constraint_name,
            att.attname AS column_name,
            ref_cls.relname AS referenced_table_name,
            ref_att.attname AS referenced_column_name,
            c.condeferrable,
            c.condeferred
        FROM pg_constraint c
        JOIN pg_class cls ON cls.oid = c.conrelid
        JOIN pg_namespace ns ON ns.oid = cls.relnamespace
        JOIN pg_class ref_cls ON ref_cls.oid = c.confrelid
        JOIN pg_namespace ref_ns ON ref_ns.oid = ref_cls.relnamespace
        JOIN pg_attribute att ON att.attrelid = c.conrelid AND att.attnum = c.conkey[1]
        JOIN pg_attribute ref_att ON ref_att.attrelid = c.confrelid AND ref_att.attnum = c.confkey[1]
        WHERE c.contype = 'f'
          AND ns.nspname = 'public'
          AND ref_ns.nspname = 'public'
          AND c.confdeltype = 'a'
          AND array_length(c.conkey, 1) = 1
          AND array_length(c.confkey, 1) = 1
          AND NOT att.attnotnull
          AND (cls.relname, att.attname, ref_cls.relname) IN (
              ('tencent_cos_cosaccount', 'project_id', 'projects_project'),
              ('tencent_cos_cosaccount', 'created_by_id', 'users_user'),
              ('tencent_cos_cosbucket', 'project_id', 'projects_project'),
              ('tencent_cos_cosbucket', 'created_by_id', 'users_user'),
              ('tencent_cos_cosuploadrecord', 'bucket_id', 'tencent_cos_cosbucket'),
              ('tencent_cos_cosuploadrecord', 'project_id', 'projects_project'),
              ('tencent_cos_cosuploadrecord', 'created_by_id', 'users_user'),
              ('tencent_cos_cosauditlog', 'bucket_id', 'tencent_cos_cosbucket'),
              ('tencent_cos_cosauditlog', 'project_id', 'projects_project'),
              ('tencent_cos_cosauditlog', 'operator_id', 'users_user')
          )
    LOOP
        EXECUTE format(
            'ALTER TABLE %I.%I DROP CONSTRAINT %I, ADD CONSTRAINT %I FOREIGN KEY (%I) REFERENCES public.%I(%I) ON DELETE SET NULL%s',
            fk_record.schema_name,
            fk_record.table_name,
            fk_record.constraint_name,
            fk_record.constraint_name,
            fk_record.column_name,
            fk_record.referenced_table_name,
            fk_record.referenced_column_name,
            CASE
                WHEN fk_record.condeferrable AND fk_record.condeferred THEN ' DEFERRABLE INITIALLY DEFERRED'
                WHEN fk_record.condeferrable THEN ' DEFERRABLE INITIALLY IMMEDIATE'
                ELSE ''
            END
        );
    END LOOP;
END $$;
"#;

pub async fn ensure_fk_on_delete_policies(pool: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::raw_sql(FK_POLICY_SQL).execute(pool).await?;
    Ok(())
}

pub(crate) async fn delete_account(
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

pub(crate) async fn delete_bucket(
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
    let mut transaction = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(error) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("开启删除 COS 存储桶事务失败：{error}"),
            );
        }
    };
    if let Err(error) = sqlx::query(
        "UPDATE public.tencent_cos_cosuploadrecord SET bucket_id = NULL WHERE bucket_id = $1",
    )
    .bind(bucket_id)
    .execute(&mut *transaction)
    .await
    {
        let _ = transaction.rollback().await;
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("解除存储桶上传记录关联失败：{error}"),
        );
    }
    if let Err(error) = sqlx::query(
        "UPDATE public.tencent_cos_cosauditlog SET bucket_id = NULL WHERE bucket_id = $1",
    )
    .bind(bucket_id)
    .execute(&mut *transaction)
    .await
    {
        let _ = transaction.rollback().await;
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("解除存储桶审计日志关联失败：{error}"),
        );
    }
    if let Err(error) = sqlx::query("DELETE FROM public.tencent_cos_cosbucket WHERE id = $1")
        .bind(bucket_id)
        .execute(&mut *transaction)
        .await
    {
        let _ = transaction.rollback().await;
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("删除 COS 存储桶失败：{error}"),
        );
    }
    if let Err(error) = transaction.commit().await {
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("提交删除 COS 存储桶事务失败：{error}"),
        );
    }
    StatusCode::NO_CONTENT.into_response()
}
