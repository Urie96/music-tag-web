// @vitest-environment happy-dom
import { describe, expect, it } from 'vitest'

import type { FileEntry } from '@/api/types'
import { filterByRecordState, stateFilterLabel } from './fileFilter'

function entry(path: string, record: FileEntry['record'], kind: FileEntry['kind'] = 'file'): FileEntry {
  return {
    name: path.split('/').pop()!,
    path,
    kind,
    size_bytes: kind === 'dir' ? null : 1000,
    mtime: '2024-05-01T12:00:00Z',
    ext: kind === 'dir' ? null : 'flac',
    supported: true,
    record,
  }
}

const rec = (state: 'ok' | 'failed' | 'skipped'): FileEntry['record'] => ({
  state,
  source: 'netease',
  updated_at: '2024-05-01T12:00:00Z',
})

const entries = [
  entry('/a/ok.flac', rec('ok')),
  entry('/a/failed.flac', rec('failed')),
  entry('/a/skipped.flac', rec('skipped')),
  entry('/a/none.flac', null),
  entry('/a/sub', null, 'dir'),
]

describe('filterByRecordState', () => {
  it('空筛选原样返回（同一个数组引用，列表里不做无谓重算）', () => {
    expect(filterByRecordState(entries, '')).toBe(entries)
  })

  it('none 只留没有记录的条目', () => {
    const out = filterByRecordState(entries, 'none')
    expect(out.map((e) => e.name)).toEqual(['none.flac', 'sub'])
  })

  it('按状态筛，目录始终保留', () => {
    expect(filterByRecordState(entries, 'failed').map((e) => e.name)).toEqual([
      'failed.flac',
      'sub',
    ])
    expect(filterByRecordState(entries, 'ok').map((e) => e.name)).toEqual(['ok.flac', 'sub'])
    expect(filterByRecordState(entries, 'skipped').map((e) => e.name)).toEqual([
      'skipped.flac',
      'sub',
    ])
  })

  it('标签文案与筛选值一致', () => {
    expect(stateFilterLabel('none')).toBe('未刮削')
    expect(stateFilterLabel('ok')).toBe('已刮削')
    expect(stateFilterLabel('')).toBe('')
  })
})
