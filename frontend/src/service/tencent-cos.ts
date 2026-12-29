import { http } from '@tasknexus/plugin-sdk'

export type CosScope = 'global' | 'project'

export type CosAccountItem = {
  id: number
  project: number | null
  project_name: string
  scope: CosScope
  name: string
  slug: string
  app_id: string
  secret_id: string
  secret_id_masked: string
  has_secret_key: boolean
  default_region: string
  sts_endpoint: string
  enabled: boolean
  description: string
  bucket_count: number
  created_at: string
  updated_at: string
}

export type CosAccountPayload = {
  project?: number | null
  name: string
  slug: string
  app_id?: string
  secret_id: string
  secret_key?: string
  default_region?: string
  sts_endpoint?: string
  enabled?: boolean
  description?: string
}

export type CosStorageClass =
  | ''
  | 'STANDARD'
  | 'MAZ_STANDARD'
  | 'STANDARD_IA'
  | 'MAZ_STANDARD_IA'
  | 'ARCHIVE'
  | 'INTELLIGENT_TIERING'
  | 'MAZ_INTELLIGENT_TIERING'

export const STORAGE_CLASS_OPTIONS: Array<{ value: CosStorageClass; label: string }> = [
  { value: '', label: '继承存储桶默认（自动适配单/多AZ）' },
  { value: 'STANDARD', label: '标准存储 (STANDARD)' },
  { value: 'MAZ_STANDARD', label: '标准存储·多AZ (MAZ_STANDARD)' },
  { value: 'STANDARD_IA', label: '低频存储 (STANDARD_IA)' },
  { value: 'MAZ_STANDARD_IA', label: '低频存储·多AZ (MAZ_STANDARD_IA)' },
  { value: 'ARCHIVE', label: '归档存储 (ARCHIVE)' },
  { value: 'INTELLIGENT_TIERING', label: '智能分层 (INTELLIGENT_TIERING)' },
  { value: 'MAZ_INTELLIGENT_TIERING', label: '智能分层·多AZ (MAZ_INTELLIGENT_TIERING)' },
]

export type CosBucketItem = {
  id: number
  project: number | null
  project_name: string
  scope: CosScope
  account: number
  account_name: string
  account_scope: CosScope
  name: string
  slug: string
  bucket_name: string
  region: string
  endpoint_mode: 'public' | 'internal' | 'accelerate'
  root_prefix: string
  custom_domain: string
  cdn_domain: string
  cdn_refresh_enabled: boolean
  default_acl: 'default' | 'private' | 'public-read'
  default_storage_class: CosStorageClass
  default_cache_control: string
  allow_write: boolean
  allow_delete: boolean
  enable_sts_direct_upload: boolean
  sts_max_duration_seconds: number
  is_default: boolean
  enabled: boolean
  description: string
  created_at: string
  updated_at: string
}

export type CosBucketPayload = {
  project?: number | null
  account: number
  name: string
  slug: string
  bucket_name: string
  region: string
  endpoint_mode?: 'public' | 'internal' | 'accelerate'
  root_prefix?: string
  custom_domain?: string
  cdn_domain?: string
  cdn_refresh_enabled?: boolean
  default_acl?: 'default' | 'private' | 'public-read'
  default_storage_class?: CosStorageClass
  default_cache_control?: string
  allow_write?: boolean
  allow_delete?: boolean
  enable_sts_direct_upload?: boolean
  sts_max_duration_seconds?: number
  is_default?: boolean
  enabled?: boolean
  description?: string
}

export type CosRemoteBucketItem = {
  bucket_name: string
  region: string
  creation_date: string
}

export type CosObjectEntry = {
  name: string
  path: string
  full_key: string
  is_dir: boolean
  size: number
  mtime_ms: number
  storage_class: string
  etag: string
  content_type: string
  origin_url: string
  cdn_url: string
  public_url: string
  cos_uri: string
}

export type CosObjectsResponse = {
  bucket: CosBucketItem
  path: string
  search: string
  entries: CosObjectEntry[]
  is_truncated: boolean
  next_continuation_token: string
}

export type CosObjectMeta = {
  name: string
  path: string
  full_key: string
  size: number
  etag: string
  content_type: string
  cache_control: string
  content_disposition: string
  content_encoding: string
  storage_class: string
  version_id: string
  last_modified: string
  acl: string
  metadata: Record<string, string>
  origin_url: string
  cdn_url: string
  public_url: string
  cos_uri: string
}

export type CosObjectVersion = {
  version_id: string
  is_latest: boolean
  size: number
  etag: string
  storage_class: string
  mtime_ms: number
}

