from __future__ import annotations

from rest_framework import serializers

from plugin_system.crypto import encrypt_secret
from plugin_system.sdk.avatars import UserAvatarUrlField
from users.display import get_user_display_name

from .models import CosAccount, CosAuditLog, CosBucket, CosTransferJob
from .paths import mask_secret_id, normalize_relative_path


class CosAccountSerializer(serializers.ModelSerializer):
    secret_key = serializers.CharField(write_only=True, required=False, allow_blank=True)
    secret_id_masked = serializers.SerializerMethodField()
    has_secret_key = serializers.SerializerMethodField()
    scope = serializers.SerializerMethodField()
    project_name = serializers.SerializerMethodField()
    bucket_count = serializers.SerializerMethodField()

    class Meta:
        model = CosAccount
        fields = [
            "id",
            "project",
            "project_name",
            "scope",
            "name",
            "slug",
            "app_id",
            "secret_id",
            "secret_id_masked",
            "secret_key",
            "has_secret_key",
            "default_region",
            "sts_endpoint",
            "enabled",
            "description",
            "bucket_count",
            "created_at",
            "updated_at",
        ]
        read_only_fields = [
            "id",
            "project_name",
            "scope",
            "secret_id_masked",
            "has_secret_key",
            "bucket_count",
            "created_at",
            "updated_at",
        ]

    def get_secret_id_masked(self, obj: CosAccount) -> str:
        return mask_secret_id(obj.secret_id)

    def get_has_secret_key(self, obj: CosAccount) -> bool:
        return bool(obj.encrypted_secret_key)

    def get_scope(self, obj: CosAccount) -> str:
        return "project" if obj.project_id else "global"

    def get_project_name(self, obj: CosAccount) -> str:
        return obj.project.name if obj.project else ""

    def get_bucket_count(self, obj: CosAccount) -> int:
        return obj.buckets.count()

    def validate(self, attrs: dict) -> dict:
        if self.instance is None and not attrs.get("secret_key", "").strip():
            raise serializers.ValidationError({"secret_key": "新建腾讯云账号时必须提供 SecretKey。"})
        project = attrs.get("project", self.instance.project if self.instance else None)
        slug = attrs.get("slug", self.instance.slug if self.instance else "")
        queryset = CosAccount.objects.filter(project=project, slug=slug)
        if self.instance is not None:
            queryset = queryset.exclude(id=self.instance.id)
        if queryset.exists():
            raise serializers.ValidationError({"slug": f"同一作用域下已存在标识为 {slug} 的腾讯云账号。"})
        return attrs

    def create(self, validated_data: dict) -> CosAccount:
        raw_secret = validated_data.pop("secret_key", "").strip()
        validated_data["encrypted_secret_key"] = encrypt_secret(raw_secret)
        return super().create(validated_data)

    def update(self, instance: CosAccount, validated_data: dict) -> CosAccount:
        raw_secret = validated_data.pop("secret_key", None)
        if raw_secret is not None and raw_secret.strip():
            validated_data["encrypted_secret_key"] = encrypt_secret(raw_secret.strip())
        return super().update(instance, validated_data)


