<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'

import AudioPlayer from '@/components/AudioPlayer.vue'
import CoverPicker from '@/components/CoverPicker.vue'
import TagForm from '@/components/TagForm.vue'
import LookupPanel from '@/components/LookupPanel.vue'
import { deleteCover, isPlayable, streamUrl } from '@/api/endpoints'
import { useTags, useWriteTags } from '@/queries'
import { ApiError } from '@/api/client'
import type { Candidate, CoverRef, TagsWriteRequest, TagsWriteResult } from '@/api/types'
import { TAG_FIELDS, draftFromTags, emptyDraft, type TagDraft } from '@/lib/tagFields'
import { applyCandidateToDraft, patchFromDraft, patchSize } from '@/lib/tagPatch'
import { formatBytes, formatDuration } from '@/lib/format'

const props = defineProps<{ path: string }>()

const emit = defineEmits<{
  renamed: [path: string]
  /** 有未落盘改动时为 true，父组件据此拦住"切走会丢编辑"的操作 */
  'pending-change': [pending: boolean]
}>()

const tagsQuery = useTags(() => props.path)
const write = useWriteTags()

const tags = computed(() => tagsQuery.data.value?.tags)
const info = computed(() => tagsQuery.data.value ?? null)

const draft = ref<TagDraft>(emptyDraft())
const coverRef = ref<CoverRef>({ kind: 'keep' })
const sidecarLrc = ref(false)
const sidecarCover = ref(false)
const rename = ref(false)
const renameTemplate = ref('${artist}/${album}/${tracknumber}. ${title}')
const cacheBust = ref(String(Date.now()))
/** 最近一次 dry_run 预览结果，与它对应的请求指纹 */
const lastPreview = ref<TagsWriteResult | null>(null)
const previewKey = ref<string | null>(null)

// 读到标签（含写入后重新拉取）就重置草稿
watch(
  tags,
  (value) => {
    if (!value) return
    draft.value = draftFromTags(value)
    coverRef.value = { kind: 'keep' }
    sidecarLrc.value = false
    sidecarCover.value = false
    rename.value = false
    lastPreview.value = null
    cacheBust.value = String(Date.now())
  },
  { immediate: true },
)

// 换文件时先清空，避免把上一个文件的草稿带过来
watch(
  () => props.path,
  () => {
    draft.value = emptyDraft()
    coverRef.value = { kind: 'keep' }
    lastPreview.value = null
  },
)

const patch = computed(() => (tags.value ? patchFromDraft(draft.value, tags.value) : {}))
const changedFields = computed(() => patchSize(patch.value))

const hasChanges = computed(
  () =>
    changedFields.value > 0 ||
    coverRef.value.kind !== 'keep' ||
    sidecarLrc.value ||
    sidecarCover.value ||
    rename.value,
)

function buildBody(dryRun: boolean): TagsWriteRequest {
  const p = { ...patch.value }
  const trimmedTemplate = renameTemplate.value.trim()
  if (rename.value && trimmedTemplate) p.filename = trimmedTemplate
  return {
    path: props.path,
    patch: p,
    cover: coverRef.value,
    sidecar: { lrc: sidecarLrc.value, cover: sidecarCover.value },
    rename: rename.value,
    dry_run: dryRun,
  }
}

const bodyKey = computed(() => JSON.stringify(buildBody(false)))

/** 必须针对「当前这份改动」预览过，才允许真正写入 */
const canWrite = computed(
  () => hasChanges.value && lastPreview.value !== null && previewKey.value === bodyKey.value,
)

const errorText = computed(() => {
  const err = write.error.value
  if (!err) return null
  if (err instanceof ApiError) return `${err.code}: ${err.message}`
  return (err as Error).message
})

const writable = computed(() => info.value?.capabilities.writable !== false)

/** 浏览器能不能解这个容器（ape/wv/mpc/dsf/dff 放不了，§3.19） */
const playable = computed(() => isPlayable(info.value?.filename.split('.').pop()))

function preview() {
  write.mutate(buildBody(true), {
    onSuccess: (result) => {
      lastPreview.value = result
      previewKey.value = bodyKey.value
    },
  })
}

function commit() {
  write.mutate(buildBody(false), {
    onSuccess: (result) => {
      lastPreview.value = null
      previewKey.value = null
      if (result.renamed_to) emit('renamed', result.renamed_to)
    },
  })
}

function resetDraft() {
  if (tags.value) draft.value = draftFromTags(tags.value)
  coverRef.value = { kind: 'keep' }
  sidecarLrc.value = false
  sidecarCover.value = false
  rename.value = false
  lastPreview.value = null
}

const actionNotice = ref<string | null>(null)
let noticeTimer: ReturnType<typeof setTimeout> | undefined
function flash(text: string) {
  actionNotice.value = text
  clearTimeout(noticeTimer)
  noticeTimer = setTimeout(() => (actionNotice.value = null), 5000)
}

