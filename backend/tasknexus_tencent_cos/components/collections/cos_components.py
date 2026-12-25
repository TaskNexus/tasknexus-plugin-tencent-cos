from __future__ import annotations

import json
from typing import Any
from urllib.request import Request, urlopen

from pipeline.component_framework.component import Component
from pipeline.core.flow.activity import Service
from pipeline.core.flow.io import (
    ArrayItemSchema,
    BooleanItemSchema,
    IntItemSchema,
    StringItemSchema,
)
from tasks.models import TaskInstance

from ...cos_client import CosBucketClient
from ...exceptions import TencentCosError
from ...models import CosAuditLog
from ...paths import join_relative_path, normalize_relative_path
from ...services import (
    execute_file_center_import,
    get_file_center_service,
    get_project_by_id,
    record_audit_log,
    resolve_enabled_bucket,
    trigger_bucket_cdn_refresh,
)


def _as_text(value: Any) -> str:
    return str(value).strip() if value is not None else ""


def _as_bool(value: Any, default: bool = False) -> bool:
    if value in (None, ""):
        return default
    if isinstance(value, bool):
        return value
    return str(value).strip().lower() in {"1", "true", "yes", "on"}


def _resolve_execution_context(parent_data) -> tuple[Any, Any]:
    project_id = parent_data.get_one_of_inputs("tn_project_id")
    project = get_project_by_id(project_id) if project_id not in (None, "") else None
    operator = None
    task_id = parent_data.get_one_of_inputs("tn_task_id")
    if task_id not in (None, ""):
        task = TaskInstance.objects.select_related("workflow__project", "created_by").filter(id=int(task_id)).first()
        if task is not None:
            if project is None:
                project = getattr(task.workflow, "project", None)
            operator = task.created_by
    return project, operator


def _parse_targets(raw_value: Any) -> list[str]:
    if isinstance(raw_value, list):
        return [str(item).strip() for item in raw_value if str(item).strip()]
    text = _as_text(raw_value)
    if not text:
        return []
    if text.startswith("["):
        parsed = json.loads(text)
        if isinstance(parsed, list):
            return [str(item).strip() for item in parsed if str(item).strip()]
    return [line.strip() for line in text.splitlines() if line.strip()]


