from __future__ import annotations

from celery import shared_task

from .models import CosAuditLog, CosTransferJob
from .services import execute_file_center_import


@shared_task(name="tasknexus_tencent_cos.run_file_center_import_job")
def run_file_center_import_job(job_id: int) -> dict:
    job = CosTransferJob.objects.select_related("bucket__account", "bucket__project", "created_by").get(
        id=job_id
    )
    params = job.params_json or {}
    return execute_file_center_import(
        job.bucket,
        source_slug=str(params.get("source_slug") or ""),
        source_path=str(params.get("source_path") or ""),
        target_prefix=str(params.get("target_prefix") or ""),
        target_key=str(params.get("target_key") or ""),
        acl=str(params.get("acl") or ""),
        storage_class=str(params.get("storage_class") or ""),
        cache_control=str(params.get("cache_control") or ""),
        auto_purge_cdn=bool(params.get("auto_purge_cdn", False)),
        operator=job.created_by,
        source_channel=CosAuditLog.SourceChannels.WEB,
        job=job,
    )