const fieldLabel = (key: string) => TAG_FIELDS.find((f) => f.key === key)?.label ?? key

function onApplyCandidate(candidate: Candidate) {
  const before = { ...draft.value }
  applyCandidateToDraft(draft.value, candidate)
  const changed = (Object.keys(before) as Array<keyof TagDraft>).filter(
    (key) => before[key] !== draft.value[key],
  )
  flash(
    changed.length
      ? `已从 ${candidate.source} 填入：${changed.map(fieldLabel).join('、')}`
      : `该候选与当前字段相同，没有改动（${candidate.title}）`,
  )
}

function onUseCover(candidate: Candidate) {
  if (!candidate.cover_url) return
  coverRef.value = { kind: 'url', url: candidate.cover_url }
  flash('已选好封面，写入时由后端下载并嵌入')
}

function onUseLyric(lyrics: string) {
  draft.value.lyrics = lyrics
  flash(`歌词已填入（${lyrics ? lyrics.split('\n').length : 0} 行）`)
}

watch(hasChanges, (v) => emit('pending-change', v), { immediate: true })
onUnmounted(() => {
  emit('pending-change', false)
  // 只上传没写入：把暂存图删掉（后端还有 1 小时 TTL 兜底）
  if (coverRef.value.kind === 'upload') void deleteCover(coverRef.value.id).catch(() => {})
})

