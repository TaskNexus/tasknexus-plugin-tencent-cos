from __future__ import annotations

from datetime import timedelta

from django.db import transaction
from django.db.models.functions import Coalesce

from plugin_system.base import PluginCleanupProvider, PluginCleanupResult
from time_utils.utils import now

from .models import CosAuditLog, CosTransferJob


TERMINAL_JOB_STATUSES = (
    CosTransferJob.Statuses.SUCCEEDED,
    CosTransferJob.Statuses.FAILED,
)


def _iter_chunks(items: list[int], chunk_size: int):
    step = max(1, chunk_size)
    for start in range(0, len(items), step):
        yield items[start : start + step]


def _transfer_job_queryset(retention_days: int):
    cutoff = now() - timedelta(days=retention_days)
    return CosTransferJob.objects.annotate(
        effective_time=Coalesce("finished_at", "created_at")
    ).filter(
        status__in=TERMINAL_JOB_STATUSES,
        effective_time__lt=cutoff,
    )


def preview_transfer_jobs(
    retention_days: int,
    keep_min: int,
    max_items: int,
) -> PluginCleanupResult:
    candidate_ids = list(
        _transfer_job_queryset(retention_days)
        .order_by("effective_time", "id")
        .values_list("id", flat=True)[:max_items]
    )
    return PluginCleanupResult(deleted_count=len(candidate_ids))


def execute_transfer_jobs(
    retention_days: int,
    keep_min: int,
    batch_size: int,
    max_items: int,
) -> PluginCleanupResult:
    candidate_ids = list(
        _transfer_job_queryset(retention_days)
        .order_by("effective_time", "id")
        .values_list("id", flat=True)[:max_items]
    )
    deleted_count = 0
    for chunk in _iter_chunks(candidate_ids, batch_size):
        with transaction.atomic():
            CosTransferJob.objects.filter(id__in=chunk).delete()
        deleted_count += len(chunk)
    return PluginCleanupResult(deleted_count=deleted_count)


def preview_audit_logs(
    retention_days: int,
    keep_min: int,
    max_items: int,
) -> PluginCleanupResult:
    cutoff = now() - timedelta(days=retention_days)
    candidate_ids = list(
        CosAuditLog.objects.filter(created_at__lt=cutoff)
        .order_by("created_at", "id")
        .values_list("id", flat=True)[:max_items]
    )
    return PluginCleanupResult(deleted_count=len(candidate_ids))


def execute_audit_logs(
    retention_days: int,
    keep_min: int,
    batch_size: int,
    max_items: int,
) -> PluginCleanupResult:
    cutoff = now() - timedelta(days=retention_days)
    candidate_ids = list(
        CosAuditLog.objects.filter(created_at__lt=cutoff)
        .order_by("created_at", "id")
        .values_list("id", flat=True)[:max_items]
    )
    deleted_count = 0
    for chunk in _iter_chunks(candidate_ids, batch_size):
        with transaction.atomic():
            CosAuditLog.objects.filter(id__in=chunk).delete()
        deleted_count += len(chunk)
    return PluginCleanupResult(deleted_count=deleted_count)


def build_tencent_cos_cleanup_providers() -> list[PluginCleanupProvider]:
    return [
        PluginCleanupProvider(
            key="transfer_jobs",
            name_zh="历史 COS 传输作业记录",
            name_en="Historical COS Transfer Jobs",
            description_zh="清理已终结（已完成/已失败）的历史批量传输、同步与 CDN 刷新作业记录。",
            description_en="Delete concluded COS transfer, sync, and CDN refresh job records past retention.",
            preview=preview_transfer_jobs,
            execute=execute_transfer_jobs,
            default_enabled=True,
            default_retention_days=60,
            min_retention_days=7,
            max_retention_days=3650,
            guard_note_zh="排队中与执行中的传输作业不会被清理，且不会删除 COS 存储桶中的远端对象。",
            guard_note_en="Pending/running jobs and remote COS objects are never deleted.",
        ),
        PluginCleanupProvider(
            key="audit_logs",
            name_zh="COS 操作审计日志",
            name_en="COS Audit Logs",
            description_zh="清理超过保留天数的存储桶上传、编辑、删除与预签名审计日志。",
            description_en="Delete COS operation audit logs past retention.",
            preview=preview_audit_logs,
            execute=execute_audit_logs,
            default_enabled=True,
            default_retention_days=90,
            min_retention_days=7,
            max_retention_days=3650,
            guard_note_zh="仅清理历史审计记录，不影响账号凭证、存储桶配置与对象数据。",
            guard_note_en="Only deletes historical audit records; accounts, buckets, and objects remain untouched.",
        ),
    ]
