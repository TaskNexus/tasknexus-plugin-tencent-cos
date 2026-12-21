from __future__ import annotations

import mimetypes
from urllib.parse import quote

from .exceptions import TencentCosError

MAX_TEXT_EDIT_BYTES = 5 * 1024 * 1024


def normalize_relative_path(raw_path: str, *, allow_root: bool = True) -> str:
    cleaned = str(raw_path or "").strip().replace("\\", "/")
    segments = [part for part in cleaned.split("/") if part not in ("", ".")]
    for segment in segments:
        if segment == ".." or "\x00" in segment:
            raise TencentCosError("对象路径包含非法段（不允许包含 .. 或空字节）。", 400)
    normalized = "/".join(segments)
    if not normalized and not allow_root:
        raise TencentCosError("对象路径不能为空。", 400)
    return normalized


def normalize_prefix(raw_prefix: str) -> str:
    normalized = normalize_relative_path(raw_prefix, allow_root=True)
    return f"{normalized}/" if normalized else ""


def join_relative_path(parent_path: str, child_name: str) -> str:
    clean_parent = normalize_relative_path(parent_path, allow_root=True)
    clean_child = normalize_relative_path(child_name, allow_root=False)
    return f"{clean_parent}/{clean_child}" if clean_parent else clean_child


def apply_root_prefix(root_prefix: str, relative_path: str, *, is_dir: bool = False) -> str:
    clean_root = normalize_relative_path(root_prefix, allow_root=True)
    clean_relative = normalize_relative_path(relative_path, allow_root=True)
    if clean_root and clean_relative:
        full_key = f"{clean_root}/{clean_relative}"
    elif clean_root:
        full_key = clean_root
    else:
        full_key = clean_relative
    if is_dir and full_key:
        return f"{full_key}/"
    return full_key


def strip_root_prefix(root_prefix: str, full_key: str) -> str:
    clean_root = normalize_prefix(root_prefix)
    normalized_key = str(full_key or "").lstrip("/")
    if clean_root:
        if normalized_key == clean_root.rstrip("/"):
            return ""
        if not normalized_key.startswith(clean_root):
            raise TencentCosError("对象路径超出当前存储桶允许的根前缀范围。", 403)
        normalized_key = normalized_key[len(clean_root) :]
    return normalized_key.lstrip("/")


def guess_content_type(file_name: str) -> str:
    lowered = file_name.lower()
    if lowered.endswith(".apk"):
        return "application/vnd.android.package-archive"
    if lowered.endswith(".ipa"):
        return "application/octet-stream"
    if lowered.endswith(".plist"):
        return "application/xml; charset=utf-8"
    if lowered.endswith((".json", ".manifest")):
        return "application/json; charset=utf-8"
    if lowered.endswith((".yaml", ".yml", ".txt", ".md", ".log", ".ini", ".toml", ".sh")):
        return "text/plain; charset=utf-8"
    guessed, _ = mimetypes.guess_type(file_name)
    return guessed or "application/octet-stream"


def encode_cos_key(object_key: str) -> str:
    return "/".join(quote(part, safe="") for part in object_key.split("/") if part)


def build_cos_origin_url(bucket_name: str, region: str, full_key: str, *, custom_domain: str = "") -> str:
    encoded = encode_cos_key(full_key)
    if custom_domain.strip():
        base = custom_domain.strip().rstrip("/")
        if not base.startswith(("http://", "https://")):
            base = f"https://{base}"
        return f"{base}/{encoded}" if encoded else f"{base}/"
    base = f"https://{bucket_name}.cos.{region}.myqcloud.com"
    return f"{base}/{encoded}" if encoded else f"{base}/"


def build_cdn_url(cdn_domain: str, full_key: str) -> str:
    cleaned = cdn_domain.strip().rstrip("/")
    if not cleaned:
        return ""
    if not cleaned.startswith(("http://", "https://")):
        cleaned = f"https://{cleaned}"
    encoded = encode_cos_key(full_key)
    return f"{cleaned}/{encoded}" if encoded else f"{cleaned}/"


def mask_secret_id(secret_id: str) -> str:
    value = secret_id.strip()
    if len(value) <= 8:
        return "*" * len(value)
    return f"{value[:6]}****{value[-4:]}"
