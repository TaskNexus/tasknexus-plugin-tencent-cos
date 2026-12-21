import COS from 'cos-js-sdk-v5'
import { tencentCosApi, type CosBucketItem, type CosStsCredentials } from './tencent-cos'

export type UploadTaskProgress = {
  loaded: number
  total: number
  percent: number
  speed: number
}

export type DirectUploadOptions = {
  bucket: CosBucketItem
  file: File
  targetRelativePath: string
  acl?: string
  storageClass?: string
  cacheControl?: string
  autoDetectContentType?: boolean
  autoPurgeCdn?: boolean
  credentials?: CosStsCredentials
  onProgress?: (progress: UploadTaskProgress) => void
  onTaskReady?: (taskId: string, cosInstance: COS) => void
}

function detectContentType(fileName: string, fallbackType: string): string {
  const lowered = fileName.toLowerCase()
  if (lowered.endsWith('.apk')) return 'application/vnd.android.package-archive'
  if (lowered.endsWith('.ipa')) return 'application/octet-stream'
  if (lowered.endsWith('.plist')) return 'application/xml; charset=utf-8'
  if (lowered.endsWith('.json') || lowered.endsWith('.manifest')) return 'application/json; charset=utf-8'
  if (
    lowered.endsWith('.txt') ||
    lowered.endsWith('.md') ||
    lowered.endsWith('.yaml') ||
    lowered.endsWith('.yml')
  ) {
    return 'text/plain; charset=utf-8'
  }
  return fallbackType || 'application/octet-stream'
}

function joinObjectKey(rootPrefix: string, relativePath: string): string {
  const cleanRoot = rootPrefix.replace(/^\/+|\/+$/g, '')
  const cleanRelative = relativePath.replace(/^\/+/, '')
  return cleanRoot ? `${cleanRoot}/${cleanRelative}` : cleanRelative
}

export async function uploadFileDirectWithSts(
  options: DirectUploadOptions,
): Promise<{ etag: string; path: string; credentials: CosStsCredentials }> {
  const { bucket, file, targetRelativePath } = options
  const parentDir = targetRelativePath.includes('/')
    ? targetRelativePath.slice(0, targetRelativePath.lastIndexOf('/'))
    : ''
  const credentials =
    options.credentials ??
    (await tencentCosApi.issueStsCredentials(bucket.id, {
      prefix: parentDir,
      actions: ['upload'],
      duration_seconds: 900,
    }))

  const cos = new COS({
    getAuthorization: (_authOptions, callback) => {
      callback({
        TmpSecretId: credentials.tmp_secret_id,
        TmpSecretKey: credentials.tmp_secret_key,
        SecurityToken: credentials.session_token,
        StartTime: credentials.start_time,
        ExpiredTime: credentials.expired_time,
      })
    },
  })

  const fullKey = joinObjectKey(bucket.root_prefix, targetRelativePath)
  const headers: Record<string, string> = {}
  if (options.autoDetectContentType !== false) {
    headers['Content-Type'] = detectContentType(file.name, file.type)
  }
  if (options.cacheControl?.trim()) {
    headers['Cache-Control'] = options.cacheControl.trim()
  }
  if (options.acl && options.acl !== 'default') {
    headers['x-cos-acl'] = options.acl
  }

  const resolvedStorageClass = (options.storageClass ?? bucket.default_storage_class ?? '').trim()
  const uploadParams: Parameters<COS['uploadFile']>[0] = {
    Bucket: bucket.bucket_name,
    Region: bucket.region,
    Key: fullKey,
    Body: file,
    Headers: headers,
    SliceSize: 1024 * 1024 * 8,
    onTaskReady: (taskId) => {
      options.onTaskReady?.(taskId, cos)
    },
    onProgress: (info) => {
      options.onProgress?.({
        loaded: info.loaded,
        total: info.total || file.size,
        percent: Math.round((info.percent || 0) * 100),
        speed: info.speed || 0,
      })
    },
  }
  if (resolvedStorageClass && resolvedStorageClass.toUpperCase() !== 'DEFAULT') {
    uploadParams.StorageClass = resolvedStorageClass as 'STANDARD'
  }

  const uploadResult = await new Promise<{ ETag?: string }>((resolve, reject) => {
    cos.uploadFile(uploadParams, (error, data) => {
      if (error) {
        reject(new Error(`直传 COS 失败：${error.message || String(error)}`))
        return
      }
      resolve(data ?? {})
    })
  })

  const etag = String(uploadResult.ETag || '').replace(/^"|"$/g, '')
  await tencentCosApi.notifyUploadComplete(bucket.id, {
    path: targetRelativePath,
    size_bytes: file.size,
    etag,
    auto_purge_cdn: Boolean(options.autoPurgeCdn),
  })

  return { etag, path: targetRelativePath, credentials }
}
