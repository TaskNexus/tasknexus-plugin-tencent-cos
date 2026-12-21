import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import {
  Badge,
  Button,
  Field,
  Input,
  SegmentedControl,
  Select,
  Switch,
  Textarea,
  type PluginNodeConfigPanelProps,
  type PluginWorkflowDesignerExtension,
} from '@tasknexus/plugin-sdk'
import { tencentCosApi, tencentCosKeys } from '@/service/tencent-cos'
import { CosPathPickerDialog } from './cos-param-controls'

function BucketSelectField({
  projectId,
  value,
  readOnly,
  onChange,
}: {
  projectId?: number | string | null
  value: string
  readOnly: boolean
  onChange: (value: string) => void
}) {
  const bucketsQuery = useQuery({
    queryKey: tencentCosKeys.buckets(projectId ?? null, false),
    queryFn: () => tencentCosApi.listBuckets({ project_id: projectId ?? undefined }),
  })
  const buckets = bucketsQuery.data ?? []
  return (
    <Field label="目标 COS 存储桶">
      <Select
        value={value}
        disabled={readOnly}
        onChange={onChange}
        options={[
          { value: '', label: '默认存储桶（按项目/平台配置继承）' },
          ...buckets.map((item) => ({
            value: item.slug,
            label: `${item.bucket_name} (${item.scope === 'project' ? '项目专属' : '全局'} · ${item.region})`,
          })),
        ]}
      />
    </Field>
  )
}

function OutputBadges({ keys }: { keys: string[] }) {
  return (
    <div className="space-y-1.5 border-t border-divider-subtle pt-3">
      <div className="text-xs font-medium text-text-secondary">节点输出变量（供下游引用）</div>
      <div className="flex flex-wrap gap-1.5">
        {keys.map((key) => (
          <Badge key={key} tone="gray">
            {key}
          </Badge>
        ))}
      </div>
    </div>
  )
}

