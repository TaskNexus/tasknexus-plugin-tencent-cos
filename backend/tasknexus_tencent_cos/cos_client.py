from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime
import io
from pathlib import Path
from typing import Any, BinaryIO, Iterator

from plugin_system.crypto import decrypt_secret

from .exceptions import TencentCosError
from .models import CosAccount, CosBucket
from .paths import (
    MAX_TEXT_EDIT_BYTES,
    apply_root_prefix,
    build_cdn_url,
    build_cos_origin_url,
    guess_content_type,
    normalize_relative_path,
    strip_root_prefix,
)


@dataclass
class CosObjectStream:
    chunks: Iterator[bytes]
    content_type: str
    content_length: int | None
    file_name: str
    etag: str = ""


def _get_cos_error_types() -> tuple[type[Exception], ...]:
    try:
        from qcloud_cos.cos_exception import CosClientError, CosServiceError
    except ImportError:
        return ()
    return (CosClientError, CosServiceError)


def _import_cos_sdk():
    try:
        from qcloud_cos import CosConfig, CosS3Client
    except ImportError as error:
        raise TencentCosError("未安装腾讯云 COS Python SDK（cos-python-sdk-v5）。", 500) from error
    return CosConfig, CosS3Client


def _resolve_account_secret_key(account: CosAccount) -> str:
    if not account.encrypted_secret_key:
        raise TencentCosError(f"腾讯云账号「{account.name}」未配置 SecretKey。", 400)
    secret_key = decrypt_secret(account.encrypted_secret_key)
    if not secret_key:
        raise TencentCosError(f"腾讯云账号「{account.name}」SecretKey 解密失败。", 500)
    return secret_key


SAZ_TO_MAZ_STORAGE_CLASS = {
    "STANDARD": "MAZ_STANDARD",
    "STANDARD_IA": "MAZ_STANDARD_IA",
    "INTELLIGENT_TIERING": "MAZ_INTELLIGENT_TIERING",
}


def _is_saz_on_maz_error(error: Exception) -> bool:
    code = str(getattr(error, "get_error_code", lambda: "")() or "")
    return code == "SAZOperationNotSupportOnMAZBucket"


def _normalize_storage_class(value: str) -> str:
    cleaned = str(value or "").strip()
    if cleaned.upper() in {"", "DEFAULT"}:
        return ""
    return cleaned


def _format_sdk_error(error: Exception, action_label: str) -> TencentCosError:
    status_code = getattr(error, "get_status_code", lambda: 502)()
    error_code = getattr(error, "get_error_code", lambda: "")()
    error_message = getattr(error, "get_error_msg", lambda: str(error))()
    http_status = int(status_code) if isinstance(status_code, int) and 400 <= status_code < 600 else 502
    detail = f"{action_label}失败：{error_message}"
    if error_code:
        detail = f"{action_label}失败（{error_code}）：{error_message}"
    return TencentCosError(detail, http_status)


def _parse_iso_timestamp_ms(raw_value: str) -> int:
    text = str(raw_value or "").strip()
    if not text:
        return 0
    if text.endswith("Z"):
        text = f"{text[:-1]}+00:00"
    try:
        parsed = datetime.fromisoformat(text)
    except ValueError:
        return 0
    return int(parsed.timestamp() * 1000)


def _normalize_acl_from_grants(acl_response: dict[str, Any]) -> str:
    grants = acl_response.get("AccessControlList", {}).get("Grant") or []
    if isinstance(grants, dict):
        grants = [grants]
    has_public_read = False
    has_public_write = False
    for grant in grants:
        grantee = grant.get("Grantee") or {}
        uri = str(grantee.get("URI") or "")
        permission = str(grant.get("Permission") or "").upper()
        if uri.endswith("/global/AllUsers"):
            if permission in {"READ", "FULL_CONTROL"}:
                has_public_read = True
            if permission in {"WRITE", "FULL_CONTROL"}:
                has_public_write = True
    if has_public_read and has_public_write:
        return "public-read-write"
    if has_public_read:
        return "public-read"
    return "private"


def build_raw_cos_client_for_account(account: CosAccount, region: str = "", endpoint_mode: str = "public"):
    CosConfig, CosS3Client = _import_cos_sdk()
    secret_key = _resolve_account_secret_key(account)
    resolved_region = region.strip() or account.default_region or "ap-guangzhou"
    kwargs: dict[str, Any] = {
        "Region": resolved_region,
        "SecretId": account.secret_id,
        "SecretKey": secret_key,
        "Scheme": "https",
        "Timeout": 60,
    }
    if endpoint_mode == CosBucket.EndpointModes.ACCELERATE:
        kwargs["Endpoint"] = "cos.accelerate.myqcloud.com"
    elif endpoint_mode == CosBucket.EndpointModes.INTERNAL:
        kwargs["Endpoint"] = f"cos-internal.{resolved_region}.tencentcos.cn"
    config = CosConfig(**kwargs)
    return CosS3Client(config)


