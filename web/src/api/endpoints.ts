import { api } from './client'
import type {
  AutotagJobRequest,
  BatchWriteRequest,
  BatchWriteSyncResult,
  DeleteResponse,
  DirListing,
  FingerprintResponse,
  Job,
  JobItemState,
  JobKind,
  JobState,
  LookupRequest,
  LookupResponse,
  LyricResponse,
  Meta,
  Page,
  RecordRow,
  RecordState,
  ReconcileResponse,
  TagsResponse,
  TagsWriteRequest,
  TagsWriteResult,
  TidyRequest,
  TidyResponse,
  UploadedCover,
} from './types'

/* §3.1 */
export const getMeta = () => api.get<Meta>('/meta')

/* §3.2 */
export interface ListQuery {
  path: string
  sort?: 'name' | 'mtime' | 'size'
  order?: 'asc' | 'desc'
  q?: string
  include_unsupported?: boolean
  /** 递归平铺子目录里的文件（目录本身不返回） */
  recursive?: boolean
  with_record?: boolean
}

export const listDir = (q: ListQuery) => api.get<DirListing>('/fs/list', { ...q })

/* §3.3 / §3.4 */
export const getTags = (path: string) => api.get<TagsResponse>('/tags', { path })

export const putTags = (body: TagsWriteRequest) => api.put<TagsWriteResult>('/tags', body)

/* §3.5 —— 同步/异步由后端按文件数决定（async=auto） */
export type BatchAsyncMode = 'auto' | 'always' | 'never'

export const putTagsBatch = (body: BatchWriteRequest, async: BatchAsyncMode = 'auto') =>
  api.put<BatchWriteSyncResult | { job: Job }>('/tags/batch', body, { params: { async } })

/* §3.6 封面 URL 直接由后端给，这里只用于手工拼（一般不需要） */
export const coverUrl = (path: string, size: 'thumb' | 'full' = 'thumb', v?: string) => {
  const usp = new URLSearchParams({ path, size })
  if (v) usp.set('v', v)
  return `/api/v1/cover?${usp.toString()}`
}

/* §3.19 试听：原始字节 + Range，后端不转码 */
export const streamUrl = (path: string) => {
  const usp = new URLSearchParams({ path })
  return `/api/v1/stream?${usp.toString()}`
}

/**
 * 容器 → 探测用的 MIME 链。**不硬编码“能播哪些格式”**，运行时问浏览器
 * （`Audio().canPlayType()`，和 navidrome 的 `browserProfile` 一个思路）:
 * 同一个 flac，Chrome/Firefox/Safari 13+ 都报 `probably`，老 Safari 报空；
 * m4a 在没装 AAC 解码器的 Linux Firefox 上也会诚实地报空。
 */
const CONTAINER_PROBES: Record<string, readonly string[]> = {
  flac: ['audio/flac', 'audio/x-flac'],
  mp3: ['audio/mpeg', 'audio/mp3'],
  m4a: ['audio/mp4; codecs="mp4a.40.2"', 'audio/mp4', 'audio/x-m4a'],
  mp4: ['audio/mp4; codecs="mp4a.40.2"', 'audio/mp4'],
  ogg: ['audio/ogg; codecs="vorbis"', 'audio/ogg'],
  opus: ['audio/ogg; codecs="opus"', 'audio/opus'],
  wav: ['audio/wav', 'audio/x-wav'],
}

/** 探针不可用时的保守表（ape/wv/mpc/dsf/dff 浏览器解不了，见 docs/api.md §3.19） */
export const PLAYABLE_EXTS = ['flac', 'mp3', 'm4a', 'mp4', 'ogg', 'opus', 'wav'] as const

let probe: HTMLAudioElement | null | undefined

function probeElement(): HTMLAudioElement | null {
  if (probe === undefined) probe = typeof Audio === 'function' ? new Audio() : null
  return probe
}

/** 浏览器能不能解这个容器（ext 不带点，大小写不敏感） */
export const isPlayable = (ext: string | null | undefined) => {
  if (!ext) return false
  const container = ext.toLowerCase()
  const mimes = CONTAINER_PROBES[container]
  if (!mimes) return false

  const el = probeElement()
  // 没媒体实现（SSR）或实现是空壳（happy-dom 任何格式都返回 ''）→ 退回静态表
  if (!el || typeof el.canPlayType !== 'function' || el.canPlayType('audio/mpeg') === '') {
    return (PLAYABLE_EXTS as readonly string[]).includes(container)
  }
  return mimes.some((mime) => el.canPlayType(mime) !== '')
}

/* §3.7 / §3.8 */
export const uploadCover = (file: File, format: 'jpeg' | 'png' | 'keep' = 'jpeg', maxEdge = 2048) => {
  const form = new FormData()
  form.set('file', file)
  form.set('format', format)
  form.set('max_edge', String(maxEdge))
  return api.upload<UploadedCover>('/covers', form)
}

export const deleteCover = (id: string) => api.del<void>(`/covers/${encodeURIComponent(id)}`)

/* §3.9 */
export const lookup = (body: LookupRequest) => api.post<LookupResponse>('/lookup', body)

/* §3.10 */
export const fingerprint = (path: string) =>
  api.post<FingerprintResponse>('/lookup/fingerprint', { path })

/* §3.11 */
export const getLyric = (source: string, id: string) =>
  api.get<LyricResponse>('/lyric', { source, id })

/* §3.12 */
export const startAutotagJob = (body: AutotagJobRequest) =>
  api.post<{ job: Job }>('/autotag/jobs', body)

/* §3.13 */
export const listJobs = (q: { kind?: JobKind; state?: JobState; page?: number; page_size?: number }) =>
  api.get<Page<Job>>('/jobs', { ...q })

/* §3.14 */
export const getJob = (
  id: string,
  q: { items_page?: number; items_page_size?: number; items_state?: JobItemState } = {},
) => api.get<Job>(`/jobs/${encodeURIComponent(id)}`, { ...q })

/* §3.16 */
export const cancelJob = (id: string) => api.post<Job>(`/jobs/${encodeURIComponent(id)}/cancel`)

/* §3.17 */
export const listRecords = (q: {
  prefix?: string
  state?: RecordState
  page?: number
  page_size?: number
}) => api.get<Page<RecordRow>>('/records', { ...q })

/* §3.21：删文件（不进回收站，只删文件不删目录） */
export const deleteFiles = (paths: string[], dryRun = false) =>
  api.post<DeleteResponse>('/fs/delete', { paths, dry_run: dryRun })

/* §3.20：把「文件被 mv 走」的记录认领回新路径（D33） */
export const reconcileRecords = (body: {
  paths?: string[]
  recursive?: boolean
  dry_run?: boolean
}) => api.post<ReconcileResponse>('/records/reconcile', body)

/* §3.18 */
export const tidy = (body: TidyRequest) => api.post<TidyResponse>('/tidy', body)
