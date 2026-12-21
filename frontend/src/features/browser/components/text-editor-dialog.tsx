import { useMutation, useQuery } from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import {
  Button,
  Dialog,
  Loading,
  Textarea,
  errorMessage,
  toast,
} from '@tasknexus/plugin-sdk'
import { tencentCosApi, type CosBucketItem, type CosObjectEntry } from '@/service/tencent-cos'

type TextEditorDialogProps = {
  open: boolean
  bucket: CosBucketItem
  entry: CosObjectEntry | null
  canWrite: boolean
  onClose: () => void
  onSaved: () => void
}

export function TextEditorDialog({
  open,
  bucket,
  entry,
  canWrite,
  onClose,
  onSaved,
}: TextEditorDialogProps) {
  const [content, setContent] = useState('')

  const contentQuery = useQuery({
    queryKey: ['tencent-cos', 'text-content', bucket.id, entry?.path ?? ''],
    queryFn: () => tencentCosApi.readTextContent(bucket.id, entry!.path),
    enabled: open && Boolean(entry),
  })

  useEffect(() => {
    if (contentQuery.data) {
      setContent(contentQuery.data.content)
    }
  }, [contentQuery.data])

  const saveMutation = useMutation({
    mutationFn: () => tencentCosApi.writeTextContent(bucket.id, entry!.path, content),
    onSuccess: () => {
      toast.success('文件内容已保存至 COS')
      onSaved()
      onClose()
    },
    onError: (error) => toast.error(errorMessage(error, '保存文件内容失败')),
  })

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose()
      }}
      title={entry ? `在线预览与编辑：${entry.name}` : '在线预览与编辑'}
      description={entry?.full_key}
      width={880}
    >
      {contentQuery.isLoading ? (
        <Loading label="加载文件内容..." />
      ) : contentQuery.isError ? (
        <div className="rounded-lg border border-state-destructive-border bg-state-destructive-hover p-4 text-xs text-text-destructive">
          {errorMessage(contentQuery.error, '该文件无法作为文本读取')}
        </div>
      ) : (
        <div className="space-y-3">
          <Textarea
            mono
            rows={18}
            value={content}
            disabled={!canWrite || !bucket.allow_write}
            onChange={(event) => setContent(event.target.value)}
          />
          <div className="flex justify-end gap-2">
            <Button variant="secondary" onClick={onClose}>
              取消
            </Button>
            {canWrite && bucket.allow_write && (
              <Button
                variant="primary"
                disabled={saveMutation.isPending}
                onClick={() => saveMutation.mutate()}
              >
                {saveMutation.isPending ? '保存中...' : '保存到 COS'}
              </Button>
            )}
          </div>
        </div>
      )}
    </Dialog>
  )
}
