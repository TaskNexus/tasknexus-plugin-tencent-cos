import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  Badge,
  Button,
  Dialog,
  Drawer,
  EmptyState,
  Field,
  Input,
  MultiSelect,
  Panel,
  ResourceToolbar,
  SaveBar,
  SecretField,
  SegmentedControl,
  Select,
  SettingsQueryGuard,
  SettingsSection,
  SettingSwitch,
  StatusDot,
  Tabs,
  Tooltip,
  cn,
  confirm,
  errorMessage,
  pluginKeys,
  pluginsApi,
  toast,
  type PluginGeneralSettingsSectionProps,
  type PluginProjectSettingsSectionProps,
  type TabItem,
} from '@tasknexus/plugin-sdk'
import {
  STORAGE_CLASS_OPTIONS,
  tencentCosApi,
  tencentCosKeys,
  type CosAccountItem,
  type CosBucketItem,
  type CosRemoteBucketItem,
  type CosStorageClass,
} from '@/service/tencent-cos'

const REGION_CODES = [
  'ap-guangzhou',
  'ap-shanghai',
  'ap-beijing',
  'ap-chengdu',
  'ap-nanjing',
  'ap-hongkong',
  'ap-singapore',
] as const

type CosSettingsTab = 'binding' | 'buckets' | 'accounts'
type ScopeFilter = 'all' | 'global' | 'project'

type BindingState = {
  defaultBucketId: string
  defaultPrefix: string
  allowedGlobalIds: string[]
  defaultCdnRefresh: boolean
}

type AccountFormErrors = {
  name?: string
  slug?: string
  secretId?: string
  secretKey?: string
}

type BucketFormErrors = {
  accountId?: string
  region?: string
  name?: string
  slug?: string
  cosName?: string
}

const DEFAULT_BINDING: BindingState = {
  defaultBucketId: '',
  defaultPrefix: '',
  allowedGlobalIds: [],
  defaultCdnRefresh: true,
}

function areBindingsEqual(left: BindingState, right: BindingState): boolean {
  if (
    left.defaultBucketId !== right.defaultBucketId ||
    left.defaultPrefix !== right.defaultPrefix ||
    left.defaultCdnRefresh !== right.defaultCdnRefresh ||
    left.allowedGlobalIds.length !== right.allowedGlobalIds.length
  ) {
    return false
  }
  return left.allowedGlobalIds.every((item, index) => item === right.allowedGlobalIds[index])
}

type CosSettingsWorkspaceProps = {
  projectId?: number | null
  onDirtyChange: (dirty: boolean) => void
}

