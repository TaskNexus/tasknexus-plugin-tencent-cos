# TaskNexus 腾讯云 COS 插件（`tasknexus-plugin-tencent-cos`）

TaskNexus 官方生态插件（`plugin_id: tencent_cos`），提供腾讯云对象存储（COS）与腾讯云 CDN 刷新预热的全生命周期管理与工作流自动化能力。

## 核心功能

- **双层作用域凭据与存储桶管理**：支持平台全局共享账号/存储桶池，同时支持单项目配置独立的腾讯云账号（`SecretId` / 加密 `SecretKey`）与专属存储桶、项目默认绑定策略与全局桶白名单。
- **Web 对象浏览器（`/tencent-cos`）**：基于 `ListObjectsV2` 分页列举、前缀搜索、右侧对象详情与属性抽屉、预签名临时链接与手机扫码下载二维码、在线文本预览编辑、新建目录、复制移动与批量删除。
- **STS 大文件分片直传 & 文件中心内网直转**：基于最小权限前缀受限的 STS 临时凭证实现浏览器端分片直传（含服务端代理降级模式），并可选联动 `file_center` 实现「内网文件中心 → 公网 COS」一键直转。
- **内置腾讯云 CDN 刷新预热**：支持绑定 CDN 加速域名，执行 URL 刷新、目录刷新与 URL 预热，并支持上传完成后自动触发刷新。
- **工作流原生组件与参数控件**：提供 `cos_upload`、`cos_download`、`cos_manage`、`cos_presign`、`cos_cdn_refresh` 节点及 `cos_bucket`、`cos_object_path` 可视化参数控件。
- **跨插件服务与 MCP 工具**：注册 `tencent_cos.storage` 服务与 7 个受 RBAC 权限保护的 MCP 工具。

## 构建与打包

```bash
cd frontend
npm install
npm run type-check
npm run test
npm run build

cd ..
python scripts/build_plugin.py
```
