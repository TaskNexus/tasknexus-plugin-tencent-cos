import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useEffect, useMemo, useState } from 'react'
import { useNavigate, useSearchParams } from 'react-router'
import {
  Badge,
  Button,
  Checkbox,
  Dialog,
  EmptyState,
  Field,
  Input,
  Loading,
  Panel,
  Select,
  StatusDot,
  buildPluginConfigPath,
  confirm,
  copyToClipboard,
  errorMessage,
  formatDateTime,
  toast,
  useCurrentProjectId,
  usePermission,
} from '@tasknexus/plugin-sdk'
import {
  formatFileSize,
  storageClassLabel,
  tencentCosApi,
  tencentCosKeys,
  type CosObjectEntry,
} from '@/service/tencent-cos'
import { AuditLogDialog } from '../components/audit-log-dialog'
import { CdnRefreshDialog } from '../components/cdn-refresh-dialog'
import { ObjectInspectorDrawer } from '../components/object-inspector-drawer'
import { TextEditorDialog } from '../components/text-editor-dialog'
import { UploadImportDialog } from '../components/upload-import-dialog'

function entryIconClass(entry: CosObjectEntry): string {
  if (entry.is_dir) return 'icon-[ri--folder-3-fill] text-text-warning'
  const lower = entry.name.toLowerCase()
  if (lower.endsWith('.apk') || lower.endsWith('.ipa')) return 'icon-[ri--android-line] text-text-accent'
  if (lower.endsWith('.json') || lower.endsWith('.yaml') || lower.endsWith('.yml')) {
    return 'icon-[ri--braces-line] text-text-secondary'
  }
  if (lower.endsWith('.txt') || lower.endsWith('.md') || lower.endsWith('.log')) {
    return 'icon-[ri--file-text-line] text-text-secondary'
  }
  if (/\.(png|jpe?g|webp|gif|svg)$/i.test(lower)) return 'icon-[ri--image-line] text-text-accent'
  return 'icon-[ri--file-3-line] text-text-tertiary'
}

