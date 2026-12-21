import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useEffect, useMemo, useState } from 'react'
import {
  Badge,
  Button,
  Dialog,
  EmptyState,
  Field,
  Input,
  Loading,
  MultiSelect,
  Panel,
  SegmentedControl,
  Select,
  StatusDot,
  Switch,
  confirm,
  errorMessage,
  pluginKeys,
  pluginsApi,
  toast,
  type PluginGeneralSettingsSectionProps,
  type PluginProjectSettingsSectionProps,
} from '@tasknexus/plugin-sdk'
import {
  tencentCosApi,
  tencentCosKeys,
  type CosAccountItem,
  type CosBucketItem,
  type CosRemoteBucketItem,
} from '@/service/tencent-cos'

const REGION_OPTIONS = [
  { value: 'ap-guangzhou', label: '华南地区（广州） ap-guangzhou' },
  { value: 'ap-shanghai', label: '华东地区（上海） ap-shanghai' },
  { value: 'ap-beijing', label: '华北地区（北京） ap-beijing' },
  { value: 'ap-chengdu', label: '西南地区（成都） ap-chengdu' },
  { value: 'ap-nanjing', label: '华东地区（南京） ap-nanjing' },
  { value: 'ap-hongkong', label: '中国香港 ap-hongkong' },
  { value: 'ap-singapore', label: '新加坡 ap-singapore' },
]

type CosSettingsWorkspaceProps = {
  projectId?: number | null
  onDirtyChange: (dirty: boolean) => void
}

