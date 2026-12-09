/** 展示用的格式化。不参与业务逻辑。 */

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined) return '—'
  if (bytes < 1024) return `${bytes} B`
  const units = ['KB', 'MB', 'GB', 'TB']
  let value = bytes / 1024
  let i = 0
  while (value >= 1024 && i < units.length - 1) {
    value /= 1024
    i += 1
  }
  return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${units[i]}`
}

export function formatDuration(ms: number | null | undefined): string {
  if (!ms || ms < 0) return '—'
  const total = Math.round(ms / 1000)
  const m = Math.floor(total / 60)
  const s = total % 60
  return `${m}:${String(s).padStart(2, '0')}`
}

export function formatDateTime(iso: string | null | undefined): string {
  if (!iso) return '—'
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return iso
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`
}

export function formatRelative(iso: string | null | undefined): string {
  if (!iso) return '—'
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return iso
  const diff = Date.now() - d.getTime()
  if (diff < 60_000) return '刚刚'
  if (diff < 3_600_000) return `${Math.floor(diff / 60_000)} 分钟前`
  if (diff < 86_400_000) return `${Math.floor(diff / 3_600_000)} 小时前`
  if (diff < 30 * 86_400_000) return `${Math.floor(diff / 86_400_000)} 天前`
  return formatDateTime(iso)
}

/** 目录 / 文件路径工具（一律相对 library_root，均以 / 开头） */

export function parentPath(path: string): string {
  if (path === '/' || path === '') return '/'
  const idx = path.lastIndexOf('/')
  return idx <= 0 ? '/' : path.slice(0, idx)
}

/** 平铺列表用：文件相对于 `root` 的目录（不含文件名）；就在根上时返回空串 */
export function relativeDir(path: string, root: string): string {
  const base = root.replace(/\/+$/, '')
  const full = base && path.startsWith(base) ? path.slice(base.length) : path
  const idx = full.lastIndexOf('/')
  return idx > 0 ? full.slice(1, idx) : ''
}

export function baseName(path: string): string {
  if (path === '/' || path === '') return '/'
  return path.slice(path.lastIndexOf('/') + 1)
}

/** 拆成面包屑：[{name, path}]，从根开始 */
export function breadcrumbs(path: string, rootLabel: string): Array<{ name: string; path: string }> {
  const crumbs = [{ name: rootLabel, path: '/' }]
  const parts = path.split('/').filter(Boolean)
  let acc = ''
  for (const part of parts) {
    acc += '/' + part
    crumbs.push({ name: part, path: acc })
  }
  return crumbs
}

/** 规范化用户输入的相对路径 → 以 / 开头的形式（docs/api.md §1.2） */
export function normalizePath(input: string): string {
  const trimmed = input.trim()
  if (!trimmed || trimmed === '/') return '/'
  const joined = trimmed.startsWith('/') ? trimmed : '/' + trimmed
  return joined.replace(/\/{2,}/g, '/').replace(/\/$/, '')
}