function CosUploadNodePanel({ projectId, inputs, readOnly, onInputChange }: PluginNodeConfigPanelProps) {
  const [pickerOpen, setPickerOpen] = useState(false)
  const sourceType = String(inputs.source_type ?? 'file_center')
  const autoPurgeCdn = inputs.auto_purge_cdn === true || inputs.auto_purge_cdn === 'true'

  const fileCenterQuery = useQuery({
    queryKey: tencentCosKeys.fileCenterSources(),
    queryFn: () => tencentCosApi.listFileCenterSources(),
    enabled: sourceType === 'file_center',
  })

  return (
    <div className="space-y-4">
      <BucketSelectField
        projectId={projectId}
        value={String(inputs.bucket ?? '')}
        readOnly={readOnly}
        onChange={(nextValue) => onInputChange('bucket', nextValue)}
      />

      <Field label="目标对象路径 / 目录前缀">
        <div className="flex items-center gap-2">
          <Input
            value={String(inputs.target_path ?? '')}
            disabled={readOnly}
            onChange={(event) => onInputChange('target_path', event.target.value)}
            placeholder="例如 apk/${platform}-${build_env}/"
          />
          <Button variant="secondary" size="small" disabled={readOnly} onClick={() => setPickerOpen(true)}>
            浏览 COS 目录
          </Button>
        </div>
      </Field>

      <Field label="文件来源">
        <SegmentedControl
          value={sourceType}
          onChange={(nextValue) => onInputChange('source_type', nextValue)}
          options={[
            { value: 'file_center', label: '内网文件中心' },
            { value: 'http_url', label: 'HTTP URL' },
            { value: 'inline_text', label: '内联文本' },
          ]}
        />
      </Field>

      {sourceType === 'file_center' && (
        <>
          <Field label="文件中心源">
            <Select
              value={String(inputs.file_center_source ?? '')}
              disabled={readOnly}
              onChange={(nextValue) => onInputChange('file_center_source', nextValue)}
              options={[
                { value: '', label: '默认文件源' },
                ...(fileCenterQuery.data?.sources ?? []).map((item) => ({
                  value: item.slug,
                  label: `${item.name} (${item.slug})`,
                })),
              ]}
            />
          </Field>
          <Field label="文件中心源路径">
            <Input
              value={String(inputs.source_path ?? '')}
              disabled={readOnly}
              onChange={(event) => onInputChange('source_path', event.target.value)}
              placeholder="例如 android/${build_env}/${file_name}"
            />
          </Field>
        </>
      )}

      {sourceType === 'http_url' && (
        <Field label="HTTP(S) 下载地址">
          <Input
            value={String(inputs.source_path ?? '')}
            disabled={readOnly}
            onChange={(event) => onInputChange('source_path', event.target.value)}
            placeholder="https://..."
          />
        </Field>
      )}

      {sourceType === 'inline_text' && (
        <Field label="写入文本内容">
          <Textarea
            mono
            rows={5}
            value={String(inputs.inline_content ?? '')}
            disabled={readOnly}
            onChange={(event) => onInputChange('inline_content', event.target.value)}
            placeholder="支持模板变量，例如 ${version}"
          />
        </Field>
      )}

      <div className="grid grid-cols-2 gap-3">
        <Field label="访问权限 ACL">
          <Select
            value={String(inputs.acl ?? 'default')}
            disabled={readOnly}
            onChange={(nextValue) => onInputChange('acl', nextValue)}
            options={[
              { value: 'default', label: '继承桶策略' },
              { value: 'private', label: '私有读写' },
              { value: 'public-read', label: '公有读私有写' },
            ]}
          />
        </Field>
        <Field label="存储类型">
          <Select
            value={String(inputs.storage_class ?? 'STANDARD')}
            disabled={readOnly}
            onChange={(nextValue) => onInputChange('storage_class', nextValue)}
            options={[
              { value: 'STANDARD', label: '标准存储' },
              { value: 'STANDARD_IA', label: '低频存储' },
              { value: 'ARCHIVE', label: '归档存储' },
              { value: 'INTELLIGENT_TIERING', label: '智能分层' },
            ]}
          />
        </Field>
      </div>

      <div className="grid grid-cols-2 gap-3">
        <Field label="Content-Type（可选）">
          <Input
            value={String(inputs.content_type ?? '')}
            disabled={readOnly}
            onChange={(event) => onInputChange('content_type', event.target.value)}
            placeholder="留空按扩展名自动识别"
          />
        </Field>
        <Field label="Cache-Control（可选）">
          <Input
            value={String(inputs.cache_control ?? '')}
            disabled={readOnly}
            onChange={(event) => onInputChange('cache_control', event.target.value)}
            placeholder="public, max-age=3600"
          />
        </Field>
      </div>

      <div className="space-y-3 rounded-lg border border-divider-accent bg-state-accent-hover p-3">
        <div className="flex items-center justify-between text-xs">
          <span className="font-medium text-text-primary">上传完成后自动触发 CDN 刷新</span>
          <Switch
            checked={autoPurgeCdn}
            disabled={readOnly}
            onChange={(checked) => onInputChange('auto_purge_cdn', checked)}
          />
        </div>
        {autoPurgeCdn && (
          <SegmentedControl
            value={String(inputs.cdn_refresh_mode ?? 'url')}
            onChange={(nextValue) => onInputChange('cdn_refresh_mode', nextValue)}
            options={[
              { value: 'url', label: 'URL 精准刷新' },
              { value: 'path', label: '目录刷新' },
              { value: 'push', label: 'URL 预热' },
            ]}
          />
        )}
      </div>

      <OutputBadges keys={['bucket', 'key', 'cos_uri', 'origin_url', 'cdn_url', 'etag', 'size_bytes', 'cdn_task_id']} />

      <CosPathPickerDialog
        open={pickerOpen}
        projectId={projectId}
        initialBucketSlug={String(inputs.bucket ?? '')}
        initialPath={String(inputs.target_path ?? '')}
        onClose={() => setPickerOpen(false)}
        onSelect={(picked) => onInputChange('target_path', picked)}
      />
    </div>
  )
}