export type CosPresignResult = {
  path: string
  full_key: string
  method: string
  expires_seconds: number
  signed_url: string
  origin_url: string
  cdn_url: string
}

export type CosStsCredentials = {
  tmp_secret_id: string
  tmp_secret_key: string
  session_token: string
  start_time: number
  expired_time: number
  duration_seconds: number
  bucket_name: string
  region: string
  scoped_prefix: string
  allow_prefix: string
  allow_actions: string[]
}

export type CosCdnRefreshResult = {
  mode: string
  task_id: string
  request_id: string
  target_count: number
  targets: string[]
}

export type CosCorsInspection = {
  cors_ready: boolean | null
  status?: 'ready' | 'missing' | 'unknown'
  rules: Array<Record<string, unknown>>
}

export type CosTransferJob = {
  id: number
  project: number | null
  bucket: number | null
  bucket_slug: string
  bucket_name: string
  job_type: string
  status: 'pending' | 'running' | 'succeeded' | 'failed'
  progress_percent: number
  total_count: number
  processed_count: number
  total_bytes: number
  transferred_bytes: number
  params_json: Record<string, unknown>
  result_json: Record<string, unknown>
  error_message: string
  operator_name: string
  operator_avatar_url?: string
  created_at: string
  finished_at: string | null
}

export type CosAuditLogItem = {
  id: number
  project: number | null
  bucket: number | null
  bucket_slug: string
  operator: number | null
  operator_name: string
  operator_avatar_url?: string
  source_channel: string
  action: string
  object_key: string
  target_key: string
  size_bytes: number
  succeeded: boolean
  error_message: string
  extra_json: Record<string, unknown>
  created_at: string
}

export type FileCenterSourceSummary = {
  id: number
  name: string
  slug: string
  driver: string
  base_url: string
  public_url_prefix: string
  is_default: boolean
}

export const tencentCosKeys = {
  all: ['tencent-cos'] as const,
  accounts: (projectId?: number | string | null, includeDisabled = true) =>
    ['tencent-cos', 'accounts', projectId ?? 'all', includeDisabled] as const,
  buckets: (projectId?: number | string | null, includeDisabled = false) =>
    ['tencent-cos', 'buckets', projectId ?? 'all', includeDisabled] as const,
  objects: (bucketId: number | string, path: string, search: string, token = '') =>
    ['tencent-cos', 'objects', bucketId, path, search, token] as const,
  objectMeta: (bucketId: number | string, path: string) =>
    ['tencent-cos', 'meta', bucketId, path] as const,
  objectVersions: (bucketId: number | string, path: string) =>
    ['tencent-cos', 'versions', bucketId, path] as const,
  cors: (bucketId: number | string) => ['tencent-cos', 'cors', bucketId] as const,
  auditLogs: (bucketId?: number | string | null) => ['tencent-cos', 'audit', bucketId ?? 'all'] as const,
  jobs: (bucketId?: number | string | null) => ['tencent-cos', 'jobs', bucketId ?? 'all'] as const,
  fileCenterSources: () => ['tencent-cos', 'file-center-sources'] as const,
}

export function formatFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let current = bytes
  let unitIndex = 0
  while (current >= 1024 && unitIndex < units.length - 1) {
    current /= 1024
    unitIndex += 1
  }
  const precision = current >= 100 || unitIndex === 0 ? 0 : 1
  return `${current.toFixed(precision)} ${units[unitIndex]}`
}

export function storageClassLabel(value: string): string {
  switch (value) {
    case '':
    case 'DEFAULT':
      return '继承桶默认'
    case 'STANDARD':
      return '标准存储'
    case 'MAZ_STANDARD':
      return '标准存储（多AZ）'
    case 'STANDARD_IA':
      return '低频存储'
    case 'MAZ_STANDARD_IA':
      return '低频存储（多AZ）'
    case 'ARCHIVE':
      return '归档存储'
    case 'INTELLIGENT_TIERING':
      return '智能分层'
    case 'MAZ_INTELLIGENT_TIERING':
      return '智能分层（多AZ）'
    default:
      return value || '标准存储'
  }
}

export function aclLabel(value: string): string {
  switch (value) {
    case 'public-read':
      return '公有读'
    case 'public-read-write':
      return '公有读写'
    case 'private':
      return '私有'
    default:
      return '继承桶策略'
  }
}

