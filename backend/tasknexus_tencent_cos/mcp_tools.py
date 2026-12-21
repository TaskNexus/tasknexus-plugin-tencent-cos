from __future__ import annotations

from plugin_system.base import PluginMcpTool

from .cos_client import CosBucketClient
from .exceptions import TencentCosError
from .models import CosAuditLog
from .services import (
    get_project_by_id,
    get_visible_buckets,
    record_audit_log,
    resolve_enabled_bucket,
    trigger_bucket_cdn_refresh,
)


def build_tencent_cos_mcp_tools() -> list[PluginMcpTool]:
    def list_buckets(user, arguments):
        project = get_project_by_id(arguments.get("project_id"))
        buckets = get_visible_buckets(user, project=project)
        return {
            "buckets": [
                {
                    "id": item.id,
                    "name": item.name,
                    "slug": item.slug,
                    "bucket_name": item.bucket_name,
                    "region": item.region,
                    "scope": "project" if item.project_id else "global",
                    "project_id": item.project_id,
                    "root_prefix": item.root_prefix,
                    "cdn_domain": item.cdn_domain,
                    "allow_write": item.allow_write,
                    "allow_delete": item.allow_delete,
                }
                for item in buckets[:100]
            ]
        }

    def list_objects(user, arguments):
        project = get_project_by_id(arguments.get("project_id"))
        bucket = resolve_enabled_bucket(
            str(arguments.get("bucket") or ""),
            project=project,
            user=user,
            action="tencent_cos.view",
        )
        listing = CosBucketClient(bucket).list_objects(
            str(arguments.get("prefix") or ""),
            search=str(arguments.get("search") or ""),
            continuation_token=str(arguments.get("continuation_token") or ""),
            max_keys=min(int(arguments.get("max_keys") or 100), 200),
        )
        return {
            "bucket": bucket.slug,
            "bucket_name": bucket.bucket_name,
            **listing,
        }

    def head_object(user, arguments):
        project = get_project_by_id(arguments.get("project_id"))
        bucket = resolve_enabled_bucket(
            str(arguments.get("bucket") or ""),
            project=project,
            user=user,
            action="tencent_cos.view",
        )
        info = CosBucketClient(bucket).head_object(str(arguments.get("path") or ""))
        return {"bucket": bucket.slug, **info}

    def read_text(user, arguments):
        project = get_project_by_id(arguments.get("project_id"))
        bucket = resolve_enabled_bucket(
            str(arguments.get("bucket") or ""),
            project=project,
            user=user,
            action="tencent_cos.view",
        )
        path = str(arguments.get("path") or "")
        client = CosBucketClient(bucket)
        content = client.read_text(path)
        urls = client.build_urls(path)
        return {
            "bucket": bucket.slug,
            "path": path,
            "public_url": urls["public_url"],
            "cdn_url": urls["cdn_url"],
            "content": content,
        }

    def get_presigned_url(user, arguments):
        project = get_project_by_id(arguments.get("project_id"))
        bucket = resolve_enabled_bucket(
            str(arguments.get("bucket") or ""),
            project=project,
            user=user,
            action="tencent_cos.view",
        )
        path = str(arguments.get("path") or "")
        expires = int(arguments.get("expires_seconds") or 3600)
        result = CosBucketClient(bucket).get_presigned_url(
            path,
            method="GET",
            expires_seconds=expires,
            download_filename=str(arguments.get("download_filename") or ""),
        )
        record_audit_log(
            bucket=bucket,
            operator=user,
            action=CosAuditLog.Actions.PRESIGN,
            source_channel=CosAuditLog.SourceChannels.MCP,
            object_key=result["path"],
            extra_json={"expires_seconds": expires},
        )
        return {"bucket": bucket.slug, **result}

    def write_text(user, arguments):
        project = get_project_by_id(arguments.get("project_id"))
        bucket = resolve_enabled_bucket(
            str(arguments.get("bucket") or ""),
            project=project,
            user=user,
            action="tencent_cos.write",
        )
        if not bucket.allow_write:
            raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
        path = str(arguments.get("path") or "")
        content = str(arguments.get("content") or "")
        result = CosBucketClient(bucket).write_text(
            path,
            content,
            content_type=str(arguments.get("content_type") or ""),
        )
        record_audit_log(
            bucket=bucket,
            operator=user,
            action=CosAuditLog.Actions.EDIT,
            source_channel=CosAuditLog.SourceChannels.MCP,
            object_key=result["path"],
            size_bytes=result["size_bytes"],
        )
        return {"bucket": bucket.slug, **result}

    def cdn_refresh(user, arguments):
        project = get_project_by_id(arguments.get("project_id"))
        bucket = resolve_enabled_bucket(
            str(arguments.get("bucket") or ""),
            project=project,
            user=user,
            action="tencent_cos.cdn_refresh",
        )
        targets = arguments.get("targets") or []
        if isinstance(targets, str):
            targets = [item.strip() for item in targets.splitlines() if item.strip()]
        mode = str(arguments.get("mode") or "url")
        return trigger_bucket_cdn_refresh(
            bucket,
            mode=mode,
            targets=targets,
            flush_type=str(arguments.get("flush_type") or "flush"),
            operator=user,
            source_channel=CosAuditLog.SourceChannels.MCP,
        )

    return [
        PluginMcpTool(
            name="cos_list_buckets",
            description="列出当前用户有权限访问的腾讯云 COS 存储桶配置与 CDN 绑定信息。",
            input_schema={
                "type": "object",
                "properties": {
                    "project_id": {"type": "integer", "description": "可选项目 ID，传入时按项目绑定范围过滤"},
                },
            },
            handler=list_buckets,
        ),
        PluginMcpTool(
            name="cos_list_objects",
            description="分页列举腾讯云 COS 存储桶指定前缀下的目录与对象（支持关键词过滤）。",
            input_schema={
                "type": "object",
                "properties": {
                    "bucket": {"type": "string", "description": "存储桶标识（slug / ID / bucket_name），留空使用默认桶"},
                    "project_id": {"type": "integer", "description": "可选项目 ID"},
                    "prefix": {"type": "string", "description": "相对目录前缀"},
                    "search": {"type": "string", "description": "可选前缀搜索词"},
                    "continuation_token": {"type": "string", "description": "分页游标"},
                    "max_keys": {"type": "integer", "description": "每页数量（最大 200）"},
                },
            },
            handler=list_objects,
        ),
        PluginMcpTool(
            name="cos_head_object",
            description="查看腾讯云 COS 对象的大小、ETag、Content-Type、Cache-Control、ACL、存储类型与自定义元数据。",
            input_schema={
                "type": "object",
                "properties": {
                    "bucket": {"type": "string", "description": "存储桶标识，留空使用默认桶"},
                    "project_id": {"type": "integer", "description": "可选项目 ID"},
                    "path": {"type": "string", "description": "对象相对路径"},
                },
                "required": ["path"],
            },
            handler=head_object,
        ),
        PluginMcpTool(
            name="cos_read_text",
            description="读取腾讯云 COS 上的 UTF-8 文本文件内容（上限 5MB，适合读取 version.txt、assets.txt、JSON 配置等）。",
            input_schema={
                "type": "object",
                "properties": {
                    "bucket": {"type": "string", "description": "存储桶标识，留空使用默认桶"},
                    "project_id": {"type": "integer", "description": "可选项目 ID"},
                    "path": {"type": "string", "description": "对象相对路径"},
                },
                "required": ["path"],
            },
            handler=read_text,
        ),
        PluginMcpTool(
            name="cos_get_presigned_url",
            description="为腾讯云 COS 对象签发有时效性的预签名临时下载链接，兼容私有桶安全分享。",
            input_schema={
                "type": "object",
                "properties": {
                    "bucket": {"type": "string", "description": "存储桶标识，留空使用默认桶"},
                    "project_id": {"type": "integer", "description": "可选项目 ID"},
                    "path": {"type": "string", "description": "对象相对路径"},
                    "expires_seconds": {"type": "integer", "description": "链接有效秒数，默认 3600"},
                    "download_filename": {"type": "string", "description": "可选强制下载文件名"},
                },
                "required": ["path"],
            },
            handler=get_presigned_url,
        ),
        PluginMcpTool(
            name="cos_write_text",
            description="向腾讯云 COS 指定对象写入 UTF-8 文本内容（上限 5MB，需具备 tencent_cos.write 权限）。",
            input_schema={
                "type": "object",
                "properties": {
                    "bucket": {"type": "string", "description": "存储桶标识，留空使用默认桶"},
                    "project_id": {"type": "integer", "description": "可选项目 ID"},
                    "path": {"type": "string", "description": "目标对象相对路径"},
                    "content": {"type": "string", "description": "UTF-8 文本内容"},
                    "content_type": {"type": "string", "description": "可选 Content-Type"},
                },
                "required": ["path", "content"],
            },
            handler=write_text,
        ),
        PluginMcpTool(
            name="cos_cdn_refresh",
            description="触发腾讯云 CDN URL 刷新、目录刷新或 URL 预热（需具备 tencent_cos.cdn_refresh 权限）。",
            input_schema={
                "type": "object",
                "properties": {
                    "bucket": {"type": "string", "description": "存储桶标识，留空使用默认桶"},
                    "project_id": {"type": "integer", "description": "可选项目 ID"},
                    "mode": {"type": "string", "enum": ["url", "path", "push"], "description": "操作模式"},
                    "targets": {
                        "type": "array",
                        "items": {"type": "string"},
                        "description": "待刷新/预热的完整 URL 或相对对象路径列表",
                    },
                    "flush_type": {"type": "string", "enum": ["flush", "delete"], "description": "目录刷新方式"},
                },
                "required": ["targets"],
            },
            handler=cdn_refresh,
        ),
    ]
