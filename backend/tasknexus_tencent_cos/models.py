from __future__ import annotations

from django.db import models
from django.db.models import Q

from projects.models import Project
from users.models import User


class CosAccount(models.Model):
    project = models.ForeignKey(
        Project,
        on_delete=models.CASCADE,
        null=True,
        blank=True,
        related_name="tencent_cos_accounts",
    )
    name = models.CharField(max_length=128)
    slug = models.SlugField(max_length=64)
    app_id = models.CharField(max_length=32, blank=True, default="")
    secret_id = models.CharField(max_length=128)
    encrypted_secret_key = models.TextField(blank=True, default="")
    default_region = models.CharField(max_length=64, default="ap-guangzhou")
    sts_endpoint = models.CharField(max_length=255, blank=True, default="")
    enabled = models.BooleanField(default=True)
    description = models.TextField(blank=True, default="")
    created_by = models.ForeignKey(
        User,
        on_delete=models.SET_NULL,
        null=True,
        blank=True,
        related_name="created_tencent_cos_accounts",
    )
    created_at = models.DateTimeField(auto_now_add=True)
    updated_at = models.DateTimeField(auto_now=True)

    class Meta:
        ordering = ["project_id", "name", "id"]
        constraints = [
            models.UniqueConstraint(
                fields=["slug"],
                condition=Q(project__isnull=True),
                name="unique_global_cos_account_slug",
            ),
            models.UniqueConstraint(
                fields=["project", "slug"],
                condition=Q(project__isnull=False),
                name="unique_project_cos_account_slug",
            ),
        ]

    def __str__(self) -> str:
        scope = f"project:{self.project_id}" if self.project_id else "global"
        return f"CosAccount<{scope}:{self.slug}>"


class CosBucket(models.Model):
    class EndpointModes(models.TextChoices):
        PUBLIC = "public", "公网域名"
        INTERNAL = "internal", "内网域名"
        ACCELERATE = "accelerate", "全球加速域名"

    class DefaultAcls(models.TextChoices):
        DEFAULT = "default", "继承存储桶策略"
        PRIVATE = "private", "私有读写"
        PUBLIC_READ = "public-read", "公有读私有写"

    class StorageClasses(models.TextChoices):
        DEFAULT = "", "继承存储桶默认（自动适配单/多AZ）"
        STANDARD = "STANDARD", "标准存储"
        MAZ_STANDARD = "MAZ_STANDARD", "标准存储（多AZ）"
        STANDARD_IA = "STANDARD_IA", "低频存储"
        MAZ_STANDARD_IA = "MAZ_STANDARD_IA", "低频存储（多AZ）"
        ARCHIVE = "ARCHIVE", "归档存储"
        INTELLIGENT_TIERING = "INTELLIGENT_TIERING", "智能分层存储"
        MAZ_INTELLIGENT_TIERING = "MAZ_INTELLIGENT_TIERING", "智能分层存储（多AZ）"

    project = models.ForeignKey(
        Project,
        on_delete=models.CASCADE,
        null=True,
        blank=True,
        related_name="tencent_cos_buckets",
    )
    account = models.ForeignKey(
        CosAccount,
        on_delete=models.PROTECT,
        related_name="buckets",
    )
    name = models.CharField(max_length=128)
    slug = models.SlugField(max_length=64)
    bucket_name = models.CharField(max_length=128)
    region = models.CharField(max_length=64, default="ap-guangzhou")
    endpoint_mode = models.CharField(
        max_length=16,
        choices=EndpointModes.choices,
        default=EndpointModes.PUBLIC,
    )
    root_prefix = models.CharField(max_length=512, blank=True, default="")
    custom_domain = models.CharField(max_length=512, blank=True, default="")
    cdn_domain = models.CharField(max_length=512, blank=True, default="")
    cdn_refresh_enabled = models.BooleanField(default=True)
    default_acl = models.CharField(
        max_length=24,
        choices=DefaultAcls.choices,
        default=DefaultAcls.DEFAULT,
    )
    default_storage_class = models.CharField(
        max_length=32,
        choices=StorageClasses.choices,
        blank=True,
        default=StorageClasses.DEFAULT,
    )
    default_cache_control = models.CharField(max_length=255, blank=True, default="")
    allow_write = models.BooleanField(default=True)
    allow_delete = models.BooleanField(default=True)
    enable_sts_direct_upload = models.BooleanField(default=True)
    sts_max_duration_seconds = models.PositiveIntegerField(default=1800)
    is_default = models.BooleanField(default=False)
    enabled = models.BooleanField(default=True)
    description = models.TextField(blank=True, default="")
    created_by = models.ForeignKey(
        User,
        on_delete=models.SET_NULL,
        null=True,
        blank=True,
        related_name="created_tencent_cos_buckets",
    )
    created_at = models.DateTimeField(auto_now_add=True)
    updated_at = models.DateTimeField(auto_now=True)

    class Meta:
        ordering = ["-is_default", "project_id", "name", "id"]
        constraints = [
            models.UniqueConstraint(
                fields=["slug"],
                condition=Q(project__isnull=True),
                name="unique_global_cos_bucket_slug",
            ),
            models.UniqueConstraint(
                fields=["project", "slug"],
                condition=Q(project__isnull=False),
                name="unique_project_cos_bucket_slug",
            ),
        ]

    def __str__(self) -> str:
        scope = f"project:{self.project_id}" if self.project_id else "global"
        return f"CosBucket<{scope}:{self.slug}:{self.bucket_name}>"


