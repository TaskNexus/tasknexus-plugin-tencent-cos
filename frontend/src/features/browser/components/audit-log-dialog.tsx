import { useQuery } from '@tanstack/react-query'
import { Avatar, Badge, Dialog, Loading, formatDateTime } from '@tasknexus/plugin-sdk'
import { formatFileSize, tencentCosApi, tencentCosKeys } from '@/service/tencent-cos'

type AuditLogDialogProps = {
  open: boolean
  bucketId: number | null
  onClose: () => void
}

const ACTION_LABELS: Record<string, string> = {
  upload: '上传',
  edit: '在线编辑',
  mkdir: '新建目录',
  copy: '复制',
  move: '移动',
  delete: '删除',
  meta_update: '元信息',
  presign: '预签名',
  sts_issue: 'STS 签发',
  cdn_refresh: 'CDN 刷新',
  import_file_center: '文件中心导入',
  cors_update: 'CORS 配置',
}

export function AuditLogDialog({ open, bucketId, onClose }: AuditLogDialogProps) {
  const logsQuery = useQuery({
    queryKey: tencentCosKeys.auditLogs(bucketId),
    queryFn: () => tencentCosApi.listAuditLogs(bucketId),
    enabled: open,
  })

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose()
      }}
      title="腾讯云 COS 操作审计日志"
      description="记录 Web 控制台、工作流节点、MCP 与跨插件服务的全部写/删/签发/刷新行为"
      width={920}
    >
      {logsQuery.isLoading ? (
        <Loading label="加载审计日志..." />
      ) : (logsQuery.data ?? []).length === 0 ? (
        <div className="py-8 text-center text-xs text-text-tertiary">暂无审计记录</div>
      ) : (
        <div className="max-h-[480px] overflow-y-auto">
          <table className="w-full text-left text-xs">
            <thead className="sticky top-0 bg-background-section text-text-tertiary">
              <tr className="border-b border-divider-regular">
                <th className="px-2.5 py-2 font-medium">时间</th>
                <th className="px-2.5 py-2 font-medium">操作人</th>
                <th className="px-2.5 py-2 font-medium">渠道</th>
                <th className="px-2.5 py-2 font-medium">动作</th>
                <th className="px-2.5 py-2 font-medium">对象 / 目标</th>
                <th className="px-2.5 py-2 font-medium">大小</th>
                <th className="px-2.5 py-2 font-medium">状态</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-divider-subtle">
              {(logsQuery.data ?? []).map((log) => (
                <tr key={log.id} className="hover:bg-background-default-hover">
                  <td className="whitespace-nowrap px-2.5 py-2 tabular-nums text-text-tertiary">
                    {formatDateTime(log.created_at)}
                  </td>
                  <td className="whitespace-nowrap px-2.5 py-2 text-text-primary">
                    <span className="inline-flex items-center gap-1.5">
                      {log.operator ? (
                        <Avatar
                          name={log.operator_name}
                          src={log.operator_avatar_url}
                          size={16}
                          className="rounded-full"
                        />
                      ) : null}
                      <span>{log.operator_name}</span>
                    </span>
                  </td>
                  <td className="whitespace-nowrap px-2.5 py-2">
                    <Badge tone="gray">{log.source_channel}</Badge>
                  </td>
                  <td className="whitespace-nowrap px-2.5 py-2 font-medium text-text-primary">
                    {ACTION_LABELS[log.action] || log.action}
                  </td>
                  <td className="max-w-xs truncate px-2.5 py-2 text-text-secondary" title={log.object_key}>
                    {log.object_key || '—'}
                  </td>
                  <td className="whitespace-nowrap px-2.5 py-2 tabular-nums text-text-tertiary">
                    {log.size_bytes > 0 ? formatFileSize(log.size_bytes) : '—'}
                  </td>
                  <td className="whitespace-nowrap px-2.5 py-2">
                    {log.succeeded ? (
                      <Badge tone="green">成功</Badge>
                    ) : (
                      <span title={log.error_message}>
                        <Badge tone="red">失败</Badge>
                      </span>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Dialog>
  )
}
