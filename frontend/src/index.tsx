import { definePlugin } from '@tasknexus/plugin-sdk'
import { TencentCosConsoleLayout } from '@/features/browser/console-layout'
import CosBrowserPage from '@/features/browser/pages/cos-browser-page'
import { GeneralCosSettingsPanel, ProjectCosSettingsPanel } from '@/features/settings/cos-settings-panel'
import { cosWorkflowExtension } from '@/features/workflow/cos-node-config-panels'
import { CosBucketParamInput, CosObjectPathParamInput } from '@/features/workflow/cos-param-controls'
import { tencentCosLocale, tencentCosSettingsLocale } from '@/locales'
import './style.css'

const tencentCosPlugin = definePlugin({
  id: 'tencent_cos',
  version: __TASKNEXUS_PLUGIN_VERSION__,
  routes: [
    {
      path: 'tencent-cos',
      element: <TencentCosConsoleLayout />,
      children: [
        {
          index: true,
          handle: { name: 'tencent-cos-browser' },
          element: <CosBrowserPage />,
        },
      ],
    },
  ],
  navigation: [
    {
      id: 'tencent_cos',
      labelKey: 'pluginNav.group',
      namespace: 'tencentCos',
      order: 50,
      items: [
        {
          id: 'tencent_cos',
          to: '/tencent-cos',
          labelKey: 'pluginNav.tencentCos',
          namespace: 'tencentCos',
          icon: 'icon-[ri--cloud-line]',
          activeIcon: 'icon-[ri--cloud-fill]',
          routeNames: ['tencent-cos-browser'],
          keywords: 'tencent cos cdn bucket object storage cloud tengxunyun',
          permission: 'tencent_cos.view',
        },
      ],
    },
  ],
  settings: {
    general: [
      {
        key: 'general',
        labelKey: 'nav.general',
        titleKey: 'generalTitle',
        descriptionKey: 'generalDescription',
        namespace: 'tencentCosSettings',
        icon: 'icon-[ri--cloud-line]',
        wide: true,
        component: GeneralCosSettingsPanel,
      },
    ],
    project: [
      {
        key: 'project',
        group: 'integration',
        labelKey: 'nav.project',
        titleKey: 'projectTitle',
        descriptionKey: 'projectDescription',
        namespace: 'tencentCosSettings',
        icon: 'icon-[ri--cloud-line]',
        wide: true,
        component: ProjectCosSettingsPanel,
      },
    ],
  },
  permissionGroups: [
    {
      key: 'tencent_cos',
      labelZh: '腾讯云 COS',
      labelEn: 'Tencent COS',
      permissions: [
        {
          key: 'tencent_cos.view',
          defaultRole: 'REPORTER',
          labelZh: '浏览存储桶对象、查看属性与生成临时下载链接',
          labelEn: 'Browse COS objects, inspect metadata, and presign downloads',
        },
        {
          key: 'tencent_cos.write',
          defaultRole: 'DEVELOPER',
          labelZh: '上传对象、新建目录、复制移动、在线编辑与修改元信息',
          labelEn: 'Upload, create folders, copy/move, edit text, and update metadata',
        },
        {
          key: 'tencent_cos.delete',
          defaultRole: 'MAINTAINER',
          labelZh: '删除存储桶对象与目录',
          labelEn: 'Delete COS objects and folders',
        },
        {
          key: 'tencent_cos.cdn_refresh',
          defaultRole: 'DEVELOPER',
          labelZh: '触发腾讯云 CDN 刷新与预热',
          labelEn: 'Trigger Tencent Cloud CDN purge and prefetch',
        },
        {
          key: 'tencent_cos.manage',
          defaultRole: 'OWNER',
          labelZh: '管理腾讯云账号凭证、存储桶配置、CORS 规则与项目绑定',
          labelEn: 'Manage Tencent Cloud accounts, buckets, CORS rules, and bindings',
        },
      ],
    },
  ],
  workflowDesigner: cosWorkflowExtension,
  paramControls: [
    {
      type: 'cos_bucket',
      labelKey: 'paramControl.bucketLabel',
      namespace: 'tencentCos',
      supportedValueTypes: ['string'],
      multiValue: false,
      inputComponent: CosBucketParamInput,
    },
    {
      type: 'cos_object_path',
      labelKey: 'paramControl.objectPathLabel',
      namespace: 'tencentCos',
      supportedValueTypes: ['string'],
      multiValue: false,
      inputComponent: CosObjectPathParamInput,
    },
  ],
  locales: {
    zh: {
      tencentCos: tencentCosLocale.zh,
      tencentCosSettings: tencentCosSettingsLocale.zh,
    },
    en: {
      tencentCos: tencentCosLocale.en,
      tencentCosSettings: tencentCosSettingsLocale.en,
    },
  },
})

export default tencentCosPlugin