def list_remote_buckets_for_account(account: CosAccount) -> list[dict[str, Any]]:
    error_types = _get_cos_error_types()
    client = build_raw_cos_client_for_account(account)
    try:
        response = client.list_buckets()
    except error_types as error:
        raise _format_sdk_error(error, "拉取腾讯云存储桶列表") from error
    raw_buckets = (response.get("Buckets") or {}).get("Bucket") or []
    if isinstance(raw_buckets, dict):
        raw_buckets = [raw_buckets]
    items: list[dict[str, Any]] = []
    for entry in raw_buckets:
        items.append(
            {
                "bucket_name": str(entry.get("Name") or ""),
                "region": str(entry.get("Location") or account.default_region),
                "creation_date": str(entry.get("CreationDate") or ""),
            }
        )
    return items


def _is_access_denied_error(error: Exception) -> bool:
    code = str(getattr(error, "get_error_code", lambda: "")() or "")
    status_code = getattr(error, "get_status_code", lambda: 0)()
    return code == "AccessDenied" or status_code == 403


def test_account_connection(account: CosAccount) -> dict[str, Any]:
    error_types = _get_cos_error_types()
    client = build_raw_cos_client_for_account(account)
    try:
        response = client.list_buckets()
        raw_buckets = (response.get("Buckets") or {}).get("Bucket") or []
        if isinstance(raw_buckets, dict):
            raw_buckets = [raw_buckets]
        return {
            "ok": True,
            "scoped_account": False,
            "bucket_count": len(raw_buckets),
            "message": f"凭证校验通过，共发现 {len(raw_buckets)} 个可访问存储桶。",
        }
    except error_types as error:
        if not _is_access_denied_error(error):
            raise _format_sdk_error(error, "检测腾讯云账号连通性") from error

    existing_buckets = list(account.buckets.filter(enabled=True)[:5])
    if existing_buckets:
        verified: list[str] = []
        last_error: TencentCosError | None = None
        for bucket in existing_buckets:
            try:
                CosBucketClient(bucket).test_connection()
                verified.append(bucket.bucket_name)
            except TencentCosError as bucket_error:
                last_error = bucket_error
        if verified:
            return {
                "ok": True,
                "scoped_account": True,
                "bucket_count": len(verified),
                "message": (
                    f"最小权限子账号鉴权通过（无全局列举桶权限），已通过授权前缀验证存储桶：{', '.join(verified)}。"
                ),
            }
        if last_error is not None:
            raise last_error

    return {
        "ok": True,
        "scoped_account": True,
        "bucket_count": 0,
        "message": (
            "SecretId / SecretKey 签名校验有效，但该子账号无全局 GetService（列举全部存储桶）权限。"
            "请直接点击「新增存储桶」，手动填写存储桶名称与授权根前缀后测试存储桶连通性。"
        ),
    }