export default function CosBrowserPage() {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const currentProjectId = useCurrentProjectId()
  const [searchParams, setSearchParams] = useSearchParams()

  const canWrite = usePermission('tencent_cos.write')
  const canDelete = usePermission('tencent_cos.delete')
  const canRefreshCdn = usePermission('tencent_cos.cdn_refresh')
  const canManage = usePermission('tencent_cos.manage')

  const requestedBucketRef = searchParams.get('bucket') || ''
  const currentPath = (searchParams.get('path') || '').replace(/^\/+|\/+$/g, '')

  const [searchInput, setSearchInput] = useState('')
  const [activeSearch, setActiveSearch] = useState('')
  const [selectedPaths, setSelectedPaths] = useState<string[]>([])
  const [inspectedEntry, setInspectedEntry] = useState<CosObjectEntry | null>(null)
  const [loadedEntries, setLoadedEntries] = useState<CosObjectEntry[]>([])
  const [continuationToken, setContinuationToken] = useState('')

  const [uploadOpen, setUploadOpen] = useState(false)
  const [mkdirOpen, setMkdirOpen] = useState(false)
  const [newDirName, setNewDirName] = useState('')
  const [moveTarget, setMoveTarget] = useState<CosObjectEntry | null>(null)
  const [moveDestPath, setMoveDestPath] = useState('')
  const [moveMode, setMoveMode] = useState<'move' | 'copy'>('move')
  const [editorEntry, setEditorEntry] = useState<CosObjectEntry | null>(null)
  const [cdnOpen, setCdnOpen] = useState(false)
  const [auditOpen, setAuditOpen] = useState(false)

  const bucketsQuery = useQuery({
    queryKey: tencentCosKeys.buckets(currentProjectId, false),
    queryFn: () => tencentCosApi.listBuckets({ project_id: currentProjectId ?? undefined }),
  })

  const buckets = bucketsQuery.data ?? []

  const activeBucket = useMemo(() => {
    if (buckets.length === 0) return null
    if (requestedBucketRef) {
      const matched = buckets.find(
        (item) => item.slug === requestedBucketRef || String(item.id) === requestedBucketRef,
      )
      if (matched) return matched
    }
    return buckets.find((item) => item.is_default) ?? buckets[0]
  }, [buckets, requestedBucketRef])

  useEffect(() => {
    setSearchInput('')
    setActiveSearch('')
    setSelectedPaths([])
    setInspectedEntry(null)
    setContinuationToken('')
    setLoadedEntries([])
  }, [activeBucket?.id, currentPath])

  const objectsQuery = useQuery({
    queryKey: tencentCosKeys.objects(activeBucket?.id ?? '', currentPath, activeSearch, continuationToken),
    queryFn: () =>
      tencentCosApi.listObjects(activeBucket!.id, {
        path: currentPath,
        search: activeSearch,
        continuation_token: continuationToken || undefined,
      }),
    enabled: Boolean(activeBucket),
  })

  const corsQuery = useQuery({
    queryKey: tencentCosKeys.cors(activeBucket?.id ?? ''),
    queryFn: () => tencentCosApi.inspectCors(activeBucket!.id),
    enabled: Boolean(activeBucket),
    retry: false,
  })

  useEffect(() => {
    if (!objectsQuery.data) return
    if (!continuationToken) {
      setLoadedEntries(objectsQuery.data.entries)
    } else {
      setLoadedEntries((previous) => {
        const seen = new Set(previous.map((item) => item.full_key))
        const appended = objectsQuery.data!.entries.filter((item) => !seen.has(item.full_key))
        return [...previous, ...appended]
      })
    }
  }, [objectsQuery.data, continuationToken])

  const navigateTo = (nextPath: string, nextBucketSlug?: string) => {
    const clean = nextPath.replace(/^\/+|\/+$/g, '')
    const slug = nextBucketSlug ?? activeBucket?.slug ?? ''
    const nextParams = new URLSearchParams()
    if (slug) nextParams.set('bucket', slug)
    if (clean) nextParams.set('path', clean)
    setSearchParams(nextParams)
  }

  const refreshObjects = () => {
    if (!activeBucket) return
    setContinuationToken('')
    setSelectedPaths([])
    void queryClient.invalidateQueries({
      queryKey: ['tencent-cos', 'objects', activeBucket.id],
    })
  }

  const mkdirMutation = useMutation({
    mutationFn: () => {
      const cleanName = newDirName.trim().replace(/^\/+|\/+$/g, '')
      const fullPath = currentPath ? `${currentPath}/${cleanName}` : cleanName
      return tencentCosApi.mkdir(activeBucket!.id, fullPath)
    },
    onSuccess: () => {
      toast.success('目录已创建')
      setNewDirName('')
      setMkdirOpen(false)
      refreshObjects()
    },
    onError: (error) => toast.error(errorMessage(error, '创建目录失败')),
  })

  const copyMoveMutation = useMutation({
    mutationFn: () =>
      tencentCosApi.copyOrMove(
        activeBucket!.id,
        moveTarget!.path,
        moveDestPath.trim().replace(/^\/+/, ''),
        moveMode === 'move',
      ),
    onSuccess: () => {
      toast.success(moveMode === 'move' ? '对象已移动' : '对象已复制')
      setMoveTarget(null)
      setMoveDestPath('')
      setInspectedEntry(null)
      refreshObjects()
    },
    onError: (error) => toast.error(errorMessage(error, '对象操作失败')),
  })

  const deleteMutation = useMutation({
    mutationFn: ({ paths, recursive }: { paths: string[]; recursive: boolean }) =>
      tencentCosApi.deleteObjects(activeBucket!.id, paths, recursive),
    onSuccess: (result) => {
      toast.success(`已删除 ${result.deleted_count} 个对象`)
      setInspectedEntry(null)
      refreshObjects()
    },
    onError: (error) => toast.error(errorMessage(error, '删除对象失败')),
  })

  const handleDownload = async (entry: CosObjectEntry) => {
    if (!activeBucket) return
    try {
      const blob = await tencentCosApi.fetchObjectBlob(activeBucket.id, entry.path)
      const objectUrl = URL.createObjectURL(blob)
      const anchor = document.createElement('a')
      anchor.href = objectUrl
      anchor.download = entry.name
      document.body.appendChild(anchor)
      anchor.click()
      anchor.remove()
      window.setTimeout(() => URL.revokeObjectURL(objectUrl), 1000)
    } catch (error) {
      toast.error(errorMessage(error, '下载对象失败'))
    }
  }

  const requestDelete = async (targets: CosObjectEntry[]) => {
    const hasDir = targets.some((item) => item.is_dir)
    const ok = await confirm({
      title: `确认删除选中的 ${targets.length} 项？`,
      description: hasDir
        ? '包含目录对象，删除将递归清空该目录下的全部文件且不可恢复。'
        : '删除后对象将无法找回（除非存储桶开启版本控制）。',
      confirmText: '确认删除',
      destructive: true,
    })
    if (!ok) return
    deleteMutation.mutate({
      paths: targets.map((item) => (item.is_dir ? `${item.path}/` : item.path)),
      recursive: hasDir,
    })
  }

  const breadcrumbs = useMemo(() => {
    if (!currentPath) return []
    const segments = currentPath.split('/').filter(Boolean)
    return segments.map((segment, index) => ({
      label: segment,
      path: segments.slice(0, index + 1).join('/'),
    }))
  }, [currentPath])

  if (bucketsQuery.isLoading) {
    return <Loading label="加载腾讯云 COS 存储桶..." />
  }

  if (!activeBucket) {
    return (
      <Panel className="p-10">
        <EmptyState
          icon="icon-[ri--cloud-line]"
          title="尚未配置可用的腾讯云 COS 存储桶"
          description="请先前往插件全局设置或项目设置中配置腾讯云账号凭证（SecretId / SecretKey）并接入存储桶。"
        />
        {canManage && (
          <div className="mt-4 flex justify-center">
            <Button
              variant="primary"
              onClick={() => navigate(buildPluginConfigPath('tencent_cos'))}
            >
              前往配置腾讯云 COS
            </Button>
          </div>
        )}
      </Panel>
    )
  }

  const allChecked =
    loadedEntries.length > 0 && loadedEntries.every((item) => selectedPaths.includes(item.path))

  return (
    <div className="flex flex-col gap-4">
      <Panel className="space-y-3 p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-2">
            <div className="w-72">
              <Select
                value={String(activeBucket.id)}
                onChange={(nextId) => {
                  const target = buckets.find((item) => String(item.id) === nextId)
                  if (target) navigateTo('', target.slug)
                }}
                options={buckets.map((item) => ({
                  value: String(item.id),
                  label: `${item.bucket_name} (${item.name})`,
                }))}
              />
            </div>
            <Badge tone="gray">{activeBucket.region}</Badge>
            <Badge tone={activeBucket.scope === 'project' ? 'blue' : 'gray'}>
              {activeBucket.scope === 'project'
                ? `项目专属 · ${activeBucket.project_name || '当前项目'}`
                : '全局共享'}
            </Badge>
            {activeBucket.cdn_domain && (
              <Badge tone="blue">CDN: {activeBucket.cdn_domain.replace(/^https?:\/\//, '')}</Badge>
            )}
            {activeBucket.root_prefix && (
              <Badge tone="gray">根前缀: {activeBucket.root_prefix}/</Badge>
            )}
            {corsQuery.data && (
              <span
                className="inline-flex items-center gap-1.5 rounded-full border border-divider-regular px-2.5 py-0.5 text-xs text-text-secondary"
                title={
                  corsQuery.data.cors_ready === null
                    ? '当前子账号无 GetBucketCORS 查询权限，如前端直传跨域失败可在上传弹窗勾选「服务端中转模式」'
                    : undefined
                }
              >
                <StatusDot
                  tone={
                    corsQuery.data.cors_ready === true
                      ? 'success'
                      : corsQuery.data.cors_ready === false
                        ? 'warning'
                        : 'normal'
                  }
                />
                {corsQuery.data.cors_ready === true
                  ? 'CORS 就绪'
                  : corsQuery.data.cors_ready === false
                    ? '缺少 CORS'
                    : 'CORS 未知'}
              </span>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Button variant="secondary" size="small" onClick={() => setAuditOpen(true)}>
              <span className="icon-[ri--history-line] mr-1" />
              审计日志
            </Button>
            {canRefreshCdn && activeBucket.cdn_refresh_enabled && (
              <Button variant="secondary" size="small" onClick={() => setCdnOpen(true)}>
                <span className="icon-[ri--refresh-line] mr-1" />
                CDN 刷新
              </Button>
            )}
            {canManage && (
              <Button
                variant="secondary"
                size="small"
                onClick={() => navigate(buildPluginConfigPath('tencent_cos'))}
              >
                <span className="icon-[ri--settings-3-line] mr-1" />
                管理配置
              </Button>
            )}
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-divider-subtle pt-3">
          <div className="flex min-w-0 flex-wrap items-center gap-1 text-xs">
            <button
              type="button"
              onClick={() => navigateTo('')}
              className="inline-flex items-center gap-1 rounded px-1.5 py-1 text-text-secondary hover:bg-state-base-hover hover:text-text-primary"
            >
              <span className="icon-[ri--home-4-line]" />
              根目录
            </button>
            {breadcrumbs.map((crumb) => (
              <span key={crumb.path} className="inline-flex items-center gap-1">
                <span className="text-text-quaternary">/</span>
                <button
                  type="button"
                  onClick={() => navigateTo(crumb.path)}
                  className="rounded px-1.5 py-1 text-text-secondary hover:bg-state-base-hover hover:text-text-primary"
                >
                  {crumb.label}
                </button>
              </span>
            ))}
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <div className="flex items-center gap-1.5">
              <Input
                value={searchInput}
                onChange={(event) => setSearchInput(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter') {
                    setContinuationToken('')
                    setActiveSearch(searchInput.trim())
                  }
                }}
                placeholder="按前缀或文件名过滤..."
                className="w-52"
              />
              {activeSearch && (
                <Button
                  variant="ghost"
                  size="small"
                  onClick={() => {
                    setSearchInput('')
                    setActiveSearch('')
                  }}
                >
                  清除
                </Button>
              )}
            </div>

            {selectedPaths.length > 0 && canDelete && activeBucket.allow_delete && (
              <Button
                variant="secondary" tone="destructive"
                size="small"
                onClick={() => {
                  const targets = loadedEntries.filter((item) => selectedPaths.includes(item.path))
                  void requestDelete(targets)
                }}
              >
                删除选中 ({selectedPaths.length})
              </Button>
            )}
            {canWrite && activeBucket.allow_write && (
              <>
                <Button variant="primary" size="small" onClick={() => setUploadOpen(true)}>
                  <span className="icon-[ri--upload-cloud-2-line] mr-1" />
                  上传文件 (STS 直传)
                </Button>
                <Button variant="secondary" size="small" onClick={() => setMkdirOpen(true)}>
                  <span className="icon-[ri--folder-add-line] mr-1" />
                  新建目录
                </Button>
              </>
            )}
            <Button variant="secondary" size="small" onClick={refreshObjects} title="刷新列表">
              <span className="icon-[ri--refresh-line]" />
            </Button>
          </div>
        </div>
      </Panel>

      <div className="grid grid-cols-1 gap-4 xl:grid-cols-12">
        <Panel className={inspectedEntry ? 'overflow-hidden xl:col-span-8' : 'overflow-hidden xl:col-span-12'}>
          {objectsQuery.isLoading && !continuationToken ? (
            <div className="p-8">
              <Loading label="加载对象列表..." />
            </div>
          ) : loadedEntries.length === 0 ? (
            <div className="p-10">
              <EmptyState
                icon="icon-[ri--folder-open-line]"
                title="当前目录为空"
                description="可点击右上角「上传文件 (STS 直传)」或「新建目录」开始管理云端对象。"
              />
            </div>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full text-left text-xs">
                <thead className="border-b border-divider-regular bg-background-section text-text-tertiary">
                  <tr>
                    <th className="w-9 px-3 py-2.5">
                      <Checkbox
                        checked={allChecked}
                        onChange={(checked) =>
                          setSelectedPaths(checked ? loadedEntries.map((item) => item.path) : [])
                        }
                      />
                    </th>
                    <th className="px-3 py-2.5 font-medium">名称</th>
                    <th className="whitespace-nowrap px-3 py-2.5 font-medium">大小</th>
                    <th className="whitespace-nowrap px-3 py-2.5 font-medium">存储类型</th>
                    <th className="whitespace-nowrap px-3 py-2.5 font-medium">最后修改时间</th>
                    <th className="whitespace-nowrap px-3 py-2.5 text-right font-medium">操作</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-divider-subtle">
                  {loadedEntries.map((entry) => {
                    const isSelected = inspectedEntry?.path === entry.path
                    const isChecked = selectedPaths.includes(entry.path)
                    return (
                      <tr
                        key={entry.full_key}
                        onClick={() => {
                          if (entry.is_dir) {
                            navigateTo(entry.path)
                          } else {
                            setInspectedEntry(entry)
                          }
                        }}
                        className={
                          isSelected
                            ? 'cursor-pointer bg-state-accent-hover'
                            : 'cursor-pointer hover:bg-background-default-hover'
                        }
                      >
                        <td
                          className="px-3 py-2.5"
                          onClick={(event) => event.stopPropagation()}
                        >
                          <Checkbox
                            checked={isChecked}
                            onChange={(checked) => {
                              setSelectedPaths((previous) =>
                                checked
                                  ? [...previous, entry.path]
                                  : previous.filter((path) => path !== entry.path),
                              )
                            }}
                          />
                        </td>
                        <td className="px-3 py-2.5">
                          <div className="flex items-center gap-2">
                            <span className={`${entryIconClass(entry)} shrink-0 text-base`} />
                            <span className="truncate font-medium text-text-primary">
                              {entry.is_dir ? `${entry.name}/` : entry.name}
                            </span>
                          </div>
                        </td>
                        <td className="whitespace-nowrap px-3 py-2.5 tabular-nums text-text-secondary">
                          {entry.is_dir ? '—' : formatFileSize(entry.size)}
                        </td>
                        <td className="whitespace-nowrap px-3 py-2.5">
                          {entry.is_dir ? (
                            <span className="text-text-tertiary">目录</span>
                          ) : (
                            <Badge tone="gray">{storageClassLabel(entry.storage_class)}</Badge>
                          )}
                        </td>
                        <td className="whitespace-nowrap px-3 py-2.5 tabular-nums text-text-tertiary">
                          {entry.mtime_ms ? formatDateTime(new Date(entry.mtime_ms).toISOString()) : '—'}
                        </td>
                        <td
                          className="whitespace-nowrap px-3 py-2.5 text-right"
                          onClick={(event) => event.stopPropagation()}
                        >
                          <div className="inline-flex items-center gap-1">
                            {!entry.is_dir && (
                              <>
                                <Button
                                  variant="ghost"
                                  size="small"
                                  title="复制公网/CDN 链接"
                                  onClick={() => {
                                    void copyToClipboard(entry.public_url)
                                    toast.success('已复制访问链接')
                                  }}
                                >
                                  <span className="icon-[ri--link-m]" />
                                </Button>
                                <Button
                                  variant="ghost"
                                  size="small"
                                  title="查看详情与预签名分享"
                                  onClick={() => setInspectedEntry(entry)}
                                >
                                  <span className="icon-[ri--share-forward-line]" />
                                </Button>
                                <Button
                                  variant="ghost"
                                  size="small"
                                  title="在线预览编辑"
                                  onClick={() => setEditorEntry(entry)}
                                >
                                  <span className="icon-[ri--edit-box-line]" />
                                </Button>
                              </>
                            )}
                            {canDelete && activeBucket.allow_delete && (
                              <Button
                                variant="ghost" tone="destructive"
                                size="small"
                                title="删除"
                                onClick={() => void requestDelete([entry])}
                              >
                                <span className="icon-[ri--delete-bin-line]" />
                              </Button>
                            )}
                          </div>
                        </td>
                      </tr>
                    )
                  })}
                </tbody>
              </table>
            </div>
          )}

          <div className="flex items-center justify-between border-t border-divider-subtle px-4 py-2.5 text-xs text-text-tertiary">
            <span>已加载 {loadedEntries.length} 项 · ListObjectsV2 分页</span>
            {objectsQuery.data?.is_truncated && objectsQuery.data.next_continuation_token && (
              <Button
                variant="secondary"
                size="small"
                disabled={objectsQuery.isFetching}
                onClick={() => setContinuationToken(objectsQuery.data!.next_continuation_token)}
              >
                加载更多
              </Button>
            )}
          </div>
        </Panel>

        {inspectedEntry && (
          <div className="xl:col-span-4">
            <ObjectInspectorDrawer
              bucket={activeBucket}
              entry={inspectedEntry}
              canWrite={canWrite}
              canDelete={canDelete}
              canRefreshCdn={canRefreshCdn}
              onClose={() => setInspectedEntry(null)}
              onDownload={handleDownload}
              onEditText={(target) => setEditorEntry(target)}
              onMoveCopy={(target) => {
                setMoveTarget(target)
                setMoveDestPath(target.path)
                setMoveMode('move')
              }}
              onDelete={(target) => void requestDelete([target])}
            />
          </div>
        )}
      </div>

      <UploadImportDialog
        open={uploadOpen}
        bucket={activeBucket}
        currentPath={currentPath}
        canRefreshCdn={canRefreshCdn}
        onClose={() => setUploadOpen(false)}
        onCompleted={refreshObjects}
      />

      <TextEditorDialog
        open={Boolean(editorEntry)}
        bucket={activeBucket}
        entry={editorEntry}
        canWrite={canWrite}
        onClose={() => setEditorEntry(null)}
        onSaved={refreshObjects}
      />

      <CdnRefreshDialog
        open={cdnOpen}
        bucket={activeBucket}
        initialTargets={currentPath ? `${currentPath}/` : ''}
        onClose={() => setCdnOpen(false)}
      />

      <AuditLogDialog open={auditOpen} bucketId={activeBucket.id} onClose={() => setAuditOpen(false)} />

      <Dialog
        open={mkdirOpen}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) setMkdirOpen(false)
        }}
        title="新建目录"
        width={440}
      >
        <div className="space-y-4">
          <Field label="目录名称">
            <Input
              value={newDirName}
              onChange={(event) => setNewDirName(event.target.value)}
              placeholder="例如 android-prod"
            />
          </Field>
          <div className="flex justify-end gap-2">
            <Button variant="secondary" onClick={() => setMkdirOpen(false)}>
              取消
            </Button>
            <Button
              variant="primary"
              disabled={!newDirName.trim() || mkdirMutation.isPending}
              onClick={() => mkdirMutation.mutate()}
            >
              创建
            </Button>
          </div>
        </div>
      </Dialog>

      <Dialog
        open={Boolean(moveTarget)}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) setMoveTarget(null)
        }}
        title="复制或移动对象"
        width={520}
      >
        <div className="space-y-4">
          <Field label="操作类型">
            <Select
              value={moveMode}
              onChange={(value) => setMoveMode(value as 'move' | 'copy')}
              options={[
                { value: 'move', label: '移动 / 重命名' },
                { value: 'copy', label: '复制副本' },
              ]}
            />
          </Field>
          <Field label="目标相对路径">
            <Input
              value={moveDestPath}
              onChange={(event) => setMoveDestPath(event.target.value)}
              placeholder="例如 archive/v2.14.0.apk"
            />
          </Field>
          <div className="flex justify-end gap-2">
            <Button variant="secondary" onClick={() => setMoveTarget(null)}>
              取消
            </Button>
            <Button
              variant="primary"
              disabled={!moveDestPath.trim() || copyMoveMutation.isPending}
              onClick={() => copyMoveMutation.mutate()}
            >
              确认执行
            </Button>
          </div>
        </div>
      </Dialog>
    </div>
  )
}
