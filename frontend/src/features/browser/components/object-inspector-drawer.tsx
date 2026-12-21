import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import QRCode from 'qrcode'
import { useEffect, useState } from 'react'
import {
  Badge,
  Button,
  Divider,
  Field,
  Input,
  Loading,
  Panel,
  SegmentedControl,
  Select,
  Tabs,
  copyToClipboard,
  errorMessage,
  formatDateTime,
  toast,
} from '@tasknexus/plugin-sdk'
import {
  aclLabel,
  formatFileSize,
  storageClassLabel,
  tencentCosApi,
  tencentCosKeys,
  type CosBucketItem,
  type CosObjectEntry,
  type CosPresignResult,
} from '@/service/tencent-cos'

type ObjectInspectorDrawerProps = {
  bucket: CosBucketItem
  entry: CosObjectEntry
  canWrite: boolean
  canDelete: boolean
  canRefreshCdn: boolean
  onClose: () => void
  onDownload: (entry: CosObjectEntry) => void
  onEditText: (entry: CosObjectEntry) => void
  onMoveCopy: (entry: CosObjectEntry) => void
  onDelete: (entry: CosObjectEntry) => void
}

const EXPIRES_OPTIONS = [
  { value: '900', label: '15分钟' },
  { value: '3600', label: '1小时' },
  { value: '86400', label: '24小时' },
  { value: '604800', label: '7天' },
]