class CosBucketClient:
    def __init__(self, bucket: CosBucket, raw_client: Any | None = None) -> None:
        self.bucket = bucket
        self._raw_client = raw_client

    @property
    def client(self):
        if self._raw_client is None:
            self._raw_client = build_raw_cos_client_for_account(
                self.bucket.account,
                region=self.bucket.region,
                endpoint_mode=self.bucket.endpoint_mode,
            )
        return self._raw_client

    def full_key(self, relative_path: str, *, is_dir: bool = False) -> str:
        return apply_root_prefix(self.bucket.root_prefix, relative_path, is_dir=is_dir)

    def relative_key(self, full_key: str) -> str:
        return strip_root_prefix(self.bucket.root_prefix, full_key)

    def build_urls(self, relative_path: str, *, is_dir: bool = False) -> dict[str, str]:
        target_key = self.full_key(relative_path, is_dir=is_dir)
        origin_url = build_cos_origin_url(
            self.bucket.bucket_name,
            self.bucket.region,
            target_key,
            custom_domain=self.bucket.custom_domain,
        )
        cdn_url = build_cdn_url(self.bucket.cdn_domain, target_key) if self.bucket.cdn_domain else ""
        return {
            "full_key": target_key,
            "cos_uri": f"cos://{self.bucket.bucket_name}/{target_key}",
            "origin_url": origin_url,
            "cdn_url": cdn_url,
            "public_url": cdn_url or origin_url,
        }

    def test_connection(self) -> dict[str, Any]:
        error_types = _get_cos_error_types()
        clean_root = normalize_relative_path(self.bucket.root_prefix, allow_root=True)
        scoped_prefix = self.full_key("", is_dir=bool(clean_root))
        probe_mode = "prefix_list"
        try:
            self.list_objects("", max_keys=1)
        except TencentCosError as list_error:
            try:
                self.client.head_bucket(Bucket=self.bucket.bucket_name)
                probe_mode = "head_bucket"
            except error_types as head_error:
                if list_error.status_code == 403 and not clean_root:
                    raise TencentCosError(
                        "存储桶访问被拒绝（AccessDenied）：如果该子账号仅拥有指定目录权限，请在存储桶配置中填写「挂载根前缀」后重试。",
                        403,
                    ) from head_error
                raise list_error from head_error

        cors_status = self.inspect_cors()
        prefix_hint = f"（授权前缀：{scoped_prefix}）" if scoped_prefix else ""
        return {
            "ok": True,
            "bucket_name": self.bucket.bucket_name,
            "region": self.bucket.region,
            "probe_mode": probe_mode,
            "cors_ready": cors_status["cors_ready"],
            "cors_status": cors_status["status"],
            "message": f"存储桶 {self.bucket.bucket_name}（{self.bucket.region}）{prefix_hint}连通正常。",
        }

    def list_objects(
        self,
        prefix: str = "",
        *,
        search: str = "",
        continuation_token: str = "",
        max_keys: int = 100,
        recursive: bool = False,
    ) -> dict[str, Any]:
        error_types = _get_cos_error_types()
        clean_prefix = normalize_relative_path(prefix, allow_root=True)
        clean_search = str(search or "").strip()
        full_prefix = self.full_key(clean_prefix, is_dir=bool(clean_prefix))
        if clean_search and "/" not in clean_search:
            query_prefix = f"{full_prefix}{clean_search}"
        elif clean_search:
            query_prefix = self.full_key(clean_search, is_dir=False)
        else:
            query_prefix = full_prefix

        request_params: dict[str, Any] = {
            "Bucket": self.bucket.bucket_name,
            "Prefix": query_prefix,
            "MaxKeys": max(1, min(int(max_keys), 1000)),
        }
        if not recursive:
            request_params["Delimiter"] = "/"
        if continuation_token:
            request_params["ContinuationToken"] = continuation_token

        try:
            if hasattr(self.client, "list_objects_v2"):
                response = self.client.list_objects_v2(**request_params)
            else:
                legacy_params = dict(request_params)
                if "ContinuationToken" in legacy_params:
                    legacy_params["Marker"] = legacy_params.pop("ContinuationToken")
                response = self.client.list_objects(**legacy_params)
        except error_types as error:
            raise _format_sdk_error(error, "列举存储桶对象") from error

        entries: list[dict[str, Any]] = []
        raw_prefixes = response.get("CommonPrefixes") or []
        if isinstance(raw_prefixes, dict):
            raw_prefixes = [raw_prefixes]
        for item in raw_prefixes:
            raw_prefix_key = str(item.get("Prefix") or "")
            rel = self.relative_key(raw_prefix_key).rstrip("/")
            if not rel:
                continue
            name = rel.rsplit("/", 1)[-1]
            urls = self.build_urls(rel, is_dir=True)
            entries.append(
                {
                    "name": name,
                    "path": rel,
                    "full_key": urls["full_key"],
                    "is_dir": True,
                    "size": 0,
                    "mtime_ms": 0,
                    "storage_class": "",
                    "etag": "",
                    "content_type": "",
                    "origin_url": urls["origin_url"],
                    "cdn_url": urls["cdn_url"],
                    "public_url": urls["public_url"],
                    "cos_uri": urls["cos_uri"],
                }
            )

        raw_contents = response.get("Contents") or []
        if isinstance(raw_contents, dict):
            raw_contents = [raw_contents]
        for item in raw_contents:
            raw_key = str(item.get("Key") or "")
            if raw_key == full_prefix or raw_key.endswith("/"):
                continue
            rel = self.relative_key(raw_key)
            if not rel:
                continue
            name = rel.rsplit("/", 1)[-1]
            urls = self.build_urls(rel, is_dir=False)
            entries.append(
                {
                    "name": name,
                    "path": rel,
                    "full_key": urls["full_key"],
                    "is_dir": False,
                    "size": int(item.get("Size") or 0),
                    "mtime_ms": _parse_iso_timestamp_ms(str(item.get("LastModified") or "")),
                    "storage_class": str(item.get("StorageClass") or "STANDARD"),
                    "etag": str(item.get("ETag") or "").strip('"'),
                    "content_type": guess_content_type(name),
                    "origin_url": urls["origin_url"],
                    "cdn_url": urls["cdn_url"],
                    "public_url": urls["public_url"],
                    "cos_uri": urls["cos_uri"],
                }
            )

        is_truncated = str(response.get("IsTruncated") or "").lower() == "true"
        next_token = str(
            response.get("NextContinuationToken") or response.get("NextMarker") or ""
        )
        return {
            "path": clean_prefix,
            "search": clean_search,
            "entries": entries,
            "is_truncated": is_truncated,
            "next_continuation_token": next_token if is_truncated else "",
        }

    def head_object(self, relative_path: str) -> dict[str, Any]:
        error_types = _get_cos_error_types()
        clean_path = normalize_relative_path(relative_path, allow_root=False)
        target_key = self.full_key(clean_path, is_dir=False)
        try:
            headers = self.client.head_object(Bucket=self.bucket.bucket_name, Key=target_key)
        except error_types as error:
            raise _format_sdk_error(error, "查询对象元信息") from error

        acl_value = "default"
        try:
            acl_resp = self.client.get_object_acl(Bucket=self.bucket.bucket_name, Key=target_key)
            acl_value = _normalize_acl_from_grants(acl_resp)
        except error_types:
            acl_value = "default"

        custom_metadata = {
            key[len("x-cos-meta-") :]: str(val)
            for key, val in headers.items()
            if key.lower().startswith("x-cos-meta-")
        }
        urls = self.build_urls(clean_path, is_dir=False)
        return {
            "name": clean_path.rsplit("/", 1)[-1],
            "path": clean_path,
            "full_key": target_key,
            "size": int(headers.get("Content-Length") or 0),
            "etag": str(headers.get("ETag") or "").strip('"'),
            "content_type": str(headers.get("Content-Type") or guess_content_type(clean_path)),
            "cache_control": str(headers.get("Cache-Control") or ""),
            "content_disposition": str(headers.get("Content-Disposition") or ""),
            "content_encoding": str(headers.get("Content-Encoding") or ""),
            "storage_class": str(headers.get("x-cos-storage-class") or "STANDARD"),
            "version_id": str(headers.get("x-cos-version-id") or ""),
            "last_modified": str(headers.get("Last-Modified") or ""),
            "acl": acl_value,
            "metadata": custom_metadata,
            "origin_url": urls["origin_url"],
            "cdn_url": urls["cdn_url"],
            "public_url": urls["public_url"],
            "cos_uri": urls["cos_uri"],
        }

    def put_bytes(
        self,
        relative_path: str,
        payload: bytes,
        *,
        content_type: str = "",
        cache_control: str = "",
        acl: str = "",
        storage_class: str = "",
        metadata: dict[str, str] | None = None,
    ) -> dict[str, Any]:
        return self.put_stream(
            relative_path,
            io.BytesIO(payload),
            size_bytes=len(payload),
            content_type=content_type,
            cache_control=cache_control,
            acl=acl,
            storage_class=storage_class,
            metadata=metadata,
        )

    def put_stream(
        self,
        relative_path: str,
        stream: BinaryIO,
        *,
        size_bytes: int | None = None,
        content_type: str = "",
        cache_control: str = "",
        acl: str = "",
        storage_class: str = "",
        metadata: dict[str, str] | None = None,
    ) -> dict[str, Any]:
        error_types = _get_cos_error_types()
        clean_path = normalize_relative_path(relative_path, allow_root=False)
        target_key = self.full_key(clean_path, is_dir=False)
        resolved_content_type = content_type.strip() or guess_content_type(clean_path)
        resolved_acl = acl.strip() or self.bucket.default_acl
        resolved_storage_class = _normalize_storage_class(storage_class) or _normalize_storage_class(
            self.bucket.default_storage_class
        )
        resolved_cache_control = cache_control.strip() or self.bucket.default_cache_control

        kwargs: dict[str, Any] = {
            "Bucket": self.bucket.bucket_name,
            "Key": target_key,
            "Body": stream,
            "ContentType": resolved_content_type,
        }
        if resolved_storage_class:
            kwargs["StorageClass"] = resolved_storage_class
        if resolved_cache_control:
            kwargs["CacheControl"] = resolved_cache_control
        if resolved_acl and resolved_acl != CosBucket.DefaultAcls.DEFAULT:
            kwargs["ACL"] = resolved_acl
        if metadata:
            kwargs["Metadata"] = {
                (k if k.lower().startswith("x-cos-meta-") else f"x-cos-meta-{k}"): str(v)
                for k, v in metadata.items()
                if str(k).strip()
            }

        try:
            response = self.client.put_object(**kwargs)
        except error_types as error:
            if _is_saz_on_maz_error(error) and "StorageClass" in kwargs:
                if hasattr(stream, "seek"):
                    stream.seek(0)
                mapped = SAZ_TO_MAZ_STORAGE_CLASS.get(kwargs["StorageClass"], "")
                if mapped:
                    kwargs["StorageClass"] = mapped
                else:
                    kwargs.pop("StorageClass", None)
                try:
                    response = self.client.put_object(**kwargs)
                except error_types as retry_error:
                    raise _format_sdk_error(retry_error, "上传对象到 COS") from retry_error
            else:
                raise _format_sdk_error(error, "上传对象到 COS") from error

        urls = self.build_urls(clean_path, is_dir=False)
        return {
            "path": clean_path,
            "full_key": target_key,
            "etag": str(response.get("ETag") or "").strip('"'),
            "size_bytes": int(size_bytes or 0),
            "content_type": resolved_content_type,
            "origin_url": urls["origin_url"],
            "cdn_url": urls["cdn_url"],
            "public_url": urls["public_url"],
            "cos_uri": urls["cos_uri"],
        }

    def put_file_path(
        self,
        relative_path: str,
        local_path: Path,
        *,
        content_type: str = "",
        cache_control: str = "",
        acl: str = "",
        storage_class: str = "",
        metadata: dict[str, str] | None = None,
    ) -> dict[str, Any]:
        error_types = _get_cos_error_types()
        clean_path = normalize_relative_path(relative_path, allow_root=False)
        target_key = self.full_key(clean_path, is_dir=False)
        resolved_content_type = content_type.strip() or guess_content_type(clean_path)
        resolved_acl = acl.strip() or self.bucket.default_acl
        resolved_storage_class = _normalize_storage_class(storage_class) or _normalize_storage_class(
            self.bucket.default_storage_class
        )
        resolved_cache_control = cache_control.strip() or self.bucket.default_cache_control
        size_bytes = local_path.stat().st_size

        kwargs: dict[str, Any] = {
            "Bucket": self.bucket.bucket_name,
            "LocalFilePath": str(local_path),
            "Key": target_key,
            "ContentType": resolved_content_type,
            "PartSize": 10,
            "MAXThread": 5,
        }
        if resolved_storage_class:
            kwargs["StorageClass"] = resolved_storage_class
        if resolved_cache_control:
            kwargs["CacheControl"] = resolved_cache_control
        if resolved_acl and resolved_acl != CosBucket.DefaultAcls.DEFAULT:
            kwargs["ACL"] = resolved_acl
        if metadata:
            kwargs["Metadata"] = {
                (k if k.lower().startswith("x-cos-meta-") else f"x-cos-meta-{k}"): str(v)
                for k, v in metadata.items()
                if str(k).strip()
            }

        try:
            response = self.client.upload_file(**kwargs)
        except error_types as error:
            if _is_saz_on_maz_error(error) and "StorageClass" in kwargs:
                mapped = SAZ_TO_MAZ_STORAGE_CLASS.get(kwargs["StorageClass"], "")
                if mapped:
                    kwargs["StorageClass"] = mapped
                else:
                    kwargs.pop("StorageClass", None)
                try:
                    response = self.client.upload_file(**kwargs)
                except error_types as retry_error:
                    raise _format_sdk_error(retry_error, "分片上传本地文件到 COS") from retry_error
            else:
                raise _format_sdk_error(error, "分片上传本地文件到 COS") from error

        urls = self.build_urls(clean_path, is_dir=False)
        return {
            "path": clean_path,
            "full_key": target_key,
            "etag": str(response.get("ETag") or "").strip('"'),
            "size_bytes": size_bytes,
            "content_type": resolved_content_type,
            "origin_url": urls["origin_url"],
            "cdn_url": urls["cdn_url"],
            "public_url": urls["public_url"],
            "cos_uri": urls["cos_uri"],
        }

    def download_stream(self, relative_path: str) -> CosObjectStream:
        error_types = _get_cos_error_types()
        clean_path = normalize_relative_path(relative_path, allow_root=False)
        target_key = self.full_key(clean_path, is_dir=False)
        try:
            response = self.client.get_object(Bucket=self.bucket.bucket_name, Key=target_key)
        except error_types as error:
            raise _format_sdk_error(error, "下载 COS 对象") from error

        body = response["Body"]
        raw_stream = body.get_raw_stream() if hasattr(body, "get_raw_stream") else body

        def iterate_chunks() -> Iterator[bytes]:
            try:
                while True:
                    chunk = raw_stream.read(1024 * 256)
                    if not chunk:
                        break
                    yield chunk
            finally:
                if hasattr(raw_stream, "close"):
                    raw_stream.close()

        content_length_raw = response.get("Content-Length")
        content_length = int(content_length_raw) if content_length_raw is not None else None
        return CosObjectStream(
            chunks=iterate_chunks(),
            content_type=str(response.get("Content-Type") or guess_content_type(clean_path)),
            content_length=content_length,
            file_name=clean_path.rsplit("/", 1)[-1],
            etag=str(response.get("ETag") or "").strip('"'),
        )

    def read_bytes(self, relative_path: str, *, max_bytes: int | None = None) -> bytes:
        stream_response = self.download_stream(relative_path)
        collected = bytearray()
        for chunk in stream_response.chunks:
            collected.extend(chunk)
            if max_bytes is not None and len(collected) > max_bytes:
                break
        return bytes(collected)

    def read_text(self, relative_path: str, *, max_bytes: int = MAX_TEXT_EDIT_BYTES) -> str:
        raw = self.read_bytes(relative_path, max_bytes=max_bytes + 1)
        if len(raw) > max_bytes:
            raise TencentCosError(
                f"文件体积超过在线预览编辑上限（{max_bytes // (1024 * 1024)} MB），请下载查看。",
                413,
            )
        try:
            return raw.decode("utf-8")
        except UnicodeDecodeError as error:
            raise TencentCosError("当前文件不是 UTF-8 文本格式，无法在线编辑。", 400) from error

    def write_text(self, relative_path: str, content: str, *, content_type: str = "") -> dict[str, Any]:
        payload = content.encode("utf-8")
        if len(payload) > MAX_TEXT_EDIT_BYTES:
            raise TencentCosError(
                f"文本内容超过在线编辑上限（{MAX_TEXT_EDIT_BYTES // (1024 * 1024)} MB）。",
                413,
            )
        resolved_type = content_type.strip() or guess_content_type(relative_path)
        return self.put_bytes(relative_path, payload, content_type=resolved_type)

    def mkdir(self, relative_path: str) -> dict[str, Any]:
        error_types = _get_cos_error_types()
        clean_path = normalize_relative_path(relative_path, allow_root=False)
        target_key = self.full_key(clean_path, is_dir=True)
        try:
            self.client.put_object(
                Bucket=self.bucket.bucket_name,
                Key=target_key,
                Body=b"",
            )
        except error_types as error:
            raise _format_sdk_error(error, "创建目录") from error
        return {"path": clean_path, "full_key": target_key}

    def copy_object(
        self,
        source_path: str,
        target_path: str,
        *,
        move: bool = False,
        metadata_directive: str = "Copy",
        content_type: str = "",
        cache_control: str = "",
        content_disposition: str = "",
        content_encoding: str = "",
        storage_class: str = "",
        metadata: dict[str, str] | None = None,
    ) -> dict[str, Any]:
        error_types = _get_cos_error_types()
        clean_source = normalize_relative_path(source_path, allow_root=False)
        clean_target = normalize_relative_path(target_path, allow_root=False)
        source_key = self.full_key(clean_source, is_dir=False)
        target_key = self.full_key(clean_target, is_dir=False)
        copy_source = {
            "Bucket": self.bucket.bucket_name,
            "Key": source_key,
            "Region": self.bucket.region,
        }
        kwargs: dict[str, Any] = {
            "Bucket": self.bucket.bucket_name,
            "Key": target_key,
            "CopySource": copy_source,
            "MetadataDirective": metadata_directive,
        }
        normalized_storage_class = _normalize_storage_class(storage_class)
        if normalized_storage_class:
            kwargs["StorageClass"] = normalized_storage_class
        if metadata_directive == "Replaced":
            if content_type:
                kwargs["ContentType"] = content_type
            if cache_control:
                kwargs["CacheControl"] = cache_control
            if content_disposition:
                kwargs["ContentDisposition"] = content_disposition
            if content_encoding:
                kwargs["ContentEncoding"] = content_encoding
            if metadata is not None:
                kwargs["Metadata"] = {
                    (k if k.lower().startswith("x-cos-meta-") else f"x-cos-meta-{k}"): str(v)
                    for k, v in metadata.items()
                    if str(k).strip()
                }
        try:
            self.client.copy_object(**kwargs)
            if move and source_key != target_key:
                self.client.delete_object(Bucket=self.bucket.bucket_name, Key=source_key)
        except error_types as error:
            if _is_saz_on_maz_error(error) and "StorageClass" in kwargs:
                mapped = SAZ_TO_MAZ_STORAGE_CLASS.get(kwargs["StorageClass"], "")
                if mapped:
                    kwargs["StorageClass"] = mapped
                else:
                    kwargs.pop("StorageClass", None)
                try:
                    self.client.copy_object(**kwargs)
                    if move and source_key != target_key:
                        self.client.delete_object(Bucket=self.bucket.bucket_name, Key=source_key)
                except error_types as retry_error:
                    action_label = "移动对象" if move else "复制对象"
                    raise _format_sdk_error(retry_error, action_label) from retry_error
            else:
                action_label = "移动对象" if move else "复制对象"
                raise _format_sdk_error(error, action_label) from error

        urls = self.build_urls(clean_target, is_dir=False)
        return {
            "source_path": clean_source,
            "target_path": clean_target,
            "full_key": target_key,
            "origin_url": urls["origin_url"],
            "cdn_url": urls["cdn_url"],
            "public_url": urls["public_url"],
        }

    def update_object_metadata(
        self,
        relative_path: str,
        *,
        content_type: str | None = None,
        cache_control: str | None = None,
        content_disposition: str | None = None,
        content_encoding: str | None = None,
        storage_class: str | None = None,
        acl: str | None = None,
        metadata: dict[str, str] | None = None,
    ) -> dict[str, Any]:
        error_types = _get_cos_error_types()
        current = self.head_object(relative_path)
        need_replace = any(
            item is not None
            for item in (
                content_type,
                cache_control,
                content_disposition,
                content_encoding,
                storage_class,
                metadata,
            )
        )
        if need_replace:
            self.copy_object(
                relative_path,
                relative_path,
                move=False,
                metadata_directive="Replaced",
                content_type=content_type if content_type is not None else current["content_type"],
                cache_control=cache_control if cache_control is not None else current["cache_control"],
                content_disposition=(
                    content_disposition
                    if content_disposition is not None
                    else current["content_disposition"]
                ),
                content_encoding=(
                    content_encoding if content_encoding is not None else current["content_encoding"]
                ),
                storage_class=storage_class if storage_class is not None else current["storage_class"],
                metadata=metadata if metadata is not None else current["metadata"],
            )
        if acl is not None and acl in {"default", "private", "public-read"}:
            target_key = self.full_key(relative_path, is_dir=False)
            try:
                self.client.put_object_acl(
                    Bucket=self.bucket.bucket_name,
                    Key=target_key,
                    ACL=acl,
                )
            except error_types as error:
                raise _format_sdk_error(error, "更新对象访问权限 ACL") from error
        return self.head_object(relative_path)

    def delete_objects(self, relative_paths: list[str], *, recursive_dir: bool = False) -> dict[str, Any]:
        error_types = _get_cos_error_types()
        keys_to_delete: list[str] = []
        for raw_path in relative_paths:
            is_dir_hint = str(raw_path).endswith("/")
            clean_path = normalize_relative_path(raw_path, allow_root=False)
            if recursive_dir or is_dir_hint:
                prefix = self.full_key(clean_path, is_dir=True)
                token = ""
                while True:
                    listing = self.list_objects(
                        clean_path,
                        continuation_token=token,
                        max_keys=500,
                        recursive=True,
                    )
                    for item in listing["entries"]:
                        keys_to_delete.append(item["full_key"])
                    token = listing["next_continuation_token"]
                    if not token:
                        break
                keys_to_delete.append(prefix)
            else:
                keys_to_delete.append(self.full_key(clean_path, is_dir=False))

        unique_keys = list(dict.fromkeys(keys_to_delete))
        deleted_keys: list[str] = []
        for offset in range(0, len(unique_keys), 1000):
            batch = unique_keys[offset : offset + 1000]
            try:
                self.client.delete_objects(
                    Bucket=self.bucket.bucket_name,
                    Delete={"Object": [{"Key": key} for key in batch], "Quiet": "true"},
                )
                deleted_keys.extend(batch)
            except error_types as error:
                raise _format_sdk_error(error, "批量删除 COS 对象") from error
        return {"deleted_count": len(deleted_keys), "deleted_keys": deleted_keys}

    def get_presigned_url(
        self,
        relative_path: str,
        *,
        method: str = "GET",
        expires_seconds: int = 3600,
        download_filename: str = "",
    ) -> dict[str, Any]:
        error_types = _get_cos_error_types()
        clean_path = normalize_relative_path(relative_path, allow_root=False)
        target_key = self.full_key(clean_path, is_dir=False)
        normalized_method = method.strip().upper()
        if normalized_method not in {"GET", "PUT", "HEAD"}:
            raise TencentCosError(f"不支持的预签名 HTTP 方法：{method}", 400)
        params: dict[str, str] = {}
        if download_filename.strip() and normalized_method == "GET":
            params["response-content-disposition"] = f'attachment; filename="{download_filename.strip()}"'
        try:
            signed_url = self.client.get_presigned_url(
                Method=normalized_method,
                Bucket=self.bucket.bucket_name,
                Key=target_key,
                Expired=max(60, min(int(expires_seconds), 2592000)),
                Params=params,
            )
        except error_types as error:
            raise _format_sdk_error(error, "生成预签名链接") from error
        urls = self.build_urls(clean_path, is_dir=False)
        return {
            "path": clean_path,
            "full_key": target_key,
            "method": normalized_method,
            "expires_seconds": int(expires_seconds),
            "signed_url": signed_url,
            "origin_url": urls["origin_url"],
            "cdn_url": urls["cdn_url"],
        }

    def inspect_cors(self, expected_origin: str = "") -> dict[str, Any]:
        error_types = _get_cos_error_types()
        rules: list[dict[str, Any]] = []
        try:
            response = self.client.get_bucket_cors(Bucket=self.bucket.bucket_name)
            raw_rules = response.get("CORSRule") or []
            if isinstance(raw_rules, dict):
                raw_rules = [raw_rules]
            rules = list(raw_rules)
        except error_types as error:
            error_code = str(getattr(error, "get_error_code", lambda: "")() or "")
            if error_code == "NoSuchCORSConfiguration":
                return {"cors_ready": False, "status": "missing", "rules": []}
            if _is_access_denied_error(error):
                return {"cors_ready": None, "status": "unknown", "rules": []}
            raise _format_sdk_error(error, "查询存储桶 CORS 规则") from error

        required_methods = {"GET", "PUT", "POST", "HEAD"}
        cors_ready = False
        for rule in rules:
            origins = rule.get("AllowedOrigin") or []
            if isinstance(origins, str):
                origins = [origins]
            methods = rule.get("AllowedMethod") or []
            if isinstance(methods, str):
                methods = [methods]
            method_set = {str(m).upper() for m in methods}
            origin_matched = "*" in origins or (expected_origin and expected_origin in origins)
            if origin_matched and required_methods.issubset(method_set):
                cors_ready = True
                break

        return {
            "cors_ready": cors_ready,
            "status": "ready" if cors_ready else "missing",
            "rules": rules,
        }

    def configure_cors(self, allowed_origins: list[str] | None = None) -> dict[str, Any]:
        error_types = _get_cos_error_types()
        origins = [item.strip() for item in (allowed_origins or ["*"]) if item.strip()] or ["*"]
        cors_configuration = {
            "CORSRule": [
                {
                    "ID": "tasknexus-direct-upload",
                    "AllowedOrigin": origins,
                    "AllowedMethod": ["GET", "PUT", "POST", "DELETE", "HEAD"],
                    "AllowedHeader": ["*"],
                    "ExposeHeader": ["ETag", "Content-Length", "x-cos-request-id", "x-cos-version-id"],
                    "MaxAgeSeconds": 600,
                }
            ]
        }
        try:
            self.client.put_bucket_cors(
                Bucket=self.bucket.bucket_name,
                CORSConfiguration=cors_configuration,
            )
        except error_types as error:
            raise _format_sdk_error(error, "配置存储桶 CORS 规则") from error
        return self.inspect_cors(expected_origin=origins[0])

    def list_object_versions(self, relative_path: str) -> list[dict[str, Any]]:
        error_types = _get_cos_error_types()
        clean_path = normalize_relative_path(relative_path, allow_root=False)
        target_key = self.full_key(clean_path, is_dir=False)
        try:
            response = self.client.list_objects_versions(
                Bucket=self.bucket.bucket_name,
                Prefix=target_key,
                MaxKeys=50,
            )
        except error_types as error:
            raise _format_sdk_error(error, "查询对象历史版本") from error

        raw_versions = response.get("Version") or []
        if isinstance(raw_versions, dict):
            raw_versions = [raw_versions]
        versions: list[dict[str, Any]] = []
        for item in raw_versions:
            if str(item.get("Key") or "") != target_key:
                continue
            versions.append(
                {
                    "version_id": str(item.get("VersionId") or ""),
                    "is_latest": str(item.get("IsLatest") or "").lower() == "true",
                    "size": int(item.get("Size") or 0),
                    "etag": str(item.get("ETag") or "").strip('"'),
                    "storage_class": str(item.get("StorageClass") or "STANDARD"),
                    "mtime_ms": _parse_iso_timestamp_ms(str(item.get("LastModified") or "")),
                }
            )
        return versions
