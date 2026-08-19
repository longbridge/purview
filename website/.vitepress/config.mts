import { defineConfig } from 'vitepress'

// Sidebars are per-locale so the section labels are translated too. The page
// files themselves live under the locale directory (en at the root).
const sidebarEn = [
  {
    text: 'Guide',
    items: [
      { text: 'What Purview is', link: '/guide/' },
      { text: 'Quick start', link: '/guide/quick-start' },
      { text: 'Windows & blocks', link: '/guide/windows' },
      { text: 'Actions', link: '/guide/actions' },
      { text: 'Errors & validation', link: '/guide/errors' },
      { text: 'Serving', link: '/guide/serving' },
    ],
  },
  {
    text: 'gpui integration',
    items: [
      { text: 'Using purview-gpui', link: '/guide/gpui-setup' },
      { text: 'Complete example', link: '/guide/gpui-example' },
    ],
  },
  {
    text: 'Reference',
    items: [
      { text: 'Free protocol behaviour', link: '/guide/protocol-behaviour' },
      { text: 'Other toolkits', link: '/guide/other-toolkits' },
      { text: 'Examples', link: '/guide/examples' },
    ],
  },
  {
    text: 'Specification',
    items: [{ text: 'MCP GUI Bridge Protocol v0.1.0', link: '/spec/' }],
  },
]

const sidebarZhCN = [
  {
    text: '指南',
    items: [
      { text: 'Purview 是什么', link: '/zh-CN/guide/' },
      { text: '快速开始', link: '/zh-CN/guide/quick-start' },
      { text: '窗口与内容块', link: '/zh-CN/guide/windows' },
      { text: '动作', link: '/zh-CN/guide/actions' },
      { text: '错误与校验', link: '/zh-CN/guide/errors' },
      { text: '启动服务', link: '/zh-CN/guide/serving' },
    ],
  },
  {
    text: 'gpui 集成',
    items: [
      { text: '使用 purview-gpui', link: '/zh-CN/guide/gpui-setup' },
      { text: '完整示例', link: '/zh-CN/guide/gpui-example' },
    ],
  },
  {
    text: '参考',
    items: [
      { text: '免费获得的协议行为', link: '/zh-CN/guide/protocol-behaviour' },
      { text: '其他 GUI 框架', link: '/zh-CN/guide/other-toolkits' },
      { text: '示例', link: '/zh-CN/guide/examples' },
    ],
  },
  {
    text: '规范',
    items: [{ text: 'MCP GUI Bridge Protocol v0.1.0', link: '/zh-CN/spec/' }],
  },
]

const sidebarZhHK = [
  {
    text: '指南',
    items: [
      { text: 'Purview 是什麼', link: '/zh-HK/guide/' },
      { text: '快速開始', link: '/zh-HK/guide/quick-start' },
      { text: '視窗與內容區塊', link: '/zh-HK/guide/windows' },
      { text: '動作', link: '/zh-HK/guide/actions' },
      { text: '錯誤與驗證', link: '/zh-HK/guide/errors' },
      { text: '啟動服務', link: '/zh-HK/guide/serving' },
    ],
  },
  {
    text: 'gpui 整合',
    items: [
      { text: '使用 purview-gpui', link: '/zh-HK/guide/gpui-setup' },
      { text: '完整範例', link: '/zh-HK/guide/gpui-example' },
    ],
  },
  {
    text: '參考',
    items: [
      { text: '免費獲得的協定行為', link: '/zh-HK/guide/protocol-behaviour' },
      { text: '其他 GUI 框架', link: '/zh-HK/guide/other-toolkits' },
      { text: '範例', link: '/zh-HK/guide/examples' },
    ],
  },
  {
    text: '規範',
    items: [{ text: 'MCP GUI Bridge Protocol v0.1.0', link: '/zh-HK/spec/' }],
  },
]

// Drives the GitHub social link and the per-page "edit this page" links.
const REPO = 'https://github.com/longbridge/purview'

export default defineConfig({
  title: 'Purview',
  description:
    'Expose a multi-window desktop GUI to AI agents over MCP: read all windows, operate the operable ones.',
  // Set for GitHub Pages at https://<user>.github.io/purview/. Override with
  // the BASE env var (e.g. BASE=/ for a custom domain).
  base: process.env.BASE ?? '/purview/',
  cleanUrls: true,
  lastUpdated: true,

  head: [['meta', { name: 'theme-color', content: '#5b5bd6' }]],

  themeConfig: {
    search: { provider: 'local' },
    socialLinks: [{ icon: 'github', link: REPO }],
  },

  locales: {
    root: {
      label: 'English',
      lang: 'en',
      themeConfig: {
        nav: [
          { text: 'Guide', link: '/guide/', activeMatch: '/guide/' },
          { text: 'Spec', link: '/spec/', activeMatch: '/spec/' },
          // rustdoc, built by the Pages workflow and served from public/api/.
          // `target` also stops the SPA router from claiming the path.
          { text: 'API', link: '/api/', target: '_blank' },
        ],
        sidebar: sidebarEn,
        outline: { level: [2, 3], label: 'On this page' },
        docFooter: { prev: 'Previous', next: 'Next' },
        editLink: {
          pattern: `${REPO}/edit/main/website/:path`,
          text: 'Edit this page on GitHub',
        },
      },
    },

    'zh-CN': {
      label: '简体中文',
      lang: 'zh-CN',
      link: '/zh-CN/',
      themeConfig: {
        nav: [
          { text: '指南', link: '/zh-CN/guide/', activeMatch: '/zh-CN/guide/' },
          { text: '规范', link: '/zh-CN/spec/', activeMatch: '/zh-CN/spec/' },
          // rustdoc is English-only, so every locale points at the same page.
          { text: 'API 文档', link: '/api/', target: '_blank' },
        ],
        sidebar: sidebarZhCN,
        outline: { level: [2, 3], label: '本页内容' },
        docFooter: { prev: '上一页', next: '下一页' },
        darkModeSwitchLabel: '外观',
        returnToTopLabel: '回到顶部',
        sidebarMenuLabel: '菜单',
        langMenuLabel: '切换语言',
        editLink: {
          pattern: `${REPO}/edit/main/website/:path`,
          text: '在 GitHub 上编辑此页',
        },
      },
    },

    'zh-HK': {
      label: '繁體中文',
      lang: 'zh-HK',
      link: '/zh-HK/',
      themeConfig: {
        nav: [
          { text: '指南', link: '/zh-HK/guide/', activeMatch: '/zh-HK/guide/' },
          { text: '規範', link: '/zh-HK/spec/', activeMatch: '/zh-HK/spec/' },
          // rustdoc is English-only, so every locale points at the same page.
          { text: 'API 文件', link: '/api/', target: '_blank' },
        ],
        sidebar: sidebarZhHK,
        outline: { level: [2, 3], label: '本頁內容' },
        docFooter: { prev: '上一頁', next: '下一頁' },
        darkModeSwitchLabel: '外觀',
        returnToTopLabel: '回到頂部',
        sidebarMenuLabel: '選單',
        langMenuLabel: '切換語言',
        editLink: {
          pattern: `${REPO}/edit/main/website/:path`,
          text: '在 GitHub 上編輯此頁',
        },
      },
    },
  },
})
