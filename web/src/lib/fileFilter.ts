import type { FileEntry } from '@/api/types'

/** 刮削状态筛选：`''` 不筛，`none` 表示「没有 record」（从没刮过）。 */
export type StateFilter = '' | 'ok' | 'failed' | 'skipped' | 'none'

export const STATE_FILTERS: { value: Exclude<StateFilter, ''>; label: string }[] = [
  { value: 'none', label: '未刮削' },
  { value: 'ok', label: '已刮削' },
  { value: 'failed', label: '失败' },
  { value: 'skipped', label: '已跳过' },
]

export function stateFilterLabel(filter: StateFilter): string {
  return STATE_FILTERS.find((f) => f.value === filter)?.label ?? ''
}

/**
 * 按下界记录筛条目。目录一律保留：它本身没有 record，但要能点进去继续找。
 * `record` 由 `GET /fs/list` 顺带返回，所以这里是纯前端过滤（不发请求）。
 */
export function filterByRecordState(entries: FileEntry[], filter: StateFilter): FileEntry[] {
  if (!filter) return entries
  return entries.filter((e) => {
    if (e.kind === 'dir') return true
    if (filter === 'none') return !e.record
    return e.record?.state === filter
  })
}
