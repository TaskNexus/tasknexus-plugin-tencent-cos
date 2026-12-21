import { useMutation, useQuery } from '@tanstack/react-query'
import { useRef, useState } from 'react'
import {
  Badge,
  Button,
  Checkbox,
  Dialog,
  Field,
  Input,
  SegmentedControl,
  Select,
  Switch,
  errorMessage,
  toast,
} from '@tasknexus/plugin-sdk'
import { uploadFileDirectWithSts } from '@/service/sts-uploader'
import {
  formatFileSize,
  tencentCosApi,
  tencentCosKeys,
  type CosBucketItem,
} from '@/service/tencent-cos'

type UploadQueueItem = {
  id: string
  file: File
  relativePath: string
  status: 'pending' | 'uploading' | 'done' | 'failed'
  percent: number
  speed: number
  etag?: string
  error?: string
}

type UploadImportDialogProps = {
  open: boolean
  bucket: CosBucketItem
  currentPath: string
  canRefreshCdn: boolean
  onClose: () => void
  onCompleted: () => void
}

export function UploadImportDialog({
  open,
  bucket,
  currentPath,
  canRefreshCdn,
  onClose,
  onCompleted,
}: UploadImportDialogProps) {
  const fileInputRef = useRef<HTMLInputElement | null>(null)
  const folderInputRef = useRef<HTMLInputElement | null>(null)

  const [mode, setMode] = useState<'sts' | 'file_center'>('sts')
  const [targetPrefix, setTargetPrefix] = useState(currentPath)
  const [acl, setAcl] = useState<string>(bucket.default_acl || 'default')
  const [storageClass, setStorageClass] = useState<string>(bucket.default_storage_class || 'STANDARD')
  const [cacheControl, setCacheControl] = useState(bucket.default_cache_control || '')
  const [autoDetectContentType, setAutoDetectContentType] = useState(true)
  const [autoPurgeCdn, setAutoPurgeCdn] = useState(Boolean(bucket.cdn_domain && bucket.cdn_refresh_enabled))
  const [useProxyFallback, setUseProxyFallback] = useState(!bucket.enable_sts_direct_upload)
  const [queue, setQueue] = useState<UploadQueueItem[]>([])
  const [uploading, setUploading] = useState(false)

  const [fileCenterSourceSlug, setFileCenterSourceSlug] = useState('')
  const [fileCenterSourcePath, setFileCenterSourcePath] = useState('')
  const [runImportAsync, setRunImportAsync] = useState(false)

  const fileCenterSourcesQuery = useQuery({
    queryKey: tencentCosKeys.fileCenterSources(),
    queryFn: () => tencentCosApi.listFileCenterSources(),
    enabled: open && mode === 'file_center',
  })

  const appendFiles = (fileList: FileList | null) => {
    if (!fileList || fileList.length === 0) return
    const nextItems: UploadQueueItem[] = []
    for (const file of Array.from(fileList)) {
      if (file.name === '.DS_Store') continue
      const webkitRelative = (file as File & { webkitRelativePath?: string }).webkitRelativePath
      const relative = webkitRelative && webkitRelative.trim() ? webkitRelative : file.name
      nextItems.push({
        id: `${relative}-${file.size}-${Date.now()}-${Math.random()}`,
        file,
        relativePath: relative,
        status: 'pending',
        percent: 0,
        speed: 0,
      })
    }
    setQueue((previous) => [...previous, ...nextItems])
  }

  const updateItem = (id: string, patch: Partial<UploadQueueItem>) => {
    setQueue((previous) => previous.map((item) => (item.id === id ? { ...item, ...patch } : item)))
  }

  const startUploadQueue = async () => {
    const pendingItems = queue.filter((item) => item.status === 'pending' || item.status === 'failed')
    if (pendingItems.length === 0) {
      toast.warning('请先选择需要上传的文件或目录')
      return
    }
    setUploading(true)
    const cleanPrefix = targetPrefix.replace(/^\/+|\/+$/g, '')
    let cachedCredentials = undefined
    let succeededCount = 0

    for (const item of pendingItems) {
      const finalRelativePath = cleanPrefix ? `${cleanPrefix}/${item.relativePath}` : item.relativePath
      updateItem(item.id, { status: 'uploading', percent: 0, error: undefined })
      try {
        if (useProxyFallback || !bucket.enable_sts_direct_upload) {
          const response = await tencentCosApi.uploadViaProxy(
            bucket.id,
            item.file,
            {
              path: cleanPrefix,
              relativePath: item.relativePath,
              acl,
              storageClass,
              cacheControl,
              autoPurgeCdn: autoPurgeCdn && canRefreshCdn,
            },
            (percent) => updateItem(item.id, { percent }),
          )
          updateItem(item.id, { status: 'done', percent: 100, etag: String(response.etag || '') })
        } else {
          const result = await uploadFileDirectWithSts({
            bucket,
            file: item.file,
            targetRelativePath: finalRelativePath,
            acl,
            storageClass,
            cacheControl,
            autoDetectContentType,
            autoPurgeCdn: autoPurgeCdn && canRefreshCdn,
            credentials: cachedCredentials,
            onProgress: (progress) =>
              updateItem(item.id, { percent: progress.percent, speed: progress.speed }),
          })
          cachedCredentials = result.credentials
          updateItem(item.id, { status: 'done', percent: 100, etag: result.etag })
        }
        succeededCount += 1
      } catch (error) {
        updateItem(item.id, { status: 'failed', error: errorMessage(error, '上传失败') })
      }
    }

    setUploading(false)
    if (succeededCount > 0) {
      toast.success(`已完成 ${succeededCount} 个文件上传`)
      onCompleted()
    }
  }

  const importMutation = useMutation({
    mutationFn: () =>
      tencentCosApi.importFromFileCenter(bucket.id, {
        source_slug: fileCenterSourceSlug,
        source_path: fileCenterSourcePath.trim(),
        target_prefix: targetPrefix.replace(/^\/+|\/+$/g, ''),
        acl,
        storage_class: storageClass,
        cache_control: cacheControl.trim(),
        auto_purge_cdn: autoPurgeCdn && canRefreshCdn,
        async: runImportAsync,
      }),
    onSuccess: (job) => {
      if (job.status === 'succeeded') {
        toast.success('已从内网文件中心直转到 COS')
        onCompleted()
        onClose()
      } else {
        toast.success(`已提交后台搬运任务 #${job.id}`)
        onClose()
      }
    },
    onError: (error) => toast.error(errorMessage(error, '从文件中心导入失败')),
  })

  const totalBytes = queue.reduce((sum, item) => sum + item.file.size, 0)

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen && !uploading) onClose()
      }}
      title="上传与导入到 COS"
      description={`目标存储桶：${bucket.bucket_name}（${bucket.region}）`}
      width={940}
    >
      <div className="space-y-4">
        <SegmentedControl
          value={mode}
          onChange={(value) => setMode(value as 'sts' | 'file_center')}
          options={[
            { value: 'sts', label: '浏览器 STS 直传' },
            { value: 'file_center', label: '从文件中心导入 (dl.gem.io)' },
          ]}
        />

        <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
          <div className="space-y-3 lg:col-span-7">
            {mode === 'sts' ? (
              <>
                <div
                  onDragOver={(event) => event.preventDefault()}
                  onDrop={(event) => {
                    event.preventDefault()
                    appendFiles(event.dataTransfer.files)
                  }}
                  className="flex flex-col items-center justify-center rounded-xl border border-dashed border-divider-deep bg-background-section p-6 text-center"
                >
                  <span className="icon-[ri--upload-cloud-2-line] text-3xl text-text-accent" />
                  <div className="mt-2 text-sm font-medium text-text-primary">
                    拖拽文件或文件夹到此处，或点击下方按钮选择
                  </div>
                  <div className="mt-1 text-xs text-text-tertiary">
                    支持 GB 级分片直传 COS，自动过滤 .DS_Store
                  </div>
                  <div className="mt-3 flex gap-2">
                    <Button variant="secondary" size="small" onClick={() => fileInputRef.current?.click()}>
                      选择文件
                    </Button>
                    <Button variant="secondary" size="small" onClick={() => folderInputRef.current?.click()}>
                      选择文件夹
                    </Button>
                  </div>
                  <input
                    ref={fileInputRef}
                    type="file"
                    multiple
                    className="hidden"
                    onChange={(event) => appendFiles(event.target.files)}
                  />
                  <input
                    ref={folderInputRef}
                    type="file"
                    multiple
                    {...({ webkitdirectory: '' } as Record<string, string>)}
                    className="hidden"
                    onChange={(event) => appendFiles(event.target.files)}
                  />
                </div>

                <div className="space-y-2">
                  <div className="flex items-center justify-between text-xs text-text-tertiary">
                    <span>上传队列（{queue.length}）</span>
                    <span className="tabular-nums">总计 {formatFileSize(totalBytes)}</span>
                  </div>
                  <div className="max-h-60 space-y-2 overflow-y-auto">
                    {queue.map((item) => (
                      <div
                        key={item.id}
                        className="rounded-lg border border-divider-regular bg-background-default p-2.5 text-xs"
                      >
                        <div className="flex items-center justify-between gap-2">
                          <span className="truncate font-medium text-text-primary">{item.relativePath}</span>
                          <div className="flex shrink-0 items-center gap-2">
                            <span className="tabular-nums text-text-tertiary">
                              {formatFileSize(item.file.size)}
                            </span>
                            {item.status === 'done' && <Badge tone="green">已完成</Badge>}
                            {item.status === 'failed' && <Badge tone="red">失败</Badge>}
                            {item.status === 'pending' && <Badge tone="gray">等待中</Badge>}
                            {item.status === 'uploading' && (
                              <Badge tone="blue" className="tabular-nums">
                                {item.percent}%
                              </Badge>
                            )}
                          </div>
                        </div>
                        {item.status === 'uploading' && (
                          <div className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-background-default-burn">
                            <div
                              className="h-full bg-state-accent-solid transition-all"
                              style={{ width: `${item.percent}%` }}
                            />
                          </div>
                        )}
                        {item.error && <div className="mt-1 text-text-destructive">{item.error}</div>}
                      </div>
                    ))}
                  </div>
                </div>
              </>
            ) : (
              <div className="space-y-3 rounded-xl border border-divider-regular bg-background-section p-4">
                {fileCenterSourcesQuery.data && !fileCenterSourcesQuery.data.available ? (
                  <div className="text-xs text-text-warning">
                    尚未检测到已启用的文件中心（file_center）插件，请先在插件管理中启用文件中心。
                  </div>
                ) : (
                  <>
                    <Field label="内网文件中心源">
                      <Select
                        value={fileCenterSourceSlug}
                        onChange={setFileCenterSourceSlug}
                        placeholder="留空自动使用默认文件源"
                        options={[
                          { value: '', label: '默认文件源' },
                          ...(fileCenterSourcesQuery.data?.sources ?? []).map((source) => ({
                            value: source.slug,
                            label: `${source.name} (${source.slug})`,
                          })),
                        ]}
                      />
                    </Field>
                    <Field label="文件中心相对路径">
                      <Input
                        value={fileCenterSourcePath}
                        onChange={(event) => setFileCenterSourcePath(event.target.value)}
                        placeholder="例如 android/prod/gem-client-v2.15.0.apk"
                      />
                    </Field>
                    <div className="flex items-center justify-between pt-1">
                      <span className="text-xs text-text-secondary">后台异步执行（适合超大安装包）</span>
                      <Switch checked={runImportAsync} onChange={setRunImportAsync} />
                    </div>
                  </>
                )}
              </div>
            )}
          </div>

          <div className="space-y-3 rounded-xl border border-divider-regular bg-background-section p-4 lg:col-span-5">
            <div className="text-xs font-semibold text-text-primary">上传策略与元信息</div>
            <Field label="目标目录前缀">
              <Input
                value={targetPrefix}
                onChange={(event) => setTargetPrefix(event.target.value)}
                placeholder="例如 apk/android-prod"
              />
            </Field>
            <div className="grid grid-cols-2 gap-2.5">
              <Field label="访问权限 (ACL)">
                <Select
                  value={acl}
                  onChange={setAcl}
                  options={[
                    { value: 'default', label: '继承桶策略' },
                    { value: 'private', label: '私有读写' },
                    { value: 'public-read', label: '公有读私有写' },
                  ]}
                />
              </Field>
              <Field label="存储类型">
                <Select
                  value={storageClass}
                  onChange={setStorageClass}
                  options={[
                    { value: 'STANDARD', label: '标准存储' },
                    { value: 'STANDARD_IA', label: '低频存储' },
                    { value: 'ARCHIVE', label: '归档存储' },
                    { value: 'INTELLIGENT_TIERING', label: '智能分层' },
                  ]}
                />
              </Field>
            </div>
            <Field label="Cache-Control">
              <Input
                value={cacheControl}
                onChange={(event) => setCacheControl(event.target.value)}
                placeholder="例如 public, max-age=3600"
              />
            </Field>
            {mode === 'sts' && (
              <>
                <div className="flex items-center justify-between text-xs">
                  <span className="text-text-secondary">自动识别 Content-Type</span>
                  <Checkbox checked={autoDetectContentType} onChange={setAutoDetectContentType} />
                </div>
                <div className="flex items-center justify-between text-xs">
                  <span className="text-text-secondary">服务端中转模式（无公网直连时启用）</span>
                  <Checkbox checked={useProxyFallback} onChange={setUseProxyFallback} />
                </div>
              </>
            )}
            {bucket.cdn_domain && bucket.cdn_refresh_enabled && canRefreshCdn && (
              <div className="rounded-lg border border-divider-accent bg-state-accent-hover p-2.5">
                <div className="flex items-start gap-2">
                  <Checkbox checked={autoPurgeCdn} onChange={setAutoPurgeCdn} />
                  <div className="text-xs">
                    <div className="font-medium text-text-primary">上传完成后自动触发 CDN 刷新</div>
                    <div className="mt-0.5 text-text-tertiary">关联域名：{bucket.cdn_domain}</div>
                  </div>
                </div>
              </div>
            )}
          </div>
        </div>

        <div className="flex items-center justify-between border-t border-divider-regular pt-3">
          <div className="flex items-center gap-1.5 text-xs text-text-success">
            <span className="icon-[ri--shield-check-line]" />
            {useProxyFallback
              ? '当前使用服务端代理中转上传'
              : '基于最小权限 STS 临时凭证直传，仅授权目标前缀'}
          </div>
          <div className="flex gap-2">
            <Button variant="secondary" disabled={uploading} onClick={onClose}>
              关闭
            </Button>
            {mode === 'sts' ? (
              <Button variant="primary" disabled={uploading || queue.length === 0} onClick={startUploadQueue}>
                {uploading ? '上传中...' : `开始上传 (${queue.length})`}
              </Button>
            ) : (
              <Button
                variant="primary"
                disabled={importMutation.isPending || !fileCenterSourcePath.trim()}
                onClick={() => importMutation.mutate()}
              >
                {importMutation.isPending ? '导入中...' : '立即导入到 COS'}
              </Button>
            )}
          </div>
        </div>
      </div>
    </Dialog>
  )
}
