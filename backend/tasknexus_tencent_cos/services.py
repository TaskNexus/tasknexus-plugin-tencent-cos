from __future__ import annotations

from pathlib import Path
from typing import Any, BinaryIO
from urllib.parse import quote

from django.db.models import Q
from rest_framework.exceptions import PermissionDenied

from config.permissions import check_platform_permission, check_project_permission
from plugin_system.sdk.services import get_service
from projects.models import Project, ProjectMember
from time_utils.utils import now

from .cdn_client import execute_cdn_refresh
from .config_schema import get_project_cos_binding
from .cos_client import CosBucketClient, CosObjectStream
from .exceptions import TencentCosError
from .models import CosAccount, CosAuditLog, CosBucket, CosTransferJob
from .paths import apply_root_prefix, build_cdn_url, join_relative_path, normalize_relative_path
from .sts_service import issue_bucket_sts_credentials


def get_project_by_id(project_id: int | str | None) -> Project | None:
    if project_id in (None, ""):
        return None
    project = Project.objects.filter(id=int(project_id)).first()
    if project is None:
        raise TencentCosError(f"项目不存在：{project_id}", 404)
    return project


def check_cos_permission(user, action: str, project: Project | None = None) -> None:
    if project is not None:
        check_project_permission(user, project, action)
        return
    check_platform_permission(user, action)


def has_cos_permission(user, action: str, project: Project | None = None) -> bool:
    try:
        check_cos_permission(user, action, project=project)
        return True
    except PermissionDenied:
        return False


def get_user_accessible_project_ids(user) -> list[int]:
    if getattr(user, "platform_role", None) == "OWNER":
        return list(Project.objects.values_list("id", flat=True))
    return list(ProjectMember.objects.filter(user=user).values_list("project_id", flat=True))


def get_visible_accounts(user, project: Project | None = None, *, include_disabled: bool = False):
    queryset = CosAccount.objects.select_related("project", "created_by")
    if not include_disabled:
        queryset = queryset.filter(enabled=True)
    if project is not None:
        check_project_permission(user, project, "tencent_cos.view")
        return queryset.filter(Q(project=project) | Q(project__isnull=True))
    if has_cos_permission(user, "tencent_cos.manage"):
        return queryset
    project_ids = get_user_accessible_project_ids(user)
    return queryset.filter(Q(project__isnull=True) | Q(project_id__in=project_ids))


def get_visible_buckets(user, project: Project | None = None, *, include_disabled: bool = False):
    queryset = CosBucket.objects.select_related("account", "project", "created_by")
    if not include_disabled:
        queryset = queryset.filter(enabled=True, account__enabled=True)
    if project is not None:
        check_project_permission(user, project, "tencent_cos.view")
        binding = get_project_cos_binding(project)
        allowed_global_ids = binding.get("allowed_global_bucket_ids") or []
        if allowed_global_ids:
            return queryset.filter(
                Q(project=project) | Q(project__isnull=True, id__in=allowed_global_ids)
            )
        return queryset.filter(Q(project=project) | Q(project__isnull=True))
    if has_cos_permission(user, "tencent_cos.manage"):
        return queryset
    project_ids = get_user_accessible_project_ids(user)
    return queryset.filter(Q(project__isnull=True) | Q(project_id__in=project_ids))


def ensure_bucket_access(user, bucket: CosBucket, action: str) -> None:
    if bucket.project is not None:
        check_project_permission(user, bucket.project, action)
        return
    check_platform_permission(user, action)


def resolve_bucket_by_id(bucket_id: int, *, user=None, action: str = "") -> CosBucket:
    bucket = CosBucket.objects.select_related("account", "project").filter(id=bucket_id).first()
    if bucket is None:
        raise TencentCosError("存储桶配置不存在。", 404)
    if user is not None and action:
        ensure_bucket_access(user, bucket, action)
    return bucket


