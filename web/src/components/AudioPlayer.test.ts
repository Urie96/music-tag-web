// @vitest-environment happy-dom
import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'

import AudioPlayer from './AudioPlayer.vue'

const timed = '[00:01.00]第一句\n[00:05.00]第二句\n[00:09.00]第三句'

/** 模拟播放到某个时刻（happy-dom 没有真的解码器） */
async function playTo(wrapper: ReturnType<typeof mount>, seconds: number) {
  const el = wrapper.find('audio').element as HTMLAudioElement
  el.currentTime = seconds
  await wrapper.find('audio').trigger('timeupdate')
}

const highlighted = (wrapper: ReturnType<typeof mount>) =>
  wrapper.findAll('p').filter((p) => p.classes('bg-primary-soft')).map((p) => p.text())

describe('AudioPlayer 歌词对齐', () => {
  it('有时间轴时高亮当前句', async () => {
    const wrapper = mount(AudioPlayer, { props: { src: '/api/v1/stream?path=/a.flac', lyrics: timed } })

    expect(wrapper.text()).toContain('第一句')
    expect(highlighted(wrapper)).toEqual([])

    await playTo(wrapper, 6)
    expect(highlighted(wrapper)).toEqual(['第二句'])

    await playTo(wrapper, 9)
    expect(highlighted(wrapper)).toEqual(['第三句'])
  })

  it('点某一句会跳到那句', async () => {
    const wrapper = mount(AudioPlayer, { props: { src: '/api/v1/stream?path=/a.flac', lyrics: timed } })
    const el = wrapper.find('audio').element as HTMLAudioElement

    await wrapper.findAll('p').find((p) => p.text() === '第三句')!.trigger('click')
    expect(el.currentTime).toBe(9)
  })

  it('纯文本歌词给出「无时间轴」提示，且不高亮', () => {
    const wrapper = mount(AudioPlayer, { props: { src: '/x', lyrics: '第一句\n第二句' } })
    expect(wrapper.text()).toContain('无时间轴')
    expect(highlighted(wrapper)).toEqual([])
  })

  it('没有歌词时不显示歌词区', () => {
    const wrapper = mount(AudioPlayer, { props: { src: '/x', lyrics: '' } })
    expect(wrapper.text()).not.toContain('歌词')
  })
})
