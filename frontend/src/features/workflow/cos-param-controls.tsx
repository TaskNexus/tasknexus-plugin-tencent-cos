import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import {
  Button,
  Dialog,
  Input,
  Loading,
  Select,
  TemplateInput,
  type PluginParamControlInputProps,
} from '@tasknexus/plugin-sdk'
import { tencentCosApi, tencentCosKeys } from '@/service/tencent-cos'

export function CosBucketParamInput({
  value,
  onChange,
  placeholder,
  projectId,
  disabled,
}: PluginParamControlInputProps) {
  const bucketsQuery = useQuery({
    queryKey: tencentCosKeys.buckets(projectId ?? null, false),
    queryFn: () => tencentCosApi.listBuckets({ project_id: projectId ?? undefined }),
  })

  const buckets = bucketsQuery.data ?? []

  return (
    <Select
      value={String(value ?? '')}
      onChange={(nextValue) => onChange(nextValue)}
      disabled={disabled || bucketsQuery.isLoading}
      placeholder={placeholder || '选择腾讯云 COS 存储桶（留空使用默认桶）'}
      options={[
        { value: '', label: '默认存储桶' },
        ...buckets.map((item) => ({
          value: item.slug,
          label: `${item.bucket_name} · ${item.name} (${item.scope === 'project' ? '项目专属' : '全局'})`,
        })),
      ]}
    />
  )
}

type CosPathPickerDialogProps = {
  open: boolean
  projectId?: number | string | null
  initialBucketSlug?: string
  initialPath?: string
  onClose: () => void
  onSelect: (path: string) => void
}

export function CosPathPickerDialog({
  open,
  projectId,
  initialBucketSlug = '',
  initialPath = '',
  onClose,
  onSelect,
}: CosPathPickerDialogProps) {
  const [selectedBucketSlug, setSelectedBucketSlug] = useState(initialBucketSlug)
  const [browsePath, setBrowsePath] = useState(initialPath.replace(/^\/+|\/+$/g, ''))

  const bucketsQuery = useQuery({
    queryKey: tencentCosKeys.buckets(projectId ?? null, false),
    queryFn: () => tencentCosApi.listBuckets({ project_id: projectId ?? undefined }),
    enabled: open,
  })

  const buckets = bucketsQuery.data ?? []
  const activeBucket =
    buckets.find((item) => item.slug === selectedBucketSlug || String(item.id) === selectedBucketSlug) ??
    buckets.find((item) => item.is_default) ??
    buckets[0] ??
    null

  const objectsQuery = useQuery({
    queryKey: tencentCosKeys.objects(activeBucket?.id ?? '', browsePath, '', ''),
    queryFn: () => tencentCosApi.listObjects(activeBucket!.id, { path: browsePath }),
    enabled: open && Boolean(activeBucket),
  })

  const goParent = () => {
    if (!browsePath) return
    const segments = browsePath.split('/').filter(Boolean)
    segments.pop()
    setBrowsePath(segments.join('/'))
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose()
      }}
      title="浏览并选择 COS 对象或目录路径"
      width={680}
    >
      <div className="space-y-3">
        <div className="flex items-center gap-2">
          <div className="w-64">
            <Select
              value={activeBucket?.slug ?? ''}
              onChange={(slug) => {
                setSelectedBucketSlug(slug)
                setBrowsePath('')
              }}
              options={buckets.map((item) => ({
                value: item.slug,
                label: `${item.bucket_name} (${item.region})`,
              }))}
            />
          </div>
          <Button variant="secondary" size="small" disabled={!browsePath} onClick={goParent}>
            上级目录
          </Button>
          <div className="min-w-0 flex-1 truncate rounded bg-background-section px-2.5 py-1.5 text-xs text-text-secondary">
            /{browsePath}
          </div>
          <Button
            variant="primary"
            size="small"
            onClick={() => {
              onSelect(browsePath ? `${browsePath}/` : '')
              onClose()
            }}
          >
            选用当前目录
          </Button>
        </div>

        <div className="max-h-80 overflow-y-auto rounded-lg border border-divider-regular">
          {objectsQuery.isLoading ? (
            <div className="p-6">
              <Loading label="加载目录..." />
            </div>
          ) : (objectsQuery.data?.entries ?? []).length === 0 ? (
            <div className="p-6 text-center text-xs text-text-tertiary">该目录下暂无对象</div>
          ) : (
            <div className="divide-y divide-divider-subtle">
              {(objectsQuery.data?.entries ?? []).map((entry) => (
                <div
                  key={entry.full_key}
                  className="flex items-center justify-between px-3 py-2 text-xs hover:bg-background-default-hover"
                >
                  <button
                    type="button"
                    onClick={() => {
                      if (entry.is_dir) {
                        setBrowsePath(entry.path)
                      } else {
                        onSelect(entry.path)
                        onClose()
                      }
                    }}
                    className="flex min-w-0 flex-1 items-center gap-2 text-left"
                  >
                    <span
                      className={
                        entry.is_dir
                          ? 'icon-[ri--folder-3-fill] text-text-warning'
                          : 'icon-[ri--file-3-line] text-text-tertiary'
                      }
                    />
                    <span className="truncate font-medium text-text-primary">
                      {entry.is_dir ? `${entry.name}/` : entry.name}
                    </span>
                  </button>
                  <Button
                    variant="ghost"
                    size="small"
                    onClick={() => {
                      onSelect(entry.is_dir ? `${entry.path}/` : entry.path)
                      onClose()
                    }}
                  >
                    选择
                  </Button>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </Dialog>
  )
}

export function CosObjectPathParamInput({
  value,
  onChange,
  placeholder,
  projectId,
  variables,
  disabled,
  allowTemplate,
}: PluginParamControlInputProps) {
  const [pickerOpen, setPickerOpen] = useState(false)
  const stringValue = String(value ?? '')

  return (
    <div className="flex items-center gap-2">
      <div className="min-w-0 flex-1">
        {allowTemplate && variables ? (
          <TemplateInput
            value={stringValue}
            onChange={(nextValue) => onChange(nextValue)}
            variables={variables}
            disabled={disabled}
            placeholder={placeholder || '例如 apk/android-prod/'}
          />
        ) : (
          <Input
            value={stringValue}
            onChange={(event) => onChange(event.target.value)}
            disabled={disabled}
            placeholder={placeholder || '例如 apk/android-prod/'}
          />
        )}
      </div>
      <Button
        variant="secondary"
        size="small"
        disabled={disabled}
        onClick={() => setPickerOpen(true)}
      >
        <span className="icon-[ri--folder-open-line] mr-1" />
        浏览 COS 目录
      </Button>
      <CosPathPickerDialog
        open={pickerOpen}
        projectId={projectId}
        initialPath={stringValue}
        onClose={() => setPickerOpen(false)}
        onSelect={(picked) => onChange(picked)}
      />
    </div>
  )
}
