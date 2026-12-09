/**
 * 与 docs/api.md §2 一一对应的类型定义。
 * 契约以 docs/api.md 为准；这里只做 TS 映射，不发明字段。
 */

/* ---------- §1.5 分页 ---------- */

export interface Page<T> {
  page: number
  page_size: number
  total: number
  items: T[]
}

/* ---------- §2.1 FileEntry ---------- */

export type RecordState = 'ok' | 'failed' | 'skipped'

export interface RecordBadge {
  state: RecordState
  source: string | null
  updated_at: string
}

export interface FileEntry {
  name: string
  path: string
  kind: 'file' | 'dir'
  size_bytes: number | null
  mtime: string
  ext: string | null
  /** 扩展名在 allow_ext 内；false 时只能看不能改 */
  supported: boolean
  /** 目录恒为 null */
  record: RecordBadge | null
  /** 仅目录 */
  child_count?: number | null
}

export interface DirSummary {
  dirs: number
  files: number
  bytes: number
}

export interface DirListing {
  path: string
  parent: string | null
  entries: FileEntry[]
  summary: DirSummary
  /** 单目录 > 5000 条时截断 */
  truncated: boolean
}

/* ---------- §2.2 Tags ---------- */

export type ReleaseType =
  | 'album'
  | 'ep'
  | 'single'
  | 'compilation'
  | 'live'
  | 'remix'
  | 'soundtrack'
  | 'demo'

export interface Tags {
  title: string | null
  artist: string[]
  albumartist: string[]
  album: string | null
  genre: string[]
  year: number | null
  date: string | null
  track_number: number | null
  track_total: number | null
  disc_number: number | null
  disc_total: number | null
  comment: string | null
  lyrics: string | null
  release_type: ReleaseType | null
  language: string | null
  /** true 表示 language 是后端从歌词推断的，不是文件里真实存在的 */
  language_detected: boolean
}

/**
 * §2.3 三态 patch：
 *   缺省 / undefined / null → 不改
 *   '' / []                 → 清空
 *   非空值                  → 设置
 */
export interface TagPatch {
  title?: string | null
  artist?: string[] | string | null
  albumartist?: string[] | string | null
  album?: string | null
  genre?: string[] | string | null
  year?: number | string | null
  date?: string | null
  track_number?: number | string | null
  track_total?: number | null
  disc_number?: number | string | null
  disc_total?: number | null
  comment?: string | null
  lyrics?: string | null
  release_type?: ReleaseType | '' | null
  language?: string | null
  /** 重命名模板/文件名，仅在请求 `rename: true` 时生效（§3.4、§4） */
  filename?: string | null
}

/* ---------- §2.4 Cover ---------- */

export type CoverRef =
  | { kind: 'keep' }
  | { kind: 'remove' }
  | { kind: 'url'; url: string }
  | { kind: 'upload'; id: string }

export interface CoverInfo {
  thumb_url: string
  full_url: string
  width: number | null
  height: number | null
  bytes: number
  format: string
  etag: string
}

export interface UploadedCover {
  id: string
  url: string
  width: number
  height: number
  bytes: number
  format: string
  expires_at: string
}

/* ---------- §3.3 GET /tags ---------- */

export interface AudioInfo {
  codec: string
  container: string
  lossless: boolean
  duration_ms: number | null
  bitrate_kbps: number | null
  sample_rate: number | null
  bit_depth: number | null
  channels: number | null
}

export interface TagCapabilities {
  writable: boolean
  can_write_lyrics: boolean
  can_write_cover: boolean
  reason: string | null
}

export interface TagsResponse {
  path: string
  filename: string
  size_bytes: number
  mtime: string
  audio: AudioInfo
  tags: Tags
  cover: CoverInfo | null
  capabilities: TagCapabilities
  warnings: string[]
}

/* ---------- §3.4 PUT /tags ---------- */

export interface WriteOptions {
  rename?: boolean
  dry_run?: boolean
}

export interface TagsWriteRequest extends WriteOptions {
  path: string
  patch: TagPatch
  cover?: CoverRef
}

export interface TagsWriteResult {
  path: string
  renamed_to: string | null
  written: string[]
  cleared: string[]
  unchanged: string[]
  warnings: string[]
  dry_run?: boolean
}

/* ---------- §3.5 批量 ---------- */

export interface BatchWriteRequest extends WriteOptions {
  paths: string[]
  /** paths 里的目录是否递归展开（默认只第一层） */
  recursive?: boolean
  patch: TagPatch
  cover?: CoverRef
  on_error?: 'continue' | 'abort'
}

export interface BatchItemResult {
  path: string
  ok: boolean
  renamed_to?: string | null
  warnings?: string[]
  error?: { code: string; message: string }
}

export interface BatchWriteSyncResult {
  ok: number
  failed: number
  results: BatchItemResult[]
}

/* ---------- §3.1 meta ---------- */

