import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { render, screen, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { describe, expect, it, vi } from 'vitest'
import CosBrowserPage from './pages/cos-browser-page'
import { aclLabel, formatFileSize, storageClassLabel, tencentCosApi } from '@/service/tencent-cos'

describe('CosBrowserPage', () => {
  it('formats byte sizes and labels cleanly', () => {
    expect(formatFileSize(0)).toBe('0 B')
    expect(formatFileSize(1024 * 1024 * 482.6)).toBe('483 MB')
    expect(storageClassLabel('STANDARD_IA')).toBe('低频存储')
    expect(aclLabel('public-read')).toBe('公有读')
  })

  it('renders bucket metadata and object rows', async () => {
    const bucket = {
      id: 1,
      project: 1,
      project_name: 'GEM 客户端',
      scope: 'project' as const,
      account: 1,
      account_name: 'GEM 独立账号',
      account_scope: 'project' as const,
      name: '发版包桶',
      slug: 'gem-release',
      bucket_name: 'gem-release-1258000000',
      region: 'ap-guangzhou',
      endpoint_mode: 'public' as const,
      root_prefix: 'gem',
      custom_domain: '',
      cdn_domain: 'https://cdn-dl.gem.io',
      cdn_refresh_enabled: true,
      default_acl: 'default' as const,
      default_storage_class: 'STANDARD' as const,
      default_cache_control: '',
      allow_write: true,
      allow_delete: true,
      enable_sts_direct_upload: true,
      sts_max_duration_seconds: 1800,
      is_default: true,
      enabled: true,
      description: '',
      created_at: '2026-12-21T00:00:00Z',
      updated_at: '2026-12-21T00:00:00Z',
    }
    vi.spyOn(tencentCosApi, 'listBuckets').mockResolvedValue([bucket])
    vi.spyOn(tencentCosApi, 'inspectCors').mockResolvedValue({ cors_ready: true, rules: [] })
    vi.spyOn(tencentCosApi, 'listObjects').mockResolvedValue({
      bucket,
      path: '',
      search: '',
      is_truncated: false,
      next_continuation_token: '',
      entries: [
        {
          name: 'version.txt',
          path: 'apk/version.txt',
          full_key: 'gem/apk/version.txt',
          is_dir: false,
          size: 1840,
          mtime_ms: 1766280000000,
          storage_class: 'STANDARD',
          etag: 'abc123',
          content_type: 'text/plain; charset=utf-8',
          origin_url: 'https://gem-release-1258000000.cos.ap-guangzhou.myqcloud.com/gem/apk/version.txt',
          cdn_url: 'https://cdn-dl.gem.io/gem/apk/version.txt',
          public_url: 'https://cdn-dl.gem.io/gem/apk/version.txt',
          cos_uri: 'cos://gem-release-1258000000/gem/apk/version.txt',
        },
      ],
    })

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    })

    render(
      <QueryClientProvider client={queryClient}>
        <MemoryRouter>
          <CosBrowserPage />
        </MemoryRouter>
      </QueryClientProvider>,
    )

    await waitFor(() => {
      expect(screen.getByText('version.txt')).toBeTruthy()
      expect(screen.getByText('CORS 就绪')).toBeTruthy()
    })
  })
})
