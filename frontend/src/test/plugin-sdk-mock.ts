import { createElement, type InputHTMLAttributes, type ReactNode, type TextareaHTMLAttributes } from 'react'

export function definePlugin<T>(plugin: T): T {
  return plugin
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

export function Badge({ children }: { children?: ReactNode }) {
  return createElement('span', null, children)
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
}: {
  children?: ReactNode
  onClick?: () => void
  disabled?: boolean
}) {
  return createElement('button', { type: 'button', disabled, onClick }, children)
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
  return createElement('div', null, label)
}

export function EmptyState({ title, description }: { title: string; icon?: string; description?: string }) {
  return createElement('div', null, createElement('div', null, title), createElement('div', null, description))
}

export function Field({ label, children }: { label: string; children?: ReactNode }) {
  return createElement('label', null, createElement('span', null, label), children)
}

export function Input(props: InputHTMLAttributes<HTMLInputElement>) {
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
}: {
  value: string
  options: Array<{ value: string; label: string }>
  onChange: (value: string) => void
}) {
  return createElement(
    'select',
    {
      value,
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

export function Switch({ checked, onChange }: { checked: boolean; onChange: (checked: boolean) => void }) {
  return createElement('input', {
    type: 'checkbox',
    checked,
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
}) {
  return createElement(
    'div',
    null,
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
  items: Array<{ value: string; label: string }>
  onChange: (value: string) => void
}) {
  return createElement(
    'div',
    null,
    items.map((item) =>
      createElement(
        'button',
        { key: item.value, type: 'button', onClick: () => onChange(item.value) },
        item.label,
      ),
    ),
  )
}

export function Dialog({
  open,
  title,
  children,
}: {
  open: boolean
  title?: ReactNode
  onOpenChange: (open: boolean) => void
  children?: ReactNode
}) {
  if (!open) return null
  return createElement('div', { role: 'dialog' }, title, children)
}

export async function confirm(): Promise<boolean> {
  return true
}
