from __future__ import annotations

from unittest.mock import MagicMock, patch

from django.test import TestCase
from rest_framework.exceptions import PermissionDenied

from config.permissions import DEFAULT_PERMISSION_MATRIX
from plugin_system.crypto import decrypt_secret, encrypt_secret
from projects.models import Project, ProjectMember
from users.models import User

from .components.collections.cos_components import (
    CosCdnRefreshService,
    CosPresignService,
    CosUploadService,
)
from .cos_client import CosBucketClient
from .exceptions import TencentCosError
from .mcp_tools import build_tencent_cos_mcp_tools
from .models import CosAccount, CosAuditLog, CosBucket
from .paths import apply_root_prefix, mask_secret_id, normalize_relative_path, strip_root_prefix
from .plugin import TENCENT_COS_PERMISSIONS
from .serializers import CosAccountSerializer, CosBucketSerializer
from .services import (
    get_visible_buckets,
    resolve_cdn_targets_for_bucket,
    resolve_enabled_bucket,
    tencent_cos_storage_service,
)
from .sts_service import build_scoped_sts_actions, issue_bucket_sts_credentials


class DummyData:
    def __init__(self, inputs: dict):
        self.inputs = inputs
        self.outputs: dict = {}

    def get_one_of_inputs(self, key: str):
        return self.inputs.get(key)

    def set_outputs(self, key: str, value):
        self.outputs[key] = value


class TencentCosPathsAndSecurityTest(TestCase):
    def test_path_normalization_blocks_traversal(self):
        self.assertEqual(normalize_relative_path("/apk/android//build.apk"), "apk/android/build.apk")
        with self.assertRaises(TencentCosError):
            normalize_relative_path("../secret.txt")
        with self.assertRaises(TencentCosError):
            normalize_relative_path("apk/\x00evil")

    def test_root_prefix_isolation(self):
        full = apply_root_prefix("gem/release", "apk/v1.apk")
        self.assertEqual(full, "gem/release/apk/v1.apk")
        self.assertEqual(strip_root_prefix("gem/release", full), "apk/v1.apk")
        with self.assertRaises(TencentCosError):
            strip_root_prefix("gem/release", "other/file.apk")

    def test_mask_secret_id(self):
        self.assertEqual(mask_secret_id("AKID9xK2abcdef8M1P"), "AKID9x****8M1P")

    def test_sts_action_presets(self):
        actions = build_scoped_sts_actions(["upload"])
        self.assertIn("name/cos:PutObject", actions)
        self.assertIn("name/cos:UploadPart", actions)
        with self.assertRaises(TencentCosError):
            build_scoped_sts_actions(["invalid_scope"])


