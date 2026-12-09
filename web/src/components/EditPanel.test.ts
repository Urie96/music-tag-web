// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { QueryClient, VueQueryPlugin } from '@tanstack/vue-query'

import EditPanel from './EditPanel.vue'
import type { TagsResponse } from '@/api/types'

const tagsPayload: TagsResponse = {
  path: '/inbox/01.flac',
  filename: '01.flac',
  size_bytes: 16072,
  mtime: '2024-05-01T12:00:00Z',
  audio: {
    codec: 'flac',
    container: 'flac',
    lossless: true,
    duration_ms: 500,
    bitrate_kbps: 1012,
    sample_rate: 44100,
    bit_depth: 16,
    channels: 2,
  },
  tags: {
    title: '稻香',
    artist: ['周杰伦'],
    albumartist: ['周杰伦'],
    album: '魔杰座',
    genre: ['Pop'],
    year: 2008,
    date: null,
    track_number: 1,
    track_total: 10,
    disc_number: null,
    disc_total: null,
    comment: null,
    lyrics: null,
    release_type: 'album',
    language: '中文',
    language_detected: false,
  },
  cover: null,
  capabilities: { writable: true, can_write_lyrics: true, can_write_cover: true, reason: null },
  warnings: [],
}

const metaPayload = {
  version: '1.0.0',
  root_label: '曲库',
  allow_ext: ['flac', 'mp3'],
  cover_thumb_size: 320,
  sources: [{ id: 'kugou', name: '酷狗音乐', can_lookup: true, can_lyric: true }],
  limits: {
    sync_batch_max: 100,
    max_page_size: 1000,
    upload_max_bytes: 20971520,
    lookup_limit_per_source: 20,
  },
  features: { fingerprint: false },
}

const requested: string[] = []

beforeEach(() => {
  requested.length = 0
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input)
      requested.push(url)
      if (url.includes('/api/v1/meta')) return new Response(JSON.stringify(metaPayload))
      if (url.includes('/api/v1/tags')) return new Response(JSON.stringify(tagsPayload))
      return new Response(JSON.stringify({ error: { code: 'NOT_FOUND', message: 'no' } }), {
        status: 404,
      })
    }),
  )
})

function mountPanel() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return mount(EditPanel, {
    props: { path: '/inbox/01.flac' },
    global: { plugins: [[VueQueryPlugin, { queryClient }]] },
  })
}

describe('EditPanel 对缺字段的容忍度', () => {
  it('响应缺 warnings/genre/mtime 时仍能渲染表单（不能让整棵树渲染失败）', async () => {
    const lean = JSON.parse(JSON.stringify(tagsPayload)) as Record<string, unknown>
    delete lean.warnings
    delete lean.mtime
    delete (lean.tags as Record<string, unknown>).genre

    vi.stubGlobal(
      'fetch',
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input)
        if (url.includes('/api/v1/tags')) return new Response(JSON.stringify(lean))
        return new Response(JSON.stringify(metaPayload))
      }),
    )

    const wrapper = mountPanel()
    await flushPromises()
    expect(wrapper.find('#tag-title').exists()).toBe(true)
  })
})

describe('EditPanel', () => {
  it('挂载后会真的去请求 /tags', async () => {
    mountPanel()
    await flushPromises()
    expect(requested.some((u) => u.includes('/api/v1/tags'))).toBe(true)
  })

  it('拿到标签后渲染表单，而不是停在「读取标签…」', async () => {
    const wrapper = mountPanel()
    await flushPromises()
    expect(wrapper.text()).not.toContain('读取标签')
    expect(wrapper.find('#tag-title').exists()).toBe(true)
    expect((wrapper.find('#tag-title').element as HTMLInputElement).value).toBe('稻香')
  })
})

describe('改动预览', () => {
  it('逐字段显示「旧值 → 新值」，而不是只报字段名', async () => {
    const wrapper = mountPanel()
    await flushPromises()

    await wrapper.find('#tag-title').setValue('稻香 (Live)')
    await flushPromises()

    const box = wrapper.find('[data-test="diff-preview"]').text()
    expect(box).toContain('标题')
    expect(box).toContain('稻香')
    expect(box).toContain('稻香 (Live)')
    expect(box).toContain('→')
    // 没改的字段不出现
    expect(box).not.toContain('专辑艺术家')
  })

  it('清空字段显示「（空）」，歌词只给行数摘要', async () => {
    const wrapper = mountPanel()
    await flushPromises()

    await wrapper.find('#tag-album').setValue('')
    await wrapper.find('#tag-lyrics').setValue('[00:01.00] 第一行\n[00:05.00] 第二行')
    await flushPromises()

    const box = wrapper.find('[data-test="diff-preview"]').text()
    expect(box).toContain('（空）')
    expect(box).toContain('2 行')
  })

  it('没改动时不显示预览框', async () => {
    const wrapper = mountPanel()
    await flushPromises()
    expect(wrapper.find('[data-test="diff-preview"]').exists()).toBe(false)
  })
})