function CosSettingsWorkspace({ projectId = null, onDirtyChange }: CosSettingsWorkspaceProps) {
  const queryClient = useQueryClient()
  const isProjectMode = Boolean(projectId)

  const [scopeFilter, setScopeFilter] = useState<'all' | 'global' | 'project'>('all')
  const [accountDialogOpen, setAccountDialogOpen] = useState(false)
  const [editingAccount, setEditingAccount] = useState<CosAccountItem | null>(null)
  const [accountName, setAccountName] = useState('')
  const [accountSlug, setAccountSlug] = useState('')
  const [accountAppId, setAccountAppId] = useState('')
  const [accountSecretId, setAccountSecretId] = useState('')
  const [accountSecretKey, setAccountSecretKey] = useState('')
  const [accountRegion, setAccountRegion] = useState('ap-guangzhou')
  const [accountStsEndpoint, setAccountStsEndpoint] = useState('')
  const [accountDescription, setAccountDescription] = useState('')

  const [bucketDialogOpen, setBucketDialogOpen] = useState(false)
  const [editingBucket, setEditingBucket] = useState<CosBucketItem | null>(null)
  const [bucketAccountId, setBucketAccountId] = useState('')
  const [bucketNameLabel, setBucketNameLabel] = useState('')
  const [bucketSlug, setBucketSlug] = useState('')
  const [bucketCosName, setBucketCosName] = useState('')
  const [bucketRegion, setBucketRegion] = useState('ap-guangzhou')
  const [bucketEndpointMode, setBucketEndpointMode] = useState<'public' | 'internal' | 'accelerate'>('public')
  const [bucketRootPrefix, setBucketRootPrefix] = useState('')
  const [bucketCustomDomain, setBucketCustomDomain] = useState('')
  const [bucketCdnDomain, setBucketCdnDomain] = useState('')
  const [bucketCdnRefreshEnabled, setBucketCdnRefreshEnabled] = useState(true)
  const [bucketDefaultAcl, setBucketDefaultAcl] = useState<'default' | 'private' | 'public-read'>('default')
  const [bucketDefaultStorageClass, setBucketDefaultStorageClass] = useState<
    'STANDARD' | 'STANDARD_IA' | 'ARCHIVE' | 'INTELLIGENT_TIERING'
  >('STANDARD')
  const [bucketDefaultCacheControl, setBucketDefaultCacheControl] = useState('')
  const [bucketAllowWrite, setBucketAllowWrite] = useState(true)
  const [bucketAllowDelete, setBucketAllowDelete] = useState(true)
  const [bucketEnableSts, setBucketEnableSts] = useState(true)
  const [bucketIsDefault, setBucketIsDefault] = useState(false)

  const [syncDialogAccountId, setSyncDialogAccountId] = useState<number | null>(null)
  const [remoteBuckets, setRemoteBuckets] = useState<CosRemoteBucketItem[]>([])

  const [defaultBucketId, setDefaultBucketId] = useState('')
  const [defaultPrefix, setDefaultPrefix] = useState('')
  const [allowedGlobalIds, setAllowedGlobalIds] = useState<string[]>([])
  const [defaultCdnRefresh, setDefaultCdnRefresh] = useState(true)
  const [bindingDirty, setBindingDirty] = useState(false)

  useEffect(() => {
    onDirtyChange(bindingDirty)
  }, [bindingDirty, onDirtyChange])

  const accountsQuery = useQuery({
    queryKey: tencentCosKeys.accounts(projectId, true),
    queryFn: () => tencentCosApi.listAccounts({ project_id: projectId, include_disabled: true }),
  })

  const bucketsQuery = useQuery({
    queryKey: tencentCosKeys.buckets(projectId, true),
    queryFn: () => tencentCosApi.listBuckets({ project_id: projectId, include_disabled: true }),
  })

  const projectBindingQuery = useQuery({
    queryKey: pluginKeys.projectConfig(projectId ?? 0, 'tencent_cos'),
    queryFn: () => pluginsApi.getProjectConfig(projectId!, 'tencent_cos'),
    enabled: isProjectMode,
  })

  useEffect(() => {
    if (!projectBindingQuery.data?.config) return
    const cfg = projectBindingQuery.data.config as Record<string, unknown>
    setDefaultBucketId(cfg.default_bucket_id ? String(cfg.default_bucket_id) : '')
    setDefaultPrefix(String(cfg.default_prefix || ''))
    const allowed = Array.isArray(cfg.allowed_global_bucket_ids)
      ? cfg.allowed_global_bucket_ids.map((item) => String(item))
      : []
    setAllowedGlobalIds(allowed)
    setDefaultCdnRefresh(cfg.default_cdn_refresh_enabled !== false)
    setBindingDirty(false)
  }, [projectBindingQuery.data])

  const accounts = accountsQuery.data ?? []
  const buckets = bucketsQuery.data ?? []
  const selectableAccounts = useMemo(
    () => accounts.filter((item) => (isProjectMode ? true : item.scope === 'global')),
    [accounts, isProjectMode],
  )

  const filteredBuckets = useMemo(() => {
    if (scopeFilter === 'all') return buckets
    return buckets.filter((item) => item.scope === scopeFilter)
  }, [buckets, scopeFilter])

  const globalBuckets = useMemo(() => buckets.filter((item) => item.scope === 'global'), [buckets])

  const refreshAll = () => {
    void queryClient.invalidateQueries({ queryKey: tencentCosKeys.all })
  }

  const openAccountDialog = (account?: CosAccountItem) => {
    if (account) {
      setEditingAccount(account)
      setAccountName(account.name)
      setAccountSlug(account.slug)
      setAccountAppId(account.app_id)
      setAccountSecretId(account.secret_id)
      setAccountSecretKey('')
      setAccountRegion(account.default_region)
      setAccountStsEndpoint(account.sts_endpoint)
      setAccountDescription(account.description)
    } else {
      setEditingAccount(null)
      setAccountName('')
      setAccountSlug('')
      setAccountAppId('')
      setAccountSecretId('')
      setAccountSecretKey('')
      setAccountRegion('ap-guangzhou')
      setAccountStsEndpoint('')
      setAccountDescription('')
    }
    setAccountDialogOpen(true)
  }

  const saveAccountMutation = useMutation({
    mutationFn: () => {
      const payload = {
        project: isProjectMode ? projectId : null,
        name: accountName.trim(),
        slug: accountSlug.trim(),
        app_id: accountAppId.trim(),
        secret_id: accountSecretId.trim(),
        secret_key: accountSecretKey.trim() || undefined,
        default_region: accountRegion,
        sts_endpoint: accountStsEndpoint.trim(),
        description: accountDescription.trim(),
      }
      if (editingAccount) {
        return tencentCosApi.updateAccount(editingAccount.id, payload)
      }
      return tencentCosApi.createAccount(payload)
    },
    onSuccess: () => {
      toast.success(editingAccount ? '腾讯云账号配置已更新' : '腾讯云账号已添加')
      setAccountDialogOpen(false)
      refreshAll()
    },
    onError: (error) => toast.error(errorMessage(error, '保存腾讯云账号失败')),
  })

  const testAccountMutation = useMutation({
    mutationFn: (accountId: number) => tencentCosApi.testAccount(accountId),
    onSuccess: (result) => toast.success(result.message),
    onError: (error) => toast.error(errorMessage(error, '连通性测试失败')),
  })

  const deleteAccountMutation = useMutation({
    mutationFn: (accountId: number) => tencentCosApi.deleteAccount(accountId),
    onSuccess: () => {
      toast.success('已删除腾讯云账号')
      refreshAll()
    },
    onError: (error) => toast.error(errorMessage(error, '删除腾讯云账号失败')),
  })

  const openBucketDialog = (bucket?: CosBucketItem, preset?: { accountId: number; bucketName: string; region: string }) => {
    if (bucket) {
      setEditingBucket(bucket)
      setBucketAccountId(String(bucket.account))
      setBucketNameLabel(bucket.name)
      setBucketSlug(bucket.slug)
      setBucketCosName(bucket.bucket_name)
      setBucketRegion(bucket.region)
      setBucketEndpointMode(bucket.endpoint_mode)
      setBucketRootPrefix(bucket.root_prefix)
      setBucketCustomDomain(bucket.custom_domain)
      setBucketCdnDomain(bucket.cdn_domain)
      setBucketCdnRefreshEnabled(bucket.cdn_refresh_enabled)
      setBucketDefaultAcl(bucket.default_acl)
      setBucketDefaultStorageClass(bucket.default_storage_class)
      setBucketDefaultCacheControl(bucket.default_cache_control)
      setBucketAllowWrite(bucket.allow_write)
      setBucketAllowDelete(bucket.allow_delete)
      setBucketEnableSts(bucket.enable_sts_direct_upload)
      setBucketIsDefault(bucket.is_default)
    } else {
      setEditingBucket(null)
      setBucketAccountId(
        preset ? String(preset.accountId) : selectableAccounts[0] ? String(selectableAccounts[0].id) : '',
      )
      setBucketNameLabel(preset ? preset.bucketName : '')
      setBucketSlug(preset ? preset.bucketName.toLowerCase().replace(/[^a-z0-9-]/g, '-').slice(0, 48) : '')
      setBucketCosName(preset ? preset.bucketName : '')
      setBucketRegion(preset ? preset.region : 'ap-guangzhou')
      setBucketEndpointMode('public')
      setBucketRootPrefix('')
      setBucketCustomDomain('')
      setBucketCdnDomain('')
      setBucketCdnRefreshEnabled(true)
      setBucketDefaultAcl('default')
      setBucketDefaultStorageClass('STANDARD')
      setBucketDefaultCacheControl('')
      setBucketAllowWrite(true)
      setBucketAllowDelete(true)
      setBucketEnableSts(true)
      setBucketIsDefault(buckets.length === 0)
    }
    setBucketDialogOpen(true)
  }

  const saveBucketMutation = useMutation({
    mutationFn: () => {
      const payload = {
        project: isProjectMode ? projectId : null,
        account: Number(bucketAccountId),
        name: bucketNameLabel.trim(),
        slug: bucketSlug.trim(),
        bucket_name: bucketCosName.trim(),
        region: bucketRegion,
        endpoint_mode: bucketEndpointMode,
        root_prefix: bucketRootPrefix.trim(),
        custom_domain: bucketCustomDomain.trim(),
        cdn_domain: bucketCdnDomain.trim(),
        cdn_refresh_enabled: bucketCdnRefreshEnabled,
        default_acl: bucketDefaultAcl,
        default_storage_class: bucketDefaultStorageClass,
        default_cache_control: bucketDefaultCacheControl.trim(),
        allow_write: bucketAllowWrite,
        allow_delete: bucketAllowDelete,
        enable_sts_direct_upload: bucketEnableSts,
        is_default: bucketIsDefault,
      }
      if (editingBucket) {
        return tencentCosApi.updateBucket(editingBucket.id, payload)
      }
      return tencentCosApi.createBucket(payload)
    },
    onSuccess: () => {
      toast.success(editingBucket ? '存储桶配置已更新' : '存储桶已接入')
      setBucketDialogOpen(false)
      refreshAll()
    },
    onError: (error) => toast.error(errorMessage(error, '保存存储桶配置失败')),
  })

  const testBucketMutation = useMutation({
    mutationFn: (bucketId: number) => tencentCosApi.testBucket(bucketId),
    onSuccess: (result) => {
      const corsSuffix =
        result.cors_ready === true
          ? '（CORS 已就绪）'
          : result.cors_ready === false
            ? '（建议点击「一键 CORS」配置跨域）'
            : '（无 CORS 查询权限，若前端直传跨域失败请使用服务端中转上传）'
      toast.success(`${result.message}${corsSuffix}`)
    },
    onError: (error) => toast.error(errorMessage(error, '存储桶连通测试失败')),
  })

  const configureCorsMutation = useMutation({
    mutationFn: (bucketId: number) =>
      tencentCosApi.configureCors(bucketId, [window.location.origin, '*']),
    onSuccess: () => toast.success('已自动写入支持浏览器 STS 直传的 CORS 规则'),
    onError: (error) => toast.error(errorMessage(error, '配置 CORS 失败')),
  })

  const deleteBucketMutation = useMutation({
    mutationFn: (bucketId: number) => tencentCosApi.deleteBucket(bucketId),
    onSuccess: () => {
      toast.success('已移除存储桶配置')
      refreshAll()
    },
    onError: (error) => toast.error(errorMessage(error, '删除存储桶失败')),
  })

  const syncRemoteMutation = useMutation({
    mutationFn: (accountId: number) => tencentCosApi.listRemoteBuckets(accountId),
    onSuccess: (items, accountId) => {
      setRemoteBuckets(items)
      setSyncDialogAccountId(accountId)
    },
    onError: (error, accountId) => {
      const message = errorMessage(error, '拉取云端存储桶列表失败')
      if (message.includes('AccessDenied')) {
        toast.warning('当前子账号无全局列举存储桶权限，已为你打开手动接入表单，请填写存储桶名称与授权根前缀。')
        openBucketDialog(undefined, { accountId, bucketName: '', region: 'ap-guangzhou' })
        return
      }
      toast.error(message)
    },
  })

  const saveBindingMutation = useMutation({
    mutationFn: () =>
      pluginsApi.updateProjectConfig(projectId!, 'tencent_cos', {
        default_bucket_id: defaultBucketId ? Number(defaultBucketId) : null,
        default_prefix: defaultPrefix.trim(),
        allowed_global_bucket_ids: allowedGlobalIds.map((item) => Number(item)),
        default_cdn_refresh_enabled: defaultCdnRefresh,
      }),
    onSuccess: () => {
      toast.success('项目默认 COS 绑定策略已保存')
      setBindingDirty(false)
      void queryClient.invalidateQueries({ queryKey: pluginKeys.projectConfig(projectId!, 'tencent_cos') })
    },
    onError: (error) => toast.error(errorMessage(error, '保存项目绑定策略失败')),
  })

  if (accountsQuery.isLoading || bucketsQuery.isLoading) {
    return <Loading label="加载腾讯云 COS 配置..." />
  }

  return (
    <div className="space-y-6">
      <div className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <div className="text-sm font-semibold text-text-primary">腾讯云账号凭证</div>
            <div className="text-xs text-text-tertiary">
              {isProjectMode
                ? '项目专属账号与平台全局账号完全隔离，SecretKey 加密落库且仅本项目可用'
                : '管理平台共享腾讯云主账号或 CAM 子账号凭证，供各项目按白名单复用'}
            </div>
          </div>
          <Button variant="secondary" size="small" onClick={() => openAccountDialog()}>
            <span className="icon-[ri--add-line] mr-1" />
            {isProjectMode ? '添加项目独立账号' : '添加全局腾讯云账号'}
          </Button>
        </div>

        <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
          {accounts.map((account) => {
            const canEditAccount = isProjectMode ? account.scope === 'project' : account.scope === 'global'
            return (
              <Panel key={account.id} className="flex flex-col justify-between gap-3 p-4">
                <div className="space-y-2">
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <div className="truncate text-sm font-semibold text-text-primary">{account.name}</div>
                      <div className="mt-1 flex flex-wrap gap-1.5">
                        <Badge tone={account.scope === 'project' ? 'blue' : 'gray'}>
                          {account.scope === 'project'
                            ? `项目专属${account.project_name ? ` · ${account.project_name}` : ''}`
                            : '全局共享'}
                        </Badge>
                        <Badge tone="gray">{account.default_region}</Badge>
                      </div>
                    </div>
                  </div>
                  <div className="grid grid-cols-2 gap-2 text-xs">
                    <div>
                      <div className="text-text-tertiary">SecretId</div>
                      <div className="mt-0.5 truncate text-text-secondary">{account.secret_id_masked}</div>
                    </div>
                    <div>
                      <div className="text-text-tertiary">AppID</div>
                      <div className="mt-0.5 tabular-nums text-text-secondary">{account.app_id || '—'}</div>
                    </div>
                  </div>
                </div>
                <div className="flex items-center justify-between border-t border-divider-subtle pt-2.5 text-xs">
                  <span className="inline-flex items-center gap-1.5 text-text-success">
                    <StatusDot tone={account.has_secret_key ? 'success' : 'warning'} />
                    {account.has_secret_key ? '已加密托管' : '未配置密钥'}
                  </span>
                  <div className="flex items-center gap-1">
                    {canEditAccount && (
                      <Button
                        variant="ghost"
                        size="small"
                        onClick={() => syncRemoteMutation.mutate(account.id)}
                      >
                        拉取桶
                      </Button>
                    )}
                    <Button
                      variant="ghost"
                      size="small"
                      onClick={() => testAccountMutation.mutate(account.id)}
                    >
                      测试
                    </Button>
                    {canEditAccount && (
                      <>
                        <Button variant="ghost" size="small" onClick={() => openAccountDialog(account)}>
                          编辑
                        </Button>
                        <Button
                          variant="ghost" tone="destructive"
                          size="small"
                          onClick={async () => {
                            const ok = await confirm({
                              title: `确认删除账号「${account.name}」？`,
                              description: '删除前请确保该账号下无关联存储桶。',
                              destructive: true,
                            })
                            if (ok) deleteAccountMutation.mutate(account.id)
                          }}
                        >
                          删除
                        </Button>
                      </>
                    )}
                  </div>
                </div>
              </Panel>
            )
          })}
        </div>
      </div>

      <Panel className="overflow-hidden">
        <div className="flex flex-wrap items-center justify-between gap-3 border-b border-divider-regular px-4 py-3">
          <div className="flex items-center gap-3">
            <span className="text-sm font-semibold text-text-primary">存储桶管理（{buckets.length}）</span>
            <SegmentedControl
              value={scopeFilter}
              onChange={(value) => setScopeFilter(value as 'all' | 'global' | 'project')}
              options={[
                { value: 'all', label: '全部' },
                { value: 'global', label: '平台共享' },
                { value: 'project', label: '项目专属' },
              ]}
            />
          </div>
          <Button
            variant="primary"
            size="small"
            disabled={selectableAccounts.length === 0}
            title={
              selectableAccounts.length === 0
                ? isProjectMode
                  ? '请先添加腾讯云账号'
                  : '全局存储桶需绑定全局腾讯云账号；若要使用项目专属账号，请前往对应项目设置'
                : undefined
            }
            onClick={() => openBucketDialog()}
          >
            <span className="icon-[ri--add-line] mr-1" />
            新增存储桶
          </Button>
        </div>

        {filteredBuckets.length === 0 ? (
          <div className="p-8">
            <EmptyState
              icon="icon-[ri--database-2-line]"
              title="暂无存储桶配置"
              description="请先添加腾讯云账号凭证，再点击「新增存储桶」或从账号卡片「拉取桶」一键接入。"
            />
          </div>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs">
              <thead className="border-b border-divider-regular bg-background-section text-text-tertiary">
                <tr>
                  <th className="px-4 py-2.5 font-medium">存储桶 / 归属</th>
                  <th className="whitespace-nowrap px-3 py-2.5 font-medium">地域</th>
                  <th className="whitespace-nowrap px-3 py-2.5 font-medium">根前缀</th>
                  <th className="px-3 py-2.5 font-medium">CDN 加速域名</th>
                  <th className="whitespace-nowrap px-3 py-2.5 font-medium">权限与直传</th>
                  <th className="whitespace-nowrap px-4 py-2.5 text-right font-medium">操作</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-divider-subtle">
                {filteredBuckets.map((bucket) => {
                  const canEditBucket = isProjectMode ? bucket.scope === 'project' : bucket.scope === 'global'
                  return (
                    <tr key={bucket.id} className="hover:bg-background-default-hover">
                      <td className="px-4 py-3">
                        <div className="flex items-center gap-2">
                          <span className="font-semibold text-text-primary">{bucket.bucket_name}</span>
                          {bucket.is_default && <Badge tone="blue">默认</Badge>}
                        </div>
                        <div className="mt-1 flex flex-wrap items-center gap-1.5 text-text-tertiary">
                          <span>{bucket.name}</span>
                          <span>·</span>
                          <Badge tone={bucket.scope === 'project' ? 'blue' : 'gray'}>
                            {bucket.scope === 'project' ? '项目专属' : '全局共享'}
                          </Badge>
                        </div>
                      </td>
                      <td className="whitespace-nowrap px-3 py-3 text-text-secondary">{bucket.region}</td>
                      <td className="whitespace-nowrap px-3 py-3 text-text-secondary">
                        {bucket.root_prefix ? `${bucket.root_prefix}/` : '/'}
                      </td>
                      <td className="px-3 py-3">
                        {bucket.cdn_domain ? (
                          <div className="space-y-1">
                            <div className="text-text-primary">{bucket.cdn_domain}</div>
                            {bucket.cdn_refresh_enabled && <Badge tone="blue">CDN 刷新已启用</Badge>}
                          </div>
                        ) : (
                          <span className="text-text-tertiary">未绑定（使用 COS 源站）</span>
                        )}
                      </td>
                      <td className="whitespace-nowrap px-3 py-3 text-text-secondary">
                        {[
                          '读',
                          bucket.allow_write ? '写' : null,
                          bucket.allow_delete ? '删' : null,
                          bucket.enable_sts_direct_upload ? 'STS 直传' : null,
                        ]
                          .filter(Boolean)
                          .join(' / ')}
                      </td>
                      <td className="whitespace-nowrap px-4 py-3 text-right">
                        <div className="inline-flex items-center gap-1">
                          <Button
                            variant="ghost"
                            size="small"
                            onClick={() => testBucketMutation.mutate(bucket.id)}
                          >
                            测试
                          </Button>
                          {canEditBucket && (
                            <>
                              <Button
                                variant="ghost"
                                size="small"
                                onClick={() => configureCorsMutation.mutate(bucket.id)}
                              >
                                一键 CORS
                              </Button>
                              <Button
                                variant="ghost"
                                size="small"
                                onClick={() => openBucketDialog(bucket)}
                              >
                                编辑
                              </Button>
                              <Button
                                variant="ghost" tone="destructive"
                                size="small"
                                onClick={async () => {
                                  const ok = await confirm({
                                    title: `确认移除存储桶「${bucket.bucket_name}」？`,
                                    description: '仅移除 TaskNexus 中的接入配置，不会删除云端真实桶与数据。',
                                    destructive: true,
                                  })
                                  if (ok) deleteBucketMutation.mutate(bucket.id)
                                }}
                              >
                                删除
                              </Button>
                            </>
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
      </Panel>

      {isProjectMode && (
        <Panel className="space-y-4 p-4">
          <div className="flex items-center justify-between">
            <div>
              <div className="text-sm font-semibold text-text-primary">项目默认绑定策略</div>
              <div className="text-xs text-text-tertiary">
                配置当前项目在工作流编排与制品上传时默认选中的存储桶、目录前缀及允许引用的全局存储桶白名单
              </div>
            </div>
            <Button
              variant="primary"
              size="small"
              disabled={!bindingDirty || saveBindingMutation.isPending}
              onClick={() => saveBindingMutation.mutate()}
            >
              保存项目绑定
            </Button>
          </div>
          <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
            <Field label="当前项目默认存储桶">
              <Select
                value={defaultBucketId}
                onChange={(value) => {
                  setDefaultBucketId(value)
                  setBindingDirty(true)
                }}
                options={[
                  { value: '', label: '自动继承默认桶' },
                  ...buckets.map((item) => ({
                    value: String(item.id),
                    label: `${item.bucket_name} (${item.scope === 'project' ? '项目专属' : '全局'})`,
                  })),
                ]}
              />
            </Field>
            <Field label="默认工作流目录前缀">
              <Input
                value={defaultPrefix}
                placeholder="例如 gem/apk"
                onChange={(event) => {
                  setDefaultPrefix(event.target.value)
                  setBindingDirty(true)
                }}
              />
            </Field>
            <Field label="允许引用的全局存储桶白名单（留空表示全部可用）">
              <MultiSelect
                value={allowedGlobalIds}
                onChange={(values) => {
                  setAllowedGlobalIds(values)
                  setBindingDirty(true)
                }}
                options={globalBuckets.map((item) => ({
                  value: String(item.id),
                  label: `${item.bucket_name} (${item.name})`,
                }))}
                placeholder="选择允许引用的全局桶"
              />
            </Field>
          </div>
          <div className="flex items-center justify-between border-t border-divider-subtle pt-3 text-xs">
            <span className="text-text-secondary">新建上传任务默认勾选「上传完成后自动触发 CDN 刷新」</span>
            <Switch
              checked={defaultCdnRefresh}
              onChange={(checked) => {
                setDefaultCdnRefresh(checked)
                setBindingDirty(true)
              }}
            />
          </div>
        </Panel>
      )}

      <Dialog
        open={accountDialogOpen}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) setAccountDialogOpen(false)
        }}
        title={editingAccount ? '编辑腾讯云账号' : isProjectMode ? '添加项目独立腾讯云账号' : '添加全局腾讯云账号'}
        width={640}
      >
        <div className="space-y-3">
          <div className="grid grid-cols-2 gap-3">
            <Field label="展示名称">
              <Input value={accountName} onChange={(event) => setAccountName(event.target.value)} placeholder="例如 GEM 客户端独立账号" />
            </Field>
            <Field label="唯一标识 (slug)">
              <Input value={accountSlug} onChange={(event) => setAccountSlug(event.target.value)} placeholder="例如 gem-client-cos" />
            </Field>
          </div>
          <div className="grid grid-cols-2 gap-3">
            <Field label="SecretId">
              <Input value={accountSecretId} onChange={(event) => setAccountSecretId(event.target.value)} placeholder="AKID..." />
            </Field>
            <Field label="AppID（可选）">
              <Input value={accountAppId} onChange={(event) => setAccountAppId(event.target.value)} placeholder="例如 1258000000" />
            </Field>
          </div>
          <Field label={editingAccount ? 'SecretKey（留空则保持原加密密钥不变）' : 'SecretKey'}>
            <Input
              type="password"
              value={accountSecretKey}
              onChange={(event) => setAccountSecretKey(event.target.value)}
              placeholder="输入腾讯云 CAM 子账号 SecretKey"
            />
          </Field>
          <div className="grid grid-cols-2 gap-3">
            <Field label="默认地域">
              <Select value={accountRegion} onChange={setAccountRegion} options={REGION_OPTIONS} />
            </Field>
            <Field label="自定义 STS 域名（可选）">
              <Input
                value={accountStsEndpoint}
                onChange={(event) => setAccountStsEndpoint(event.target.value)}
                placeholder="留空使用 sts.tencentcloudapi.com"
              />
            </Field>
          </div>
          <Field label="备注">
            <Input value={accountDescription} onChange={(event) => setAccountDescription(event.target.value)} />
          </Field>
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="secondary" onClick={() => setAccountDialogOpen(false)}>
              取消
            </Button>
            <Button
              variant="primary"
              disabled={!accountName.trim() || !accountSlug.trim() || !accountSecretId.trim() || saveAccountMutation.isPending}
              onClick={() => saveAccountMutation.mutate()}
            >
              保存账号
            </Button>
          </div>
        </div>
      </Dialog>

      <Dialog
        open={bucketDialogOpen}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) setBucketDialogOpen(false)
        }}
        title={editingBucket ? '编辑存储桶配置' : '接入腾讯云 COS 存储桶'}
        width={760}
      >
        <div className="space-y-3">
          <div className="grid grid-cols-2 gap-3">
            <Field label="关联腾讯云账号">
              <Select
                value={bucketAccountId}
                onChange={setBucketAccountId}
                placeholder={
                  selectableAccounts.length === 0
                    ? '暂无可用的全局腾讯云账号'
                    : '请选择关联的腾讯云账号'
                }
                options={selectableAccounts.map((item) => ({
                  value: String(item.id),
                  label: `${item.name} (${item.scope === 'project' ? '项目专属' : '全局'})`,
                }))}
              />
            </Field>
            <Field label="所属地域 (Region)">
              <Select value={bucketRegion} onChange={setBucketRegion} options={REGION_OPTIONS} />
            </Field>
          </div>
          <div className="grid grid-cols-3 gap-3">
            <Field label="展示名称">
              <Input value={bucketNameLabel} onChange={(event) => setBucketNameLabel(event.target.value)} placeholder="发版安装包桶" />
            </Field>
            <Field label="唯一标识 (slug)">
              <Input value={bucketSlug} onChange={(event) => setBucketSlug(event.target.value)} placeholder="gem-release" />
            </Field>
            <Field label="COS BucketName-APPID">
              <Input value={bucketCosName} onChange={(event) => setBucketCosName(event.target.value)} placeholder="gem-release-1258000000" />
            </Field>
          </div>
          <div className="grid grid-cols-3 gap-3">
            <Field label="挂载根前缀（子账号仅授权特定路径时必填）">
              <Input value={bucketRootPrefix} onChange={(event) => setBucketRootPrefix(event.target.value)} placeholder="例如 gem/apk（不含前后斜杠）" />
            </Field>
            <Field label="绑定 CDN 加速域名">
              <Input value={bucketCdnDomain} onChange={(event) => setBucketCdnDomain(event.target.value)} placeholder="https://cdn-dl.gem.io" />
            </Field>
            <Field label="自定义源站域名（可选）">
              <Input value={bucketCustomDomain} onChange={(event) => setBucketCustomDomain(event.target.value)} placeholder="可选" />
            </Field>
          </div>
          <div className="grid grid-cols-3 gap-3">
            <Field label="接入端点模式">
              <Select
                value={bucketEndpointMode}
                onChange={(value) => setBucketEndpointMode(value as 'public' | 'internal' | 'accelerate')}
                options={[
                  { value: 'public', label: '公网域名' },
                  { value: 'internal', label: '腾讯云内网域名' },
                  { value: 'accelerate', label: '全球加速域名' },
                ]}
              />
            </Field>
            <Field label="默认 ACL">
              <Select
                value={bucketDefaultAcl}
                onChange={(value) => setBucketDefaultAcl(value as 'default' | 'private' | 'public-read')}
                options={[
                  { value: 'default', label: '继承桶策略' },
                  { value: 'private', label: '私有读写' },
                  { value: 'public-read', label: '公有读私有写' },
                ]}
              />
            </Field>
            <Field label="默认存储类型">
              <Select
                value={bucketDefaultStorageClass}
                onChange={(value) =>
                  setBucketDefaultStorageClass(
                    value as 'STANDARD' | 'STANDARD_IA' | 'ARCHIVE' | 'INTELLIGENT_TIERING',
                  )
                }
                options={[
                  { value: 'STANDARD', label: '标准存储' },
                  { value: 'STANDARD_IA', label: '低频存储' },
                  { value: 'ARCHIVE', label: '归档存储' },
                  { value: 'INTELLIGENT_TIERING', label: '智能分层' },
                ]}
              />
            </Field>
          </div>
          <Field label="默认 Cache-Control">
            <Input
              value={bucketDefaultCacheControl}
              onChange={(event) => setBucketDefaultCacheControl(event.target.value)}
              placeholder="例如 public, max-age=3600"
            />
          </Field>
          <div className="grid grid-cols-2 gap-3 rounded-lg border border-divider-regular bg-background-section p-3 text-xs">
            <div className="flex items-center justify-between">
              <span>允许写入对象</span>
              <Switch checked={bucketAllowWrite} onChange={setBucketAllowWrite} />
            </div>
            <div className="flex items-center justify-between">
              <span>允许删除对象</span>
              <Switch checked={bucketAllowDelete} onChange={setBucketAllowDelete} />
            </div>
            <div className="flex items-center justify-between">
              <span>开启 STS 浏览器分片直传</span>
              <Switch checked={bucketEnableSts} onChange={setBucketEnableSts} />
            </div>
            <div className="flex items-center justify-between">
              <span>启用腾讯云 CDN 刷新预热</span>
              <Switch checked={bucketCdnRefreshEnabled} onChange={setBucketCdnRefreshEnabled} />
            </div>
            <div className="flex items-center justify-between">
              <span>设为当前作用域默认桶</span>
              <Switch checked={bucketIsDefault} onChange={setBucketIsDefault} />
            </div>
          </div>
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="secondary" onClick={() => setBucketDialogOpen(false)}>
              取消
            </Button>
            <Button
              variant="primary"
              disabled={!bucketAccountId || !bucketNameLabel.trim() || !bucketSlug.trim() || !bucketCosName.trim() || saveBucketMutation.isPending}
              onClick={() => saveBucketMutation.mutate()}
            >
              保存存储桶
            </Button>
          </div>
        </div>
      </Dialog>

      <Dialog
        open={syncDialogAccountId !== null}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) setSyncDialogAccountId(null)
        }}
        title="从腾讯云导入存储桶"
        description="点击任一云端存储桶即可预填表单并快速接入"
        width={640}
      >
        <div className="max-h-80 space-y-2 overflow-y-auto">
          {remoteBuckets.length === 0 ? (
            <div className="py-6 text-center text-xs text-text-tertiary">未查询到可访问的云端存储桶</div>
          ) : (
            remoteBuckets.map((item) => (
              <div
                key={item.bucket_name}
                className="flex items-center justify-between rounded-lg border border-divider-regular p-3 text-xs"
              >
                <div>
                  <div className="font-semibold text-text-primary">{item.bucket_name}</div>
                  <div className="mt-0.5 text-text-tertiary">{item.region}</div>
                </div>
                <Button
                  variant="secondary"
                  size="small"
                  onClick={() => {
                    const accountId = syncDialogAccountId!
                    setSyncDialogAccountId(null)
                    openBucketDialog(undefined, {
                      accountId,
                      bucketName: item.bucket_name,
                      region: item.region,
                    })
                  }}
                >
                  导入接入
                </Button>
              </div>
            ))
          )}
        </div>
      </Dialog>
    </div>
  )
}

export function GeneralCosSettingsPanel({ onDirtyChange }: PluginGeneralSettingsSectionProps) {
  return <CosSettingsWorkspace projectId={null} onDirtyChange={onDirtyChange} />
}

export function ProjectCosSettingsPanel({ projectId, onDirtyChange }: PluginProjectSettingsSectionProps) {
  return <CosSettingsWorkspace projectId={Number(projectId)} onDirtyChange={onDirtyChange} />
}