class CosUploadService(Service):
    def inputs_format(self):
        return [
            self.InputItem(
                name="目标 COS 存储桶",
                key="bucket",
                type="string",
                schema=StringItemSchema(description="存储桶 ID 或标识，留空使用项目/平台默认桶"),
            ),
            self.InputItem(
                name="来源类型",
                key="source_type",
                type="string",
                schema=StringItemSchema(description="file_center / http_url / inline_text"),
            ),
            self.InputItem(
                name="文件中心源",
                key="file_center_source",
                type="string",
                schema=StringItemSchema(description="文件中心源标识，留空使用默认源"),
            ),
            self.InputItem(
                name="源路径或 URL",
                key="source_path",
                type="string",
                schema=StringItemSchema(description="文件中心相对路径或 HTTP(S) 下载地址"),
            ),
            self.InputItem(
                name="内联文本内容",
                key="inline_content",
                type="string",
                schema=StringItemSchema(description="当来源类型为 inline_text 时写入的 UTF-8 文本"),
            ),
            self.InputItem(
                name="目标对象路径",
                key="target_path",
                type="string",
                schema=StringItemSchema(description="COS 相对对象路径或目录前缀（以 / 结尾表示目录）"),
            ),
            self.InputItem(
                name="访问权限 ACL",
                key="acl",
                type="string",
                schema=StringItemSchema(description="default / private / public-read"),
            ),
            self.InputItem(
                name="存储类型",
                key="storage_class",
                type="string",
                schema=StringItemSchema(description="STANDARD / STANDARD_IA / ARCHIVE / INTELLIGENT_TIERING"),
            ),
            self.InputItem(
                name="Content-Type",
                key="content_type",
                type="string",
                schema=StringItemSchema(description="可选覆盖 Content-Type"),
            ),
            self.InputItem(
                name="Cache-Control",
                key="cache_control",
                type="string",
                schema=StringItemSchema(description="可选 Cache-Control 头"),
            ),
            self.InputItem(
                name="上传后自动刷新 CDN",
                key="auto_purge_cdn",
                type="boolean",
                schema=BooleanItemSchema(description="上传完成后自动刷新绑定 CDN 域名下的对应链接"),
            ),
            self.InputItem(
                name="CDN 刷新模式",
                key="cdn_refresh_mode",
                type="string",
                schema=StringItemSchema(description="url / path / push"),
            ),
        ]

    def outputs_format(self):
        return [
            self.OutputItem(name="存储桶标识", key="bucket", type="string", schema=StringItemSchema(description="存储桶标识")),
            self.OutputItem(name="对象相对路径", key="key", type="string", schema=StringItemSchema(description="对象相对路径")),
            self.OutputItem(name="COS URI", key="cos_uri", type="string", schema=StringItemSchema(description="cos:// 路径")),
            self.OutputItem(name="源站地址", key="origin_url", type="string", schema=StringItemSchema(description="COS 源站地址")),
            self.OutputItem(name="CDN 地址", key="cdn_url", type="string", schema=StringItemSchema(description="CDN 加速地址")),
            self.OutputItem(name="ETag", key="etag", type="string", schema=StringItemSchema(description="对象 ETag")),
            self.OutputItem(name="字节大小", key="size_bytes", type="int", schema=IntItemSchema(description="上传字节大小")),
            self.OutputItem(name="CDN 任务 ID", key="cdn_task_id", type="string", schema=StringItemSchema(description="CDN 刷新任务 ID")),
        ]

    def execute(self, data, parent_data):
        try:
            project, operator = _resolve_execution_context(parent_data)
            bucket = resolve_enabled_bucket(_as_text(data.get_one_of_inputs("bucket")), project=project)
            if not bucket.allow_write:
                raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)

            source_type = _as_text(data.get_one_of_inputs("source_type")) or "file_center"
            raw_target = _as_text(data.get_one_of_inputs("target_path"))
            acl = _as_text(data.get_one_of_inputs("acl"))
            storage_class = _as_text(data.get_one_of_inputs("storage_class"))
            content_type = _as_text(data.get_one_of_inputs("content_type"))
            cache_control = _as_text(data.get_one_of_inputs("cache_control"))
            auto_purge_cdn = _as_bool(data.get_one_of_inputs("auto_purge_cdn"), False)
            cdn_mode = _as_text(data.get_one_of_inputs("cdn_refresh_mode")) or "url"

            if source_type == "file_center":
                source_slug = _as_text(data.get_one_of_inputs("file_center_source"))
                source_path = _as_text(data.get_one_of_inputs("source_path"))
                is_dir_target = raw_target.endswith("/") or not raw_target
                result = execute_file_center_import(
                    bucket,
                    source_slug=source_slug,
                    source_path=source_path,
                    target_prefix=raw_target if is_dir_target else "",
                    target_key="" if is_dir_target else raw_target,
                    acl=acl,
                    storage_class=storage_class,
                    cache_control=cache_control,
                    auto_purge_cdn=False,
                    operator=operator,
                    source_channel=CosAuditLog.SourceChannels.WORKFLOW,
                )
            elif source_type == "http_url":
                source_url = _as_text(data.get_one_of_inputs("source_path"))
                if not source_url.startswith(("http://", "https://")):
                    raise TencentCosError("HTTP 来源地址必须以 http:// 或 https:// 开头。", 400)
                request = Request(source_url, headers={"User-Agent": "TaskNexus-TencentCOS/1.0"})
                with urlopen(request, timeout=300) as response:
                    payload = response.read()
                file_name = source_url.split("?", 1)[0].rstrip("/").rsplit("/", 1)[-1] or "artifact.bin"
                resolved_target = (
                    join_relative_path(raw_target, file_name)
                    if (raw_target.endswith("/") or not raw_target)
                    else normalize_relative_path(raw_target, allow_root=False)
                )
                result = CosBucketClient(bucket).put_bytes(
                    resolved_target,
                    payload,
                    content_type=content_type,
                    cache_control=cache_control,
                    acl=acl,
                    storage_class=storage_class,
                )
                record_audit_log(
                    bucket=bucket,
                    operator=operator,
                    action=CosAuditLog.Actions.UPLOAD,
                    source_channel=CosAuditLog.SourceChannels.WORKFLOW,
                    object_key=result["path"],
                    size_bytes=len(payload),
                    extra_json={"source_type": "http_url", "source_url": source_url},
                )
            elif source_type == "inline_text":
                inline_content = str(data.get_one_of_inputs("inline_content") or "")
                resolved_target = normalize_relative_path(raw_target, allow_root=False)
                payload = inline_content.encode("utf-8")
                result = CosBucketClient(bucket).put_bytes(
                    resolved_target,
                    payload,
                    content_type=content_type,
                    cache_control=cache_control,
                    acl=acl,
                    storage_class=storage_class,
                )
                record_audit_log(
                    bucket=bucket,
                    operator=operator,
                    action=CosAuditLog.Actions.UPLOAD,
                    source_channel=CosAuditLog.SourceChannels.WORKFLOW,
                    object_key=result["path"],
                    size_bytes=len(payload),
                    extra_json={"source_type": "inline_text"},
                )
            else:
                raise TencentCosError(f"不支持的上传来源类型：{source_type}", 400)

            cdn_task_id = ""
            if auto_purge_cdn and bucket.cdn_domain and bucket.cdn_refresh_enabled:
                refresh_target = (
                    result["path"].rsplit("/", 1)[0] if (cdn_mode == "path" and "/" in result["path"]) else result["path"]
                )
                cdn_resp = trigger_bucket_cdn_refresh(
                    bucket,
                    mode=cdn_mode,
                    targets=[refresh_target],
                    operator=operator,
                    source_channel=CosAuditLog.SourceChannels.WORKFLOW,
                )
                cdn_task_id = cdn_resp["task_id"]

            data.set_outputs("bucket", bucket.slug)
            data.set_outputs("key", result["path"])
            data.set_outputs("cos_uri", result["cos_uri"])
            data.set_outputs("origin_url", result["origin_url"])
            data.set_outputs("cdn_url", result["cdn_url"])
            data.set_outputs("etag", result.get("etag", ""))
            data.set_outputs("size_bytes", int(result.get("size_bytes") or 0))
            data.set_outputs("cdn_task_id", cdn_task_id)
            return True
        except Exception as error:
            message = error.message if isinstance(error, TencentCosError) else str(error)
            data.set_outputs("ex_data", f"COS 上传节点执行失败：{message}")
            return False