function CosSettingsWorkspace({ projectId = null, onDirtyChange }: CosSettingsWorkspaceProps) {
  const { t } = useTranslation('tencentCosSettings')
  const queryClient = useQueryClient()
  const isProjectMode = Boolean(projectId)

  const [activeTab, setActiveTab] = useState<CosSettingsTab>(isProjectMode ? 'binding' : 'accounts')
  const [accountSearch, setAccountSearch] = useState('')
  const [accountScopeFilter, setAccountScopeFilter] = useState<ScopeFilter>('all')
  const [bucketSearch, setBucketSearch] = useState('')
  const [bucketScopeFilter, setBucketScopeFilter] = useState<ScopeFilter>('all')

  const [accountDrawerOpen, setAccountDrawerOpen] = useState(false)
  const [editingAccount, setEditingAccount] = useState<CosAccountItem | null>(null)
  const [accountName, setAccountName] = useState('')
  const [accountSlug, setAccountSlug] = useState('')
  const [accountAppId, setAccountAppId] = useState('')
  const [accountSecretId, setAccountSecretId] = useState('')
  const [accountSecretKey, setAccountSecretKey] = useState('')
  const [accountRegion, setAccountRegion] = useState('ap-guangzhou')
  const [accountStsEndpoint, setAccountStsEndpoint] = useState('')
  const [accountDescription, setAccountDescription] = useState('')
  const [accountErrors, setAccountErrors] = useState<AccountFormErrors>({})

  const [bucketDrawerOpen, setBucketDrawerOpen] = useState(false)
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
  const [bucketDefaultStorageClass, setBucketDefaultStorageClass] = useState<CosStorageClass>('')
  const [bucketDefaultCacheControl, setBucketDefaultCacheControl] = useState('')
  const [bucketAllowWrite, setBucketAllowWrite] = useState(true)
  const [bucketAllowDelete, setBucketAllowDelete] = useState(true)
  const [bucketEnableSts, setBucketEnableSts] = useState(true)
  const [bucketIsDefault, setBucketIsDefault] = useState(false)
  const [bucketErrors, setBucketErrors] = useState<BucketFormErrors>({})

  const [testingAccountId, setTestingAccountId] = useState<number | null>(null)
  const [fetchingBucketsAccountId, setFetchingBucketsAccountId] = useState<number | null>(null)
  const [deletingAccountId, setDeletingAccountId] = useState<number | null>(null)
  const [testingBucketId, setTestingBucketId] = useState<number | null>(null)
  const [configuringCorsBucketId, setConfiguringCorsBucketId] = useState<number | null>(null)
  const [deletingBucketId, setDeletingBucketId] = useState<number | null>(null)

  const [syncDialogAccountId, setSyncDialogAccountId] = useState<number | null>(null)
  const [remoteBuckets, setRemoteBuckets] = useState<CosRemoteBucketItem[]>([])

  const [binding, setBinding] = useState<BindingState>(DEFAULT_BINDING)
  const [savedBinding, setSavedBinding] = useState<BindingState>(DEFAULT_BINDING)
  const bindingDirty = isProjectMode && !areBindingsEqual(binding, savedBinding)

  useEffect(() => {
    onDirtyChange(bindingDirty)
    return () => onDirtyChange(false)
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
    const config = projectBindingQuery.data.config as Record<string, unknown>
    const loaded: BindingState = {
      defaultBucketId: config.default_bucket_id ? String(config.default_bucket_id) : '',
      defaultPrefix: String(config.default_prefix || ''),
      allowedGlobalIds: Array.isArray(config.allowed_global_bucket_ids)
        ? config.allowed_global_bucket_ids.map((item) => String(item))
        : [],
      defaultCdnRefresh: config.default_cdn_refresh_enabled !== false,
    }
    setBinding(loaded)
    setSavedBinding(loaded)
  }, [projectBindingQuery.data])

  const accounts = accountsQuery.data ?? []
  const buckets = bucketsQuery.data ?? []

  const regionOptions = useMemo(
    () => REGION_CODES.map((code) => ({ value: code, label: t(`regions.${code}`) })),
    [t],
  )

  const scopeFilterOptions = useMemo(
    () => [
      { value: 'all', label: t('scopes.all') },
      { value: 'global', label: t('scopes.global') },
      { value: 'project', label: t('scopes.project') },
    ],
    [t],
  )

  const storageClassOptions = useMemo(
    () =>
      STORAGE_CLASS_OPTIONS.map((option) => ({
        value: option.value,
        label: t(`buckets.storageClasses.${option.value || 'default'}`),
      })),
    [t],
  )

  const selectableAccounts = useMemo(
    () => accounts.filter((item) => (isProjectMode ? true : item.scope === 'global')),
    [accounts, isProjectMode],
  )

  const filteredAccounts = useMemo(() => {
    const keyword = accountSearch.trim().toLowerCase()
    return accounts.filter((item) => {
      if (isProjectMode && accountScopeFilter !== 'all' && item.scope !== accountScopeFilter) {
        return false
      }
      if (!keyword) return true
      return [
        item.name,
        item.slug,
        item.app_id,
        item.secret_id_masked,
        item.default_region,
        item.project_name,
      ]
        .join(' ')
        .toLowerCase()
        .includes(keyword)
    })
  }, [accounts, isProjectMode, accountScopeFilter, accountSearch])

  const filteredBuckets = useMemo(() => {
    const keyword = bucketSearch.trim().toLowerCase()
    return buckets.filter((item) => {
      if (isProjectMode && bucketScopeFilter !== 'all' && item.scope !== bucketScopeFilter) {
        return false
      }
      if (!keyword) return true
      return [
        item.name,
        item.slug,
        item.bucket_name,
        item.region,
        item.root_prefix,
        item.cdn_domain,
      ]
        .join(' ')
        .toLowerCase()
        .includes(keyword)
    })
  }, [buckets, isProjectMode, bucketScopeFilter, bucketSearch])

  const globalBuckets = useMemo(() => buckets.filter((item) => item.scope === 'global'), [buckets])

  const tabItems = useMemo<TabItem<CosSettingsTab>[]>(() => {
    const accountsTab: TabItem<CosSettingsTab> = {
      value: 'accounts',
      label: t('tabs.accounts'),
      icon: 'icon-[ri--key-2-line]',
      badge: (
        <Badge tone="gray" size="small" className="tabular-nums">
          {accounts.length}
        </Badge>
      ),
    }
    const bucketsTab: TabItem<CosSettingsTab> = {
      value: 'buckets',
      label: t('tabs.buckets'),
      icon: 'icon-[ri--database-2-line]',
      badge: (
        <Badge tone="gray" size="small" className="tabular-nums">
          {buckets.length}
        </Badge>
      ),
    }
    if (!isProjectMode) {
      return [accountsTab, bucketsTab]
    }
    const bindingTab: TabItem<CosSettingsTab> = {
      value: 'binding',
      label: t('tabs.binding'),
      icon: 'icon-[ri--settings-3-line]',
      badge: bindingDirty ? (
        <Badge tone="orange" size="small">
          {t('binding.unsavedBadge')}
        </Badge>
      ) : undefined,
    }
    return [bindingTab, bucketsTab, accountsTab]
  }, [isProjectMode, t, accounts.length, buckets.length, bindingDirty])

  const refreshAll = () => {
    void queryClient.invalidateQueries({ queryKey: tencentCosKeys.all })
  }

  const retryQueries = () => {
    void accountsQuery.refetch()
    void bucketsQuery.refetch()
    if (isProjectMode) {
      void projectBindingQuery.refetch()
    }
  }

  const openAccountDrawer = (account?: CosAccountItem) => {
    setAccountErrors({})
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
    setAccountDrawerOpen(true)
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
      toast.success(editingAccount ? t('accounts.updateSuccess') : t('accounts.createSuccess'))
      setAccountDrawerOpen(false)
      refreshAll()
    },
    onError: (error) => toast.error(errorMessage(error, t('accounts.saveFailed'))),
  })

  const handleSaveAccount = () => {
    const errors: AccountFormErrors = {}
    if (!accountName.trim()) errors.name = t('accounts.nameRequired')
    if (!accountSlug.trim()) errors.slug = t('accounts.slugRequired')
    if (!accountSecretId.trim()) errors.secretId = t('accounts.secretIdRequired')
    if (!editingAccount && !accountSecretKey.trim()) errors.secretKey = t('accounts.secretKeyRequired')
    setAccountErrors(errors)
    if (Object.keys(errors).length > 0) return
    saveAccountMutation.mutate()
  }

  const testAccountMutation = useMutation({
    mutationFn: (accountId: number) => tencentCosApi.testAccount(accountId),
    onMutate: (accountId) => setTestingAccountId(accountId),
    onSuccess: (result) => toast.success(result.message),
    onError: (error) => toast.error(errorMessage(error, t('accounts.testFailed'))),
    onSettled: () => setTestingAccountId(null),
  })

  const deleteAccountMutation = useMutation({
    mutationFn: (accountId: number) => tencentCosApi.deleteAccount(accountId),
    onMutate: (accountId) => setDeletingAccountId(accountId),
    onSuccess: () => {
      toast.success(t('accounts.deleteSuccess'))
      refreshAll()
    },
    onError: (error) => toast.error(errorMessage(error, t('accounts.deleteFailed'))),
    onSettled: () => setDeletingAccountId(null),
  })

  const openBucketDrawer = (
    bucket?: CosBucketItem,
    preset?: { accountId: number; bucketName: string; region: string },
  ) => {
    setBucketErrors({})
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
      setBucketSlug(
        preset ? preset.bucketName.toLowerCase().replace(/[^a-z0-9-]/g, '-').slice(0, 48) : '',
      )
      setBucketCosName(preset ? preset.bucketName : '')
      setBucketRegion(preset ? preset.region : 'ap-guangzhou')
      setBucketEndpointMode('public')
      setBucketRootPrefix('')
      setBucketCustomDomain('')
      setBucketCdnDomain('')
      setBucketCdnRefreshEnabled(true)
      setBucketDefaultAcl('default')
      setBucketDefaultStorageClass('')
      setBucketDefaultCacheControl('')
      setBucketAllowWrite(true)
      setBucketAllowDelete(true)
      setBucketEnableSts(true)
      setBucketIsDefault(buckets.length === 0)
    }
    setBucketDrawerOpen(true)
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
      toast.success(editingBucket ? t('buckets.updateSuccess') : t('buckets.createSuccess'))
      setBucketDrawerOpen(false)
      refreshAll()
    },
    onError: (error) => toast.error(errorMessage(error, t('buckets.saveFailed'))),
  })

  const handleSaveBucket = () => {
    const errors: BucketFormErrors = {}
    if (!bucketAccountId) errors.accountId = t('buckets.accountRequired')
    if (!bucketRegion) errors.region = t('buckets.regionRequired')
    if (!bucketNameLabel.trim()) errors.name = t('buckets.nameRequired')
    if (!bucketSlug.trim()) errors.slug = t('buckets.slugRequired')
    if (!bucketCosName.trim()) errors.cosName = t('buckets.cosNameRequired')
    setBucketErrors(errors)
    if (Object.keys(errors).length > 0) return
    saveBucketMutation.mutate()
  }

  const testBucketMutation = useMutation({
    mutationFn: (bucketId: number) => tencentCosApi.testBucket(bucketId),
    onMutate: (bucketId) => setTestingBucketId(bucketId),
    onSuccess: (result) => {
      const corsSuffix =
        result.cors_ready === true
          ? t('buckets.corsReadySuffix')
          : result.cors_ready === false
            ? t('buckets.corsMissingSuffix')
            : t('buckets.corsUnknownSuffix')
      toast.success(`${result.message}${corsSuffix}`)
    },
    onError: (error) => toast.error(errorMessage(error, t('buckets.testFailed'))),
    onSettled: () => setTestingBucketId(null),
  })

  const configureCorsMutation = useMutation({
    mutationFn: (bucketId: number) =>
      tencentCosApi.configureCors(bucketId, [window.location.origin, '*']),
    onMutate: (bucketId) => setConfiguringCorsBucketId(bucketId),
    onSuccess: () => toast.success(t('buckets.configureCorsSuccess')),
    onError: (error) => toast.error(errorMessage(error, t('buckets.configureCorsFailed'))),
    onSettled: () => setConfiguringCorsBucketId(null),
  })

  const deleteBucketMutation = useMutation({
    mutationFn: (bucketId: number) => tencentCosApi.deleteBucket(bucketId),
    onMutate: (bucketId) => setDeletingBucketId(bucketId),
    onSuccess: () => {
      toast.success(t('buckets.deleteSuccess'))
      refreshAll()
    },
    onError: (error) => toast.error(errorMessage(error, t('buckets.deleteFailed'))),
    onSettled: () => setDeletingBucketId(null),
  })

  const syncRemoteMutation = useMutation({
    mutationFn: (accountId: number) => tencentCosApi.listRemoteBuckets(accountId),
    onMutate: (accountId) => setFetchingBucketsAccountId(accountId),
    onSuccess: (items, accountId) => {
      setRemoteBuckets(items)
      setSyncDialogAccountId(accountId)
    },
    onError: (error, accountId) => {
      const message = errorMessage(error, t('accounts.fetchRemoteFailed'))
      if (message.includes('AccessDenied')) {
        toast.warning(t('accounts.fetchRemoteAccessDenied'))
        openBucketDrawer(undefined, { accountId, bucketName: '', region: 'ap-guangzhou' })
        return
      }
      toast.error(message)
    },
    onSettled: () => setFetchingBucketsAccountId(null),
  })

  const saveBindingMutation = useMutation({
    mutationFn: () =>
      pluginsApi.updateProjectConfig(projectId!, 'tencent_cos', {
        default_bucket_id: binding.defaultBucketId ? Number(binding.defaultBucketId) : null,
        default_prefix: binding.defaultPrefix.trim(),
        allowed_global_bucket_ids: binding.allowedGlobalIds.map((item) => Number(item)),
        default_cdn_refresh_enabled: binding.defaultCdnRefresh,
      }),
    onSuccess: () => {
      const committed: BindingState = {
        ...binding,
        defaultPrefix: binding.defaultPrefix.trim(),
      }
      setBinding(committed)
      setSavedBinding(committed)
      toast.success(t('binding.saveSuccess'))
      void queryClient.invalidateQueries({ queryKey: pluginKeys.projectConfig(projectId!, 'tencent_cos') })
    },
    onError: (error) => toast.error(errorMessage(error, t('binding.saveFailed'))),
  })

  const isLoading =
    accountsQuery.isLoading ||
    bucketsQuery.isLoading ||
    (isProjectMode && projectBindingQuery.isLoading)
  const isError =
    accountsQuery.isError ||
    bucketsQuery.isError ||
    (isProjectMode && projectBindingQuery.isError)
  const queryError = accountsQuery.error ?? bucketsQuery.error ?? projectBindingQuery.error

  return (
    <SettingsQueryGuard
      isLoading={isLoading}
      isError={isError}
      error={queryError}
      errorTitle={t('loadFailedTitle')}
      onRetry={retryQueries}
    >
      <div className="space-y-5">
        <Tabs value={activeTab} onChange={setActiveTab} items={tabItems} />

        {isProjectMode && activeTab === 'binding' && (
          <div>
            <SettingsSection
              icon="icon-[ri--settings-3-line]"
              iconTone="accent"
              title={t('binding.title')}
              description={t('binding.description')}
            >
              <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
                <Field label={t('binding.defaultBucketLabel')}>
                  <Select
                    value={binding.defaultBucketId}
                    onChange={(value) =>
                      setBinding((previous) => ({ ...previous, defaultBucketId: value }))
                    }
                    options={[
                      { value: '', label: t('binding.defaultBucketAuto') },
                      ...buckets.map((item) => ({
                        value: String(item.id),
                        label: t('binding.defaultBucketOption', {
                          bucketName: item.bucket_name,
                          scope:
                            item.scope === 'project'
                              ? t('scopes.projectShort')
                              : t('scopes.globalTag'),
                        }),
                      })),
                    ]}
                  />
                </Field>
                <Field label={t('binding.defaultPrefixLabel')}>
                  <Input
                    value={binding.defaultPrefix}
                    placeholder={t('binding.defaultPrefixPlaceholder')}
                    onChange={(event) =>
                      setBinding((previous) => ({ ...previous, defaultPrefix: event.target.value }))
                    }
                  />
                </Field>
              </div>
              <Field
                label={t('binding.allowedGlobalLabel')}
                hint={t('binding.allowedGlobalHint')}
              >
                <MultiSelect
                  value={binding.allowedGlobalIds}
                  onChange={(values) =>
                    setBinding((previous) => ({ ...previous, allowedGlobalIds: values }))
                  }
                  options={globalBuckets.map((item) => ({
                    value: String(item.id),
                    label: t('binding.allowedGlobalOption', {
                      bucketName: item.bucket_name,
                      name: item.name,
                    }),
                  }))}
                  placeholder={t('binding.allowedGlobalPlaceholder')}
                />
              </Field>
              <SettingSwitch
                title={t('binding.defaultCdnRefreshTitle')}
                description={t('binding.defaultCdnRefreshDescription')}
                checked={binding.defaultCdnRefresh}
                onChange={(checked) =>
                  setBinding((previous) => ({ ...previous, defaultCdnRefresh: checked }))
                }
              />
            </SettingsSection>
            <SaveBar
              dirty={bindingDirty}
              loading={saveBindingMutation.isPending}
              label={t('binding.save')}
              resetLabel={t('actions.reset')}
              disableWhenClean
              onSave={() => saveBindingMutation.mutate()}
              onReset={() => setBinding(savedBinding)}
            />
          </div>
        )}

        {activeTab === 'accounts' && (
          <div className="space-y-4">
            <ResourceToolbar
              search={accountSearch}
              onSearchChange={setAccountSearch}
              searchPlaceholder={t('accounts.searchPlaceholder')}
              filters={
                isProjectMode ? (
                  <SegmentedControl
                    value={accountScopeFilter}
                    size="small"
                    onChange={(value) => setAccountScopeFilter(value as ScopeFilter)}
                    options={scopeFilterOptions}
                  />
                ) : undefined
              }
              summary={t('accounts.countSummary', { count: filteredAccounts.length })}
              actions={
                <Button variant="primary" size="small" onClick={() => openAccountDrawer()}>
                  <span className="icon-[ri--add-line] size-3.5" />
                  {isProjectMode ? t('accounts.addProject') : t('accounts.addGlobal')}
                </Button>
              }
            />

            {accounts.length === 0 ? (
              <Panel className="p-8">
                <EmptyState
                  icon="icon-[ri--key-2-line]"
                  title={t('accounts.emptyTitle')}
                  description={
                    isProjectMode
                      ? t('accounts.emptyDescriptionProject')
                      : t('accounts.emptyDescriptionGlobal')
                  }
                  action={
                    <Button variant="primary" size="small" onClick={() => openAccountDrawer()}>
                      <span className="icon-[ri--add-line] size-3.5" />
                      {isProjectMode ? t('accounts.addProject') : t('accounts.addGlobal')}
                    </Button>
                  }
                />
              </Panel>
            ) : filteredAccounts.length === 0 ? (
              <Panel className="p-8">
                <EmptyState
                  icon="icon-[ri--search-line]"
                  title={t('accounts.noMatchTitle')}
                  description={t('accounts.noMatchDescription')}
                />
              </Panel>
            ) : (
              <div className="grid grid-cols-1 gap-3.5 md:grid-cols-2 2xl:grid-cols-3">
                {filteredAccounts.map((account) => {
                  const canEditAccount = isProjectMode
                    ? account.scope === 'project'
                    : account.scope === 'global'
                  return (
                    <Panel key={account.id} className="flex flex-col justify-between gap-3 p-4">
                      <div className="space-y-2.5">
                        <div className="flex items-start justify-between gap-2">
                          <div className="min-w-0">
                            <div className="truncate text-text-primary system-md-semibold">
                              {account.name}
                            </div>
                            <div className="mt-1 flex flex-wrap gap-1.5">
                              <Badge tone={account.scope === 'project' ? 'blue' : 'gray'} size="small">
                                {account.scope === 'project'
                                  ? account.project_name
                                    ? t('scopes.projectWithName', { name: account.project_name })
                                    : t('scopes.projectShort')
                                  : t('scopes.globalShort')}
                              </Badge>
                              <Badge tone="gray" size="small">
                                {account.default_region}
                              </Badge>
                            </div>
                          </div>
                        </div>
                        <div className="grid grid-cols-2 gap-3 system-xs-regular">
                          <div className="min-w-0">
                            <div className="text-text-tertiary">{t('accounts.secretIdLabel')}</div>
                            <div className="mt-0.5 truncate text-text-secondary">
                              {account.secret_id_masked}
                            </div>
                          </div>
                          <div className="min-w-0">
                            <div className="text-text-tertiary">{t('accounts.appIdLabel')}</div>
                            <div className="mt-0.5 truncate text-text-secondary tabular-nums">
                              {account.app_id || '—'}
                            </div>
                          </div>
                        </div>
                      </div>
                      <div className="flex flex-wrap items-center justify-between gap-2 border-t border-divider-subtle pt-2.5">
                        <span
                          className={cn(
                            'inline-flex items-center gap-1.5 system-xs-medium',
                            account.has_secret_key ? 'text-text-success' : 'text-text-warning',
                          )}
                        >
                          <StatusDot tone={account.has_secret_key ? 'success' : 'warning'} />
                          {account.has_secret_key
                            ? t('accounts.secretConfigured')
                            : t('accounts.secretUnconfigured')}
                        </span>
                        <div className="flex flex-wrap items-center gap-1">
                          {canEditAccount && (
                            <Button
                              variant="ghost"
                              size="small"
                              loading={fetchingBucketsAccountId === account.id}
                              onClick={() => syncRemoteMutation.mutate(account.id)}
                            >
                              {t('accounts.fetchBuckets')}
                            </Button>
                          )}
                          <Button
                            variant="ghost"
                            size="small"
                            loading={testingAccountId === account.id}
                            onClick={() => testAccountMutation.mutate(account.id)}
                          >
                            {t('actions.test')}
                          </Button>
                          {canEditAccount && (
                            <>
                              <Button
                                variant="ghost"
                                size="small"
                                onClick={() => openAccountDrawer(account)}
                              >
                                {t('actions.edit')}
                              </Button>
                              <Button
                                variant="ghost"
                                tone="destructive"
                                size="small"
                                loading={deletingAccountId === account.id}
                                onClick={async () => {
                                  const confirmed = await confirm({
                                    title: t('accounts.deleteConfirmTitle', { name: account.name }),
                                    description: t('accounts.deleteConfirmDescription'),
                                    destructive: true,
                                  })
                                  if (confirmed) deleteAccountMutation.mutate(account.id)
                                }}
                              >
                                {t('actions.delete')}
                              </Button>
                            </>
                          )}
                        </div>
                      </div>
                    </Panel>
                  )
                })}
              </div>
            )}
          </div>
        )}

        {activeTab === 'buckets' && (
          <div className="space-y-4">
            <ResourceToolbar
              search={bucketSearch}
              onSearchChange={setBucketSearch}
              searchPlaceholder={t('buckets.searchPlaceholder')}
              filters={
                isProjectMode ? (
                  <SegmentedControl
                    value={bucketScopeFilter}
                    size="small"
                    onChange={(value) => setBucketScopeFilter(value as ScopeFilter)}
                    options={scopeFilterOptions}
                  />
                ) : undefined
              }
              summary={t('buckets.countSummary', { count: filteredBuckets.length })}
              actions={
                <Tooltip
                  content={
                    isProjectMode
                      ? t('buckets.addDisabledProjectHint')
                      : t('buckets.addDisabledGlobalHint')
                  }
                  disabled={selectableAccounts.length > 0}
                >
                  <span className="inline-flex">
                    <Button
                      variant="primary"
                      size="small"
                      disabled={selectableAccounts.length === 0}
                      onClick={() => openBucketDrawer()}
                    >
                      <span className="icon-[ri--add-line] size-3.5" />
                      {t('buckets.addButton')}
                    </Button>
                  </span>
                </Tooltip>
              }
            />

            <SettingsSection
              icon="icon-[ri--database-2-line]"
              iconTone="accent"
              title={t('buckets.sectionTitle')}
              description={t('buckets.sectionDescription')}
              badge={
                <Badge tone="gray" size="small" className="tabular-nums">
                  {filteredBuckets.length}
                </Badge>
              }
              noPadding
            >
              {buckets.length === 0 ? (
                <div className="p-8">
                  <EmptyState
                    icon="icon-[ri--database-2-line]"
                    title={t('buckets.emptyTitle')}
                    description={t('buckets.emptyDescription')}
                  />
                </div>
              ) : filteredBuckets.length === 0 ? (
                <div className="p-8">
                  <EmptyState
                    icon="icon-[ri--search-line]"
                    title={t('buckets.noMatchTitle')}
                    description={t('buckets.noMatchDescription')}
                  />
                </div>
              ) : (
                <div className="overflow-x-auto">
                  <table className="w-full text-left system-xs-regular">
                    <thead className="border-b border-divider-regular bg-background-section text-text-tertiary">
                      <tr>
                        <th className="px-4 py-2.5 system-xs-medium">{t('buckets.columns.bucket')}</th>
                        <th className="whitespace-nowrap px-3 py-2.5 system-xs-medium">
                          {t('buckets.columns.region')}
                        </th>
                        <th className="whitespace-nowrap px-3 py-2.5 system-xs-medium">
                          {t('buckets.columns.rootPrefix')}
                        </th>
                        <th className="px-3 py-2.5 system-xs-medium">{t('buckets.columns.cdnDomain')}</th>
                        <th className="whitespace-nowrap px-3 py-2.5 system-xs-medium">
                          {t('buckets.columns.permissions')}
                        </th>
                        <th className="whitespace-nowrap px-4 py-2.5 text-right system-xs-medium">
                          {t('buckets.columns.actions')}
                        </th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-divider-subtle">
                      {filteredBuckets.map((bucket) => {
                        const canEditBucket = isProjectMode
                          ? bucket.scope === 'project'
                          : bucket.scope === 'global'
                        return (
                          <tr key={bucket.id} className="hover:bg-background-default-hover">
                            <td className="px-4 py-3">
                              <div className="flex items-center gap-2">
                                <span className="text-text-primary system-sm-semibold tabular-nums">
                                  {bucket.bucket_name}
                                </span>
                                {bucket.is_default && (
                                  <Badge tone="blue" size="small">
                                    {t('buckets.defaultBadge')}
                                  </Badge>
                                )}
                              </div>
                              <div className="mt-1 flex flex-wrap items-center gap-1.5 text-text-tertiary system-xs-regular">
                                <span>{bucket.name}</span>
                                <span>·</span>
                                <Badge tone={bucket.scope === 'project' ? 'blue' : 'gray'} size="small">
                                  {bucket.scope === 'project'
                                    ? t('scopes.projectShort')
                                    : t('scopes.globalShort')}
                                </Badge>
                              </div>
                            </td>
                            <td className="whitespace-nowrap px-3 py-3 text-text-secondary">
                              {bucket.region}
                            </td>
                            <td className="whitespace-nowrap px-3 py-3 text-text-secondary">
                              {bucket.root_prefix ? `${bucket.root_prefix}/` : '/'}
                            </td>
                            <td className="px-3 py-3">
                              {bucket.cdn_domain ? (
                                <div className="space-y-1">
                                  <div className="text-text-primary">{bucket.cdn_domain}</div>
                                  {bucket.cdn_refresh_enabled && (
                                    <Badge tone="blue" size="small">
                                      {t('buckets.cdnRefreshEnabledBadge')}
                                    </Badge>
                                  )}
                                </div>
                              ) : (
                                <span className="text-text-tertiary">{t('buckets.cdnUnbound')}</span>
                              )}
                            </td>
                            <td className="whitespace-nowrap px-3 py-3 text-text-secondary">
                              {[
                                t('buckets.permRead'),
                                bucket.allow_write ? t('buckets.permWrite') : null,
                                bucket.allow_delete ? t('buckets.permDelete') : null,
                                bucket.enable_sts_direct_upload ? t('buckets.permSts') : null,
                              ]
                                .filter(Boolean)
                                .join(' / ')}
                            </td>
                            <td className="whitespace-nowrap px-4 py-3 text-right">
                              <div className="inline-flex items-center gap-1">
                                <Button
                                  variant="ghost"
                                  size="small"
                                  loading={testingBucketId === bucket.id}
                                  onClick={() => testBucketMutation.mutate(bucket.id)}
                                >
                                  {t('actions.test')}
                                </Button>
                                {canEditBucket && (
                                  <>
                                    <Button
                                      variant="ghost"
                                      size="small"
                                      loading={configuringCorsBucketId === bucket.id}
                                      onClick={() => configureCorsMutation.mutate(bucket.id)}
                                    >
                                      {t('buckets.configureCors')}
                                    </Button>
                                    <Button
                                      variant="ghost"
                                      size="small"
                                      onClick={() => openBucketDrawer(bucket)}
                                    >
                                      {t('actions.edit')}
                                    </Button>
                                    <Button
                                      variant="ghost"
                                      tone="destructive"
                                      size="small"
                                      loading={deletingBucketId === bucket.id}
                                      onClick={async () => {
                                        const confirmed = await confirm({
                                          title: t('buckets.deleteConfirmTitle', {
                                            bucketName: bucket.bucket_name,
                                          }),
                                          description: t('buckets.deleteConfirmDescription'),
                                          destructive: true,
                                        })
                                        if (confirmed) deleteBucketMutation.mutate(bucket.id)
                                      }}
                                    >
                                      {t('actions.delete')}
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
            </SettingsSection>
          </div>
        )}

        <Drawer
          open={accountDrawerOpen}
          onOpenChange={(nextOpen) => {
            if (!nextOpen) setAccountDrawerOpen(false)
          }}
          title={
            editingAccount
              ? t('accounts.drawerEditTitle')
              : isProjectMode
                ? t('accounts.drawerCreateProjectTitle')
                : t('accounts.drawerCreateGlobalTitle')
          }
          description={
            isProjectMode
              ? t('accounts.drawerDescriptionProject')
              : t('accounts.drawerDescriptionGlobal')
          }
          width={560}
          footer={
            <>
              <Button variant="secondary" onClick={() => setAccountDrawerOpen(false)}>
                {t('actions.cancel')}
              </Button>
              <Button
                variant="primary"
                loading={saveAccountMutation.isPending}
                onClick={handleSaveAccount}
              >
                {t('accounts.saveButton')}
              </Button>
            </>
          }
        >
          <div className="space-y-4">
            <SettingsSection
              icon="icon-[ri--key-2-line]"
              iconTone="accent"
              title={t('accounts.sectionBasicTitle')}
            >
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <Field label={t('accounts.nameLabel')} required error={accountErrors.name}>
                  <Input
                    value={accountName}
                    invalid={Boolean(accountErrors.name)}
                    placeholder={t('accounts.namePlaceholder')}
                    onChange={(event) => {
                      setAccountName(event.target.value)
                      setAccountErrors((previous) => ({ ...previous, name: undefined }))
                    }}
                  />
                </Field>
                <Field label={t('accounts.slugLabel')} required error={accountErrors.slug}>
                  <Input
                    value={accountSlug}
                    invalid={Boolean(accountErrors.slug)}
                    placeholder={t('accounts.slugPlaceholder')}
                    onChange={(event) => {
                      setAccountSlug(event.target.value)
                      setAccountErrors((previous) => ({ ...previous, slug: undefined }))
                    }}
                  />
                </Field>
              </div>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <Field label={t('accounts.secretIdFieldLabel')} required error={accountErrors.secretId}>
                  <Input
                    value={accountSecretId}
                    invalid={Boolean(accountErrors.secretId)}
                    placeholder={t('accounts.secretIdPlaceholder')}
                    onChange={(event) => {
                      setAccountSecretId(event.target.value)
                      setAccountErrors((previous) => ({ ...previous, secretId: undefined }))
                    }}
                  />
                </Field>
                <Field label={t('accounts.appIdFieldLabel')}>
                  <Input
                    value={accountAppId}
                    className="tabular-nums"
                    placeholder={t('accounts.appIdPlaceholder')}
                    onChange={(event) => setAccountAppId(event.target.value)}
                  />
                </Field>
              </div>
              <SecretField
                label={t('accounts.secretKeyLabel')}
                value={accountSecretKey}
                configured={Boolean(editingAccount?.has_secret_key)}
                required={!editingAccount}
                hint={editingAccount ? t('accounts.secretKeyHintEdit') : undefined}
                error={accountErrors.secretKey}
                placeholder={editingAccount ? undefined : t('accounts.secretKeyPlaceholder')}
                onChange={(value) => {
                  setAccountSecretKey(value)
                  setAccountErrors((previous) => ({ ...previous, secretKey: undefined }))
                }}
              />
            </SettingsSection>

            <SettingsSection
              icon="icon-[ri--cloud-line]"
              iconTone="neutral"
              title={t('accounts.sectionEndpointTitle')}
            >
              <Field label={t('accounts.regionLabel')}>
                <Select value={accountRegion} onChange={setAccountRegion} options={regionOptions} />
              </Field>
              <Field label={t('accounts.stsEndpointLabel')}>
                <Input
                  value={accountStsEndpoint}
                  placeholder={t('accounts.stsEndpointPlaceholder')}
                  onChange={(event) => setAccountStsEndpoint(event.target.value)}
                />
              </Field>
              <Field label={t('accounts.descriptionLabel')}>
                <Input
                  value={accountDescription}
                  placeholder={t('accounts.descriptionPlaceholder')}
                  onChange={(event) => setAccountDescription(event.target.value)}
                />
              </Field>
            </SettingsSection>
          </div>
        </Drawer>

        <Drawer
          open={bucketDrawerOpen}
          onOpenChange={(nextOpen) => {
            if (!nextOpen) setBucketDrawerOpen(false)
          }}
          title={editingBucket ? t('buckets.drawerEditTitle') : t('buckets.drawerCreateTitle')}
          description={t('buckets.drawerDescription')}
          width={560}
          footer={
            <>
              <Button variant="secondary" onClick={() => setBucketDrawerOpen(false)}>
                {t('actions.cancel')}
              </Button>
              <Button
                variant="primary"
                loading={saveBucketMutation.isPending}
                onClick={handleSaveBucket}
              >
                {t('buckets.saveButton')}
              </Button>
            </>
          }
        >
          <div className="space-y-4">
            <SettingsSection
              icon="icon-[ri--database-2-line]"
              iconTone="accent"
              title={t('buckets.sectionBasicTitle')}
            >
              <Field label={t('buckets.accountLabel')} required error={bucketErrors.accountId}>
                <Select
                  value={bucketAccountId}
                  onChange={(value) => {
                    setBucketAccountId(value)
                    setBucketErrors((previous) => ({ ...previous, accountId: undefined }))
                  }}
                  placeholder={
                    selectableAccounts.length === 0
                      ? t('buckets.accountEmptyPlaceholder')
                      : t('buckets.accountPlaceholder')
                  }
                  options={selectableAccounts.map((item) => ({
                    value: String(item.id),
                    label: t('buckets.accountOption', {
                      name: item.name,
                      scope:
                        item.scope === 'project'
                          ? t('scopes.projectShort')
                          : t('scopes.globalTag'),
                    }),
                  }))}
                />
              </Field>
              <Field label={t('buckets.regionLabel')} required error={bucketErrors.region}>
                <Select
                  value={bucketRegion}
                  onChange={(value) => {
                    setBucketRegion(value)
                    setBucketErrors((previous) => ({ ...previous, region: undefined }))
                  }}
                  options={regionOptions}
                />
              </Field>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <Field label={t('buckets.nameLabel')} required error={bucketErrors.name}>
                  <Input
                    value={bucketNameLabel}
                    invalid={Boolean(bucketErrors.name)}
                    placeholder={t('buckets.namePlaceholder')}
                    onChange={(event) => {
                      setBucketNameLabel(event.target.value)
                      setBucketErrors((previous) => ({ ...previous, name: undefined }))
                    }}
                  />
                </Field>
                <Field label={t('buckets.slugLabel')} required error={bucketErrors.slug}>
                  <Input
                    value={bucketSlug}
                    invalid={Boolean(bucketErrors.slug)}
                    placeholder={t('buckets.slugPlaceholder')}
                    onChange={(event) => {
                      setBucketSlug(event.target.value)
                      setBucketErrors((previous) => ({ ...previous, slug: undefined }))
                    }}
                  />
                </Field>
              </div>
              <Field label={t('buckets.cosNameLabel')} required error={bucketErrors.cosName}>
                <Input
                  value={bucketCosName}
                  invalid={Boolean(bucketErrors.cosName)}
                  placeholder={t('buckets.cosNamePlaceholder')}
                  onChange={(event) => {
                    setBucketCosName(event.target.value)
                    setBucketErrors((previous) => ({ ...previous, cosName: undefined }))
                  }}
                />
              </Field>
            </SettingsSection>

            <SettingsSection
              icon="icon-[ri--cloud-line]"
              iconTone="neutral"
              title={t('buckets.sectionRoutingTitle')}
            >
              <Field label={t('buckets.rootPrefixLabel')} hint={t('buckets.rootPrefixHint')}>
                <Input
                  value={bucketRootPrefix}
                  placeholder={t('buckets.rootPrefixPlaceholder')}
                  onChange={(event) => setBucketRootPrefix(event.target.value)}
                />
              </Field>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <Field label={t('buckets.cdnDomainLabel')}>
                  <Input
                    value={bucketCdnDomain}
                    placeholder={t('buckets.cdnDomainPlaceholder')}
                    onChange={(event) => setBucketCdnDomain(event.target.value)}
                  />
                </Field>
                <Field label={t('buckets.customDomainLabel')}>
                  <Input
                    value={bucketCustomDomain}
                    placeholder={t('buckets.customDomainPlaceholder')}
                    onChange={(event) => setBucketCustomDomain(event.target.value)}
                  />
                </Field>
              </div>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <Field label={t('buckets.endpointModeLabel')}>
                  <Select
                    value={bucketEndpointMode}
                    onChange={(value) =>
                      setBucketEndpointMode(value as 'public' | 'internal' | 'accelerate')
                    }
                    options={[
                      { value: 'public', label: t('buckets.endpointModes.public') },
                      { value: 'internal', label: t('buckets.endpointModes.internal') },
                      { value: 'accelerate', label: t('buckets.endpointModes.accelerate') },
                    ]}
                  />
                </Field>
                <Field label={t('buckets.defaultAclLabel')}>
                  <Select
                    value={bucketDefaultAcl}
                    onChange={(value) =>
                      setBucketDefaultAcl(value as 'default' | 'private' | 'public-read')
                    }
                    options={[
                      { value: 'default', label: t('buckets.acls.default') },
                      { value: 'private', label: t('buckets.acls.private') },
                      { value: 'public-read', label: t('buckets.acls.public-read') },
                    ]}
                  />
                </Field>
              </div>
              <Field label={t('buckets.defaultStorageClassLabel')}>
                <Select
                  value={bucketDefaultStorageClass}
                  onChange={(value) => setBucketDefaultStorageClass(value as CosStorageClass)}
                  options={storageClassOptions}
                />
              </Field>
              <Field label={t('buckets.defaultCacheControlLabel')}>
                <Input
                  value={bucketDefaultCacheControl}
                  placeholder={t('buckets.defaultCacheControlPlaceholder')}
                  onChange={(event) => setBucketDefaultCacheControl(event.target.value)}
                />
              </Field>
            </SettingsSection>

            <SettingsSection
              icon="icon-[ri--settings-3-line]"
              iconTone="green"
              title={t('buckets.sectionPoliciesTitle')}
            >
              <div className="space-y-2.5">
                <SettingSwitch
                  compact
                  title={t('buckets.allowWriteTitle')}
                  description={t('buckets.allowWriteDescription')}
                  checked={bucketAllowWrite}
                  onChange={setBucketAllowWrite}
                />
                <SettingSwitch
                  compact
                  title={t('buckets.allowDeleteTitle')}
                  description={t('buckets.allowDeleteDescription')}
                  checked={bucketAllowDelete}
                  onChange={setBucketAllowDelete}
                />
                <SettingSwitch
                  compact
                  title={t('buckets.enableStsTitle')}
                  description={t('buckets.enableStsDescription')}
                  checked={bucketEnableSts}
                  onChange={setBucketEnableSts}
                />
                <SettingSwitch
                  compact
                  title={t('buckets.cdnRefreshTitle')}
                  description={t('buckets.cdnRefreshDescription')}
                  checked={bucketCdnRefreshEnabled}
                  onChange={setBucketCdnRefreshEnabled}
                />
                <SettingSwitch
                  compact
                  title={t('buckets.isDefaultTitle')}
                  description={t('buckets.isDefaultDescription')}
                  checked={bucketIsDefault}
                  onChange={setBucketIsDefault}
                />
              </div>
            </SettingsSection>
          </div>
        </Drawer>

        <Dialog
          open={syncDialogAccountId !== null}
          onOpenChange={(nextOpen) => {
            if (!nextOpen) setSyncDialogAccountId(null)
          }}
          title={t('remoteImport.title')}
          description={t('remoteImport.description')}
          width={640}
        >
          <div className="max-h-80 space-y-2 overflow-y-auto">
            {remoteBuckets.length === 0 ? (
              <div className="py-6 text-center text-text-tertiary system-xs-regular">
                {t('remoteImport.empty')}
              </div>
            ) : (
              remoteBuckets.map((item) => (
                <div
                  key={item.bucket_name}
                  className="flex items-center justify-between rounded-lg border border-divider-regular p-3 system-xs-regular"
                >
                  <div>
                    <div className="text-text-primary system-sm-semibold tabular-nums">
                      {item.bucket_name}
                    </div>
                    <div className="mt-0.5 text-text-tertiary">{item.region}</div>
                  </div>
                  <Button
                    variant="secondary"
                    size="small"
                    onClick={() => {
                      const accountId = syncDialogAccountId!
                      setSyncDialogAccountId(null)
                      openBucketDrawer(undefined, {
                        accountId,
                        bucketName: item.bucket_name,
                        region: item.region,
                      })
                    }}
                  >
                    {t('remoteImport.importButton')}
                  </Button>
                </div>
              ))
            )}
          </div>
        </Dialog>
      </div>
    </SettingsQueryGuard>
  )
}

export function GeneralCosSettingsPanel({ onDirtyChange }: PluginGeneralSettingsSectionProps) {
  return <CosSettingsWorkspace projectId={null} onDirtyChange={onDirtyChange} />
}

export function ProjectCosSettingsPanel({ projectId, onDirtyChange }: PluginProjectSettingsSectionProps) {
  return <CosSettingsWorkspace projectId={Number(projectId)} onDirtyChange={onDirtyChange} />
}
