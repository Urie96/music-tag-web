/**
 * LRC 解析（只做播放器对齐需要的那点）：
 * * `[mm:ss.xx]` / `[mm:ss:xx]` / `[mm:ss]`，同一行可以有多个时间标签；
 * * `[offset:±ms]` 全局偏移（正数=歌词提前）；
 * * `[ti:]` `[ar:]` 这类元信息行丢掉。
 *
 * 有任意一行带时间轴就只保留带时间轴的行（按时间排序），否则原样返回纯文本行（`timeMs: null`，
 * 不做高亮）。规范见 docs/api.md §3.11（后端只保证归一化 LRC，不保证一定有轴）。
 */

export interface LyricLine {
  /** 毫秒；纯文本歌词是 `null` */
  timeMs: number | null
  text: string
}

const TIME_TAG = /^\[(\d{1,3}):(\d{1,2})(?:[.:](\d{1,3}))?\]/
const META_TAG = /^\[[a-z]+:.*\]$/i
const OFFSET_TAG = /\[offset:\s*([+-]?\d+)\s*\]/i

export function parseLyrics(raw: string): LyricLine[] {
  if (!raw.trim()) return []
  const offset = Number(OFFSET_TAG.exec(raw)?.[1] ?? 0) || 0

  const timed: LyricLine[] = []
  const plain: LyricLine[] = []

  for (const rawLine of raw.split(/\r?\n/)) {
    const line = rawLine.trim()
    if (!line) continue

    const times: number[] = []
    let rest = line
    for (;;) {
      const m = TIME_TAG.exec(rest)
      if (!m) break
      const min = Number(m[1])
      const sec = Number(m[2])
      const frac = (m[3] ?? '').padEnd(3, '0').slice(0, 3)
      times.push(min * 60_000 + sec * 1000 + Number(frac || 0))
      rest = rest.slice(m[0].length)
    }

    if (times.length) {
      const text = rest.trim()
      for (const t of times) timed.push({ timeMs: Math.max(0, t + offset), text })
    } else if (!META_TAG.test(line)) {
      plain.push({ timeMs: null, text: line })
    }
  }

  if (timed.length) return timed.sort((a, b) => (a.timeMs ?? 0) - (b.timeMs ?? 0))
  return plain
}

/** 当前该高亮第几行（`-1` = 还没到第一句 / 纯文本歌词） */
export function activeLyricIndex(lines: LyricLine[], ms: number): number {
  let idx = -1
  for (let i = 0; i < lines.length; i++) {
    const t = lines[i]!.timeMs
    if (t === null) continue
    if (t > ms) break
    idx = i
  }
  return idx
}