class CosBucketSerializer(serializers.ModelSerializer):
    scope = serializers.SerializerMethodField()
    project_name = serializers.SerializerMethodField()
    account_name = serializers.SerializerMethodField()
    account_scope = serializers.SerializerMethodField()

    class Meta:
        model = CosBucket
        fields = [
            "id",
            "project",
            "project_name",
            "scope",
            "account",
            "account_name",
            "account_scope",
            "name",
            "slug",
            "bucket_name",
            "region",
            "endpoint_mode",
            "root_prefix",
            "custom_domain",
            "cdn_domain",
            "cdn_refresh_enabled",
            "default_acl",
            "default_storage_class",
            "default_cache_control",
            "allow_write",
            "allow_delete",
            "enable_sts_direct_upload",
            "sts_max_duration_seconds",
            "is_default",
            "enabled",
            "description",
            "created_at",
            "updated_at",
        ]
        read_only_fields = [
            "id",
            "project_name",
            "scope",
            "account_name",
            "account_scope",
            "created_at",
            "updated_at",
        ]

    def get_scope(self, obj: CosBucket) -> str:
        return "project" if obj.project_id else "global"

    def get_project_name(self, obj: CosBucket) -> str:
        return obj.project.name if obj.project else ""

    def get_account_name(self, obj: CosBucket) -> str:
        return obj.account.name if obj.account_id else ""

    def get_account_scope(self, obj: CosBucket) -> str:
        return "project" if (obj.account_id and obj.account.project_id) else "global"

    def validate_root_prefix(self, value: str) -> str:
        return normalize_relative_path(value, allow_root=True)

    def validate(self, attrs: dict) -> dict:
        project = attrs.get("project", self.instance.project if self.instance else None)
        account = attrs.get("account", self.instance.account if self.instance else None)
        slug = attrs.get("slug", self.instance.slug if self.instance else "")
        if account is not None:
            if project is None and account.project_id is not None:
                raise serializers.ValidationError(
                    {"account": "平台全局存储桶不能绑定项目专属腾讯云账号。"}
                )
            if (
                project is not None
                and account.project_id is not None
                and account.project_id != project.id
            ):
                raise serializers.ValidationError(
                    {"account": "不能跨项目绑定其他项目的专属腾讯云账号。"}
                )
        queryset = CosBucket.objects.filter(project=project, slug=slug)
        if self.instance is not None:
            queryset = queryset.exclude(id=self.instance.id)
        if queryset.exists():
            raise serializers.ValidationError({"slug": f"同一作用域下已存在标识为 {slug} 的存储桶。"})
        return attrs

    def create(self, validated_data: dict) -> CosBucket:
        if validated_data.get("is_default"):
            CosBucket.objects.filter(project=validated_data.get("project"), is_default=True).update(
                is_default=False
            )
        return super().create(validated_data)

    def update(self, instance: CosBucket, validated_data: dict) -> CosBucket:
        if validated_data.get("is_default"):
            target_project = validated_data.get("project", instance.project)
            CosBucket.objects.filter(project=target_project, is_default=True).exclude(
                id=instance.id
            ).update(is_default=False)
        return super().update(instance, validated_data)


class CosTransferJobSerializer(serializers.ModelSerializer):
    bucket_slug = serializers.SerializerMethodField()
    bucket_name = serializers.SerializerMethodField()
    operator_name = serializers.SerializerMethodField()
    operator_avatar_url = UserAvatarUrlField(source="created_by")

    class Meta:
        model = CosTransferJob
        fields = [
            "id",
            "project",
            "bucket",
            "bucket_slug",
            "bucket_name",
            "job_type",
            "status",
            "progress_percent",
            "total_count",
            "processed_count",
            "total_bytes",
            "transferred_bytes",
            "params_json",
            "result_json",
            "error_message",
            "operator_name",
            "operator_avatar_url",
            "created_at",
            "finished_at",
        ]

    def get_bucket_slug(self, obj: CosTransferJob) -> str:
        return obj.bucket.slug if obj.bucket else ""

    def get_bucket_name(self, obj: CosTransferJob) -> str:
        return obj.bucket.name if obj.bucket else ""

    def get_operator_name(self, obj: CosTransferJob) -> str:
        return get_user_display_name(obj.created_by) if obj.created_by else ""


class CosAuditLogSerializer(serializers.ModelSerializer):
    operator_name = serializers.SerializerMethodField()
    operator_avatar_url = UserAvatarUrlField(source="operator")

    class Meta:
        model = CosAuditLog
        fields = [
            "id",
            "project",
            "bucket",
            "bucket_slug",
            "operator",
            "operator_name",
            "operator_avatar_url",
            "source_channel",
            "action",
            "object_key",
            "target_key",
            "size_bytes",
            "succeeded",
            "error_message",
            "extra_json",
            "created_at",
        ]

    def get_operator_name(self, obj: CosAuditLog) -> str:
        return get_user_display_name(obj.operator) if obj.operator else "系统"
