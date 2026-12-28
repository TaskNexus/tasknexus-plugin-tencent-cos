from __future__ import annotations

from typing import Any

from plugin_system.base import (
    PluginCleanupProvider,
    PluginGlobalConfigHandler,
    PluginMcpTool,
    PluginParamControlType,
    PluginPermissionGroup,
    PluginUrlMount,
    PluginWorkflowSpecDoc,
    ProjectPluginConfigHandler,
    TaskNexusPlugin,
)

PLUGIN_ID = "tencent_cos"

TENCENT_COS_PERMISSIONS = {
    "tencent_cos.view": "REPORTER",
    "tencent_cos.write": "DEVELOPER",
    "tencent_cos.delete": "MAINTAINER",
    "tencent_cos.cdn_refresh": "DEVELOPER",
    "tencent_cos.manage": "OWNER",
}


class TencentCosPlugin(TaskNexusPlugin):
    plugin_id = PLUGIN_ID
    name = "腾讯云 COS"
    version = "1.0.5"
    description = (
        "腾讯云对象存储（COS）与 CDN 刷新预热管理插件：支持全局与项目独立多账号凭证、"
        "STS 大文件分片直传、预签名分享、文件中心内网直转、工作流原生组件与 MCP 工具。"
    )

    def get_django_apps(self) -> list[str]:
        return ["tasknexus_tencent_cos.apps.TencentCosConfig"]

    def get_component_paths(self) -> list[str]:
        return ["tasknexus_tencent_cos.components"]

    def get_celery_imports(self) -> list[str]:
        return ["tasknexus_tencent_cos.tasks"]

    def get_url_mounts(self) -> list[PluginUrlMount]:
        return [
            PluginUrlMount(prefix="api/tencent-cos/", urlconf="tasknexus_tencent_cos.urls"),
        ]

    def get_param_control_types(self) -> list[PluginParamControlType]:
        return [
            PluginParamControlType(
                key="cos_bucket",
                supported_value_types=("string",),
                multi_value_default=False,
                label_zh="腾讯云 COS 存储桶",
                label_en="Tencent COS Bucket",
            ),
            PluginParamControlType(
                key="cos_object_path",
                supported_value_types=("string",),
                multi_value_default=False,
                label_zh="腾讯云 COS 对象路径",
                label_en="Tencent COS Object Path",
            ),
        ]

    def get_permissions(self) -> dict[str, str]:
        return dict(TENCENT_COS_PERMISSIONS)

    def get_permission_groups(self) -> list[PluginPermissionGroup]:
        return [
            PluginPermissionGroup(
                key="tencent_cos",
                label_zh="腾讯云 COS",
                label_en="Tencent COS",
                permissions=(
                    {
                        "key": "tencent_cos.view",
                        "default_role": "REPORTER",
                        "label_zh": "浏览存储桶对象、查看属性与生成临时下载链接",
                        "label_en": "Browse COS objects, inspect metadata, and presign downloads",
                    },
                    {
                        "key": "tencent_cos.write",
                        "default_role": "DEVELOPER",
                        "label_zh": "上传对象、新建目录、复制移动、在线编辑与修改元信息",
                        "label_en": "Upload, create folders, copy/move, edit text, and update metadata",
                    },
                    {
                        "key": "tencent_cos.delete",
                        "default_role": "MAINTAINER",
                        "label_zh": "删除存储桶对象与目录",
                        "label_en": "Delete COS objects and folders",
                    },
                    {
                        "key": "tencent_cos.cdn_refresh",
                        "default_role": "DEVELOPER",
                        "label_zh": "触发腾讯云 CDN 刷新与预热",
                        "label_en": "Trigger Tencent Cloud CDN purge and prefetch",
                    },
                    {
                        "key": "tencent_cos.manage",
                        "default_role": "OWNER",
                        "label_zh": "管理腾讯云账号凭证、存储桶配置、CORS 规则与项目绑定",
                        "label_en": "Manage Tencent Cloud accounts, buckets, CORS rules, and bindings",
                    },
                ),
            )
        ]

    def get_global_config_handler(self) -> PluginGlobalConfigHandler:
        from .config_schema import TencentCosGlobalConfigHandler

        return TencentCosGlobalConfigHandler()

    def get_project_config_handler(self) -> ProjectPluginConfigHandler:
        from .config_schema import TencentCosProjectConfigHandler

        return TencentCosProjectConfigHandler()

    def get_services(self) -> dict[str, Any]:
        from .services import tencent_cos_storage_service

        return {"tencent_cos.storage": tencent_cos_storage_service}

    def get_mcp_tools(self) -> list[PluginMcpTool]:
        from .mcp_tools import build_tencent_cos_mcp_tools

        return build_tencent_cos_mcp_tools()

    def get_cleanup_providers(self) -> list[PluginCleanupProvider]:
        from .cleanup import build_tencent_cos_cleanup_providers

        return build_tencent_cos_cleanup_providers()

    def get_workflow_spec_docs(self) -> list[PluginWorkflowSpecDoc]:
        return [
            PluginWorkflowSpecDoc(
                title="Tencent Cloud COS & CDN Pipeline Components",
                order=45,
                markdown=(
                    "Capabilities provided by the `tencent_cos` plugin:\n"
                    "- Parameter controls: `cos_bucket` (bucket selector scoped to project & allowed global buckets), "
                    "`cos_object_path` (object/folder path picker with COS directory browser).\n"
                    "- `cos_upload`: Upload objects to COS from `file_center` (LAN file server), HTTP(S) URL, or inline text, "
                    "with optional ACL, StorageClass, Content-Type, Cache-Control, and automatic CDN refresh. "
                    "Outputs: `bucket`, `key`, `cos_uri`, `origin_url`, `cdn_url`, `etag`, `size_bytes`, `cdn_task_id`.\n"
                    "- `cos_download`: Fetch a COS object and store into `file_center` or output UTF-8 text content.\n"
                    "- `cos_manage`: Execute `copy`, `move`, `delete`, or `list` operations on COS objects/prefixes.\n"
                    "- `cos_presign`: Generate time-limited presigned GET/PUT URLs for private bucket sharing.\n"
                    "- `cos_cdn_refresh`: Trigger Tencent Cloud CDN `url` purge, `path` directory purge, or `push` prefetch."
                ),
            )
        ]
