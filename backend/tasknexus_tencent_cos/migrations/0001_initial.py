from django.conf import settings
from django.db import migrations, models
import django.db.models.deletion


class Migration(migrations.Migration):
    initial = True

    dependencies = [
        ("projects", "0001_initial"),
        migrations.swappable_dependency(settings.AUTH_USER_MODEL),
    ]

    operations = [
        migrations.CreateModel(
            name="CosAccount",
            fields=[
                ("id", models.BigAutoField(auto_created=True, primary_key=True, serialize=False, verbose_name="ID")),
                ("name", models.CharField(max_length=128)),
                ("slug", models.SlugField(max_length=64)),
                ("app_id", models.CharField(blank=True, default="", max_length=32)),
                ("secret_id", models.CharField(max_length=128)),
                ("encrypted_secret_key", models.TextField(blank=True, default="")),
                ("default_region", models.CharField(default="ap-guangzhou", max_length=64)),
                ("sts_endpoint", models.CharField(blank=True, default="", max_length=255)),
                ("enabled", models.BooleanField(default=True)),
                ("description", models.TextField(blank=True, default="")),
                ("created_at", models.DateTimeField(auto_now_add=True)),
                ("updated_at", models.DateTimeField(auto_now=True)),
                (
                    "created_by",
                    models.ForeignKey(
                        blank=True,
                        null=True,
                        on_delete=django.db.models.deletion.SET_NULL,
                        related_name="created_tencent_cos_accounts",
                        to=settings.AUTH_USER_MODEL,
                    ),
                ),
                (
                    "project",
                    models.ForeignKey(
                        blank=True,
                        null=True,
                        on_delete=django.db.models.deletion.CASCADE,
                        related_name="tencent_cos_accounts",
                        to="projects.project",
                    ),
                ),
            ],
            options={
                "ordering": ["project_id", "name", "id"],
            },
        ),
        migrations.CreateModel(
            name="CosBucket",
            fields=[
                ("id", models.BigAutoField(auto_created=True, primary_key=True, serialize=False, verbose_name="ID")),
                ("name", models.CharField(max_length=128)),
                ("slug", models.SlugField(max_length=64)),
                ("bucket_name", models.CharField(max_length=128)),
                ("region", models.CharField(default="ap-guangzhou", max_length=64)),
                (
                    "endpoint_mode",
                    models.CharField(
                        choices=[("public", "公网域名"), ("internal", "内网域名"), ("accelerate", "全球加速域名")],
                        default="public",
                        max_length=16,
                    ),
                ),
                ("root_prefix", models.CharField(blank=True, default="", max_length=512)),
                ("custom_domain", models.CharField(blank=True, default="", max_length=512)),
                ("cdn_domain", models.CharField(blank=True, default="", max_length=512)),
                ("cdn_refresh_enabled", models.BooleanField(default=True)),
                (
                    "default_acl",
                    models.CharField(
                        choices=[("default", "继承存储桶策略"), ("private", "私有读写"), ("public-read", "公有读私有写")],
                        default="default",
                        max_length=24,
                    ),
                ),
                (
                    "default_storage_class",
                    models.CharField(
                        choices=[
                            ("STANDARD", "标准存储"),
                            ("STANDARD_IA", "低频存储"),
                            ("ARCHIVE", "归档存储"),
                            ("INTELLIGENT_TIERING", "智能分层存储"),
                        ],
                        default="STANDARD",
                        max_length=32,
                    ),
                ),
                ("default_cache_control", models.CharField(blank=True, default="", max_length=255)),
                ("allow_write", models.BooleanField(default=True)),
                ("allow_delete", models.BooleanField(default=True)),
                ("enable_sts_direct_upload", models.BooleanField(default=True)),
                ("sts_max_duration_seconds", models.PositiveIntegerField(default=1800)),
                ("is_default", models.BooleanField(default=False)),
                ("enabled", models.BooleanField(default=True)),
                ("description", models.TextField(blank=True, default="")),
                ("created_at", models.DateTimeField(auto_now_add=True)),
                ("updated_at", models.DateTimeField(auto_now=True)),
                (
                    "account",
                    models.ForeignKey(
                        on_delete=django.db.models.deletion.PROTECT,
                        related_name="buckets",
                        to="tencent_cos.cosaccount",
                    ),
                ),
                (
                    "created_by",
                    models.ForeignKey(
                        blank=True,
                        null=True,
                        on_delete=django.db.models.deletion.SET_NULL,
                        related_name="created_tencent_cos_buckets",
                        to=settings.AUTH_USER_MODEL,
                    ),
                ),
                (
                    "project",
                    models.ForeignKey(
                        blank=True,
                        null=True,
                        on_delete=django.db.models.deletion.CASCADE,
                        related_name="tencent_cos_buckets",
                        to="projects.project",
                    ),
                ),
            ],
            options={
                "ordering": ["-is_default", "project_id", "name", "id"],
            },
        ),
        migrations.CreateModel(
            name="CosTransferJob",
            fields=[
                ("id", models.BigAutoField(auto_created=True, primary_key=True, serialize=False, verbose_name="ID")),
                (
                    "job_type",
                    models.CharField(
                        choices=[
                            ("file_center_import", "从文件中心导入"),
                            ("batch_delete", "批量删除"),
                            ("cdn_refresh", "CDN 刷新预热"),
                            ("prefix_sync", "目录同步"),
                        ],
                        max_length=32,
                    ),
                ),
                (
                    "status",
                    models.CharField(
                        choices=[
                            ("pending", "排队中"),
                            ("running", "执行中"),
                            ("succeeded", "已完成"),
                            ("failed", "已失败"),
                        ],
                        default="pending",
                        max_length=16,
                    ),
                ),
                ("progress_percent", models.PositiveSmallIntegerField(default=0)),
                ("total_count", models.PositiveIntegerField(default=0)),
                ("processed_count", models.PositiveIntegerField(default=0)),
                ("total_bytes", models.BigIntegerField(default=0)),
                ("transferred_bytes", models.BigIntegerField(default=0)),
                ("params_json", models.JSONField(blank=True, default=dict)),
                ("result_json", models.JSONField(blank=True, default=dict)),
                ("error_message", models.TextField(blank=True, default="")),
                ("created_at", models.DateTimeField(auto_now_add=True)),
                ("finished_at", models.DateTimeField(blank=True, null=True)),
                (
                    "bucket",
                    models.ForeignKey(
                        blank=True,
                        null=True,
                        on_delete=django.db.models.deletion.SET_NULL,
                        related_name="transfer_jobs",
                        to="tencent_cos.cosbucket",
                    ),
                ),
                (
                    "created_by",
                    models.ForeignKey(
                        blank=True,
                        null=True,
                        on_delete=django.db.models.deletion.SET_NULL,
                        related_name="tencent_cos_transfer_jobs",
                        to=settings.AUTH_USER_MODEL,
                    ),
                ),
                (
                    "project",
                    models.ForeignKey(
                        blank=True,
                        null=True,
                        on_delete=django.db.models.deletion.SET_NULL,
                        related_name="tencent_cos_transfer_jobs",
                        to="projects.project",
                    ),
                ),
            ],
            options={
                "ordering": ["-created_at", "-id"],
            },
        ),
        migrations.CreateModel(
            name="CosAuditLog",
            fields=[
                ("id", models.BigAutoField(auto_created=True, primary_key=True, serialize=False, verbose_name="ID")),
                ("bucket_slug", models.CharField(blank=True, default="", max_length=64)),
                (
                    "source_channel",
                    models.CharField(
                        choices=[
                            ("web", "Web 控制台"),
                            ("workflow", "工作流节点"),
                            ("mcp", "MCP 工具"),
                            ("service", "跨插件服务"),
                            ("sts", "STS 签发"),
                        ],
                        default="web",
                        max_length=16,
                    ),
                ),
                (
                    "action",
                    models.CharField(
                        choices=[
                            ("upload", "上传对象"),
                            ("edit", "在线编辑"),
                            ("mkdir", "新建目录"),
                            ("copy", "复制对象"),
                            ("move", "移动/重命名"),
                            ("delete", "删除对象"),
                            ("meta_update", "更新元信息"),
                            ("presign", "生成预签名链接"),
                            ("sts_issue", "签发 STS 凭证"),
                            ("cdn_refresh", "CDN 刷新预热"),
                            ("import_file_center", "文件中心导入"),
                            ("cors_update", "更新 CORS 规则"),
                        ],
                        max_length=24,
                    ),
                ),
                ("object_key", models.CharField(blank=True, default="", max_length=1024)),
                ("target_key", models.CharField(blank=True, default="", max_length=1024)),
                ("size_bytes", models.BigIntegerField(default=0)),
                ("succeeded", models.BooleanField(default=True)),
                ("error_message", models.TextField(blank=True, default="")),
                ("extra_json", models.JSONField(blank=True, default=dict)),
                ("created_at", models.DateTimeField(auto_now_add=True)),
                (
                    "bucket",
                    models.ForeignKey(
                        blank=True,
                        null=True,
                        on_delete=django.db.models.deletion.SET_NULL,
                        related_name="audit_logs",
                        to="tencent_cos.cosbucket",
                    ),
                ),
                (
                    "operator",
                    models.ForeignKey(
                        blank=True,
                        null=True,
                        on_delete=django.db.models.deletion.SET_NULL,
                        related_name="tencent_cos_audit_logs",
                        to=settings.AUTH_USER_MODEL,
                    ),
                ),
                (
                    "project",
                    models.ForeignKey(
                        blank=True,
                        null=True,
                        on_delete=django.db.models.deletion.SET_NULL,
                        related_name="tencent_cos_audit_logs",
                        to="projects.project",
                    ),
                ),
            ],
            options={
                "ordering": ["-created_at", "-id"],
            },
        ),
        migrations.AddConstraint(
            model_name="cosaccount",
            constraint=models.UniqueConstraint(
                condition=models.Q(("project__isnull", True)),
                fields=("slug",),
                name="unique_global_cos_account_slug",
            ),
        ),
        migrations.AddConstraint(
            model_name="cosaccount",
            constraint=models.UniqueConstraint(
                condition=models.Q(("project__isnull", False)),
                fields=("project", "slug"),
                name="unique_project_cos_account_slug",
            ),
        ),
        migrations.AddConstraint(
            model_name="cosbucket",
            constraint=models.UniqueConstraint(
                condition=models.Q(("project__isnull", True)),
                fields=("slug",),
                name="unique_global_cos_bucket_slug",
            ),
        ),
        migrations.AddConstraint(
            model_name="cosbucket",
            constraint=models.UniqueConstraint(
                condition=models.Q(("project__isnull", False)),
                fields=("project", "slug"),
                name="unique_project_cos_bucket_slug",
            ),
        ),
        migrations.AddIndex(
            model_name="costransferjob",
            index=models.Index(fields=["bucket", "created_at"], name="tencent_cos_bucket__0744e0_idx"),
        ),
        migrations.AddIndex(
            model_name="costransferjob",
            index=models.Index(fields=["status", "created_at"], name="tencent_cos_status_0401ad_idx"),
        ),
        migrations.AddIndex(
            model_name="cosauditlog",
            index=models.Index(fields=["bucket", "created_at"], name="tencent_cos_bucket__9b2a19_idx"),
        ),
        migrations.AddIndex(
            model_name="cosauditlog",
            index=models.Index(fields=["project", "created_at"], name="tencent_cos_project_e997f1_idx"),
        ),
        migrations.AddIndex(
            model_name="cosauditlog",
            index=models.Index(fields=["action", "created_at"], name="tencent_cos_action_7c1d68_idx"),
        ),
    ]