const lyricStats = computed(() => {
  const text = draft.value.lyrics
  const lines = text ? text.split('\n').length : 0
  const timed = /\[\d{1,2}:\d{2}/.test(text)
  return { lines, timed, chars: text.length }
})
</script>

<template>
  <div class="flex h-full min-h-0 flex-col">
    <!-- 头部 -->
    <div class="shrink-0 border-b border-zinc-800 px-3 py-2">
      <div class="flex items-baseline gap-2">
        <p class="min-w-0 flex-1 truncate text-sm font-medium text-zinc-100">
          {{ info?.tags.title || info?.filename || '—' }}
        </p>
        <button class="text-[11px] text-zinc-500 hover:text-zinc-300" @click="resetDraft">
          重置
        </button>
      </div>
      <p class="truncate font-mono text-[11px] text-zinc-600">{{ path }}</p>
      <p v-if="info" class="mt-1 flex flex-wrap gap-x-2 text-[11px] text-zinc-500">
        <span>{{ info.audio.container }}</span>
        <span v-if="info.audio.lossless" class="text-emerald-500/80">lossless</span>
        <span>{{ formatDuration(info.audio.duration_ms) }}</span>
        <span v-if="info.audio.bitrate_kbps">{{ info.audio.bitrate_kbps }} kbps</span>
        <span v-if="info.audio.sample_rate">{{ info.audio.sample_rate }} Hz</span>
        <span v-if="info.audio.bit_depth">{{ info.audio.bit_depth }} bit</span>
        <span>{{ formatBytes(info.size_bytes) }}</span>
      </p>
    </div>

    <!-- 正文 -->
    <div class="min-h-0 flex-1 space-y-3 overflow-auto p-3">
      <p v-if="tagsQuery.isPending.value" class="text-xs text-zinc-500">读取标签…</p>

      <div
        v-else-if="tagsQuery.error.value"
        class="rounded border border-rose-900/60 bg-rose-950/30 p-2 text-xs text-rose-300"
      >
        {{ tagsQuery.error.value instanceof Error ? tagsQuery.error.value.message : '读取失败' }}
      </div>

      <template v-else-if="tags">
        <!-- 试听：原始字节 + Range，后端不转码（docs/api.md §3.19） -->
        <AudioPlayer v-if="playable" :key="`player-${path}`" :src="streamUrl(path)" />
        <p v-else class="rounded border border-zinc-800 bg-zinc-900/40 p-2 text-[11px] text-zinc-600">
          .{{ info?.filename.split('.').pop() }} 浏览器无法试听（容器不支持），只能编辑标签。
        </p>

        <p
          v-if="!writable"
          class="rounded border border-amber-900/60 bg-amber-950/30 p-2 text-[11px] text-amber-300"
        >
          该文件不可写：{{ info?.capabilities.reason ?? '未知原因' }}
        </p>

        <CoverPicker
          v-model="coverRef"
          :current="info?.cover ?? null"
          :cache-key="cacheBust"
        />

        <TagForm :draft="draft" :tags="tags" :disabled="!writable" />

        <!-- 写入选项 -->
        <fieldset class="space-y-1 rounded-md border border-zinc-800 p-2">
          <legend class="px-1 text-[11px] text-zinc-500">写入选项</legend>
          <label class="flex items-center gap-1.5 text-[11px] text-zinc-400">
            <input v-model="sidecarLrc" type="checkbox" class="accent-sky-600" />
            在文件旁写同名 <code>.lrc</code>
          </label>
          <label class="flex items-center gap-1.5 text-[11px] text-zinc-400">
            <input v-model="sidecarCover" type="checkbox" class="accent-sky-600" />
            在文件旁写 <code>cover-&lt;专辑&gt;.jpg</code>
          </label>
          <label class="flex items-center gap-1.5 text-[11px] text-zinc-400">
            <input v-model="rename" type="checkbox" class="accent-sky-600" />
            按模板重命名文件（冲突时拒绝，不覆盖）
          </label>
          <input
            v-if="rename"
            v-model="renameTemplate"
            class="input h-7 font-mono text-[11px]"
            placeholder="${artist}/${album}/${tracknumber}. ${title}"
            spellcheck="false"
          />
          <p v-if="rename" class="text-[10px] text-zinc-600">
            变量：${title} ${artist} ${albumartist} ${album} ${genre} ${year} ${tracknumber}
            ${discnumber} ${filename} ${ext}
          </p>
        </fieldset>

        <!-- 歌词 -->
        <details class="rounded-md border border-zinc-800" open>
          <summary class="cursor-pointer px-2 py-1 text-[11px] text-zinc-400">
            歌词
            <span class="ml-1 text-zinc-600">
              {{ lyricStats.lines }} 行
              <template v-if="lyricStats.timed"> · 有时间轴</template>
            </span>
          </summary>
          <div class="space-y-1 p-2 pt-0">
            <textarea
              v-model="draft.lyrics"
              rows="8"
              class="input w-full resize-y font-mono text-[11px] leading-relaxed"
              placeholder="[00:00.00] 歌词…（留空并保存 = 清空文件里的歌词）"
              spellcheck="false"
            />
            <p v-if="!lyricStats.timed && lyricStats.chars > 0" class="text-[10px] text-amber-500/90">
              没有 <code>[mm:ss.xx]</code> 时间轴，写入后部分播放器不会滚动显示。
            </p>
          </div>
        </details>

        <LookupPanel
          :path="path"
          :filename="info?.filename ?? ''"
          :tags="tags"
          @apply="onApplyCandidate"
          @use-cover="onUseCover"
          @use-lyric="onUseLyric"
        />

        <ul v-if="info?.warnings?.length" class="space-y-0.5">
          <li v-for="(w, i) in info.warnings ?? []" :key="i" class="text-[11px] text-amber-500/90">
            ⚠ {{ w }}
          </li>
        </ul>
      </template>
    </div>

    <!-- 底部：预览 / 写入 -->
    <div class="shrink-0 space-y-1.5 border-t border-zinc-800 bg-zinc-900/40 p-2">
      <p v-if="errorText" class="text-[11px] text-rose-400">{{ errorText }}</p>
      <p v-if="actionNotice" class="text-[11px] text-emerald-400">{{ actionNotice }}</p>

      <div
        v-if="lastPreview"
        class="max-h-32 space-y-1 overflow-auto rounded border border-zinc-800 bg-zinc-900/60 p-2 text-[11px]"
      >
        <p class="text-zinc-500">
          预览（未落盘）{{ lastPreview.renamed_to ? ` · 将重命名为 ${lastPreview.renamed_to}` : '' }}
        </p>
        <p v-if="lastPreview.written?.length" class="text-sky-300">
          + {{ lastPreview.written.join(', ') }}
        </p>
        <p v-if="lastPreview.cleared?.length" class="text-rose-300">
          − {{ lastPreview.cleared.join(', ') }}
        </p>
        <p v-if="lastPreview.unchanged?.length" class="text-zinc-600">
          = {{ lastPreview.unchanged.join(', ') }}
        </p>
        <p v-if="lastPreview.sidecar_written?.length" class="text-zinc-400">
          旁挂：{{ lastPreview.sidecar_written.join(', ') }}
        </p>
        <p v-for="(w, i) in lastPreview.warnings ?? []" :key="i" class="text-amber-500/90">
          ⚠ {{ w }}
        </p>
      </div>

      <div class="flex items-center gap-1.5">
        <span class="text-[11px] text-zinc-500">
          {{ changedFields ? `${changedFields} 个字段改动` : '无字段改动' }}
        </span>
        <button
          class="btn ml-auto h-7"
          :disabled="!hasChanges || write.isPending.value || !writable"
          @click="preview"
        >
          预览
        </button>
        <button
          class="btn btn-primary h-7"
          :disabled="!canWrite || write.isPending.value || !writable"
          :title="canWrite ? '写入到文件' : '先预览当前这份改动'"
          @click="commit"
        >
          {{ write.isPending.value ? '写入中…' : '写入' }}
        </button>
      </div>
    </div>
  </div>
</template>
