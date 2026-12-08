import type { Tags } from '@/api/types'

/**
 * 标签字段的「唯一声明处」：顺序 = docs/api.md §2.2 的字段顺序，标签 = 界面文案。
 *
 * 说明：/meta 目前只返回能力（allow_ext/sources/limits/features），没有字段表，
 * 所以字段顺序放这里而不是分散在组件里。若将来要让后端驱动，需在 /meta 增加
 * `tag_fields`（新增字段不升版本，§1.1）。
 */
export type TagFieldKind = 'text' | 'multi' | 'pair' | 'date' | 'select' | 'language'

export interface TagField {
  /** TagDraft 里的键 */
  key:
    | 'title'
    | 'artist'
    | 'albumartist'
    | 'album'
    | 'genre'
    | 'year'
    | 'date'
    | 'track_number'
    | 'disc_number'
    | 'release_type'
    | 'language'
    | 'comment'
  label: string
  kind: TagFieldKind
  placeholder?: string
  options?: readonly string[]
  /** 值可能是后端推断的（Tags.language_detected），UI 用虚线/灰字提示 */
  soft?: boolean
}

export const RELEASE_TYPES = [
  'album',
  'ep',
  'single',
  'compilation',
  'live',
  'remix',
  'soundtrack',
  'demo',
] as const

/** docs/api.md §2.2：后端不校验，接受任意 UTF-8；这里只给建议值 */
export const LANGUAGE_SUGGESTIONS = ['中文', '英文', '日文', '韩文', '纯音乐'] as const

export const TAG_FIELDS: readonly TagField[] = [
  { key: 'title', label: '标题', kind: 'text' },
  { key: 'artist', label: '艺术家', kind: 'multi', placeholder: '多个用 , 或 ; 分隔' },
  { key: 'albumartist', label: '专辑艺术家', kind: 'multi', placeholder: '多个用 , 或 ; 分隔' },
  { key: 'album', label: '专辑', kind: 'text' },
  { key: 'genre', label: '风格', kind: 'multi', placeholder: '多个用 , 或 ; 分隔' },
  { key: 'year', label: '年份', kind: 'text', placeholder: '2008' },
  { key: 'date', label: '日期', kind: 'date', placeholder: '2008-10-15' },
  { key: 'track_number', label: '音轨号', kind: 'pair', placeholder: '1/10' },
  { key: 'disc_number', label: '光盘号', kind: 'pair', placeholder: '1/2' },
  { key: 'release_type', label: '发行类型', kind: 'select', options: RELEASE_TYPES },
  { key: 'language', label: '语言', kind: 'language', options: LANGUAGE_SUGGESTIONS, soft: true },
  { key: 'comment', label: '备注', kind: 'text' },
]

/** 表单草稿：全部用字符串，方便 v-model；写入时再转成 TagPatch */
export interface TagDraft {
  title: string
  artist: string
  albumartist: string
  album: string
  genre: string
  year: string
  date: string
  track_number: string
  disc_number: string
  release_type: string
  language: string
  comment: string
  lyrics: string
}

export function emptyDraft(): TagDraft {
  return {
    title: '',
    artist: '',
    albumartist: '',
    album: '',
    genre: '',
    year: '',
    date: '',
    track_number: '',
    disc_number: '',
    release_type: '',
    language: '',
    comment: '',
    lyrics: '',
  }
}

/** 数组 ↔ 输入框字符串：`,`/`;`/`/` 都当分隔符（与后端拆分规则一致） */
export function joinMulti(values: string[] | null | undefined): string {
  return (values ?? []).join(', ')
}


export function splitMulti(value: string): string[] {
  return value
    .split(/[,;/]/)
    .map((s) => s.trim())
    .filter(Boolean)
}

/** 数字对（number/total）→ "1/10" */
export function joinPair(number: number | null, total: number | null): string {
  if (number === null && total === null) return ''
  if (total === null) return String(number ?? '')
  return `${number ?? ''}/${total}`
}

export function draftFromTags(tags: Tags): TagDraft {
  return {
    title: tags.title ?? '',
    artist: joinMulti(tags.artist),
    albumartist: joinMulti(tags.albumartist),
    album: tags.album ?? '',
    genre: joinMulti(tags.genre),
    year: tags.year === null ? '' : String(tags.year),
    date: tags.date ?? '',
    track_number: joinPair(tags.track_number, tags.track_total),
    disc_number: joinPair(tags.disc_number, tags.disc_total),
    release_type: tags.release_type ?? '',
    language: tags.language ?? '',
    comment: tags.comment ?? '',
    lyrics: tags.lyrics ?? '',
  }
}
