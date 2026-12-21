import { useMutation } from '@tanstack/react-query'
import { useState } from 'react'
import {
  Button,
  Dialog,
  Field,
  SegmentedControl,
  Select,
  Textarea,
  errorMessage,
  toast,
} from '@tasknexus/plugin-sdk'
import { tencentCosApi, type CosBucketItem } from '@/service/tencent-cos'

type CdnRefreshDialogProps = {
  open: boolean
  bucket: CosBucketItem
  initialTargets?: string
  onClose: () => void
}

export function CdnRefreshDialog({
  open,
  bucket,
  initialTargets = '',
  onClose,
}: CdnRefreshDialogProps) {
  const [mode, setMode] = useState<'url' | 'path' | 'push'>('url')
  const [flushType, setFlushType] = useState<'flush' | 'delete'>('flush')
  const [targetsText, setTargetsText] = useState(initialTargets)

  const refreshMutation = useMutation({
    mutationFn: () => {
      const targets = targetsText
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean)
      return tencentCosApi.refreshCdn(bucket.id, {
        mode,
        targets,
        flush_type: flushType,
      })
    },
    onSuccess: (result) => {
      toast.success(`已提交 ${result.target_count} 条 CDN 任务（TaskId: ${result.task_id || '已受理'}）`)
      onClose()
    },
    onError: (error) => toast.error(errorMessage(error, '提交 CDN 刷新预热任务失败')),
  })

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose()
      }}
      title="腾讯云 CDN 刷新与预热"
      description={
        bucket.cdn_domain
          ? `绑定加速域名：${bucket.cdn_domain}（支持直接填相对对象路径或完整 URL）`
          : '该存储桶尚未绑定默认 CDN 域名，请输入完整 https:// URL'
      }
      width={640}
    >
      <div className="space-y-4">
        <Field label="操作模式">
          <SegmentedControl
            value={mode}
            onChange={(value) => setMode(value as 'url' | 'path' | 'push')}
            options={[
              { value: 'url', label: 'URL 刷新' },
              { value: 'path', label: '目录刷新' },
              { value: 'push', label: 'URL 预热' },
            ]}
          />
        </Field>
        {mode === 'path' && (
          <Field label="目录刷新方式">
            <Select
              value={flushType}
              onChange={(value) => setFlushType(value as 'flush' | 'delete')}
              options={[
                { value: 'flush', label: '仅刷新产生变更的资源 (flush)' },
                { value: 'delete', label: '刷新目录下全部资源 (delete)' },
              ]}
            />
          </Field>
        )}
        <Field label="目标路径或完整 URL（每行一条）">
          <Textarea
            rows={7}
            value={targetsText}
            onChange={(event) => setTargetsText(event.target.value)}
            placeholder={
              mode === 'path'
                ? 'apk/android-prod/\nhttps://cdn-dl.gem.io/hot-update/'
                : 'apk/android-prod/version.txt\nhttps://cdn-dl.gem.io/apk/android-prod/app.apk'
            }
          />
        </Field>
        <div className="flex justify-end gap-2">
          <Button variant="secondary" onClick={onClose}>
            取消
          </Button>
          <Button
            variant="primary"
            disabled={refreshMutation.isPending || !targetsText.trim()}
            onClick={() => refreshMutation.mutate()}
          >
            {refreshMutation.isPending ? '提交中...' : '立即执行'}
          </Button>
        </div>
      </div>
    </Dialog>
  )
}
