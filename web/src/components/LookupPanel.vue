<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useMutation } from '@tanstack/vue-query'

import { fingerprint, getLyric, lookup } from '@/api/endpoints'
import { ApiError } from '@/api/client'
import { useMeta } from '@/queries'
import type { Candidate, Tags } from '@/api/types'
import { formatDuration } from '@/lib/format'

const props = defineProps<{
  path: string
  filename: string
  tags: Tags
}>()

const emit = defineEmits<{
  apply: [candidate: Candidate]
  useCover: [candidate: Candidate]
  useLyric: [lyrics: string]
}>()

const meta = useMeta()

const lookupSources = computed(() =>
  (meta.data.value?.sources ?? []).filter((s) => s.can_lookup && s.id !== 'smart'),
)
const fingerprintAvailable = computed(() => meta.data.value?.features.fingerprint ?? false)

const title = ref('')
const artist = ref('')
const album = ref('')
const selectedSources = ref<string[]>([])
const mode = ref<'smart' | 'single'>('smart')
const notice = ref<string | null>(null)

function resetQuery() {
  const base = props.filename.replace(/\.[^.]+$/, '')
  title.value = props.tags.title?.trim() || base
  artist.value = props.tags.artist?.length ? props.tags.artist.join(' ') : ''
  album.value = props.tags.album ?? ''
  notice.value = null
}

// 换文件时重置关键词；音源默认全选（不含 smart，它由 mode 表达）
watch(
  () => props.path,
  () => {
    resetQuery()
    if (selectedSources.value.length === 0) {
      selectedSources.value = lookupSources.value.map((s) => s.id)
    }
  },
  { immediate: true },
)

watch(lookupSources, (list) => {
  if (selectedSources.value.length === 0 && list.length) {
    selectedSources.value = list.map((s) => s.id)
  }
})

function toggleSource(id: string) {
  selectedSources.value = selectedSources.value.includes(id)
    ? selectedSources.value.filter((s) => s !== id)
    : [...selectedSources.value, id]
}

const search = useMutation({
  mutationFn: () =>
    lookup({
      query: {
        title: title.value.trim(),
        artist: artist.value.trim() || undefined,
        album: album.value.trim() || undefined,
      },
      sources: selectedSources.value,
      mode: mode.value,
      limit_per_source: 10,
    }),
})

const print = useMutation({ mutationFn: () => fingerprint(props.path) })

const lyric = useMutation({
  mutationFn: (candidate: Candidate) => getLyric(candidate.source, candidate.lyric_id),
  onSuccess: (data) => {
    emit('useLyric', data.lyrics)
    notice.value =
      data.format === 'lrc' && data.has_timestamps
        ? null
        : '该源歌词没有时间轴（' + data.format + '），写入后播放器可能不显示'
  },
})

const results = computed<Candidate[]>(() => {
  if (search.data.value) return search.data.value.results
  if (print.data.value) return print.data.value.results
  return []
})

const sourceStatus = computed(() => search.data.value?.sources ?? [])

/** 展开原始错误文本的音源 id（默认收起：后端透传的是平台原始 JSON） */
const expandedErrors = ref<string[]>([])
function toggleError(id: string) {
  expandedErrors.value = expandedErrors.value.includes(id)
    ? expandedErrors.value.filter((x) => x !== id)
    : [...expandedErrors.value, id]
}

const errorText = computed(() => {
  const err = search.error.value ?? print.error.value ?? lyric.error.value
  if (!err) return null
  if (err instanceof ApiError) return `${err.code}: ${err.message}`
  return (err as Error).message
})

/** 平台原始报错太吵：给一句人读的原因，原文放 tooltip（D22 仍要求透传） */
function friendlyError(source: string, raw: string): string {
  if (raw.includes('code=-462')) return `${source} 触发风控（-462），通常十几分钟后恢复，先用别的源`
  if (raw.includes('code=-460')) return `${source} 触发风控（-460），稍后再试`
  if (raw.startsWith('音源请求失败')) return raw.replace('音源请求失败: ', '')
  return raw.length > 80 ? raw.slice(0, 80) + '…' : raw
}

const busy = computed(() => search.isPending.value || print.isPending.value)

const appliedKey = ref<string | null>(null)

function applyCandidate(candidate: Candidate) {
  appliedKey.value = `${candidate.source}:${candidate.source_id}`
  emit('apply', candidate)
}

function runSearch() {
  appliedKey.value = null
  notice.value = null
  print.reset()
  search.mutate()
}

function runFingerprint() {
  appliedKey.value = null
  notice.value = null
  search.reset()
  print.mutate()
}
</script>