def resolve_enabled_bucket(
    bucket_ref: str | int = "",
    *,
    project: Project | None = None,
    user=None,
    action: str = "",
) -> CosBucket:
    queryset = CosBucket.objects.select_related("account", "project").filter(
        enabled=True,
        account__enabled=True,
    )
    bucket: CosBucket | None = None
    ref_text = str(bucket_ref or "").strip()

    if ref_text:
        if ref_text.isdigit():
            bucket = queryset.filter(id=int(ref_text)).first()
        if bucket is None and project is not None:
            bucket = queryset.filter(project=project, slug=ref_text).first()
        if bucket is None:
            bucket = queryset.filter(project__isnull=True, slug=ref_text).first()
        if bucket is None:
            bucket = queryset.filter(bucket_name=ref_text).first()
        if bucket is None:
            raise TencentCosError(f"存储桶不存在或未启用：{bucket_ref}", 404)
    else:
        if project is not None:
            binding = get_project_cos_binding(project)
            default_bucket_id = binding.get("default_bucket_id")
            if default_bucket_id:
                bucket = queryset.filter(id=default_bucket_id).first()
            if bucket is None:
                bucket = queryset.filter(project=project, is_default=True).first()
            if bucket is None:
                bucket = queryset.filter(project=project).order_by("id").first()
        if bucket is None:
            bucket = (
                queryset.filter(project__isnull=True, is_default=True).first()
                or queryset.filter(project__isnull=True).order_by("id").first()
                or queryset.order_by("id").first()
            )
        if bucket is None:
            raise TencentCosError("尚未配置可用的腾讯云 COS 存储桶，请先在腾讯云 COS 设置中添加。", 404)

    if project is not None and bucket.project_id is not None and bucket.project_id != project.id:
        raise TencentCosError("不允许跨项目访问其他项目的专属存储桶。", 403)
    if user is not None and action:
        ensure_bucket_access(user, bucket, action)
    return bucket


def record_audit_log(
    *,
    bucket: CosBucket | None,
    operator,
    action: str,
    source_channel: str = CosAuditLog.SourceChannels.WEB,
    object_key: str = "",
    target_key: str = "",
    size_bytes: int = 0,
    succeeded: bool = True,
    error_message: str = "",
    extra_json: dict[str, Any] | None = None,
) -> CosAuditLog:
    return CosAuditLog.objects.create(
        project=bucket.project if bucket is not None else None,
        bucket=bucket,
        bucket_slug=bucket.slug if bucket is not None else "",
        operator=operator if getattr(operator, "is_authenticated", False) else None,
        source_channel=source_channel,
        action=action,
        object_key=object_key[:1024],
        target_key=target_key[:1024],
        size_bytes=max(0, int(size_bytes or 0)),
        succeeded=succeeded,
        error_message=error_message[:2000],
        extra_json=extra_json or {},
    )


def resolve_cdn_targets_for_bucket(bucket: CosBucket, raw_targets: list[str], mode: str) -> list[str]:
    resolved: list[str] = []
    for raw in raw_targets:
        text = str(raw or "").strip()
        if not text:
            continue
        if text.startswith(("http://", "https://")):
            url = text
        else:
            if not bucket.cdn_domain.strip():
                raise TencentCosError(f"存储桶「{bucket.name}」未绑定 CDN 加速域名，请提供完整 URL 或先配置 CDN 域名。", 400)
            is_dir = mode == "path"
            full_key = apply_root_prefix(bucket.root_prefix, text, is_dir=is_dir)
            url = build_cdn_url(bucket.cdn_domain, full_key)
        if mode == "path" and not url.endswith("/"):
            url = f"{url}/"
        if url not in resolved:
            resolved.append(url)
    return resolved


def trigger_bucket_cdn_refresh(
    bucket: CosBucket,
    *,
    mode: str,
    targets: list[str],
    flush_type: str = "flush",
    operator=None,
    source_channel: str = CosAuditLog.SourceChannels.WEB,
) -> dict[str, Any]:
    if not bucket.cdn_refresh_enabled:
        raise TencentCosError(f"存储桶「{bucket.name}」未启用 CDN 刷新能力。", 403)
    resolved_targets = resolve_cdn_targets_for_bucket(bucket, targets, mode)
    try:
        result = execute_cdn_refresh(
            bucket.account,
            mode=mode,
            targets=resolved_targets,
            flush_type=flush_type,
        )
    except TencentCosError as error:
        record_audit_log(
            bucket=bucket,
            operator=operator,
            action=CosAuditLog.Actions.CDN_REFRESH,
            source_channel=source_channel,
            object_key=",".join(resolved_targets)[:1024],
            succeeded=False,
            error_message=error.message,
            extra_json={"mode": mode, "targets": resolved_targets},
        )
        raise
    record_audit_log(
        bucket=bucket,
        operator=operator,
        action=CosAuditLog.Actions.CDN_REFRESH,
        source_channel=source_channel,
        object_key=",".join(resolved_targets)[:1024],
        succeeded=True,
        extra_json={"mode": mode, "task_id": result["task_id"], "target_count": result["target_count"]},
    )
    return result