export interface SourceInfo {
  id: string
  name: string
  can_lookup: boolean
  can_lyric: boolean
}

export interface Meta {
  version: string
  /** 展示名，绝不是宿主机路径 */
  root_label: string
  allow_ext: string[]
  cover_thumb_size: number
  sources: SourceInfo[]
  limits: {
    sync_batch_max: number
    max_page_size: number
    upload_max_bytes: number
    lookup_limit_per_source: number
  }
  features: { fingerprint: boolean }
}

/* ---------- §2.5 Candidate ---------- */

export interface Candidate {
  source: string
  source_id: string
  title: string
  artist: string[]
  album: string | null
  albumartist: string[]
  year: number | null
  track_number: number | null
  duration_ms: number | null
  cover_url: string | null
  cover_thumb_url: string | null
  /** 仅 mode=smart */
  score?: number
  has_lyric: boolean
  /** 不透明串，取歌词时原样回传 */
  lyric_id: string
}

export interface LookupRequest {
  query: {
    title: string
    artist?: string
    album?: string
    duration_ms?: number
  }
  sources: string[]
  mode?: 'single' | 'smart'
  limit_per_source?: number
  include_lyric?: boolean
}

export interface LookupSourceStatus {
  id: string
  ok: boolean
  count: number
  /** 平台原始失败原因（字符串，直接展示；见 §3.9 / D22） */
  error: string | null
}

export interface LookupResponse {
  results: Candidate[]
  sources: LookupSourceStatus[]
  unknown_sources?: string[]
}

/* ---------- §3.10 指纹 ---------- */

export interface FingerprintResponse {
  duration_ms: number | null
  results: Candidate[]
}

/* ---------- §3.11 歌词 ---------- */

export interface LyricResponse {
  source: string
  id: string
  format: 'lrc' | 'plain' | 'krc'
  has_timestamps: boolean
  lyrics: string
  raw?: string
}

/* ---------- §2.6 Job ---------- */

export type JobKind = 'autotag' | 'batch_tags' | 'tidy'
export type JobState = 'queued' | 'running' | 'done' | 'failed' | 'canceled'
export type JobItemState = 'ok' | 'failed' | 'skipped' | 'canceled'

export interface JobProgress {
  total: number
  done: number
  ok: number
  failed: number
  skipped: number
}

export interface JobError {
  code: string
  message: string
  path?: string | null
}

export interface JobItem {
  path: string
  state: JobItemState
  source: string | null
  score: number | null
  matched: { title: string | null; artist: string[] | null; album: string | null } | null
  renamed_to: string | null
  message: string | null
}

export interface Job {
  id: string
  kind: JobKind
  state: JobState
  created_at: string
  started_at: string | null
  finished_at: string | null
  progress: JobProgress
  error: JobError | null
  request: Record<string, unknown>
  /** 仅 GET /jobs/{id} */
  items?: Page<JobItem>
}

/* ---------- §3.21 POST /fs/delete ---------- */

export interface DeleteItem {
  path: string
  ok: boolean
  error: string | null
}

export interface DeleteResponse {
  items: DeleteItem[]
  dry_run: boolean
}

/* ---------- §3.20 POST /records/reconcile ---------- */

export interface ReconcileResponse {
  /** 扫到的音频文件数 */
  scanned: number
  /** 其中没有记录、参与认领的条目数 */
  candidates: number
  adopted: { from: string; to: string }[]
  dry_run: boolean
}

export interface AutotagJobRequest {
  paths: string[]
  recursive?: boolean
  sources?: string[]
  mode?: 'loose' | 'strict'
  only_empty?: boolean
  write?: { lyrics?: boolean; cover?: boolean }
  rename?: boolean
  rename_template?: string
  on_conflict?: 'skip' | 'suffix' | 'fail'
}

/* ---------- §3.17 Record ---------- */

export interface RecordRow {
  path: string
  state: RecordState
  source: string | null
  message: string | null
  updated_at: string
  /** 文件已不存在（后端实时计算，不删记录） */
  missing?: boolean
}

/* ---------- §3.18 tidy ---------- */

export type TidyGroupField =
  | 'title'
  | 'artist'
  | 'album'
  | 'albumartist'
  | 'release_type'
  | 'genre'
  | 'language'
  | 'comment'
  | 'year'

export interface TidyRequest {
  paths: string[]
  root: string
  group_by: TidyGroupField[]
  unknown?: string
  recursive?: boolean
  /** 默认 true，前端必须先预览 */
  dry_run?: boolean
  on_conflict?: 'skip' | 'suffix' | 'fail'
}

export interface TidyMove {
  from: string
  to: string
  status: 'ok' | 'conflict' | 'skipped' | 'rolled_back' | 'failed'
  message?: string | null
}

export interface TidyResponse {
  dry_run: boolean
  moves: TidyMove[]
  created_dirs: string[]
}
