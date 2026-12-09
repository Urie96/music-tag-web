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
import { baseName, formatBytes, formatDuration } from '@/lib/format'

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
const rename = ref(false)
const renameTemplate = ref('${artist}/${album}/${tracknumber}. ${title}')
const cacheBust = ref(String(Date.now()))
/** 最近一次 dry_run 预览结果，与它对应的请求指纹 */
const lastPreview = ref<TagsWriteResult | null>(null)
const previewKey = ref<string | null>(null)

/* ---- 改动预览：面板里同时有「当前值」和「草稿」，diff 自己算，不必让后端返回 ---- */

/** 「（空）」比空白更能说明「这里会被清空」 */
function shown(value: string): string {
  return value.trim() === '' ? '（空）' : value
}

/** 歌词只给行数 + 首行摘要，别整段铺出来 */
function summarizeLyrics(text: string): string {
  const lines = text
    .split('\n')
    .map((l) => l.trim())
    .filter(Boolean)
  if (!lines.length) return '（空）'
  const head = lines[0]!.length > 24 ? `${lines[0]!.slice(0, 24)}…` : lines[0]!
  return `${lines.length} 行 · ${head}`
}

export interface DiffRow {
  key: string
  label: string
  from: string
  to: string
}

const beforeDraft = computed(() => (tags.value ? draftFromTags(tags.value) : null))

const fieldDiff = computed<DiffRow[]>(() => {
  const before = beforeDraft.value
  if (!before) return []
  const rows: DiffRow[] = []
  for (const f of TAG_FIELDS) {
    const from = before[f.key]
    const to = draft.value[f.key]
    if (from === to) continue
    rows.push({ key: f.key, label: f.label, from: shown(from), to: shown(to) })
  }
  if (before.lyrics !== draft.value.lyrics) {
    rows.push({
      key: 'lyrics',
      label: '歌词',
      from: summarizeLyrics(before.lyrics),
      to: summarizeLyrics(draft.value.lyrics),
    })
  }
  return rows
})

/** 封面改动：keep 时返回 null；否则给「当前封面 → 新封面 / 移除」 */
const coverDiff = computed(() => {
  if (coverRef.value.kind === 'keep') return null
  const from = info.value?.cover?.thumb_url ?? null
  if (coverRef.value.kind === 'remove') return { from, to: null, label: '移除封面' }
  const to =
    coverRef.value.kind === 'url'
      ? coverRef.value.url
      : `/api/v1/covers/${encodeURIComponent(coverRef.value.id)}`
  return { from, to, label: '' }
})

/** 改名只有后端算得出来（模板变量要用「写入后的值」），预览过才有具体名字 */
const renameDiff = computed(() => {
  if (!rename.value) return null
  const target = lastPreview.value?.renamed_to
  return {
    from: info.value?.filename ?? '',
    to: target ? baseName(target) : null,
  }
})

// 读到标签（含写入后重新拉取）就重置草稿
watch(
  tags,
  (value) => {
    if (!value) return
    draft.value = draftFromTags(value)
    coverRef.value = { kind: 'keep' }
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
    rename: rename.value,
    dry_run: dryRun,
  }
}

const bodyKey = computed(() => JSON.stringify(buildBody(false)))

/** 必须针对「当前这份改动」预览过，才允许真正写入。
 * 无改动也允许：空 patch 写入仍然是有效操作 —— FLAC 会顺手规整 ID3v2 前缀/PADDING，
 * 同时把 record 状态推到「已刮削」。 */
const canWrite = computed(
  () => lastPreview.value !== null && previewKey.value === bodyKey.value,
)

/** 预览/写入按钮的提示语（无改动时点它们是有意义的行为，得说清楚） */
const previewHint = computed(() =>
  hasChanges.value
    ? '校验当前这份改动（不落盘）'
    : '无改动也可预览：看容器会不会被规整（不落盘）',
)
const writeHint = computed(() => {
  if (!canWrite.value) return '先预览当前这份改动'
  return hasChanges.value
    ? '写入到文件'
    : '无字段改动，写入只重存标签（FLAC 顺带去掉非标准 ID3v2）并标记为已刮削'
})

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
  // 无改动的写入也有意义（重存标签 / 剥 FLAC 的 ID3v2 / 把状态推到已刮削），给个回馈
  const noop = !hasChanges.value
  write.mutate(buildBody(false), {
    onSuccess: (result) => {
      lastPreview.value = null
      previewKey.value = null
      if (result.renamed_to) emit('renamed', result.renamed_to)
      if (noop) {
        const extra = result.warnings.length ? `：${result.warnings.join('；')}` : ''
        flash(`无字段改动，已重存标签并标记为已刮削${extra}`)
      }
    },
  })
}

function resetDraft() {
  if (tags.value) draft.value = draftFromTags(tags.value)
  coverRef.value = { kind: 'keep' }
  rename.value = false
  lastPreview.value = null
}