export function ObjectInspectorDrawer({
  bucket,
  entry,
  canWrite,
  canDelete,
  canRefreshCdn,
  onClose,
  onDownload,
  onEditText,
  onMoveCopy,
  onDelete,
}: ObjectInspectorDrawerProps) {
  const queryClient = useQueryClient()
  const [activeTab, setActiveTab] = useState<'overview' | 'meta' | 'versions'>('overview')
  const [expiresSeconds, setExpiresSeconds] = useState('3600')
  const [presignResult, setPresignResult] = useState<CosPresignResult | null>(null)
  const [qrDataUrl, setQrDataUrl] = useState('')

  const [contentType, setContentType] = useState('')
  const [cacheControl, setCacheControl] = useState('')
  const [contentDisposition, setContentDisposition] = useState('')
  const [acl, setAcl] = useState('default')
  const [storageClass, setStorageClass] = useState('STANDARD')
  const [customMetaText, setCustomMetaText] = useState('')

  const metaQuery = useQuery({
    queryKey: tencentCosKeys.objectMeta(bucket.id, entry.path),
    queryFn: () => tencentCosApi.getObjectMeta(bucket.id, entry.path),
  })

  const versionsQuery = useQuery({
    queryKey: tencentCosKeys.objectVersions(bucket.id, entry.path),
    queryFn: () => tencentCosApi.listObjectVersions(bucket.id, entry.path),
    enabled: activeTab === 'versions',
  })

  useEffect(() => {
    setPresignResult(null)
    setQrDataUrl('')
  }, [bucket.id, entry.path])

  useEffect(() => {
    const meta = metaQuery.data
    if (!meta) return
    setContentType(meta.content_type || '')
    setCacheControl(meta.cache_control || '')
    setContentDisposition(meta.content_disposition || '')
    setAcl(meta.acl || 'default')
    setStorageClass(meta.storage_class || 'STANDARD')
    const pairs = Object.entries(meta.metadata || {}).map(([key, value]) => `${key}=${value}`)
    setCustomMetaText(pairs.join('\n'))
  }, [metaQuery.data])

  const presignMutation = useMutation({
    mutationFn: (seconds: number) =>
      tencentCosApi.presignObject(bucket.id, {
        path: entry.path,
        method: 'GET',
        expires_seconds: seconds,
      }),
    onSuccess: async (result) => {
      setPresignResult(result)
      const dataUrl = await QRCode.toDataURL(result.signed_url, { width: 140, margin: 1 })
      setQrDataUrl(dataUrl)
    },
    onError: (error) => toast.error(errorMessage(error, '生成预签名临时链接失败')),
  })

  useEffect(() => {
    presignMutation.mutate(Number(expiresSeconds))
  }, [bucket.id, entry.path, expiresSeconds])

  const updateMetaMutation = useMutation({
    mutationFn: () => {
      const metadata: Record<string, string> = {}
      for (const line of customMetaText.split('\n')) {
        const trimmed = line.trim()
        if (!trimmed || !trimmed.includes('=')) continue
        const splitIndex = trimmed.indexOf('=')
        const key = trimmed.slice(0, splitIndex).trim()
        const value = trimmed.slice(splitIndex + 1).trim()
        if (key) metadata[key] = value
      }
      return tencentCosApi.updateObjectMeta(bucket.id, {
        path: entry.path,
        content_type: contentType.trim(),
        cache_control: cacheControl.trim(),
        content_disposition: contentDisposition.trim(),
        acl,
        storage_class: storageClass,
        metadata,
      })
    },
    onSuccess: () => {
      toast.success('对象元信息与权限已更新')
      void queryClient.invalidateQueries({ queryKey: tencentCosKeys.objectMeta(bucket.id, entry.path) })
    },
    onError: (error) => toast.error(errorMessage(error, '更新对象元信息失败')),
  })

  const refreshCdnMutation = useMutation({
    mutationFn: () =>
      tencentCosApi.refreshCdn(bucket.id, {
        mode: 'url',
        targets: [entry.path],
      }),
    onSuccess: (result) => {
      toast.success(`已提交 CDN 刷新任务（TaskId: ${result.task_id || '已受理'}）`)
    },
    onError: (error) => toast.error(errorMessage(error, '刷新 CDN 缓存失败')),
  })

  const meta = metaQuery.data

  return (
    <Panel className="flex h-full flex-col gap-4 p-4">
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0">
          <div className="text-xs text-text-tertiary">对象详情</div>
          <div className="truncate text-sm font-semibold text-text-primary" title={entry.name}>
            {entry.name}
          </div>
        </div>
        <Button variant="ghost" size="small" onClick={onClose}>
          <span className="icon-[ri--close-line] text-base" />
        </Button>
      </div>

      <Tabs
        value={activeTab}
        onChange={(value) => setActiveTab(value as 'overview' | 'meta' | 'versions')}
        items={[
          { value: 'overview', label: '概览与分享' },
          { value: 'meta', label: '元信息与 ACL' },
          { value: 'versions', label: '历史版本' },
        ]}
      />

      {activeTab === 'overview' && (
        <div className="flex flex-1 flex-col gap-4 overflow-y-auto">
          <div className="rounded-lg border border-divider-regular bg-background-section p-3">
            <div className="text-xs text-text-tertiary">对象 Key</div>
            <div className="mt-1 break-all text-xs text-text-primary">{meta?.full_key || entry.full_key}</div>
            <div className="mt-3 grid grid-cols-2 gap-3 text-xs">
              <div>
                <div className="text-text-tertiary">大小</div>
                <div className="mt-0.5 font-medium tabular-nums text-text-primary">
                  {formatFileSize(meta?.size ?? entry.size)}
                </div>
              </div>
              <div>
                <div className="text-text-tertiary">存储类型</div>
                <div className="mt-0.5 font-medium text-text-primary">
                  {storageClassLabel(meta?.storage_class || entry.storage_class)}
                </div>
              </div>
              <div>
                <div className="text-text-tertiary">ETag</div>
                <div className="mt-0.5 truncate text-text-secondary" title={meta?.etag || entry.etag}>
                  {meta?.etag || entry.etag || '—'}
                </div>
              </div>
              <div>
                <div className="text-text-tertiary">访问权限</div>
                <div className="mt-0.5">
                  <Badge tone={meta?.acl === 'public-read' ? 'blue' : 'gray'}>
                    {aclLabel(meta?.acl || 'default')}
                  </Badge>
                </div>
              </div>
            </div>
          </div>

          <div className="space-y-2">
            <div className="flex items-center justify-between">
              <span className="text-xs font-medium text-text-secondary">公网与 CDN 链接</span>
              {bucket.cdn_domain ? (
                <Badge tone="blue">CDN 已加速</Badge>
              ) : (
                <Badge tone="gray">COS 源站</Badge>
              )}
            </div>
            <div className="flex gap-2">
              <Input readOnly value={entry.public_url} className="text-xs" />
              <Button
                variant="secondary"
                size="small"
                onClick={() => {
                  void copyToClipboard(entry.public_url)
                  toast.success('已复制访问链接')
                }}
              >
                复制
              </Button>
            </div>
            <div className="flex flex-wrap gap-2">
              <Button
                variant="tertiary"
                size="small"
                onClick={() => {
                  void copyToClipboard(entry.cos_uri)
                  toast.success('已复制 COS URI')
                }}
              >
                复制 cos:// 路径
              </Button>
              {bucket.cdn_domain && bucket.cdn_refresh_enabled && canRefreshCdn && (
                <Button
                  variant="secondary"
                  size="small"
                  disabled={refreshCdnMutation.isPending}
                  onClick={() => refreshCdnMutation.mutate()}
                >
                  <span className="icon-[ri--refresh-line] mr-1" />
                  刷新 CDN 缓存
                </Button>
              )}
            </div>
          </div>

          <Divider />

          <div className="space-y-2.5">
            <div className="text-xs font-medium text-text-secondary">预签名临时分享</div>
            <SegmentedControl
              value={expiresSeconds}
              onChange={setExpiresSeconds}
              options={EXPIRES_OPTIONS}
            />
            {presignMutation.isPending ? (
              <Loading label="正在签发临时链接..." />
            ) : (
              presignResult && (
                <div className="flex items-start gap-3">
                  <div className="min-w-0 flex-1 space-y-2">
                    <div className="max-h-20 overflow-y-auto break-all rounded-md border border-divider-regular bg-background-section p-2 text-xs text-text-secondary">
                      {presignResult.signed_url}
                    </div>
                    <Button
                      variant="secondary"
                      size="small"
                      className="w-full"
                      onClick={() => {
                        void copyToClipboard(presignResult.signed_url)
                        toast.success('已复制预签名临时链接')
                      }}
                    >
                      <span className="icon-[ri--file-copy-line] mr-1" />
                      复制预签名链接
                    </Button>
                  </div>
                  {qrDataUrl && (
                    <div className="flex shrink-0 flex-col items-center rounded-lg border border-divider-regular bg-background-default p-2">
                      <img src={qrDataUrl} alt="扫码下载二维码" className="h-24 w-24" />
                      <span className="mt-1 text-2xs text-text-tertiary">手机扫码下载</span>
                    </div>
                  )}
                </div>
              )
            )}
          </div>
        </div>
      )}

      {activeTab === 'meta' && (
        <div className="flex flex-1 flex-col gap-3 overflow-y-auto">
          {metaQuery.isLoading ? (
            <Loading label="加载对象属性..." />
          ) : (
            <>
              <Field label="Content-Type">
                <Input
                  value={contentType}
                  disabled={!canWrite || !bucket.allow_write}
                  onChange={(event) => setContentType(event.target.value)}
                />
              </Field>
              <Field label="Cache-Control">
                <Input
                  value={cacheControl}
                  placeholder="例如 public, max-age=3600"
                  disabled={!canWrite || !bucket.allow_write}
                  onChange={(event) => setCacheControl(event.target.value)}
                />
              </Field>
              <Field label="Content-Disposition">
                <Input
                  value={contentDisposition}
                  placeholder="可选 attachment; filename=..."
                  disabled={!canWrite || !bucket.allow_write}
                  onChange={(event) => setContentDisposition(event.target.value)}
                />
              </Field>
              <div className="grid grid-cols-2 gap-3">
                <Field label="访问权限 (ACL)">
                  <Select
                    value={acl}
                    disabled={!canWrite || !bucket.allow_write}
                    onChange={setAcl}
                    options={[
                      { value: 'default', label: '继承存储桶策略' },
                      { value: 'private', label: '私有读写' },
                      { value: 'public-read', label: '公有读私有写' },
                    ]}
                  />
                </Field>
                <Field label="存储类型">
                  <Select
                    value={storageClass}
                    disabled={!canWrite || !bucket.allow_write}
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
              <Field label="自定义元数据 (每行 key=value，自动附加 x-cos-meta-)">
                <textarea
                  rows={4}
                  value={customMetaText}
                  disabled={!canWrite || !bucket.allow_write}
                  onChange={(event) => setCustomMetaText(event.target.value)}
                  className="w-full rounded-md border border-divider-regular bg-background-default p-2 text-xs text-text-primary focus-ring"
                  placeholder="version=2.15.0"
                />
              </Field>
              {canWrite && bucket.allow_write && (
                <Button
                  variant="primary"
                  size="small"
                  disabled={updateMetaMutation.isPending}
                  onClick={() => updateMetaMutation.mutate()}
                >
                  保存元信息与权限
                </Button>
              )}
            </>
          )}
        </div>
      )}

      {activeTab === 'versions' && (
        <div className="flex flex-1 flex-col gap-2 overflow-y-auto">
          {versionsQuery.isLoading ? (
            <Loading label="加载历史版本..." />
          ) : (versionsQuery.data ?? []).length === 0 ? (
            <div className="rounded-lg border border-divider-regular bg-background-section p-4 text-center text-xs text-text-tertiary">
              当前存储桶未开启版本控制，或该对象暂无多版本记录。
            </div>
          ) : (
            (versionsQuery.data ?? []).map((version) => (
              <div
                key={version.version_id}
                className="flex items-center justify-between rounded-lg border border-divider-regular bg-background-section p-2.5 text-xs"
              >
                <div className="min-w-0">
                  <div className="flex items-center gap-1.5">
                    <span className="truncate font-medium text-text-primary">{version.version_id}</span>
                    {version.is_latest && <Badge tone="green">当前版本</Badge>}
                  </div>
                  <div className="mt-1 tabular-nums text-text-tertiary">
                    {formatFileSize(version.size)} ·{' '}
                    {version.mtime_ms ? formatDateTime(new Date(version.mtime_ms).toISOString()) : '—'}
                  </div>
                </div>
              </div>
            ))
          )}
        </div>
      )}

      <Divider />

      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex gap-2">
          <Button variant="primary" size="small" onClick={() => onDownload(entry)}>
            <span className="icon-[ri--download-2-line] mr-1" />
            下载
          </Button>
          <Button variant="secondary" size="small" onClick={() => onEditText(entry)}>
            预览 / 编辑
          </Button>
          {canWrite && bucket.allow_write && (
            <Button variant="secondary" size="small" onClick={() => onMoveCopy(entry)}>
              复制 / 移动
            </Button>
          )}
        </div>
        {canDelete && bucket.allow_delete && (
          <Button variant="ghost" tone="destructive" size="small" onClick={() => onDelete(entry)}>
            删除
          </Button>
        )}
      </div>
    </Panel>
  )
}