class CosUploadComponent(Component):
    name = "上传与同步到 COS"
    code = "cos_upload"
    category = "腾讯云 COS"
    bound_service = CosUploadService
    version = "1.0"
    description = "从内网文件中心、HTTP URL 或内联文本上传对象到腾讯云 COS，并支持自动触发 CDN 刷新。"
    icon = "icon-[ri--upload-cloud-2-line]"


class CosDownloadService(Service):
    def inputs_format(self):
        return [
            self.InputItem(name="COS 存储桶", key="bucket", type="string", schema=StringItemSchema(description="存储桶标识")),
            self.InputItem(name="对象路径", key="object_path", type="string", schema=StringItemSchema(description="COS 对象相对路径")),
            self.InputItem(name="输出模式", key="output_mode", type="string", schema=StringItemSchema(description="file_center 或 text")),
            self.InputItem(name="目标文件中心源", key="file_center_source", type="string", schema=StringItemSchema(description="文件中心源标识")),
            self.InputItem(name="目标文件中心路径", key="target_path", type="string", schema=StringItemSchema(description="文件中心相对保存路径")),
        ]

    def outputs_format(self):
        return [
            self.OutputItem(name="文件中心路径", key="saved_path", type="string", schema=StringItemSchema(description="转存路径")),
            self.OutputItem(name="文本内容", key="text_content", type="string", schema=StringItemSchema(description="读取的文本内容")),
            self.OutputItem(name="字节大小", key="size_bytes", type="int", schema=IntItemSchema(description="文件大小")),
            self.OutputItem(name="公网链接", key="public_url", type="string", schema=StringItemSchema(description="下载链接")),
        ]

    def execute(self, data, parent_data):
        try:
            project, _ = _resolve_execution_context(parent_data)
            bucket = resolve_enabled_bucket(_as_text(data.get_one_of_inputs("bucket")), project=project)
            object_path = normalize_relative_path(_as_text(data.get_one_of_inputs("object_path")), allow_root=False)
            output_mode = _as_text(data.get_one_of_inputs("output_mode")) or "text"
            client = CosBucketClient(bucket)

            if output_mode == "text":
                text = client.read_text(object_path)
                urls = client.build_urls(object_path)
                data.set_outputs("saved_path", "")
                data.set_outputs("text_content", text)
                data.set_outputs("size_bytes", len(text.encode("utf-8")))
                data.set_outputs("public_url", urls["public_url"])
                return True

            if output_mode == "file_center":
                file_center = get_file_center_service()
                payload = client.read_bytes(object_path)
                source_slug = _as_text(data.get_one_of_inputs("file_center_source"))
                target_path = _as_text(data.get_one_of_inputs("target_path")) or object_path
                saved = file_center.save_bytes(source_slug, target_path, payload)
                data.set_outputs("saved_path", saved["relative_path"])
                data.set_outputs("text_content", "")
                data.set_outputs("size_bytes", saved["size_bytes"])
                data.set_outputs("public_url", saved["public_url"])
                return True

            raise TencentCosError(f"不支持的下载输出模式：{output_mode}", 400)
        except Exception as error:
            message = error.message if isinstance(error, TencentCosError) else str(error)
            data.set_outputs("ex_data", f"COS 下载节点执行失败：{message}")
            return False