export const tencentCosApi = {
  listAccounts: (params?: { project_id?: number | string | null; include_disabled?: boolean; scope?: string }) =>
    http
      .get<CosAccountItem[]>('/api/tencent-cos/accounts/', {
        params: {
          project_id: params?.project_id ?? undefined,
          include_disabled: params?.include_disabled ? 'true' : undefined,
          scope: params?.scope ?? undefined,
        },
      })
      .then((response) => response.data),

  createAccount: (payload: CosAccountPayload) =>
    http.post<CosAccountItem>('/api/tencent-cos/accounts/', payload).then((response) => response.data),

  updateAccount: (accountId: number, payload: Partial<CosAccountPayload>) =>
    http.patch<CosAccountItem>(`/api/tencent-cos/accounts/${accountId}/`, payload).then((response) => response.data),

  deleteAccount: (accountId: number) =>
    http.delete(`/api/tencent-cos/accounts/${accountId}/`).then(() => undefined),

  testAccount: (accountId: number) =>
    http
      .post<{ ok: boolean; bucket_count: number; message: string }>(`/api/tencent-cos/accounts/${accountId}/test/`)
      .then((response) => response.data),

  listRemoteBuckets: (accountId: number) =>
    http
      .get<{ buckets: CosRemoteBucketItem[] }>(`/api/tencent-cos/accounts/${accountId}/remote-buckets/`)
      .then((response) => response.data.buckets),

  listBuckets: (params?: { project_id?: number | string | null; include_disabled?: boolean; scope?: string }) =>
    http
      .get<CosBucketItem[]>('/api/tencent-cos/buckets/', {
        params: {
          project_id: params?.project_id ?? undefined,
          include_disabled: params?.include_disabled ? 'true' : undefined,
          scope: params?.scope ?? undefined,
        },
      })
      .then((response) => response.data),

  createBucket: (payload: CosBucketPayload) =>
    http.post<CosBucketItem>('/api/tencent-cos/buckets/', payload).then((response) => response.data),

  updateBucket: (bucketId: number, payload: Partial<CosBucketPayload>) =>
    http.patch<CosBucketItem>(`/api/tencent-cos/buckets/${bucketId}/`, payload).then((response) => response.data),

  deleteBucket: (bucketId: number) =>
    http.delete(`/api/tencent-cos/buckets/${bucketId}/`).then(() => undefined),

  testBucket: (bucketId: number) =>
    http
      .post<{
        ok: boolean
        bucket_name: string
        region: string
        cors_ready: boolean | null
        cors_status?: 'ready' | 'missing' | 'unknown'
        message: string
      }>(`/api/tencent-cos/buckets/${bucketId}/test/`)
      .then((response) => response.data),

  inspectCors: (bucketId: number) =>
    http
      .get<CosCorsInspection>(`/api/tencent-cos/buckets/${bucketId}/cors/`, {
        params: { origin: typeof window !== 'undefined' ? window.location.origin : '' },
      })
      .then((response) => response.data),

  configureCors: (bucketId: number, allowedOrigins: string[]) =>
    http
      .put<CosCorsInspection>(`/api/tencent-cos/buckets/${bucketId}/cors/`, { allowed_origins: allowedOrigins })
      .then((response) => response.data),

  listObjects: (
    bucketId: number,
    params?: { path?: string; search?: string; continuation_token?: string; max_keys?: number },
  ) =>
    http
      .get<CosObjectsResponse>(`/api/tencent-cos/buckets/${bucketId}/objects/`, { params })
      .then((response) => response.data),

  deleteObjects: (bucketId: number, paths: string[], recursive = false) =>
    http
      .delete<{ deleted_count: number; deleted_keys: string[] }>(`/api/tencent-cos/buckets/${bucketId}/objects/`, {
        data: { paths, recursive },
      })
      .then((response) => response.data),

  getObjectMeta: (bucketId: number, path: string) =>
    http
      .get<CosObjectMeta>(`/api/tencent-cos/buckets/${bucketId}/objects/meta/`, { params: { path } })
      .then((response) => response.data),

  updateObjectMeta: (
    bucketId: number,
    payload: {
      path: string
      content_type?: string
      cache_control?: string
      content_disposition?: string
      content_encoding?: string
      storage_class?: string
      acl?: string
      metadata?: Record<string, string>
    },
  ) =>
    http.patch<CosObjectMeta>(`/api/tencent-cos/buckets/${bucketId}/objects/meta/`, payload).then((response) => response.data),

  listObjectVersions: (bucketId: number, path: string) =>
    http
      .get<{ path: string; versions: CosObjectVersion[] }>(`/api/tencent-cos/buckets/${bucketId}/objects/versions/`, {
        params: { path },
      })
      .then((response) => response.data.versions),

  mkdir: (bucketId: number, path: string) =>
    http.post(`/api/tencent-cos/buckets/${bucketId}/objects/mkdir/`, { path }).then((response) => response.data),

  copyOrMove: (bucketId: number, sourcePath: string, targetPath: string, move: boolean) =>
    http
      .post(`/api/tencent-cos/buckets/${bucketId}/objects/copy-move/`, {
        source_path: sourcePath,
        target_path: targetPath,
        move,
      })
      .then((response) => response.data),

  readTextContent: (bucketId: number, path: string) =>
    http
      .get<{ path: string; content: string; public_url: string; cdn_url: string }>(
        `/api/tencent-cos/buckets/${bucketId}/objects/content/`,
        { params: { path } },
      )
      .then((response) => response.data),

  writeTextContent: (bucketId: number, path: string, content: string, contentType = '') =>
    http
      .put(`/api/tencent-cos/buckets/${bucketId}/objects/content/`, {
        path,
        content,
        content_type: contentType,
      })
      .then((response) => response.data),

  uploadViaProxy: (
    bucketId: number,
    file: File,
    options: {
      path: string
      relativePath?: string
      acl?: string
      storageClass?: string
      cacheControl?: string
      contentType?: string
      autoPurgeCdn?: boolean
    },
    onProgress?: (percent: number) => void,
  ) => {
    const formData = new FormData()
    formData.append('file', file)
    formData.append('path', options.path)
    if (options.relativePath) formData.append('relative_path', options.relativePath)
    if (options.acl) formData.append('acl', options.acl)
    if (options.storageClass) formData.append('storage_class', options.storageClass)
    if (options.cacheControl) formData.append('cache_control', options.cacheControl)
    if (options.contentType) formData.append('content_type', options.contentType)
    if (options.autoPurgeCdn) formData.append('auto_purge_cdn', 'true')
    return http
      .post(`/api/tencent-cos/buckets/${bucketId}/objects/upload/`, formData, {
        headers: { 'Content-Type': 'multipart/form-data' },
        onUploadProgress: (event) => {
          if (onProgress && event.total) {
            onProgress(Math.round((event.loaded / event.total) * 100))
          }
        },
      })
      .then((response) => response.data)
  },

  fetchObjectBlob: (bucketId: number, path: string) =>
    http
      .get<Blob>(`/api/tencent-cos/buckets/${bucketId}/objects/download/`, {
        params: { path },
        responseType: 'blob',
      })
      .then((response) => response.data),

  presignObject: (
    bucketId: number,
    payload: { path: string; method?: 'GET' | 'PUT'; expires_seconds?: number; download_filename?: string },
  ) =>
    http
      .post<CosPresignResult>(`/api/tencent-cos/buckets/${bucketId}/objects/presign/`, payload)
      .then((response) => response.data),

  issueStsCredentials: (
    bucketId: number,
    payload: { prefix: string; actions?: string[]; duration_seconds?: number },
  ) =>
    http
      .post<CosStsCredentials>(`/api/tencent-cos/buckets/${bucketId}/sts-credentials/`, payload)
      .then((response) => response.data),

  notifyUploadComplete: (
    bucketId: number,
    payload: { path: string; size_bytes: number; etag: string; auto_purge_cdn?: boolean },
  ) =>
    http
      .post(`/api/tencent-cos/buckets/${bucketId}/upload-complete/`, payload)
      .then((response) => response.data),

  refreshCdn: (
    bucketId: number,
    payload: { mode: 'url' | 'path' | 'push'; targets: string[]; flush_type?: 'flush' | 'delete' },
  ) =>
    http
      .post<CosCdnRefreshResult>(`/api/tencent-cos/buckets/${bucketId}/cdn-refresh/`, payload)
      .then((response) => response.data),

  importFromFileCenter: (
    bucketId: number,
    payload: {
      source_slug: string
      source_path: string
      target_prefix?: string
      target_key?: string
      acl?: string
      storage_class?: string
      cache_control?: string
      auto_purge_cdn?: boolean
      async?: boolean
    },
  ) =>
    http
      .post<CosTransferJob>(`/api/tencent-cos/buckets/${bucketId}/import-from-file-center/`, payload)
      .then((response) => response.data),

  listFileCenterSources: () =>
    http
      .get<{ available: boolean; sources: FileCenterSourceSummary[] }>('/api/tencent-cos/file-center-sources/')
      .then((response) => response.data),

  listJobs: (bucketId?: number | null) =>
    http
      .get<CosTransferJob[]>('/api/tencent-cos/jobs/', {
        params: { bucket_id: bucketId ?? undefined },
      })
      .then((response) => response.data),

  listAuditLogs: (bucketId?: number | null, action?: string) =>
    http
      .get<CosAuditLogItem[]>('/api/tencent-cos/audit-logs/', {
        params: {
          bucket_id: bucketId ?? undefined,
          action: action || undefined,
        },
      })
      .then((response) => response.data),
}