const actionNotice = ref<string | null>(null)
let noticeTimer: ReturnType<typeof setTimeout> | undefined
// 一次操作可能连发好几条（点候选行 = 填字段 + 封面 + 歌词，歌词还是异步回来的），
// 短时间内的消息拼起来，否则后一条会把前一条盖掉，用户不知道到底做了什么。
let mergedNotice = ''
let mergedAt = 0
function flash(text: string) {
  const now = Date.now()
  mergedNotice = mergedNotice && now - mergedAt < 2000 ? `${mergedNotice}；${text}` : text
  mergedAt = now
  actionNotice.value = mergedNotice
  clearTimeout(noticeTimer)
  noticeTimer = setTimeout(() => {
    actionNotice.value = null
    mergedNotice = ''
  }, 5000)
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
    <div class="shrink-0 border-b border-line px-4 py-3">
      <div class="flex items-baseline gap-2">
        <p class="min-w-0 flex-1 truncate text-base font-medium text-ink">
          {{ info?.tags.title || info?.filename || '—' }}
        </p>
        <button class="text-xs text-ink-muted hover:text-ink" @click="resetDraft">
          重置
        </button>
      </div>
      <p class="truncate font-mono text-xs text-ink-faint">{{ path }}</p>
      <p v-if="info" class="mt-1 flex flex-wrap gap-x-2 text-xs text-ink-muted">
        <span>{{ info.audio.container }}</span>
        <span v-if="info.audio.lossless" class="text-ok">lossless</span>
        <span>{{ formatDuration(info.audio.duration_ms) }}</span>
        <span v-if="info.audio.bitrate_kbps">{{ info.audio.bitrate_kbps }} kbps</span>
        <span v-if="info.audio.sample_rate">{{ info.audio.sample_rate }} Hz</span>
        <span v-if="info.audio.bit_depth">{{ info.audio.bit_depth }} bit</span>
        <span>{{ formatBytes(info.size_bytes) }}</span>
      </p>
    </div>

    <!-- 正文 -->
    <div class="min-h-0 flex-1 space-y-4 overflow-auto p-4">
      <p v-if="tagsQuery.isPending.value" class="text-xs text-ink-muted">读取标签…</p>

      <div
        v-else-if="tagsQuery.error.value"
        class="rounded border border-danger/30 bg-danger-soft p-2 text-xs text-danger"
      >
        {{ tagsQuery.error.value instanceof Error ? tagsQuery.error.value.message : '读取失败' }}
      </div>

      <template v-else-if="tags">
        <!-- 试听：原始字节 + Range，后端不转码（docs/api.md §3.19）；
             把草稿里的歌词一起丢进去，方便对轴 -->
        <AudioPlayer
          v-if="playable"
          :key="`player-${path}`"
          :src="streamUrl(path)"
          :lyrics="draft.lyrics"
        />
        <p v-else class="rounded border border-line bg-surface p-2 text-xs text-ink-faint">
          .{{ info?.filename.split('.').pop() }} 浏览器无法试听（容器不支持），只能编辑标签。
        </p>

        <p
          v-if="!writable"
          class="rounded border border-warn/30 bg-warn-soft p-2 text-xs text-warn"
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
        <fieldset class="space-y-1.5 rounded-lg border border-line p-3">
          <legend class="px-1 text-xs text-ink-muted">写入选项</legend>
          <label class="flex items-center gap-1.5 text-xs text-ink-muted">
            <input v-model="rename" type="checkbox" class="accent-primary" />
            按模板重命名文件（冲突时拒绝，不覆盖）
          </label>
          <input
            v-if="rename"
            v-model="renameTemplate"
            class="input font-mono text-xs"
            placeholder="${artist}/${album}/${tracknumber}. ${title}"
            spellcheck="false"
          />
          <p v-if="rename" class="text-xs text-ink-faint">
            变量：${title} ${artist} ${albumartist} ${album} ${genre} ${year} ${tracknumber}
            ${discnumber} ${filename} ${ext}
          </p>
        </fieldset>

        <!-- 歌词 -->
        <details class="rounded-lg border border-line" open>
          <summary class="cursor-pointer px-3 py-2 text-xs text-ink-muted">
            歌词
            <span class="ml-1 text-ink-faint">
              {{ lyricStats.lines }} 行
              <template v-if="lyricStats.timed"> · 有时间轴</template>
            </span>
          </summary>
          <div class="space-y-1.5 p-3 pt-0">
            <textarea
              id="tag-lyrics"
              v-model="draft.lyrics"
              rows="14"
              class="textarea resize-y font-mono text-xs leading-relaxed"
              placeholder="[00:00.00] 歌词…（留空并保存 = 清空文件里的歌词）"
              spellcheck="false"
            />
            <p v-if="!lyricStats.timed && lyricStats.chars > 0" class="text-xs text-warn">
              没有 <code>[mm:ss.xx]</code> 时间轴，写入后部分播放器不会滚动显示。
            </p>
          </div>
        </details>

        <LookupPanel
          :path="path"
          :filename="info?.filename ?? ''"
          :tags="tags"
          :duration-ms="info?.audio.duration_ms ?? undefined"
          @apply="onApplyCandidate"
          @use-cover="onUseCover"
          @use-lyric="onUseLyric"
        />

        <ul v-if="info?.warnings?.length" class="space-y-0.5">
          <li v-for="(w, i) in info.warnings ?? []" :key="i" class="flex items-start gap-1.5 text-xs text-warn">
            <svg viewBox="0 0 24 24" class="mt-0.5 h-3.5 w-3.5 shrink-0" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true">
              <path d="M12 9v4M12 17h.01M10.3 3.9L2.4 18a1.6 1.6 0 001.4 2.4h16.4A1.6 1.6 0 0021.6 18L13.7 3.9a1.6 1.6 0 00-2.8 0z" />
            </svg>
            {{ w }}
          </li>
        </ul>
      </template>
    </div>

    <!-- 底部：预览 / 写入 -->
    <div class="shrink-0 space-y-2 border-t border-line bg-bg p-3">
      <p v-if="errorText" class="text-xs text-danger">{{ errorText }}</p>
      <p v-if="actionNotice" class="text-xs text-ok">{{ actionNotice }}</p>

      <!-- 改动预览：逐字段「旧值 → 新值」，点过「预览」再补上后端校验过的改名结果 -->
      <div
        v-if="hasChanges || lastPreview"
        data-test="diff-preview"
        class="max-h-48 space-y-1 overflow-auto rounded-lg border border-line bg-surface p-3 text-xs"
      >
        <p class="text-ink-muted">
          {{ lastPreview ? '预览（未落盘，后端已校验）' : '将写入的改动' }}
        </p>

        <p v-if="!fieldDiff.length && !coverDiff && !renameDiff" class="text-ink-faint">
          无字段改动 · 写入会重存标签（FLAC 顺带规整 ID3v2/PADDING）并标记为已刮削
        </p>

        <div v-for="row in fieldDiff" :key="row.key" class="flex items-baseline gap-1.5">
          <span class="w-16 shrink-0 text-ink-muted">{{ row.label }}</span>
          <span class="min-w-0 flex-1 truncate text-ink-faint" :title="row.from">{{ row.from }}</span>
          <span class="shrink-0 text-ink-faint">→</span>
          <span class="min-w-0 flex-1 truncate text-primary" :title="row.to">{{ row.to }}</span>
        </div>

        <div v-if="coverDiff" class="flex items-center gap-1.5">
          <span class="w-16 shrink-0 text-ink-muted">封面</span>
          <img
            v-if="coverDiff.from"
            :src="coverDiff.from"
            alt=""
            class="h-8 w-8 shrink-0 rounded border border-line object-cover"
          />
          <span v-else class="h-8 w-8 shrink-0 rounded border border-dashed border-line" />
          <span class="shrink-0 text-ink-faint">→</span>
          <span v-if="coverDiff.label" class="text-danger">{{ coverDiff.label }}</span>
          <img
            v-else-if="coverDiff.to"
            :src="coverDiff.to"
            alt=""
            class="h-8 w-8 shrink-0 rounded border border-line object-cover"
            referrerpolicy="no-referrer"
          />
          <span v-else class="h-8 w-8 shrink-0 rounded border border-dashed border-line" />
        </div>

        <div v-if="renameDiff" class="flex items-baseline gap-1.5">
          <span class="w-16 shrink-0 text-ink-muted">文件名</span>
          <span class="min-w-0 flex-1 truncate text-ink-faint">{{ renameDiff.from }}</span>
          <span class="shrink-0 text-ink-faint">→</span>
          <span v-if="renameDiff.to" class="min-w-0 flex-1 truncate text-primary">
            {{ renameDiff.to }}
          </span>
          <span v-else class="text-ink-muted">按模板重命名（点「预览」看结果）</span>
        </div>

        <p v-for="(w, i) in lastPreview?.warnings ?? []" :key="i" class="text-warn">{{ w }}</p>
      </div>

      <div class="flex items-center gap-1.5">
        <span class="text-xs text-ink-muted">
          {{ changedFields ? `${changedFields} 个字段改动` : '无字段改动' }}
        </span>
        <button
          class="btn ml-auto"
          :disabled="write.isPending.value || !writable"
          :title="previewHint"
          @click="preview"
        >
          预览
        </button>
        <button
          class="btn btn-primary"
          :disabled="!canWrite || write.isPending.value || !writable"
          :title="writeHint"
          @click="commit"
        >
          {{ write.isPending.value ? '写入中…' : '写入' }}
        </button>
      </div>
    </div>
  </div>
</template>