class CosDownloadComponent(Component):
    name = "从 COS 下载对象"
    code = "cos_download"
    category = "腾讯云 COS"
    bound_service = CosDownloadService
    version = "1.0"
    description = "读取腾讯云 COS 文本配置到流程变量，或将云端对象转存至内网文件中心。"
    icon = "icon-[ri--download-cloud-2-line]"


class CosManageService(Service):
    def inputs_format(self):
        return [
            self.InputItem(name="COS 存储桶", key="bucket", type="string", schema=StringItemSchema(description="存储桶标识")),
            self.InputItem(name="操作类型", key="operation", type="string", schema=StringItemSchema(description="copy / move / delete / list")),
            self.InputItem(name="源路径或前缀", key="source_path", type="string", schema=StringItemSchema(description="源对象路径或目录前缀")),
            self.InputItem(name="目标路径", key="target_path", type="string", schema=StringItemSchema(description="copy/move 目标路径")),
            self.InputItem(name="递归处理目录", key="recursive", type="boolean", schema=BooleanItemSchema(description="删除时是否递归删除目录下对象")),
        ]

    def outputs_format(self):
        return [
            self.OutputItem(name="影响对象数", key="affected_count", type="int", schema=IntItemSchema(description="处理的对象数量")),
            self.OutputItem(name="对象清单", key="items", type="array", schema=ArrayItemSchema(description="结果对象列表", item_schema=StringItemSchema(description="对象路径"))),
            self.OutputItem(name="结果摘要", key="summary", type="string", schema=StringItemSchema(description="执行摘要")),
        ]

    def execute(self, data, parent_data):
        try:
            project, operator = _resolve_execution_context(parent_data)
            bucket = resolve_enabled_bucket(_as_text(data.get_one_of_inputs("bucket")), project=project)
            operation = _as_text(data.get_one_of_inputs("operation")).lower() or "list"
            source_path = _as_text(data.get_one_of_inputs("source_path"))
            target_path = _as_text(data.get_one_of_inputs("target_path"))
            recursive = _as_bool(data.get_one_of_inputs("recursive"), False)
            client = CosBucketClient(bucket)

            if operation == "list":
                listing = client.list_objects(source_path, recursive=recursive, max_keys=200)
                paths = [item["path"] for item in listing["entries"]]
                data.set_outputs("affected_count", len(paths))
                data.set_outputs("items", paths)
                data.set_outputs("summary", f"共列举到 {len(paths)} 个对象/目录。")
                return True

            if operation in {"copy", "move"}:
                if not bucket.allow_write:
                    raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
                if operation == "move" and not bucket.allow_delete:
                    raise TencentCosError(f"存储桶「{bucket.name}」未开放删除权限。", 403)
                result = client.copy_object(source_path, target_path, move=(operation == "move"))
                record_audit_log(
                    bucket=bucket,
                    operator=operator,
                    action=CosAuditLog.Actions.MOVE if operation == "move" else CosAuditLog.Actions.COPY,
                    source_channel=CosAuditLog.SourceChannels.WORKFLOW,
                    object_key=result["source_path"],
                    target_key=result["target_path"],
                )
                data.set_outputs("affected_count", 1)
                data.set_outputs("items", [result["target_path"]])
                data.set_outputs("summary", f"已将 {result['source_path']} 处理至 {result['target_path']}。")
                return True

            if operation == "delete":
                if not bucket.allow_delete:
                    raise TencentCosError(f"存储桶「{bucket.name}」未开放删除权限。", 403)
                targets = _parse_targets(source_path)
                result = client.delete_objects(targets, recursive_dir=recursive)
                record_audit_log(
                    bucket=bucket,
                    operator=operator,
                    action=CosAuditLog.Actions.DELETE,
                    source_channel=CosAuditLog.SourceChannels.WORKFLOW,
                    object_key=",".join(targets)[:1024],
                    extra_json={"deleted_count": result["deleted_count"]},
                )
                data.set_outputs("affected_count", result["deleted_count"])
                data.set_outputs("items", result["deleted_keys"])
                data.set_outputs("summary", f"已删除 {result['deleted_count']} 个对象。")
                return True

            raise TencentCosError(f"不支持的对象管理操作：{operation}", 400)
        except Exception as error:
            message = error.message if isinstance(error, TencentCosError) else str(error)
            data.set_outputs("ex_data", f"COS 对象管理节点执行失败：{message}")
            return False


