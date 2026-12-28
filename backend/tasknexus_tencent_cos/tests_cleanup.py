from datetime import timedelta

from django.test import TestCase

from time_utils.utils import now

from .cleanup import (
    execute_audit_logs,
    execute_transfer_jobs,
    preview_audit_logs,
    preview_transfer_jobs,
)
from .models import CosAuditLog, CosTransferJob


class TencentCosCleanupTests(TestCase):
    def test_transfer_jobs_and_audit_logs_cleanup(self):
        old_time = now() - timedelta(days=120)
        old_job = CosTransferJob.objects.create(
            job_type=CosTransferJob.JobTypes.CDN_REFRESH,
            status=CosTransferJob.Statuses.SUCCEEDED,
            finished_at=old_time,
        )
        running_job = CosTransferJob.objects.create(
            job_type=CosTransferJob.JobTypes.CDN_REFRESH,
            status=CosTransferJob.Statuses.RUNNING,
        )
        CosTransferJob.objects.filter(id=running_job.id).update(created_at=old_time)

        old_log = CosAuditLog.objects.create(
            action=CosAuditLog.Actions.UPLOAD,
            object_key="a/b.bin",
        )
        CosAuditLog.objects.filter(id=old_log.id).update(created_at=old_time)
        recent_log = CosAuditLog.objects.create(
            action=CosAuditLog.Actions.UPLOAD,
            object_key="a/new.bin",
        )

        self.assertEqual(preview_transfer_jobs(60, 0, 100).deleted_count, 1)
        self.assertEqual(execute_transfer_jobs(60, 0, 50, 100).deleted_count, 1)
        self.assertFalse(CosTransferJob.objects.filter(id=old_job.id).exists())
        self.assertTrue(CosTransferJob.objects.filter(id=running_job.id).exists())

        self.assertEqual(preview_audit_logs(90, 0, 100).deleted_count, 1)
        self.assertEqual(execute_audit_logs(90, 0, 50, 100).deleted_count, 1)
        self.assertFalse(CosAuditLog.objects.filter(id=old_log.id).exists())
        self.assertTrue(CosAuditLog.objects.filter(id=recent_log.id).exists())
