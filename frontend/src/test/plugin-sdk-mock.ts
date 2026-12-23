import {
  createElement,
  type InputHTMLAttributes,
  type ReactElement,
  type ReactNode,
  type TextareaHTMLAttributes,
} from 'react'

export function definePlugin<T>(plugin: T): T {
  return plugin
}

export function cn(...values: Array<string | false | null | undefined | 0>): string {
  return values.filter(Boolean).join(' ')
}

export const http = {
  get: async () => ({ data: {} }),
  post: async () => ({ data: {} }),
  patch: async () => ({ data: {} }),
  put: async () => ({ data: {} }),
  delete: async () => ({ data: {} }),
}

export const pluginsApi = {
  getProjectConfig: async () => ({ config: {} }),
  updateProjectConfig: async () => ({ config: {} }),
}

export const pluginKeys = {
  projectConfig: (projectId: number | string, pluginId: string) => ['plugin', 'project', projectId, pluginId],
}

export function buildPluginConfigPath(pluginId: string): string {
  return `/plugins/${pluginId}/config`
}

export function errorMessage(error: unknown, fallback = ''): string {
  if (error instanceof Error && error.message) return error.message
  return fallback || String(error ?? '')
}

export function formatDateTime(value: string | null | undefined): string {
  return value ?? ''
}

export async function copyToClipboard(): Promise<void> {}

export const toast = {
  success: () => {},
  error: () => {},
  warning: () => {},
}

export function usePermission(): boolean {
  return true
}

export function useCurrentProjectId(): number | null {
  return 1
}

export function Badge({ children, className }: { children?: ReactNode; className?: string }) {
  return createElement('span', { className }, children)
}

export function StatusDot() {
  return createElement('span', null)
}

export function Divider() {
  return createElement('hr', null)
}

export function Button({
  children,
  onClick,
  disabled,
  loading,
  title,
}: {
  children?: ReactNode
  onClick?: () => void
  disabled?: boolean
  loading?: boolean
  title?: string
  variant?: string
  tone?: string
  size?: string
}) {
  return createElement(
    'button',
    {
      type: 'button',
      disabled: disabled || loading,
      title,
      'data-loading': loading ? 'true' : undefined,
      onClick,
    },
    children,
  )
}

export function Panel({ children, className }: { children?: ReactNode; className?: string }) {
  return createElement('div', { className }, children)
}

export function PageHeader({ title }: { title: string; description?: string }) {
  return createElement('header', null, createElement('h1', null, title))
}

export function PageBody({ children }: { children?: ReactNode }) {
  return createElement('main', null, children)
}

export function Loading({ label }: { label?: string }) {
  return createElement('div', null, label ?? 'loading')
}

export function EmptyState({
  title,
  description,
  action,
}: {
  title: ReactNode
  icon?: string
  description?: ReactNode
  action?: ReactNode
}) {
  return createElement(
    'div',
    null,
    createElement('div', null, title),
    description ? createElement('div', null, description) : null,
    action,
  )
}

export function Alert({
  title,
  children,
  action,
}: {
  tone?: string
  title?: ReactNode
  children?: ReactNode
  action?: ReactNode
}) {
  return createElement('div', { role: 'alert' }, title, children, action)
}

export function Tooltip({ content, children }: { content: ReactNode; children: ReactElement; disabled?: boolean }) {
  return createElement('span', { 'data-tooltip': typeof content === 'string' ? content : undefined }, children)
}

export function Field({
  label,
  error,
  hint,
  children,
}: {
  label?: ReactNode
  required?: boolean
  error?: ReactNode
  hint?: ReactNode
  children?: ReactNode
}) {
  return createElement(
    'label',
    null,
    createElement('span', null, label),
    children,
    hint ? createElement('span', null, hint) : null,
    error ? createElement('span', { role: 'alert' }, error) : null,
  )
}

