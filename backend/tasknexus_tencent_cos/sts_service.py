from __future__ import annotations

from typing import Any

from plugin_system.crypto import decrypt_secret

from .exceptions import TencentCosError
from .models import CosBucket
from .paths import apply_root_prefix, normalize_relative_path

STS_ACTION_PRESETS: dict[str, list[str]] = {
    "read": [
        "name/cos:GetObject",
        "name/cos:HeadObject",
        "name/cos:GetBucket",
    ],
    "upload": [
        "name/cos:PutObject",
        "name/cos:PostObject",
        "name/cos:InitiateMultipartUpload",
        "name/cos:ListMultipartUploads",
        "name/cos:ListParts",
        "name/cos:UploadPart",
        "name/cos:CompleteMultipartUpload",
        "name/cos:AbortMultipartUpload",
        "name/cos:HeadObject",
    ],
    "delete": [
        "name/cos:DeleteObject",
        "name/cos:DeleteMultipleObjects",
    ],
}


def _import_sts_class():
    try:
        from sts.sts import Sts
    except ImportError as error:
        raise TencentCosError("未安装腾讯云 STS Python SDK（qcloud-python-sts）。", 500) from error
    return Sts


def build_scoped_sts_actions(requested_actions: list[str]) -> list[str]:
    actions: list[str] = []
    for key in requested_actions:
        mapped = STS_ACTION_PRESETS.get(str(key).strip().lower())
        if not mapped:
            raise TencentCosError(f"不支持的 STS 权限集合：{key}", 400)
        for action in mapped:
            if action not in actions:
                actions.append(action)
    if not actions:
        raise TencentCosError("STS 权限集合不能为空。", 400)
    return actions


def issue_bucket_sts_credentials(
    bucket: CosBucket,
    *,
    prefix: str = "",
    actions: list[str] | None = None,
    duration_seconds: int = 900,
) -> dict[str, Any]:
    if not bucket.enable_sts_direct_upload:
        raise TencentCosError(f"存储桶「{bucket.name}」未开启 STS 临时凭证签发。", 403)
    account = bucket.account
    if not account.encrypted_secret_key:
        raise TencentCosError(f"腾讯云账号「{account.name}」未配置 SecretKey。", 400)
    secret_key = decrypt_secret(account.encrypted_secret_key)
    clean_prefix = normalize_relative_path(prefix, allow_root=True)
    scoped_prefix = apply_root_prefix(bucket.root_prefix, clean_prefix, is_dir=bool(clean_prefix or bucket.root_prefix))
    allow_prefix = f"{scoped_prefix}*" if scoped_prefix else "*"
    allow_actions = build_scoped_sts_actions(actions or ["upload"])
    capped_duration = max(300, min(int(duration_seconds), int(bucket.sts_max_duration_seconds or 1800)))

    Sts = _import_sts_class()
    sts_config: dict[str, Any] = {
        "duration_seconds": capped_duration,
        "secret_id": account.secret_id,
        "secret_key": secret_key,
        "bucket": bucket.bucket_name,
        "region": bucket.region,
        "allow_prefix": [allow_prefix],
        "allow_actions": allow_actions,
    }
    if account.sts_endpoint.strip():
        sts_config["domain"] = account.sts_endpoint.strip()

    try:
        response = Sts(sts_config).get_credential()
    except Exception as error:
        raise TencentCosError(f"签发腾讯云 STS 临时凭证失败：{error}", 502) from error

    credentials = response.get("credentials") or {}
    return {
        "tmp_secret_id": str(credentials.get("tmpSecretId") or ""),
        "tmp_secret_key": str(credentials.get("tmpSecretKey") or ""),
        "session_token": str(credentials.get("sessionToken") or ""),
        "start_time": int(response.get("startTime") or 0),
        "expired_time": int(response.get("expiredTime") or 0),
        "duration_seconds": capped_duration,
        "bucket_name": bucket.bucket_name,
        "region": bucket.region,
        "scoped_prefix": scoped_prefix,
        "allow_prefix": allow_prefix,
        "allow_actions": allow_actions,
    }
