# 前端设计系统

来源：ui-ux-pro-max（Pattern: App Shell / Style: Minimalism & Swiss Style，density 7、variance 3、motion 2）
+ design-system（primitive → semantic → component 三层 token）。

改动 UI 前先读这里：**组件里不写颜色字面量**，只用语义类。

## Token

全部在 `src/style.css` 的 `@theme static` 与 `.dark` 中定义，Tailwind v4 CSS-first，无需 `tailwind.config`。

| 语义 token | 浅色 | 深色 | 用在 |
|---|---|---|---|
| `--color-bg` | `#f8fafc` | `#0f1115` | 页面/侧栏底色 |
| `--color-surface` | `#ffffff` | `#171a21` | 面板、列表、弹窗 |
| `--color-sunken` | `#eef2f6` | `#1f232b` | hover、表头、分段控件底 |
| `--color-line` | `#e2e8f0` | `#2a2f3a` | 分割线、输入框边框 |
| `--color-line-strong` | `#cbd5e1` | `#3a4150` | 强调边框、空态图标 |
| `--color-ink` | `#0f172a` | `#e8edf5` | 主文字 |
| `--color-ink-muted` | `#475569` | `#9aa6b8` | 次级文字（7.4:1） |
| `--color-ink-faint` | `#64748b` | `#7d8899` | 辅助文字（4.9:1，仅 12px 以上） |
| `--color-primary` | `#0369a1` | `#38bdf8` | 选中、主按钮、链接 |
| `--color-primary-soft` | `#e0f2fe` | `#0b2a3d` | 选中行底、多选条 |
| `--color-ok` / `--color-ok-soft` | `#047857` / `#ecfdf5` | `#34d399` / `#0c2a20` | 成功状态角标 |
| `--color-warn` / `--color-warn-soft` | `#b45309` / `#fffbeb` | `#fbbf24` / `#2a2008` | 警告 |
| `--color-danger` / `--color-danger-soft` | `#b91c1c` / `#fef2f2` | `#f87171` / `#2a1214` | 错误、危险操作 |

主题：浅色为默认，`<html class="dark">` 切换到深色（`src/App.vue` 的按钮写入 `localStorage['mtw-theme']`）。

## 字号（统一 scale，禁止任意值）

| 类 | 值 | 用途 |
|---|---|---|
| `text-2xs` | 12px | 辅助信息、角标、时间/大小列 |
| `text-xs` | 13px | 紧凑控件、栏标题 |
| `text-sm` | 14px | **正文默认**：列表、表单、段落 |
| `text-base` | 16px | 面板/弹窗标题 |
| `text-lg` | 18px | 页面级标题（暂未使用） |

不要再写 `text-[11px]` 这类任意值；小于 12px 的正文视为缺陷。

## 组件类（`@layer components`）

| 类 | 规格 |
|---|---|
| `.btn` | h-9 / 13px / `border-line` + `bg-surface`，hover `bg-sunken` |
| `.btn-sm` | h-8 / 12px，用于表格行内与工具条 |
| `.btn-ghost` | 无边框，hover 出底色（图标按钮、次级导航） |
| `.btn-primary` | `bg-primary` + `text-on-primary` |
| `.btn-danger` | 红字 + hover `bg-danger-soft`（不做整块红底） |
| `.input` | h-9 / 14px，focus 时 `border-primary` + `ring-2` |
| `.textarea` | 同上但**不固定高度**（高由 `rows` / 拖拽决定），多行输入一律用它 |
| `.chip` | 12px 状态角标，只出现在状态/计数处 |
| `.panel-title` | 13px semibold 栏标题 |

## 交互与可访问性

- 焦点：`style.css` 里全局 `:focus-visible` 已给 2px 主色描边，**不要再加 `outline-none`**。
- 点击目标：可点区域 ≥ 24×24px；列表行 44px、文件列表 `ROW_HEIGHT` 必须与模板行高同步。
- 图标：一律内联 SVG（Lucide 风格），禁止 emoji / `✕ ⚠ ‹ › ↑ ↓` 当图标；纯装饰加 `aria-hidden="true"`。
- 状态色只进 chip 与圆点，正文不再整行变红/绿。
- `prefers-reduced-motion` 已在 base 层关闭动画。

## 布局

- 顶栏 56px：曲库名 + 分段导航 + 指纹状态 + 主题切换。
- 浏览页：目录树 240px（<1024px 隐藏）｜ 列表（自适应）｜ 编辑面板 352px（xl:512px）。
- 工具栏 48px 单行，次要开关收进 `⋯`（原生 `<details>`），主操作（刮削/整理）留在右侧。
- 状态栏 32px，只放计数、体积、路径。