export function Input({ invalid: _invalid, ...props }: InputHTMLAttributes<HTMLInputElement> & { invalid?: boolean }) {
  return createElement('input', props)
}

export function TemplateInput({
  value,
  onChange,
  disabled,
  placeholder,
}: {
  value: string
  onChange: (value: string) => void
  disabled?: boolean
  placeholder?: string
}) {
  return createElement('input', {
    value,
    disabled,
    placeholder,
    onChange: (event: { target: { value: string } }) => onChange(event.target.value),
  })
}

export function Textarea(props: TextareaHTMLAttributes<HTMLTextAreaElement> & { mono?: boolean }) {
  const { mono: _mono, ...rest } = props
  return createElement('textarea', rest)
}

export function Select({
  value,
  options,
  onChange,
  disabled,
}: {
  value: string
  options: Array<{ value: string; label: string }>
  onChange: (value: string) => void
  disabled?: boolean
  placeholder?: string
}) {
  return createElement(
    'select',
    {
      value,
      disabled,
      onChange: (event: { target: { value: string } }) => onChange(event.target.value),
    },
    options.map((option) => createElement('option', { key: option.value, value: option.value }, option.label)),
  )
}

export function MultiSelect({
  value,
  options,
  onChange,
}: {
  value: string[]
  options: Array<{ value: string; label: string }>
  onChange: (value: string[]) => void
  placeholder?: string
}) {
  return createElement(
    'select',
    {
      multiple: true,
      value,
      onChange: () => onChange(value),
    },
    options.map((option) => createElement('option', { key: option.value, value: option.value }, option.label)),
  )
}

export function Switch({
  checked,
  onChange,
  disabled,
}: {
  checked: boolean
  onChange: (checked: boolean) => void
  disabled?: boolean
}) {
  return createElement('input', {
    type: 'checkbox',
    checked,
    disabled,
    onChange: (event: { target: { checked: boolean } }) => onChange(event.target.checked),
  })
}

export function Checkbox({ checked, onChange }: { checked: boolean; onChange: (checked: boolean) => void }) {
  return createElement('input', {
    type: 'checkbox',
    checked,
    onChange: (event: { target: { checked: boolean } }) => onChange(event.target.checked),
  })
}

export function SegmentedControl({
  options,
  onChange,
}: {
  value: string
  options: Array<{ value: string; label: string }>
  onChange: (value: string) => void
  size?: string
}) {
  return createElement(
    'div',
    { 'data-testid': 'segmented-control' },
    options.map((option) =>
      createElement(
        'button',
        { key: option.value, type: 'button', onClick: () => onChange(option.value) },
        option.label,
      ),
    ),
  )
}

export function Tabs({
  items,
  onChange,
}: {
  value: string
  items: Array<{ value: string; label: ReactNode; badge?: ReactNode }>
  onChange: (value: string) => void
}) {
  return createElement(
    'div',
    { role: 'tablist' },
    items.map((item) =>
      createElement(
        'button',
        { key: item.value, type: 'button', role: 'tab', onClick: () => onChange(item.value) },
        item.label,
        item.badge,
      ),
    ),
  )
}

export function Dialog({
  open,
  title,
  description,
  children,
  footer,
}: {
  open: boolean
  title?: ReactNode
  description?: ReactNode
  onOpenChange: (open: boolean) => void
  children?: ReactNode
  footer?: ReactNode
  width?: number | string
}) {
  if (!open) return null
  return createElement('div', { role: 'dialog' }, title, description, children, footer)
}

export function Drawer({
  open,
  title,
  description,
  children,
  footer,
}: {
  open: boolean
  title?: ReactNode
  description?: ReactNode
  onOpenChange: (open: boolean) => void
  children?: ReactNode
  footer?: ReactNode
  width?: number | string
}) {
  if (!open) return null
  return createElement(
    'div',
    { role: 'dialog', 'data-drawer': 'true' },
    title ? createElement('h2', null, title) : null,
    description ? createElement('p', null, description) : null,
    children,
    footer,
  )
}

