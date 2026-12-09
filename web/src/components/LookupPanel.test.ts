// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { QueryClient, VueQueryPlugin } from '@tanstack/vue-query'
import { ref } from 'vue'

import type { Candidate } from '@/api/types'
import { getLyric, lookup } from '@/api/endpoints'
import LookupPanel from './LookupPanel.vue'

const candidate: Candidate = {
  source: 'netease',
  source_id: '1',
  title: '稻香',
  artist: ['周杰伦'],
  album: '魔杰座',
  albumartist: ['周杰伦'],
  year: 2008,
  track_number: 1,
  duration_ms: 223000,
  cover_url: 'https://example.test/cover.jpg',
  cover_thumb_url: 'https://example.test/thumb.jpg',
  has_lyric: true,
  lyric_id: '1',
}

vi.mock('@/api/endpoints', () => ({
  lookup: vi.fn(async () => ({
    results: [],
    sources: [],
  })),
  fingerprint: vi.fn(),
  getLyric: vi.fn(async () => ({
    lyrics: '[00:01.00] 稻香',
    format: 'lrc',
    has_timestamps: true,
  })),
}))

vi.mock('@/queries', () => ({
  useMeta: () => ({
    data: ref({
      sources: [{ id: 'netease', name: '网易云', can_lookup: true, can_lyric: true }],
      features: { fingerprint: false },
    }),
  }),
}))

const tags = {} as never

function mountPanel() {
  return mount(LookupPanel, {
    props: { path: '/inbox/01.flac', filename: '01.flac', tags, durationMs: 223000 },
    global: {
      plugins: [
        [
          VueQueryPlugin,
          { queryClient: new QueryClient({ defaultOptions: { queries: { retry: false } } }) },
        ],
      ],
    },
  })
}

/** 跑一次搜索，让候选列表出来 */
async function search(wrapper: ReturnType<typeof mountPanel>) {
  vi.mocked(lookup).mockResolvedValue({ results: [candidate], sources: [] } as never)
  await wrapper.findAll('button').find((b) => b.text().includes('搜索候选'))!.trigger('click')
  await flushPromises()
}

describe('LookupPanel', () => {
  beforeEach(() => vi.clearAllMocks())

  it('搜索时把当前文件时长一起发给后端（用于打分）', async () => {
    const wrapper = mountPanel()
    await search(wrapper)

    expect(vi.mocked(lookup).mock.calls[0]![0].query.duration_ms).toBe(223000)
  })

  it('时长差得离谱的候选会被标出来', async () => {
    const wrapper = mountPanel()
    vi.mocked(lookup).mockResolvedValue({
      results: [{ ...candidate, duration_ms: 91000 }],
      sources: [],
    } as never)
    await wrapper.findAll('button').find((b) => b.text().includes('搜索候选'))!.trigger('click')
    await flushPromises()

    const text = wrapper.text()
    expect(text).toContain('差 2:12')
  })

  it('点整行会把字段、封面、歌词一起应用', async () => {
    const wrapper = mountPanel()
    await search(wrapper)

    const row = wrapper.findAll('li').find((li) => li.text().includes('稻香'))!
    await row.trigger('click')
    await flushPromises()

    expect(wrapper.emitted('apply')![0]).toEqual([candidate])
    expect(wrapper.emitted('useCover')![0]).toEqual([candidate])
    expect(getLyric).toHaveBeenCalledWith('netease', '1')
    expect(wrapper.emitted('useLyric')![0]).toEqual(['[00:01.00] 稻香'])
  })

  it('「填字段」按钮只管字段', async () => {
    const wrapper = mountPanel()
    await search(wrapper)

    const btn = wrapper.findAll('button').find((b) => b.text() === '填字段')!
    await btn.trigger('click')
    await flushPromises()

    expect(wrapper.emitted('apply')).toHaveLength(1)
    expect(wrapper.emitted('useCover')).toBeUndefined()
    expect(getLyric).not.toHaveBeenCalled()
  })

  it('只有 cover_url 没有缩略图时也要显示封面', async () => {
    const wrapper = mountPanel()
    vi.mocked(lookup).mockResolvedValue({
      results: [{ ...candidate, cover_thumb_url: null }],
      sources: [],
    } as never)
    await wrapper.findAll('button').find((b) => b.text().includes('搜索候选'))!.trigger('click')
    await flushPromises()

    const img = wrapper.find('img')
    expect(img.exists()).toBe(true)
    expect(img.attributes('src')).toBe('https://example.test/cover.jpg')
  })

  it('该源没有歌词时点整行不会去拉歌词', async () => {
    const wrapper = mountPanel()
    vi.mocked(lookup).mockResolvedValue({
      results: [{ ...candidate, has_lyric: false }],
      sources: [],
    } as never)
    await wrapper.findAll('button').find((b) => b.text().includes('搜索候选'))!.trigger('click')
    await flushPromises()

    const row = wrapper.findAll('li').find((li) => li.text().includes('稻香'))!
    await row.trigger('click')
    await flushPromises()

    expect(wrapper.emitted('apply')).toHaveLength(1)
    expect(wrapper.emitted('useCover')).toHaveLength(1)
    expect(getLyric).not.toHaveBeenCalled()
  })
})
