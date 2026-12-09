import { describe, expect, it } from 'vitest'

import { activeLyricIndex, parseLyrics } from './lrc'

/** 把多行文本拼起来再解析，省得每处写 `\n` */
function lines(...parts: Array<string>) {
  return parseLyrics(parts.join('\n'))
}

describe('parseLyrics', () => {
  it('解析 [mm:ss.xx]，同行的多个时间标签各自成句', () => {
    expect(lines('[00:12.34]第一句', '[00:15.5][01:02.005]副歌')).toEqual([
      { timeMs: 12_340, text: '第一句' },
      { timeMs: 15_500, text: '副歌' },
      { timeMs: 62_005, text: '副歌' },
    ])
  })

  it('支持 [mm:ss] 与 [mm:ss:xx]，按时间排序', () => {
    expect(lines('[01:00]B', '[00:05.5]A')).toEqual([
      { timeMs: 5_500, text: 'A' },
      { timeMs: 60_000, text: 'B' },
    ])
  })

  it('应用 [offset:±ms]', () => {
    expect(lines('[offset:500]', '[00:10.00]早半秒')).toEqual([{ timeMs: 10_500, text: '早半秒' }])
    expect(lines('[offset:-200]', '[00:10.00]晚两百毫秒')).toEqual([
      { timeMs: 9_800, text: '晚两百毫秒' },
    ])
  })

  it('丢掉 [ti:]/[ar:] 这类元信息行，保留空句（显示为 ♪）', () => {
    expect(lines('[ti:稻香]', '[ar:周杰伦]', '[00:01.00]', '[00:03.00]词')).toEqual([
      { timeMs: 1_000, text: '' },
      { timeMs: 3_000, text: '词' },
    ])
  })

  it('纯文本歌词原样返回、时间记 null', () => {
    expect(lines('第一句', '第二句')).toEqual([
      { timeMs: null, text: '第一句' },
      { timeMs: null, text: '第二句' },
    ])
    expect(parseLyrics('')).toEqual([])
  })
})

describe('activeLyricIndex', () => {
  const l = lines('[00:01.00]A', '[00:05.00]B', '[00:09.00]C')

  it('取最后一句已开始的歌词', () => {
    expect(activeLyricIndex(l, 0)).toBe(-1)
    expect(activeLyricIndex(l, 1_000)).toBe(0)
    expect(activeLyricIndex(l, 4_999)).toBe(0)
    expect(activeLyricIndex(l, 5_000)).toBe(1)
    expect(activeLyricIndex(l, 99_000)).toBe(2)
  })

  it('纯文本歌词不高亮任何一句', () => {
    expect(activeLyricIndex(parseLyrics('A\nB'), 10_000)).toBe(-1)
    expect(activeLyricIndex([], 0)).toBe(-1)
  })
})
