import type { Candidate, ReleaseType, TagPatch, Tags } from '@/api/types'
import type { TagDraft } from './tagFields'
import { joinMulti, joinPair, splitMulti } from './tagFields'

/**
 * 草稿 → TagPatch（docs/api.md §2.3 / D27）。
 *
 * 铁律：**未修改的字段一律省略**（省略 = 不改）。
 * 只有用户真的动过的字段才进 patch；清空用 `""` / `[]`，数字对清空用 `null`
 * （number_pair 的实现里 `""` 是 no-op，`null` 才删 key）。
 */
export function patchFromDraft(draft: TagDraft, original: Tags): TagPatch {
  const patch: TagPatch = {}

  const text = (
    key: 'title' | 'album' | 'comment' | 'date' | 'language',
    before: string | null,
  ) => {
    const value = draft[key]
    if (value === (before ?? '')) return
    patch[key] = value.trim() === '' ? '' : value
  }

  // 后端某些版本会省略空数组字段，这里一律按 [] 处理
  const multi = (key: 'artist' | 'albumartist' | 'genre', before: string[] | undefined) => {
    const beforeValues = before ?? []
    const parts = splitMulti(draft[key])
    if (parts.length === beforeValues.length && parts.every((p, i) => p === beforeValues[i])) return
    patch[key] = parts
  }

  text('title', original.title)
  multi('artist', original.artist)
  multi('albumartist', original.albumartist)
  text('album', original.album)
  multi('genre', original.genre)

  const yearBefore = original.year === null ? '' : String(original.year)
  if (draft.year !== yearBefore) patch.year = draft.year.trim() === '' ? '' : draft.year.trim()

  // date 与 year 都映射到同一个 canonical 键（RecordingDate），后端 resolve_date
  // 优先 date、否则 year，因此两者都变时只关注是否互相矛盾——这里各自独立上报，
  // 后端按 date 优先处理。
  text('date', original.date)

  const pair = (key: 'track_number' | 'disc_number', before: string) => {
    const value = draft[key].trim()
    if (value === before) return
    patch[key] = value === '' ? null : value
  }
  pair('track_number', joinPair(original.track_number, original.track_total))
  pair('disc_number', joinPair(original.disc_number, original.disc_total))

  // release_type 是受限枚举，清空用 ''（TagPatch 里 release_type 的类型不允许任意串）
  if (draft.release_type !== (original.release_type ?? '')) {
    patch.release_type = draft.release_type === '' ? '' : (draft.release_type as ReleaseType)
  }
  text('language', original.language)
  text('comment', original.comment)

  const lyricsBefore = original.lyrics ?? ''
  if (draft.lyrics !== lyricsBefore) patch.lyrics = draft.lyrics

  return patch
}

export function patchSize(patch: TagPatch): number {
  return Object.keys(patch).length
}

/** 候选 → 草稿（只覆盖候选里确实有值的字段，不动用户已填的其他字段） */
export function applyCandidateToDraft(draft: TagDraft, candidate: Candidate): void {
  if (candidate.title) draft.title = candidate.title
  if (candidate.artist?.length) draft.artist = joinMulti(candidate.artist)
  if (candidate.albumartist?.length) draft.albumartist = joinMulti(candidate.albumartist)
  if (candidate.album) draft.album = candidate.album
  if (candidate.year !== null) draft.year = String(candidate.year)
  if (candidate.track_number !== null) draft.track_number = String(candidate.track_number)
}

/** 用于「搜索关键词」：没有标签时退回文件名（docs/api.md §3.12 的同一策略） */
export function guessQuery(tags: Tags | undefined, filename: string): { title: string; artist: string; album: string } {
  const base = filename.replace(/\.[^.]+$/, '')
  return {
    title: tags?.title?.trim() || base,
    artist: tags?.artist?.length ? tags.artist.join(' ') : '',
    album: tags?.album ?? '',
  }
}