class CosManageComponent(Component):
    name = "COS 对象管理"
    code = "cos_manage"
    category = "腾讯云 COS"
    bound_service = CosManageService
    version = "1.0"
    description = "在工作流中执行腾讯云 COS 对象的列举、复制、移动归档与按前缀清理。"
    icon = "icon-[ri--folder-settings-line]"


class CosPresignService(Service):
    def inputs_format(self):
        return [
            self.InputItem(name="COS 存储桶", key="bucket", type="string", schema=StringItemSchema(description="存储桶标识")),
            self.InputItem(name="对象路径", key="object_path", type="string", schema=StringItemSchema(description="COS 对象相对路径")),
            self.InputItem(name="HTTP 方法", key="method", type="string", schema=StringItemSchema(description="GET 或 PUT")),
            self.InputItem(name="有效秒数", key="expires_seconds", type="int", schema=IntItemSchema(description="签名有效时长（秒）")),
            self.InputItem(name="下载文件名", key="download_filename", type="string", schema=StringItemSchema(description="可选强制下载文件名")),
        ]

    def outputs_format(self):
        return [
            self.OutputItem(name="预签名链接", key="signed_url", type="string", schema=StringItemSchema(description="临时签名链接")),
            self.OutputItem(name="源站地址", key="origin_url", type="string", schema=StringItemSchema(description="COS 源站地址")),
            self.OutputItem(name="CDN 地址", key="cdn_url", type="string", schema=StringItemSchema(description="CDN 加速地址")),
        ]

    def execute(self, data, parent_data):
        try:
            project, operator = _resolve_execution_context(parent_data)
            bucket = resolve_enabled_bucket(_as_text(data.get_one_of_inputs("bucket")), project=project)
            object_path = _as_text(data.get_one_of_inputs("object_path"))
            method = _as_text(data.get_one_of_inputs("method")) or "GET"
            expires = int(data.get_one_of_inputs("expires_seconds") or 3600)
            filename = _as_text(data.get_one_of_inputs("download_filename"))

            result = CosBucketClient(bucket).get_presigned_url(
                object_path,
                method=method,
                expires_seconds=expires,
                download_filename=filename,
            )
            record_audit_log(
                bucket=bucket,
                operator=operator,
                action=CosAuditLog.Actions.PRESIGN,
                source_channel=CosAuditLog.SourceChannels.WORKFLOW,
                object_key=result["path"],
                extra_json={"method": method, "expires_seconds": expires},
            )
            data.set_outputs("signed_url", result["signed_url"])
            data.set_outputs("origin_url", result["origin_url"])
            data.set_outputs("cdn_url", result["cdn_url"])
            return True
        except Exception as error:
            message = error.message if isinstance(error, TencentCosError) else str(error)
            data.set_outputs("ex_data", f"生成 COS 预签名链接失败：{message}")
            return False


