import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import i18next from 'i18next'
import { I18nextProvider, initReactI18next } from 'react-i18next'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { pluginsApi } from '@tasknexus/plugin-sdk'
import { tencentCosSettingsLocale } from '@/locales'
import { tencentCosApi, type CosAccountItem, type CosBucketItem } from '@/service/tencent-cos'
import { GeneralCosSettingsPanel, ProjectCosSettingsPanel } from './cos-settings-panel'

function createI18n() {
  const instance = i18next.createInstance()
  void instance.use(initReactI18next).init({
    lng: 'zh',
    fallbackLng: 'zh',
    interpolation: { escapeValue: false, prefix: '{', suffix: '}' },
    resources: {
      zh: { tencentCosSettings: tencentCosSettingsLocale.zh },
      en: { tencentCosSettings: tencentCosSettingsLocale.en },
    },
  })
  return instance
}

function renderPanel(element: React.ReactElement) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  })
  return render(
    <I18nextProvider i18n={createI18n()}>
      <QueryClientProvider client={queryClient}>{element}</QueryClientProvider>
    </I18nextProvider>,
  )
}

const sampleAccount: CosAccountItem = {
  id: 11,
  project: null,
  project_name: '',
  scope: 'global',
  name: '平台主账号',
  slug: 'platform-cos',
  app_id: '1258000000',
  secret_id: 'AKID123456',
  secret_id_masked: 'AKID****56',
  has_secret_key: false,
  default_region: 'ap-guangzhou',
  sts_endpoint: '',
  enabled: true,
  description: '',
  bucket_count: 1,
  created_at: '2026-12-20T00:00:00Z',
  updated_at: '2026-12-20T00:00:00Z',
}

const sampleBucket: CosBucketItem = {
  id: 21,
  project: null,
  project_name: '',
  scope: 'global',
  account: 11,
  account_name: '平台主账号',
  account_scope: 'global',
  name: '发版桶',
  slug: 'release-bucket',
  bucket_name: 'release-1258000000',
  region: 'ap-guangzhou',
  endpoint_mode: 'public',
  root_prefix: 'gem',
  custom_domain: '',
  cdn_domain: 'https://cdn.example.com',
  cdn_refresh_enabled: true,
  default_acl: 'default',
  default_storage_class: 'STANDARD',
  default_cache_control: '',
  allow_write: true,
  allow_delete: false,
  enable_sts_direct_upload: true,
  sts_max_duration_seconds: 1800,
  is_default: true,
  enabled: true,
  description: '',
  created_at: '2026-12-20T00:00:00Z',
  updated_at: '2026-12-20T00:00:00Z',
}

describe('CosSettingsPanel', () => {
  afterEach(() => {
    cleanup()
    vi.restoreAllMocks()
  })

  it('shows empty state and hides redundant scope filter in global mode', async () => {
    vi.spyOn(tencentCosApi, 'listAccounts').mockResolvedValue([])
    vi.spyOn(tencentCosApi, 'listBuckets').mockResolvedValue([])

    renderPanel(<GeneralCosSettingsPanel onDirtyChange={vi.fn()} />)

    await waitFor(() => {
      expect(screen.getByText('暂无腾讯云账号凭证')).toBeTruthy()
    })
    expect(screen.queryByTestId('segmented-control')).toBeNull()
    expect(screen.getByRole('tab', { name: /云账号/ })).toBeTruthy()
    expect(screen.getByRole('tab', { name: /存储桶/ })).toBeTruthy()
  })

  it('uses warning styling for unconfigured secret key and opens manual bucket drawer on AccessDenied', async () => {
    vi.spyOn(tencentCosApi, 'listAccounts').mockResolvedValue([sampleAccount])
    vi.spyOn(tencentCosApi, 'listBuckets').mockResolvedValue([sampleBucket])
    vi.spyOn(tencentCosApi, 'listRemoteBuckets').mockRejectedValue(new Error('AccessDenied: ListAllMyBuckets'))

    renderPanel(<GeneralCosSettingsPanel onDirtyChange={vi.fn()} />)

    await waitFor(() => {
      expect(screen.getByText('未配置密钥')).toBeTruthy()
    })
    const statusLabel = screen.getByText('未配置密钥')
    expect(statusLabel.className).toContain('text-text-warning')
    expect(statusLabel.className).not.toContain('text-text-success')

    fireEvent.click(screen.getByRole('button', { name: '拉取桶' }))

    await waitFor(() => {
      expect(screen.getByRole('dialog')).toBeTruthy()
      expect(screen.getByText('接入腾讯云 COS 存储桶')).toBeTruthy()
    })
  })

  it('clears dirty state on unmount and saves project binding via SaveBar', async () => {
    vi.spyOn(tencentCosApi, 'listAccounts').mockResolvedValue([sampleAccount])
    vi.spyOn(tencentCosApi, 'listBuckets').mockResolvedValue([sampleBucket])
    vi.spyOn(pluginsApi, 'getProjectConfig').mockResolvedValue({
      project_id: 7,
      plugin_id: 'tencent_cos',
      config: {
        default_bucket_id: 21,
        default_prefix: 'gem/apk',
        allowed_global_bucket_ids: [21],
        default_cdn_refresh_enabled: true,
      },
      updated_at: null,
    })
    const updateSpy = vi.spyOn(pluginsApi, 'updateProjectConfig').mockResolvedValue({
      project_id: 7,
      plugin_id: 'tencent_cos',
      config: {},
      updated_at: null,
    })
    const onDirtyChange = vi.fn()

    const { unmount } = renderPanel(<ProjectCosSettingsPanel projectId="7" onDirtyChange={onDirtyChange} />)

    await waitFor(() => {
      expect(screen.getByDisplayValue('gem/apk')).toBeTruthy()
    })

    fireEvent.change(screen.getByDisplayValue('gem/apk'), { target: { value: 'gem/ios' } })

    await waitFor(() => {
      expect(onDirtyChange).toHaveBeenCalledWith(true)
    })

    fireEvent.click(screen.getByRole('button', { name: '保存项目绑定' }))

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith(7, 'tencent_cos', {
        default_bucket_id: 21,
        default_prefix: 'gem/ios',
        allowed_global_bucket_ids: [21],
        default_cdn_refresh_enabled: true,
      })
    })

    fireEvent.change(screen.getByDisplayValue('gem/ios'), { target: { value: 'gem/dirty' } })
    await waitFor(() => {
      expect(onDirtyChange).toHaveBeenLastCalledWith(true)
    })

    unmount()
    expect(onDirtyChange).toHaveBeenLastCalledWith(false)
  })

  it('renders SettingsQueryGuard error state and retries queries', async () => {
    const accountsSpy = vi.spyOn(tencentCosApi, 'listAccounts').mockRejectedValueOnce(new Error('network error'))
    vi.spyOn(tencentCosApi, 'listBuckets').mockResolvedValue([])

    renderPanel(<GeneralCosSettingsPanel onDirtyChange={vi.fn()} />)

    await waitFor(() => {
      expect(screen.getByText('加载腾讯云 COS 配置失败')).toBeTruthy()
    })

    accountsSpy.mockResolvedValueOnce([])
    fireEvent.click(screen.getByRole('button', { name: 'retry' }))

    await waitFor(() => {
      expect(screen.getByText('暂无腾讯云账号凭证')).toBeTruthy()
    })
  })
})