function CosDownloadNodePanel({ projectId, inputs, readOnly, onInputChange }: PluginNodeConfigPanelProps) {
  const outputMode = String(inputs.output_mode ?? 'text')
  return (
    <div className="space-y-4">
      <BucketSelectField
        projectId={projectId}
        value={String(inputs.bucket ?? '')}
        readOnly={readOnly}
        onChange={(nextValue) => onInputChange('bucket', nextValue)}
      />
      <Field label="COS 对象路径">
        <Input
          value={String(inputs.object_path ?? '')}
          disabled={readOnly}
          onChange={(event) => onInputChange('object_path', event.target.value)}
          placeholder="例如 apk/version.txt"
        />
      </Field>
      <Field label="输出模式">
        <SegmentedControl
          value={outputMode}
          onChange={(nextValue) => onInputChange('output_mode', nextValue)}
          options={[
            { value: 'text', label: '读取文本到变量' },
            { value: 'file_center', label: '转存至内网文件中心' },
          ]}
        />
      </Field>
      {outputMode === 'file_center' && (
        <>
          <Field label="文件中心源标识（可选）">
            <Input
              value={String(inputs.file_center_source ?? '')}
              disabled={readOnly}
              onChange={(event) => onInputChange('file_center_source', event.target.value)}
              placeholder="留空使用默认文件源"
            />
          </Field>
          <Field label="文件中心目标路径">
            <Input
              value={String(inputs.target_path ?? '')}
              disabled={readOnly}
              onChange={(event) => onInputChange('target_path', event.target.value)}
              placeholder="例如 downloads/version.txt"
            />
          </Field>
        </>
      )}
      <OutputBadges keys={['saved_path', 'text_content', 'size_bytes', 'public_url']} />
    </div>
  )
}

function CosManageNodePanel({ projectId, inputs, readOnly, onInputChange }: PluginNodeConfigPanelProps) {
  const operation = String(inputs.operation ?? 'list')
  const recursive = inputs.recursive === true || inputs.recursive === 'true'
  return (
    <div className="space-y-4">
      <BucketSelectField
        projectId={projectId}
        value={String(inputs.bucket ?? '')}
        readOnly={readOnly}
        onChange={(nextValue) => onInputChange('bucket', nextValue)}
      />
      <Field label="操作类型">
        <SegmentedControl
          value={operation}
          onChange={(nextValue) => onInputChange('operation', nextValue)}
          options={[
            { value: 'list', label: '列举' },
            { value: 'copy', label: '复制' },
            { value: 'move', label: '移动' },
            { value: 'delete', label: '删除' },
          ]}
        />
      </Field>
      <Field label={operation === 'delete' ? '待删除路径（每行一条）' : '源路径 / 目录前缀'}>
        <Input
          value={String(inputs.source_path ?? '')}
          disabled={readOnly}
          onChange={(event) => onInputChange('source_path', event.target.value)}
        />
      </Field>
      {(operation === 'copy' || operation === 'move') && (
        <Field label="目标路径">
          <Input
            value={String(inputs.target_path ?? '')}
            disabled={readOnly}
            onChange={(event) => onInputChange('target_path', event.target.value)}
          />
        </Field>
      )}
      {(operation === 'delete' || operation === 'list') && (
        <div className="flex items-center justify-between text-xs">
          <span className="text-text-secondary">递归处理子目录</span>
          <Switch
            checked={recursive}
            disabled={readOnly}
            onChange={(checked) => onInputChange('recursive', checked)}
          />
        </div>
      )}
      <OutputBadges keys={['affected_count', 'items', 'summary']} />
    </div>
  )
}

function CosPresignNodePanel({ projectId, inputs, readOnly, onInputChange }: PluginNodeConfigPanelProps) {
  return (
    <div className="space-y-4">
      <BucketSelectField
        projectId={projectId}
        value={String(inputs.bucket ?? '')}
        readOnly={readOnly}
        onChange={(nextValue) => onInputChange('bucket', nextValue)}
      />
      <Field label="对象路径">
        <Input
          value={String(inputs.object_path ?? '')}
          disabled={readOnly}
          onChange={(event) => onInputChange('object_path', event.target.value)}
          placeholder="例如 apk/android-prod/app.apk"
        />
      </Field>
      <div className="grid grid-cols-2 gap-3">
        <Field label="签名方法">
          <Select
            value={String(inputs.method ?? 'GET')}
            disabled={readOnly}
            onChange={(nextValue) => onInputChange('method', nextValue)}
            options={[
              { value: 'GET', label: 'GET（临时下载）' },
              { value: 'PUT', label: 'PUT（临时上传）' },
            ]}
          />
        </Field>
        <Field label="有效秒数">
          <Input
            type="number"
            value={String(inputs.expires_seconds ?? 3600)}
            disabled={readOnly}
            onChange={(event) => onInputChange('expires_seconds', Number(event.target.value) || 3600)}
          />
        </Field>
      </div>
      <Field label="下载文件名（可选）">
        <Input
          value={String(inputs.download_filename ?? '')}
          disabled={readOnly}
          onChange={(event) => onInputChange('download_filename', event.target.value)}
        />
      </Field>
      <OutputBadges keys={['signed_url', 'origin_url', 'cdn_url']} />
    </div>
  )
}