<template>
  <section class="space-y-2">
    <div class="flex items-center justify-between">
      <h3 class="text-[11px] font-medium tracking-wide text-zinc-400">在线刮削</h3>
      <button class="text-[11px] text-zinc-500 hover:text-zinc-300" @click="resetQuery">
        用文件名重填
      </button>
    </div>

    <div class="space-y-1.5">
      <input v-model="title" class="input h-8 text-[13px]" placeholder="标题" spellcheck="false" />
      <div class="flex gap-1.5">
        <input
          v-model="artist"
          class="input h-8 text-[13px]"
          placeholder="艺术家（可选）"
          spellcheck="false"
        />
        <input
          v-model="album"
          class="input h-8 text-[13px]"
          placeholder="专辑（可选）"
          spellcheck="false"
        />
      </div>
    </div>

    <div class="flex flex-wrap items-center gap-1">
      <button
        v-for="s in lookupSources"
        :key="s.id"
        class="chip border"
        :class="
          selectedSources.includes(s.id)
            ? 'border-sky-700 bg-sky-500/10 text-sky-300'
            : 'border-zinc-800 bg-zinc-900 text-zinc-500 hover:text-zinc-300'
        "
        @click="toggleSource(s.id)"
      >
        {{ s.name }}
      </button>
      <select v-model="mode" class="btn ml-auto h-6 py-0 text-[11px]">
        <option value="smart">智能排序</option>
        <option value="single">按源顺序</option>
      </select>
    </div>

    <div class="flex gap-1.5">
      <button
        class="btn btn-primary h-7 flex-1 justify-center"
        :disabled="busy || !title.trim() || selectedSources.length === 0"
        @click="runSearch"
      >
        {{ search.isPending.value ? '搜索中…' : '搜索候选' }}
      </button>
      <button
        v-if="fingerprintAvailable"
        class="btn h-7"
        title="用音频指纹识别（需要 fpcalc，约 1 秒）"
        :disabled="busy"
        @click="runFingerprint"
      >
        {{ print.isPending.value ? '识别中…' : '指纹' }}
      </button>
    </div>

    <p v-if="errorText" class="text-[11px] text-rose-400">{{ errorText }}</p>
    <p v-if="notice" class="text-[11px] text-amber-400">{{ notice }}</p>

    <!-- 单源失败要显式展示，不能伪装成「没搜到」（§3.9 / D7）。
         平台原始报错可能几百字节，结论一行 + 按需展开全文 -->
    <ul v-if="sourceStatus.some((s) => !s.ok)" class="space-y-1">
      <li
        v-for="s in sourceStatus.filter((x) => !x.ok)"
        :key="s.id"
        class="rounded border border-amber-900/40 bg-amber-950/20 px-1.5 py-1"
      >
        <div class="flex items-center gap-1.5">
          <span class="shrink-0 text-[11px] text-amber-500/90">⚠ {{ s.id }}</span>
          <span class="min-w-0 flex-1 truncate text-[11px] text-amber-300/90">
            {{ friendlyError(s.id, s.error ?? '不可用').replace(`${s.id} `, '') }}
          </span>
          <button
            v-if="s.error"
            class="shrink-0 text-[11px] text-zinc-500 hover:text-zinc-300"
            @click.stop="toggleError(s.id)"
          >
            {{ expandedErrors.includes(s.id) ? '收起' : '详情' }}
          </button>
        </div>
        <pre
          v-if="s.error && expandedErrors.includes(s.id)"
          class="mt-1 max-h-24 overflow-auto whitespace-pre-wrap break-all rounded bg-zinc-950/60 p-1 font-mono text-[10px] leading-relaxed text-zinc-500"
          >{{ s.error }}</pre
        >
      </li>
    </ul>

    <p
      v-if="(search.isSuccess.value || print.isSuccess.value) && results.length === 0"
      class="text-[11px] text-zinc-600"
    >
      没有候选。指纹识别对合成音频/冷门歌常常为空，这是音源本身的限制。
    </p>

    <ul v-if="results.length" class="max-h-72 space-y-1 overflow-auto pr-1">
      <li
        v-for="c in results"
        :key="`${c.source}:${c.source_id}`"
        class="flex cursor-pointer gap-2 rounded-md border p-1.5 transition-colors hover:border-sky-700 hover:bg-sky-500/5"
        :class="
          appliedKey === `${c.source}:${c.source_id}`
            ? 'border-emerald-700 bg-emerald-500/5'
            : 'border-zinc-800 bg-zinc-900/50'
        "
        title="点整行填入字段"
        @click="applyCandidate(c)"
      >
        <img
          v-if="c.cover_thumb_url"
          :src="c.cover_thumb_url"
          alt=""
          class="h-12 w-12 shrink-0 rounded object-cover"
          loading="lazy"
          referrerpolicy="no-referrer"
        />
        <div v-else class="h-12 w-12 shrink-0 rounded bg-zinc-800" />

        <div class="min-w-0 flex-1">
          <div class="flex items-center gap-1">
            <span class="truncate text-[13px] text-zinc-200">{{ c.title }}</span>
            <span
              v-if="typeof c.score === 'number'"
              class="chip shrink-0"
              :class="
                c.score >= 5
                  ? 'bg-emerald-500/10 text-emerald-400'
                  : c.score >= 3
                    ? 'bg-sky-500/10 text-sky-400'
                    : 'bg-zinc-800 text-zinc-500'
              "
              >{{ c.score }}</span
            >
          </div>
          <p class="truncate text-[11px] text-zinc-500">
            {{ c.artist.join(' / ') || '未知艺术家' }}
            <span v-if="c.album"> · {{ c.album }}</span>
            <span v-if="c.year"> · {{ c.year }}</span>
            <span v-if="c.duration_ms"> · {{ formatDuration(c.duration_ms) }}</span>
          </p>
          <div class="mt-1 flex items-center gap-1">
            <span class="chip bg-zinc-800 text-zinc-500">{{ c.source }}</span>
            <button class="btn h-6 px-1.5 text-[11px]" @click.stop="applyCandidate(c)">
              填字段
            </button>
            <button class="btn h-6 px-1.5 text-[11px]" @click.stop="emit('useCover', c)">
              用封面
            </button>
            <button
              v-if="c.has_lyric"
              class="btn h-6 px-1.5 text-[11px]"
              :disabled="lyric.isPending.value"
              @click.stop="lyric.mutate(c)"
            >
              拉歌词
            </button>
            <span
              v-if="appliedKey === `${c.source}:${c.source_id}`"
              class="chip bg-emerald-500/10 text-emerald-400"
              >已填入</span
            >
          </div>
        </div>
      </li>
    </ul>
  </section>
</template>