class CosPresignComponent(Component):
    name = "生成 COS 预签名链接"
    code = "cos_presign"
    category = "腾讯云 COS"
    bound_service = CosPresignService
    version = "1.0"
    description = "为私有桶或分发对象生成有时效性的预签名下载/上传链接，可直接传递给下游飞书通知节点。"
    icon = "icon-[ri--link-m]"


class CosCdnRefreshService(Service):
    def inputs_format(self):
        return [
            self.InputItem(name="COS 存储桶", key="bucket", type="string", schema=StringItemSchema(description="存储桶标识")),
            self.InputItem(name="刷新模式", key="mode", type="string", schema=StringItemSchema(description="url / path / push")),
            self.InputItem(name="目标路径或 URL 列表", key="targets", type="string", schema=StringItemSchema(description="多行 URL 或对象相对路径")),
            self.InputItem(name="目录刷新类型", key="flush_type", type="string", schema=StringItemSchema(description="flush（仅变更）或 delete（全部）")),
        ]

    def outputs_format(self):
        return [
            self.OutputItem(name="CDN 任务 ID", key="task_id", type="string", schema=StringItemSchema(description="腾讯云 CDN 任务 ID")),
            self.OutputItem(name="请求 ID", key="request_id", type="string", schema=StringItemSchema(description="腾讯云 API RequestId")),
            self.OutputItem(name="目标数量", key="target_count", type="int", schema=IntItemSchema(description="提交刷新/预热的目标数量")),
        ]

    def execute(self, data, parent_data):
        try:
            project, operator = _resolve_execution_context(parent_data)
            bucket = resolve_enabled_bucket(_as_text(data.get_one_of_inputs("bucket")), project=project)
            mode = _as_text(data.get_one_of_inputs("mode")) or "url"
            targets = _parse_targets(data.get_one_of_inputs("targets"))
            flush_type = _as_text(data.get_one_of_inputs("flush_type")) or "flush"

            result = trigger_bucket_cdn_refresh(
                bucket,
                mode=mode,
                targets=targets,
                flush_type=flush_type,
                operator=operator,
                source_channel=CosAuditLog.SourceChannels.WORKFLOW,
            )
            data.set_outputs("task_id", result["task_id"])
            data.set_outputs("request_id", result["request_id"])
            data.set_outputs("target_count", result["target_count"])
            return True
        except Exception as error:
            message = error.message if isinstance(error, TencentCosError) else str(error)
            data.set_outputs("ex_data", f"腾讯云 CDN 刷新预热失败：{message}")
            return False


class CosCdnRefreshComponent(Component):
    name = "腾讯云 CDN 刷新预热"
    code = "cos_cdn_refresh"
    category = "腾讯云 COS"
    bound_service = CosCdnRefreshService
    version = "1.0"
    description = "触发腾讯云 CDN URL 刷新、目录刷新或热门资源预热。"
    icon = "icon-[ri--refresh-line]"