function CosCdnRefreshNodePanel({ projectId, inputs, readOnly, onInputChange }: PluginNodeConfigPanelProps) {
  const mode = String(inputs.mode ?? 'url')
  return (
    <div className="space-y-4">
      <BucketSelectField
        projectId={projectId}
        value={String(inputs.bucket ?? '')}
        readOnly={readOnly}
        onChange={(nextValue) => onInputChange('bucket', nextValue)}
      />
      <Field label="刷新模式">
        <SegmentedControl
          value={mode}
          onChange={(nextValue) => onInputChange('mode', nextValue)}
          options={[
            { value: 'url', label: 'URL 刷新' },
            { value: 'path', label: '目录刷新' },
            { value: 'push', label: 'URL 预热' },
          ]}
        />
      </Field>
      {mode === 'path' && (
        <Field label="目录刷新类型">
          <Select
            value={String(inputs.flush_type ?? 'flush')}
            disabled={readOnly}
            onChange={(nextValue) => onInputChange('flush_type', nextValue)}
            options={[
              { value: 'flush', label: '仅刷新变更资源 (flush)' },
              { value: 'delete', label: '刷新全部资源 (delete)' },
            ]}
          />
        </Field>
      )}
      <Field label="目标 URL 或相对路径（每行一条）">
        <Textarea
          rows={5}
          value={String(inputs.targets ?? '')}
          disabled={readOnly}
          onChange={(event) => onInputChange('targets', event.target.value)}
          placeholder="apk/android-prod/version.txt"
        />
      </Field>
      <OutputBadges keys={['task_id', 'request_id', 'target_count']} />
    </div>
  )
}

export const cosWorkflowExtension: PluginWorkflowDesignerExtension = {
  nodeConfigPanels: {
    cos_upload: CosUploadNodePanel,
    cos_download: CosDownloadNodePanel,
    cos_manage: CosManageNodePanel,
    cos_presign: CosPresignNodePanel,
    cos_cdn_refresh: CosCdnRefreshNodePanel,
  },
  stageNodeLabels: {
    cos_upload: '上传与同步到 COS',
    cos_download: '从 COS 下载对象',
    cos_manage: 'COS 对象管理',
    cos_presign: '生成 COS 预签名链接',
    cos_cdn_refresh: '腾讯云 CDN 刷新预热',
  },
  stageNodeSummaries: {
    cos_upload: (inputs) => {
      const tags: string[] = []
      const sourceType = String(inputs.source_type ?? 'file_center')
      tags.push(
        sourceType === 'file_center'
          ? '来源: 文件中心'
          : sourceType === 'http_url'
            ? '来源: HTTP'
            : '来源: 内联文本',
      )
      if (inputs.auto_purge_cdn === true || inputs.auto_purge_cdn === 'true') {
        tags.push('自动刷新 CDN')
      }
      const bucket = String(inputs.bucket ?? '').trim() || '默认桶'
      const target = String(inputs.target_path ?? '').trim() || '/'
      return { subtitle: `${bucket} · ${target}`, tags }
    },
    cos_presign: (inputs) => ({
      subtitle: `${String(inputs.object_path ?? '').trim() || '未指定对象'} · 有效期 ${String(inputs.expires_seconds ?? 3600)}s`,
      tags: [String(inputs.method ?? 'GET')],
    }),
    cos_cdn_refresh: (inputs) => ({
      subtitle: `${String(inputs.bucket ?? '').trim() || '默认桶'} · ${String(inputs.mode ?? 'url')}`,
      tags: ['腾讯云 CDN'],
    }),
  },
  stagePickerGroup: {
    id: 'tencent_cos',
    labelKey: 'workflow.groupTitle',
    namespace: 'tencentCos',
    componentCodes: ['cos_upload', 'cos_download', 'cos_manage', 'cos_presign', 'cos_cdn_refresh'],
  },
}