def get_file_center_service():
    service = get_service("file_center.storage")
    if service is None:
        raise TencentCosError("未检测到已启用的文件中心（file_center）插件，无法执行内网文件中心联动。", 400)
    return service


def execute_file_center_import(
    bucket: CosBucket,
    *,
    source_slug: str,
    source_path: str,
    target_prefix: str = "",
    target_key: str = "",
    acl: str = "",
    storage_class: str = "",
    cache_control: str = "",
    auto_purge_cdn: bool = False,
    operator=None,
    source_channel: str = CosAuditLog.SourceChannels.WEB,
    job: CosTransferJob | None = None,
) -> dict[str, Any]:
    if not bucket.allow_write:
        raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
    file_center = get_file_center_service()
    resolved_source_slug = file_center.resolve_source_slug(source_slug)
    clean_source = normalize_relative_path(source_path, allow_root=False)
    file_name = clean_source.rsplit("/", 1)[-1]
    resolved_target = (
        normalize_relative_path(target_key, allow_root=False)
        if target_key.strip()
        else join_relative_path(target_prefix, file_name)
    )

    if job is not None:
        job.status = CosTransferJob.Statuses.RUNNING
        job.total_count = 1
        job.progress_percent = 10
        job.save(update_fields=["status", "total_count", "progress_percent"])

    client = CosBucketClient(bucket)
    try:
        payload = file_center.read_bytes(resolved_source_slug, clean_source)
        upload_result = client.put_bytes(
            resolved_target,
            payload,
            acl=acl,
            storage_class=storage_class,
            cache_control=cache_control,
        )
        cdn_result = None
        if auto_purge_cdn and bucket.cdn_domain and bucket.cdn_refresh_enabled:
            cdn_result = trigger_bucket_cdn_refresh(
                bucket,
                mode="url",
                targets=[resolved_target],
                operator=operator,
                source_channel=source_channel,
            )
        summary = {
            **upload_result,
            "source_slug": resolved_source_slug,
            "source_path": clean_source,
            "cdn_task_id": cdn_result["task_id"] if cdn_result else "",
        }
        record_audit_log(
            bucket=bucket,
            operator=operator,
            action=CosAuditLog.Actions.IMPORT_FILE_CENTER,
            source_channel=source_channel,
            object_key=resolved_target,
            target_key=f"{resolved_source_slug}:{clean_source}",
            size_bytes=len(payload),
            succeeded=True,
            extra_json={"cdn_task_id": summary["cdn_task_id"]},
        )
        if job is not None:
            job.status = CosTransferJob.Statuses.SUCCEEDED
            job.processed_count = 1
            job.total_bytes = len(payload)
            job.transferred_bytes = len(payload)
            job.progress_percent = 100
            job.result_json = summary
            job.finished_at = now()
            job.save(
                update_fields=[
                    "status",
                    "processed_count",
                    "total_bytes",
                    "transferred_bytes",
                    "progress_percent",
                    "result_json",
                    "finished_at",
                ]
            )
        return summary
    except Exception as error:
        message = error.message if isinstance(error, TencentCosError) else str(error)
        record_audit_log(
            bucket=bucket,
            operator=operator,
            action=CosAuditLog.Actions.IMPORT_FILE_CENTER,
            source_channel=source_channel,
            object_key=resolved_target,
            target_key=f"{resolved_source_slug}:{clean_source}",
            succeeded=False,
            error_message=message,
        )
        if job is not None:
            job.status = CosTransferJob.Statuses.FAILED
            job.error_message = message[:2000]
            job.finished_at = now()
            job.save(update_fields=["status", "error_message", "finished_at"])
        raise


