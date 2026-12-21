import { Outlet } from 'react-router'
import { PageBody, PageHeader } from '@tasknexus/plugin-sdk'

export function TencentCosConsoleLayout() {
  return (
    <div className="flex min-h-full flex-col">
      <PageHeader
        title="腾讯云 COS"
        description="统一管理多账号存储桶、STS 大文件分片直传、预签名临时外链分享与腾讯云 CDN 刷新预热"
      />
      <PageBody>
        <Outlet />
      </PageBody>
    </div>
  )
}