class TencentCosMultiScopeAndWorkflowTest(TestCase):
    def setUp(self):
        matrix = {**DEFAULT_PERMISSION_MATRIX, **TENCENT_COS_PERMISSIONS}
        patcher = patch("config.permissions.get_permission_matrix", return_value=matrix)
        patcher.start()
        self.addCleanup(patcher.stop)

        self.owner = User.objects.create_user(username="cos_owner", password="pwd", platform_role="OWNER")
        self.dev_a = User.objects.create_user(username="cos_dev_a", password="pwd", platform_role="REPORTER")
        self.dev_b = User.objects.create_user(username="cos_dev_b", password="pwd", platform_role="REPORTER")

        self.project_a = Project.objects.create(name="Project A", created_by=self.owner)
        self.project_b = Project.objects.create(name="Project B", created_by=self.owner)
        ProjectMember.objects.create(project=self.project_a, user=self.dev_a, role="DEVELOPER")
        ProjectMember.objects.create(project=self.project_b, user=self.dev_b, role="DEVELOPER")

        self.global_account = CosAccount.objects.create(
            name="全局账号",
            slug="global-acc",
            app_id="1258000000",
            secret_id="AKIDGLOBAL123456",
            encrypted_secret_key=encrypt_secret("GLOBAL_SECRET_KEY"),
            default_region="ap-guangzhou",
        )
        self.project_a_account = CosAccount.objects.create(
            project=self.project_a,
            name="项目A独立账号",
            slug="proj-a-acc",
            app_id="1304210099",
            secret_id="AKIDPROJA987654",
            encrypted_secret_key=encrypt_secret("PROJA_SECRET_KEY"),
            default_region="ap-shanghai",
        )

        self.global_bucket = CosBucket.objects.create(
            account=self.global_account,
            name="全局共享桶",
            slug="shared-bucket",
            bucket_name="shared-1258000000",
            region="ap-guangzhou",
            root_prefix="shared",
            cdn_domain="https://cdn-shared.example.com",
            is_default=True,
        )
        self.project_a_bucket = CosBucket.objects.create(
            project=self.project_a,
            account=self.project_a_account,
            name="项目A专属桶",
            slug="proj-a-bucket",
            bucket_name="proja-1304210099",
            region="ap-shanghai",
            root_prefix="gem",
            cdn_domain="https://cdn-proja.example.com",
        )

    def test_account_serializer_encrypts_and_masks_secret(self):
        serializer = CosAccountSerializer(
            data={
                "project": self.project_b.id,
                "name": "项目B账号",
                "slug": "proj-b-acc",
                "secret_id": "AKIDPROJB112233",
                "secret_key": "PLAIN_SECRET_B",
                "default_region": "ap-beijing",
            }
        )
        self.assertTrue(serializer.is_valid(), serializer.errors)
        created = serializer.save()
        self.assertEqual(decrypt_secret(created.encrypted_secret_key), "PLAIN_SECRET_B")
        payload = CosAccountSerializer(created).data
        self.assertTrue(payload["has_secret_key"])
        self.assertNotIn("secret_key", payload)
        self.assertEqual(payload["scope"], "project")

    def test_cross_project_account_binding_blocked(self):
        serializer = CosBucketSerializer(
            data={
                "project": self.project_b.id,
                "account": self.project_a_account.id,
                "name": "非法跨项目桶",
                "slug": "illegal-bucket",
                "bucket_name": "illegal-1304210099",
                "region": "ap-shanghai",
            }
        )
        self.assertFalse(serializer.is_valid())
        self.assertIn("account", serializer.errors)

    def test_cross_project_bucket_access_isolated(self):
        visible_for_b = list(get_visible_buckets(self.dev_b, project=self.project_b))
        slugs = [item.slug for item in visible_for_b]
        self.assertIn("shared-bucket", slugs)
        self.assertNotIn("proj-a-bucket", slugs)

        with self.assertRaises(TencentCosError):
            resolve_enabled_bucket(self.project_a_bucket.id, project=self.project_b)

        with self.assertRaises(PermissionDenied):
            resolve_enabled_bucket(self.project_a_bucket.id, user=self.dev_b, action="tencent_cos.view")

    def test_cdn_target_resolution(self):
        urls = resolve_cdn_targets_for_bucket(
            self.project_a_bucket,
            ["apk/v1.apk", "https://cdn-proja.example.com/custom/a.txt"],
            mode="url",
        )
        self.assertEqual(
            urls,
            [
                "https://cdn-proja.example.com/gem/apk/v1.apk",
                "https://cdn-proja.example.com/custom/a.txt",
            ],
        )

    @patch("tasknexus_tencent_cos.sts_service._import_sts_class")
    def test_issue_sts_scoped_prefix(self, mock_sts_import):
        fake_sts = MagicMock()
        fake_sts.get_credential.return_value = {
            "credentials": {
                "tmpSecretId": "TMP_ID",
                "tmpSecretKey": "TMP_KEY",
                "sessionToken": "TMP_TOKEN",
            },
            "startTime": 1000,
            "expiredTime": 1900,
        }
        mock_sts_import.return_value = MagicMock(return_value=fake_sts)
        result = issue_bucket_sts_credentials(
            self.project_a_bucket,
            prefix="apk/prod",
            actions=["upload"],
            duration_seconds=900,
        )
        self.assertEqual(result["allow_prefix"], "gem/apk/prod/*")
        self.assertEqual(result["tmp_secret_id"], "TMP_ID")

    @patch("tasknexus_tencent_cos.cos_client.build_raw_cos_client_for_account")
    @patch("tasknexus_tencent_cos.services.execute_cdn_refresh")
    def test_workflow_upload_presign_and_cdn_components(self, mock_cdn, mock_build_client):
        fake_cos = MagicMock()
        fake_cos.put_object.return_value = {"ETag": '"etag123"'}
        fake_cos.get_presigned_url.return_value = "https://signed.example.com/version.txt?sign=abc"
        mock_build_client.return_value = fake_cos
        mock_cdn.return_value = {"mode": "url", "task_id": "cdn-task-99", "request_id": "req-1", "target_count": 1, "targets": []}

        parent_data = DummyData({"project_id": self.project_a.id})
        upload_data = DummyData(
            {
                "bucket": "proj-a-bucket",
                "source_type": "inline_text",
                "inline_content": "2.15.0",
                "target_path": "apk/version.txt",
                "auto_purge_cdn": True,
                "cdn_refresh_mode": "url",
            }
        )
        self.assertTrue(CosUploadService().execute(upload_data, parent_data))
        self.assertEqual(upload_data.outputs["key"], "apk/version.txt")
        self.assertEqual(upload_data.outputs["cdn_task_id"], "cdn-task-99")
        self.assertEqual(
            upload_data.outputs["cdn_url"],
            "https://cdn-proja.example.com/gem/apk/version.txt",
        )

        presign_data = DummyData({"bucket": "proj-a-bucket", "object_path": "apk/version.txt", "expires_seconds": 600})
        self.assertTrue(CosPresignService().execute(presign_data, parent_data))
        self.assertIn("sign=abc", presign_data.outputs["signed_url"])

        cdn_data = DummyData({"bucket": "proj-a-bucket", "mode": "path", "targets": "apk/"})
        self.assertTrue(CosCdnRefreshService().execute(cdn_data, parent_data))
        self.assertEqual(cdn_data.outputs["task_id"], "cdn-task-99")
        self.assertTrue(CosAuditLog.objects.filter(action=CosAuditLog.Actions.CDN_REFRESH).exists())

    @patch("tasknexus_tencent_cos.cos_client.build_raw_cos_client_for_account")
    def test_mcp_and_cross_plugin_service(self, mock_build_client):
        fake_cos = MagicMock()
        fake_cos.put_object.return_value = {"ETag": '"svc-etag"'}
        mock_build_client.return_value = fake_cos

        saved = tencent_cos_storage_service.put_bytes(
            "proj-a-bucket",
            "reports/a.json",
            b'{"ok":true}',
            project_id=self.project_a.id,
        )
        self.assertEqual(saved["etag"], "svc-etag")

        tools = {tool.name: tool for tool in build_tencent_cos_mcp_tools()}
        self.assertIn("cos_list_buckets", tools)
        listed = tools["cos_list_buckets"].handler(self.dev_a, {"project_id": self.project_a.id})
        bucket_slugs = [item["slug"] for item in listed["buckets"]]
        self.assertIn("proj-a-bucket", bucket_slugs)

        client = CosBucketClient(self.project_a_bucket, raw_client=fake_cos)
        urls = client.build_urls("reports/a.json")
        self.assertEqual(urls["cos_uri"], "cos://proja-1304210099/gem/reports/a.json")

    @patch("tasknexus_tencent_cos.cos_client._get_cos_error_types")
    @patch("tasknexus_tencent_cos.cos_client.build_raw_cos_client_for_account")
    def test_scoped_prefix_subaccount_connection_and_cors_graceful_fallback(
        self,
        mock_build_client,
        mock_error_types,
    ):
        class FakeAccessDenied(Exception):
            def get_error_code(self):
                return "AccessDenied"

            def get_status_code(self):
                return 403

            def get_error_msg(self):
                return "Access Denied."

        mock_error_types.return_value = (FakeAccessDenied,)
        fake_cos = MagicMock()
        fake_cos.list_buckets.side_effect = FakeAccessDenied()
        fake_cos.head_bucket.side_effect = FakeAccessDenied()
        fake_cos.get_bucket_cors.side_effect = FakeAccessDenied()
        fake_cos.list_objects_v2.return_value = {"IsTruncated": "false", "Contents": []}
        mock_build_client.return_value = fake_cos

        from .cos_client import test_account_connection

        bucket_result = CosBucketClient(self.project_a_bucket).test_connection()
        self.assertTrue(bucket_result["ok"])
        self.assertEqual(bucket_result["probe_mode"], "prefix_list")
        self.assertIsNone(bucket_result["cors_ready"])
        self.assertEqual(bucket_result["cors_status"], "unknown")

        account_result = test_account_connection(self.project_a_account)
        self.assertTrue(account_result["ok"])
        self.assertTrue(account_result["scoped_account"])
        self.assertIn("proja-1304210099", account_result["message"])

    @patch("tasknexus_tencent_cos.cos_client._get_cos_error_types")
    @patch("tasknexus_tencent_cos.cos_client.build_raw_cos_client_for_account")
    def test_maz_bucket_auto_retry_from_saz_storage_class(self, mock_build_client, mock_error_types):
        class FakeSazOnMazError(Exception):
            def get_error_code(self):
                return "SAZOperationNotSupportOnMAZBucket"

            def get_status_code(self):
                return 400

            def get_error_msg(self):
                return "The single availability zone operation is not supported by multiple availability zones bucket."

        mock_error_types.return_value = (FakeSazOnMazError,)
        fake_cos = MagicMock()
        fake_cos.put_object.side_effect = [FakeSazOnMazError(), {"ETag": '"maz-etag"'}]
        mock_build_client.return_value = fake_cos

        result = CosBucketClient(self.project_a_bucket).put_bytes(
            "records/demo.bin",
            b"payload",
            storage_class="STANDARD",
        )
        self.assertEqual(result["etag"], "maz-etag")
        self.assertEqual(fake_cos.put_object.call_count, 2)
        self.assertEqual(fake_cos.put_object.call_args_list[1].kwargs["StorageClass"], "MAZ_STANDARD")
