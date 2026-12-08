import { describe, expect, it } from 'vitest'

import type { Candidate, Tags } from '@/api/types'
import { draftFromTags, emptyDraft, joinPair, splitMulti } from './tagFields'
import { applyCandidateToDraft, patchFromDraft } from './tagPatch'

/**
 * 这些用例守住 docs/api.md §2.3 / D27 的三态：
 *   未修改 → 字段**不出现**在 patch 里（出现即可能清空用户数据）
 *   清空   → `""` / `[]`（数字对为 `null`）
 *   修改   → 新值
 */

const tags: Tags = {
  title: '稻香',
  artist: ['周杰伦', '杨瑞'],
  albumartist: ['周杰伦'],
  album: '魔杰座',
  genre: ['Pop', 'Rock'],
  year: 2008,
  date: '2008-10-15',
  track_number: 1,
  track_total: 10,
  disc_number: 1,
  disc_total: 2,
  comment: '备注',
  lyrics: '[00:00.00]稻香',
  release_type: 'album',
  language: '中文',
  language_detected: false,
}

describe('patchFromDraft', () => {
  it('草稿与原始值一致时不产生任何字段', () => {
    const patch = patchFromDraft(draftFromTags(tags), tags)
    expect(patch).toEqual({})
  })

  it('只发送真正改动过的字段', () => {
    const draft = draftFromTags(tags)
    draft.title = '晴天'
    expect(patchFromDraft(draft, tags)).toEqual({ title: '晴天' })
  })

  it('文本字段清空为 ""，而不是省略', () => {
    const draft = draftFromTags(tags)
    draft.comment = ''
    expect(patchFromDraft(draft, tags)).toEqual({ comment: '' })
  })

  it('纯空白的输入也算清空', () => {
    const draft = draftFromTags(tags)
    draft.album = '   '
    expect(patchFromDraft(draft, tags)).toEqual({ album: '' })
  })

  it('多值字段拆成数组，清空发 []', () => {
    const draft = draftFromTags(tags)
    draft.artist = '周杰伦; 费玉清'
    expect(patchFromDraft(draft, tags)).toEqual({ artist: ['周杰伦', '费玉清'] })

    draft.artist = ''
    expect(patchFromDraft(draft, tags)).toEqual({ artist: [] })
  })

  it('多值顺序不同视为改动（后端按顺序写回）', () => {
    const draft = draftFromTags(tags)
    draft.artist = '杨瑞, 周杰伦'
    expect(patchFromDraft(draft, tags)).toEqual({ artist: ['杨瑞', '周杰伦'] })
  })

  it('数字对清空发 null（后端 number_pair 只认 null）', () => {
    const draft = draftFromTags(tags)
    draft.track_number = ''
    expect(patchFromDraft(draft, tags)).toEqual({ track_number: null })
  })

  it('数字对改动以 "1/12" 形式发送', () => {
    const draft = draftFromTags(tags)
    draft.track_number = '1/12'
    expect(patchFromDraft(draft, tags)).toEqual({ track_number: '1/12' })
  })

  it('年份清空发 ""', () => {
    const draft = draftFromTags(tags)
    draft.year = ''
    expect(patchFromDraft(draft, tags)).toEqual({ year: '' })
  })

  it('歌词改动用 "" 表示清空', () => {
    const draft = draftFromTags(tags)
    draft.lyrics = ''
    expect(patchFromDraft(draft, tags)).toEqual({ lyrics: '' })
  })

  it('发行类型清空发 ""（枚举字段）', () => {
    const draft = draftFromTags(tags)
    draft.release_type = ''
    expect(patchFromDraft(draft, tags)).toEqual({ release_type: '' })
  })

  it('文件名模板不进 patch（由调用方在 rename 时单独加）', () => {
    const draft = draftFromTags(tags)
    draft.title = '晴天'
    expect('filename' in patchFromDraft(draft, tags)).toBe(false)
  })
})

describe('applyCandidateToDraft', () => {
  const candidate: Candidate = {
    source: 'kugou',
    source_id: 'x',
    title: '稻香',
    artist: ['周杰伦'],
    album: '魔杰座',
    albumartist: [],
    year: 2008,
    track_number: 1,
    duration_ms: 223000,
    cover_url: null,
    cover_thumb_url: null,
    has_lyric: true,
    lyric_id: 'x',
  }

  it('只覆盖候选里有值的字段', () => {
    const draft = emptyDraft()
    draft.comment = '保留我'
    applyCandidateToDraft(draft, candidate)
    expect(draft.title).toBe('稻香')
    expect(draft.artist).toBe('周杰伦')
    expect(draft.album).toBe('魔杰座')
    expect(draft.year).toBe('2008')
    expect(draft.track_number).toBe('1')
    expect(draft.albumartist).toBe('') // 候选里是空数组 → 不动
    expect(draft.comment).toBe('保留我')
  })
})

describe('helpers', () => {
  it('joinPair / splitMulti 与后端规则一致', () => {
    expect(joinPair(1, 10)).toBe('1/10')
    expect(joinPair(1, null)).toBe('1')
    expect(joinPair(null, null)).toBe('')
    expect(splitMulti('a, b;c/d')).toEqual(['a', 'b', 'c', 'd'])
    expect(splitMulti(' , ')).toEqual([])
  })
})