class CosTransferJob(models.Model):
    class JobTypes(models.TextChoices):
        FILE_CENTER_IMPORT = "file_center_import", "从文件中心导入"
        BATCH_DELETE = "batch_delete", "批量删除"
        CDN_REFRESH = "cdn_refresh", "CDN 刷新预热"
        PREFIX_SYNC = "prefix_sync", "目录同步"

    class Statuses(models.TextChoices):
        PENDING = "pending", "排队中"
        RUNNING = "running", "执行中"
        SUCCEEDED = "succeeded", "已完成"
        FAILED = "failed", "已失败"

    project = models.ForeignKey(
        Project,
        on_delete=models.SET_NULL,
        null=True,
        blank=True,
        related_name="tencent_cos_transfer_jobs",
    )
    bucket = models.ForeignKey(
        CosBucket,
        on_delete=models.SET_NULL,
        null=True,
        blank=True,
        related_name="transfer_jobs",
    )
    job_type = models.CharField(max_length=32, choices=JobTypes.choices)
    status = models.CharField(max_length=16, choices=Statuses.choices, default=Statuses.PENDING)
    progress_percent = models.PositiveSmallIntegerField(default=0)
    total_count = models.PositiveIntegerField(default=0)
    processed_count = models.PositiveIntegerField(default=0)
    total_bytes = models.BigIntegerField(default=0)
    transferred_bytes = models.BigIntegerField(default=0)
    params_json = models.JSONField(default=dict, blank=True)
    result_json = models.JSONField(default=dict, blank=True)
    error_message = models.TextField(blank=True, default="")
    created_by = models.ForeignKey(
        User,
        on_delete=models.SET_NULL,
        null=True,
        blank=True,
        related_name="tencent_cos_transfer_jobs",
    )
    created_at = models.DateTimeField(auto_now_add=True)
    finished_at = models.DateTimeField(null=True, blank=True)

    class Meta:
        ordering = ["-created_at", "-id"]
        indexes = [
            models.Index(fields=["bucket", "created_at"]),
            models.Index(fields=["status", "created_at"]),
        ]


class CosAuditLog(models.Model):
    class SourceChannels(models.TextChoices):
        WEB = "web", "Web 控制台"
        WORKFLOW = "workflow", "工作流节点"
        MCP = "mcp", "MCP 工具"
        SERVICE = "service", "跨插件服务"
        STS = "sts", "STS 签发"

    class Actions(models.TextChoices):
        UPLOAD = "upload", "上传对象"
        EDIT = "edit", "在线编辑"
        MKDIR = "mkdir", "新建目录"
        COPY = "copy", "复制对象"
        MOVE = "move", "移动/重命名"
        DELETE = "delete", "删除对象"
        META_UPDATE = "meta_update", "更新元信息"
        PRESIGN = "presign", "生成预签名链接"
        STS_ISSUE = "sts_issue", "签发 STS 凭证"
        CDN_REFRESH = "cdn_refresh", "CDN 刷新预热"
        IMPORT_FILE_CENTER = "import_file_center", "文件中心导入"
        CORS_UPDATE = "cors_update", "更新 CORS 规则"

    project = models.ForeignKey(
        Project,
        on_delete=models.SET_NULL,
        null=True,
        blank=True,
        related_name="tencent_cos_audit_logs",
    )
    bucket = models.ForeignKey(
        CosBucket,
        on_delete=models.SET_NULL,
        null=True,
        blank=True,
        related_name="audit_logs",
    )
    bucket_slug = models.CharField(max_length=64, blank=True, default="")
    operator = models.ForeignKey(
        User,
        on_delete=models.SET_NULL,
        null=True,
        blank=True,
        related_name="tencent_cos_audit_logs",
    )
    source_channel = models.CharField(
        max_length=16,
        choices=SourceChannels.choices,
        default=SourceChannels.WEB,
    )
    action = models.CharField(max_length=24, choices=Actions.choices)
    object_key = models.CharField(max_length=1024, blank=True, default="")
    target_key = models.CharField(max_length=1024, blank=True, default="")
    size_bytes = models.BigIntegerField(default=0)
    succeeded = models.BooleanField(default=True)
    error_message = models.TextField(blank=True, default="")
    extra_json = models.JSONField(default=dict, blank=True)
    created_at = models.DateTimeField(auto_now_add=True)

    class Meta:
        ordering = ["-created_at", "-id"]
        indexes = [
            models.Index(fields=["bucket", "created_at"]),
            models.Index(fields=["project", "created_at"]),
            models.Index(fields=["action", "created_at"]),
        ]