def build_browser_link(bucket_slug: str, relative_path: str = "", project_id: int | None = None) -> dict[str, str]:
    clean_path = normalize_relative_path(relative_path, allow_root=True)
    params = [f"bucket={quote(bucket_slug, safe='')}"]
    if project_id:
        params.append(f"project={int(project_id)}")
    if clean_path:
        params.append(f"path={quote(clean_path, safe='/')}")
    return {
        "bucket": bucket_slug,
        "path": clean_path,
        "url": f"/tencent-cos?{'&'.join(params)}",
    }


class TencentCosStorageService:
    def list_buckets(self, project_id: int | None = None) -> list[dict[str, Any]]:
        queryset = CosBucket.objects.select_related("account", "project").filter(
            enabled=True,
            account__enabled=True,
        )
        if project_id is not None:
            queryset = queryset.filter(Q(project_id=project_id) | Q(project__isnull=True))
        return [
            {
                "id": item.id,
                "name": item.name,
                "slug": item.slug,
                "bucket_name": item.bucket_name,
                "region": item.region,
                "project_id": item.project_id,
                "root_prefix": item.root_prefix,
                "cdn_domain": item.cdn_domain,
                "allow_write": item.allow_write,
                "allow_delete": item.allow_delete,
                "is_default": item.is_default,
            }
            for item in queryset
        ]

    def put_bytes(
        self,
        bucket_slug: str,
        key: str,
        payload: bytes,
        *,
        project_id: int | None = None,
        content_type: str = "",
        acl: str = "",
        cache_control: str = "",
        storage_class: str = "",
        metadata: dict[str, str] | None = None,
    ) -> dict[str, Any]:
        project = get_project_by_id(project_id)
        bucket = resolve_enabled_bucket(bucket_slug, project=project)
        if not bucket.allow_write:
            raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
        result = CosBucketClient(bucket).put_bytes(
            key,
            payload,
            content_type=content_type,
            acl=acl,
            cache_control=cache_control,
            storage_class=storage_class,
            metadata=metadata,
        )
        record_audit_log(
            bucket=bucket,
            operator=None,
            action=CosAuditLog.Actions.UPLOAD,
            source_channel=CosAuditLog.SourceChannels.SERVICE,
            object_key=result["path"],
            size_bytes=len(payload),
        )
        return result

    def put_file_path(
        self,
        bucket_slug: str,
        key: str,
        local_path: str | Path,
        *,
        project_id: int | None = None,
        content_type: str = "",
        acl: str = "",
        cache_control: str = "",
        storage_class: str = "",
        metadata: dict[str, str] | None = None,
    ) -> dict[str, Any]:
        project = get_project_by_id(project_id)
        bucket = resolve_enabled_bucket(bucket_slug, project=project)
        if not bucket.allow_write:
            raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
        result = CosBucketClient(bucket).put_file_path(
            key,
            Path(local_path),
            content_type=content_type,
            acl=acl,
            cache_control=cache_control,
            storage_class=storage_class,
            metadata=metadata,
        )
        record_audit_log(
            bucket=bucket,
            operator=None,
            action=CosAuditLog.Actions.UPLOAD,
            source_channel=CosAuditLog.SourceChannels.SERVICE,
            object_key=result["path"],
            size_bytes=result["size_bytes"],
        )
        return result

    def put_stream(
        self,
        bucket_slug: str,
        key: str,
        stream: BinaryIO,
        *,
        size_bytes: int | None = None,
        project_id: int | None = None,
        content_type: str = "",
        acl: str = "",
        cache_control: str = "",
        storage_class: str = "",
        metadata: dict[str, str] | None = None,
    ) -> dict[str, Any]:
        project = get_project_by_id(project_id)
        bucket = resolve_enabled_bucket(bucket_slug, project=project)
        if not bucket.allow_write:
            raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
        return CosBucketClient(bucket).put_stream(
            key,
            stream,
            size_bytes=size_bytes,
            content_type=content_type,
            acl=acl,
            cache_control=cache_control,
            storage_class=storage_class,
            metadata=metadata,
        )

    def get_bytes(self, bucket_slug: str, key: str, *, project_id: int | None = None) -> bytes:
        project = get_project_by_id(project_id)
        bucket = resolve_enabled_bucket(bucket_slug, project=project)
        return CosBucketClient(bucket).read_bytes(key)

    def open_stream(self, bucket_slug: str, key: str, *, project_id: int | None = None) -> CosObjectStream:
        project = get_project_by_id(project_id)
        bucket = resolve_enabled_bucket(bucket_slug, project=project)
        return CosBucketClient(bucket).download_stream(key)

    def head_object(self, bucket_slug: str, key: str, *, project_id: int | None = None) -> dict[str, Any]:
        project = get_project_by_id(project_id)
        bucket = resolve_enabled_bucket(bucket_slug, project=project)
        return CosBucketClient(bucket).head_object(key)

    def list_objects(
        self,
        bucket_slug: str,
        prefix: str = "",
        *,
        search: str = "",
        max_keys: int = 100,
        project_id: int | None = None,
    ) -> dict[str, Any]:
        project = get_project_by_id(project_id)
        bucket = resolve_enabled_bucket(bucket_slug, project=project)
        return CosBucketClient(bucket).list_objects(prefix, search=search, max_keys=max_keys)

    def delete_object(self, bucket_slug: str, key: str, *, project_id: int | None = None) -> dict[str, Any]:
        project = get_project_by_id(project_id)
        bucket = resolve_enabled_bucket(bucket_slug, project=project)
        if not bucket.allow_delete:
            raise TencentCosError(f"存储桶「{bucket.name}」未开放删除权限。", 403)
        return CosBucketClient(bucket).delete_objects([key])

    def copy_object(
        self,
        bucket_slug: str,
        source_key: str,
        target_key: str,
        *,
        move: bool = False,
        project_id: int | None = None,
    ) -> dict[str, Any]:
        project = get_project_by_id(project_id)
        bucket = resolve_enabled_bucket(bucket_slug, project=project)
        if not bucket.allow_write:
            raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
        return CosBucketClient(bucket).copy_object(source_key, target_key, move=move)

    def get_presigned_url(
        self,
        bucket_slug: str,
        key: str,
        *,
        expires_seconds: int = 3600,
        method: str = "GET",
        download_filename: str = "",
        project_id: int | None = None,
    ) -> dict[str, Any]:
        project = get_project_by_id(project_id)
        bucket = resolve_enabled_bucket(bucket_slug, project=project)
        return CosBucketClient(bucket).get_presigned_url(
            key,
            method=method,
            expires_seconds=expires_seconds,
            download_filename=download_filename,
        )

    def get_public_url(
        self,
        bucket_slug: str,
        key: str,
        *,
        prefer_cdn: bool = True,
        project_id: int | None = None,
    ) -> str:
        project = get_project_by_id(project_id)
        bucket = resolve_enabled_bucket(bucket_slug, project=project)
        urls = CosBucketClient(bucket).build_urls(key)
        return urls["cdn_url"] if (prefer_cdn and urls["cdn_url"]) else urls["origin_url"]

    def issue_sts_token(
        self,
        bucket_slug: str,
        prefix: str = "",
        *,
        actions: list[str] | None = None,
        duration_seconds: int = 900,
        project_id: int | None = None,
    ) -> dict[str, Any]:
        project = get_project_by_id(project_id)
        bucket = resolve_enabled_bucket(bucket_slug, project=project)
        return issue_bucket_sts_credentials(
            bucket,
            prefix=prefix,
            actions=actions or ["upload"],
            duration_seconds=duration_seconds,
        )

    def purge_cdn(
        self,
        bucket_slug: str,
        targets: list[str],
        *,
        mode: str = "url",
        flush_type: str = "flush",
        project_id: int | None = None,
    ) -> dict[str, Any]:
        project = get_project_by_id(project_id)
        bucket = resolve_enabled_bucket(bucket_slug, project=project)
        return trigger_bucket_cdn_refresh(
            bucket,
            mode=mode,
            targets=targets,
            flush_type=flush_type,
            source_channel=CosAuditLog.SourceChannels.SERVICE,
        )


tencent_cos_storage_service = TencentCosStorageService()