export function SettingsQueryGuard({
  isLoading,
  isError,
  error,
  errorTitle,
  onRetry,
  children,
}: {
  isLoading: boolean
  isError: boolean
  error?: unknown
  errorTitle?: ReactNode
  onRetry?: () => void
  children: ReactNode
}) {
  if (isLoading) return createElement('div', null, 'loading')
  if (isError) {
    return createElement(
      'div',
      { role: 'alert' },
      createElement('div', null, errorTitle),
      createElement('div', null, errorMessage(error)),
      onRetry ? createElement('button', { type: 'button', onClick: onRetry }, 'retry') : null,
    )
  }
  return createElement('div', null, children)
}

export function SettingsSection({
  title,
  description,
  badge,
  actions,
  children,
}: {
  icon?: string
  iconTone?: string
  title: ReactNode
  description?: ReactNode
  badge?: ReactNode
  actions?: ReactNode
  noPadding?: boolean
  children?: ReactNode
}) {
  return createElement(
    'section',
    null,
    createElement('h3', null, title),
    description ? createElement('p', null, description) : null,
    badge,
    actions,
    children,
  )
}

export function SettingSwitch({
  title,
  description,
  checked,
  disabled,
  onChange,
}: {
  title: ReactNode
  description?: ReactNode
  badge?: ReactNode
  checked: boolean
  disabled?: boolean
  compact?: boolean
  onChange: (checked: boolean) => void
}) {
  return createElement(
    'label',
    null,
    createElement('span', null, title),
    description ? createElement('span', null, description) : null,
    createElement('input', {
      type: 'checkbox',
      checked,
      disabled,
      onChange: (event: { target: { checked: boolean } }) => onChange(event.target.checked),
    }),
  )
}

export function SecretField({
  label,
  value,
  configured,
  error,
  placeholder,
  onChange,
}: {
  label: string
  value: string
  masked?: string
  configured?: boolean
  required?: boolean
  disabled?: boolean
  hint?: ReactNode
  error?: ReactNode
  placeholder?: string
  onChange: (value: string) => void
}) {
  return createElement(
    'label',
    { 'data-configured': configured ? 'true' : 'false' },
    createElement('span', null, label),
    createElement('input', {
      type: 'password',
      value,
      placeholder,
      onChange: (event: { target: { value: string } }) => onChange(event.target.value),
    }),
    error ? createElement('span', { role: 'alert' }, error) : null,
  )
}

export function SaveBar({
  dirty,
  loading,
  label,
  resetLabel,
  onSave,
  onReset,
  disableWhenClean,
}: {
  dirty: boolean
  loading: boolean
  label?: string
  resetLabel?: string
  onSave: () => void
  onReset?: () => void
  disableWhenClean?: boolean
}) {
  return createElement(
    'div',
    { 'data-testid': 'save-bar' },
    onReset && dirty
      ? createElement('button', { type: 'button', disabled: loading, onClick: onReset }, resetLabel ?? 'reset')
      : null,
    createElement(
      'button',
      { type: 'button', disabled: loading || (disableWhenClean && !dirty), onClick: onSave },
      label ?? 'save',
    ),
  )
}

export function ResourceToolbar({
  search,
  onSearchChange,
  searchPlaceholder,
  filters,
  summary,
  actions,
}: {
  search?: string
  onSearchChange?: (value: string) => void
  searchPlaceholder?: string
  filters?: ReactNode
  summary?: ReactNode
  actions?: ReactNode
}) {
  return createElement(
    'div',
    { 'data-testid': 'resource-toolbar' },
    onSearchChange
      ? createElement('input', {
          value: search ?? '',
          placeholder: searchPlaceholder,
          onChange: (event: { target: { value: string } }) => onSearchChange(event.target.value),
        })
      : null,
    filters,
    summary,
    actions,
  )
}

export async function confirm(): Promise<boolean> {
  return true
}
