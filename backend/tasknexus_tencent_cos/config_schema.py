from __future__ import annotations

from typing import Any

from plugin_system.base import PluginGlobalConfigHandler, ProjectPluginConfigHandler
from projects.models import ProjectPluginConfig

from .paths import normalize_relative_path

PLUGIN_ID = "tencent_cos"


class TencentCosGlobalConfigHandler(PluginGlobalConfigHandler):
    plugin_id = PLUGIN_ID

    def get_default_config(self) -> dict[str, Any]:
        return {
            "default_presign_expires_seconds": 3600,
            "max_presign_expires_seconds": 604800,
            "default_sts_duration_seconds": 900,
            "allow_project_custom_accounts": True,
        }

    def normalize_config(self, value: object) -> dict[str, Any]:
        merged = self.get_default_config()
        if isinstance(value, dict):
            merged.update(value)
        return {
            "default_presign_expires_seconds": max(
                60,
                min(int(merged.get("default_presign_expires_seconds") or 3600), 604800),
            ),
            "max_presign_expires_seconds": max(
                300,
                min(int(merged.get("max_presign_expires_seconds") or 604800), 2592000),
            ),
            "default_sts_duration_seconds": max(
                300,
                min(int(merged.get("default_sts_duration_seconds") or 900), 7200),
            ),
            "allow_project_custom_accounts": bool(merged.get("allow_project_custom_accounts", True)),
        }


class TencentCosProjectConfigHandler(ProjectPluginConfigHandler):
    plugin_id = PLUGIN_ID

    def get_default_config(self) -> dict[str, Any]:
        return {
            "default_bucket_id": None,
            "default_prefix": "",
            "allowed_global_bucket_ids": [],
            "default_cdn_refresh_enabled": True,
        }

    def normalize_config(self, value: object) -> dict[str, Any]:
        merged = self.get_default_config()
        if isinstance(value, dict):
            merged.update(value)
        raw_default_bucket = merged.get("default_bucket_id")
        default_bucket_id = int(raw_default_bucket) if raw_default_bucket not in (None, "") else None
        raw_allowed = merged.get("allowed_global_bucket_ids")
        allowed_ids: list[int] = []
        if isinstance(raw_allowed, list):
            for item in raw_allowed:
                if item not in (None, ""):
                    bucket_id = int(item)
                    if bucket_id not in allowed_ids:
                        allowed_ids.append(bucket_id)
        prefix = normalize_relative_path(str(merged.get("default_prefix") or ""), allow_root=True)
        return {
            "default_bucket_id": default_bucket_id,
            "default_prefix": prefix,
            "allowed_global_bucket_ids": allowed_ids,
            "default_cdn_refresh_enabled": bool(merged.get("default_cdn_refresh_enabled", True)),
        }


def get_project_cos_binding(project) -> dict[str, Any]:
    handler = TencentCosProjectConfigHandler()
    if project is None:
        return handler.get_default_config()
    record = ProjectPluginConfig.objects.filter(project=project, plugin_id=PLUGIN_ID).first()
    if record is None:
        return handler.get_default_config()
    return handler.normalize_config(record.config)
