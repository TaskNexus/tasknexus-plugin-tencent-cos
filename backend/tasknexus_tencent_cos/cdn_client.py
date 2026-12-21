from __future__ import annotations

import json
from typing import Any

from plugin_system.crypto import decrypt_secret

from .exceptions import TencentCosError
from .models import CosAccount


def _build_cdn_client(account: CosAccount):
    try:
        from tencentcloud.cdn.v20180606 import cdn_client
        from tencentcloud.common import credential
    except ImportError as error:
        raise TencentCosError("未安装腾讯云 CDN Python SDK（tencentcloud-sdk-python-cdn）。", 500) from error
    if not account.encrypted_secret_key:
        raise TencentCosError(f"腾讯云账号「{account.name}」未配置 SecretKey。", 400)
    secret_key = decrypt_secret(account.encrypted_secret_key)
    cred = credential.Credential(account.secret_id, secret_key)
    return cdn_client.CdnClient(cred, "")


def execute_cdn_refresh(
    account: CosAccount,
    *,
    mode: str,
    targets: list[str],
    flush_type: str = "flush",
) -> dict[str, Any]:
    cleaned_targets = [str(item).strip() for item in targets if str(item).strip()]
    if not cleaned_targets:
        raise TencentCosError("请至少提供一个需要刷新或预热的 URL/目录地址。", 400)
    normalized_mode = mode.strip().lower()
    if normalized_mode not in {"url", "path", "push"}:
        raise TencentCosError(f"不支持的 CDN 操作模式：{mode}（仅支持 url / path / push）。", 400)

    try:
        from tencentcloud.cdn.v20180606 import models as cdn_models
    except ImportError as error:
        raise TencentCosError("未安装腾讯云 CDN Python SDK（tencentcloud-sdk-python-cdn）。", 500) from error

    client = _build_cdn_client(account)
    try:
        if normalized_mode == "url":
            request = cdn_models.PurgeUrlsCacheRequest()
            request.from_json_string(json.dumps({"Urls": cleaned_targets}))
            response = client.PurgeUrlsCache(request)
        elif normalized_mode == "path":
            request = cdn_models.PurgePathCacheRequest()
            request.from_json_string(
                json.dumps(
                    {
                        "Paths": cleaned_targets,
                        "FlushType": flush_type if flush_type in {"flush", "delete"} else "flush",
                    }
                )
            )
            response = client.PurgePathCache(request)
        else:
            request = cdn_models.PushUrlsCacheRequest()
            request.from_json_string(json.dumps({"Urls": cleaned_targets}))
            response = client.PushUrlsCache(request)
    except Exception as error:
        raise TencentCosError(f"调用腾讯云 CDN 接口失败：{error}", 502) from error

    payload = json.loads(response.to_json_string())
    return {
        "mode": normalized_mode,
        "task_id": str(payload.get("TaskId") or ""),
        "request_id": str(payload.get("RequestId") or ""),
        "target_count": len(cleaned_targets),
        "targets": cleaned_targets,
    }
