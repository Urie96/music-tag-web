// @vitest-environment happy-dom
import { describe, expect, it } from 'vitest'

import { isPlayable } from './endpoints'

// happy-dom 没有真的解码器（canPlayType 恒为 ''），走的是静态回退表；
// 真实浏览器里由 canPlayType 决定（flac 在 Chrome/Firefox/Safari 13+ 都是 probably）。
describe('isPlayable', () => {
  it('浏览器原生能解的容器可播', () => {
    expect(isPlayable('flac')).toBe(true)
    expect(isPlayable('FLAC')).toBe(true)
    expect(isPlayable('mp3')).toBe(true)
    expect(isPlayable('opus')).toBe(true)
  })

  it('浏览器解不了的容器不可播', () => {
    expect(isPlayable('ape')).toBe(false)
    expect(isPlayable('dsf')).toBe(false)
    expect(isPlayable('tta')).toBe(false)
    expect(isPlayable(null)).toBe(false)
    expect(isPlayable('')).toBe(false)
  })
})
