<script setup lang="ts">
import { computed, nextTick, reactive, ref, watch } from 'vue'

import Modal from '@/components/Modal.vue'
import CoverPicker from '@/components/CoverPicker.vue'
import { deleteCover } from '@/api/endpoints'
import { useBatchWrite, useMeta } from '@/queries'
import { ApiError } from '@/api/client'
import type {
  BatchItemResult,
  BatchWriteRequest,
  BatchWriteSyncResult,
  CoverRef,
  Job,
  TagPatch,
} from '@/api/types'
import { RELEASE_TYPES, splitMulti, TAG_FIELDS } from '@/lib/tagFields'

const props = defineProps<{ paths: string[] }>()
const emit = defineEmits<{ createdJob: [job: Job]; done: [] }>()

const open = defineModel<boolean>('open', { required: true })

type Mode = 'keep' | 'set' | 'clear'
type FieldKey = (typeof TAG_FIELDS)[number]['key'] | 'lyrics'

const modes = reactive<Record<string, Mode>>({})
const values = reactive<Record<string, string>>({})

function resetAll() {
  for (const f of TAG_FIELDS) {
    modes[f.key] = 'keep'
    values[f.key] = ''
  }
  modes.lyrics = 'keep'
  values.lyrics = ''
  coverRef.value = { kind: 'keep' }
  sidecarLrc.value = false
  sidecarCover.value = false
  rename.value = false
  recursive.value = false
  onError.value = 'continue'
  preview.value = null
  previewKey.value = null
  jobCreated.value = null
}

const coverRef = ref<CoverRef>({ kind: 'keep' })
const sidecarLrc = ref(false)
const sidecarCover = ref(false)
const rename = ref(false)
const renameTemplate = ref('${artist}/${album}/${tracknumber}. ${title}')
const recursive = ref(false)
const onError = ref<'continue' | 'abort'>('continue')

const meta = useMeta()
const syncMax = computed(() => meta.data.value?.limits.sync_batch_max ?? 100)
const batch = useBatchWrite()

watch(open, (isOpen) => {
  if (isOpen) {
    resetAll()
    return
  }
  // 关闭时丢弃未写盘的暂存封面
  if (coverRef.value.kind === 'upload') void deleteCover(coverRef.value.id).catch(() => {})
})

/** 统计要改几个字段——全「不改」时不允许提交 */
const ALL_KEYS: FieldKey[] = [...TAG_FIELDS.map((f) => f.key), 'lyrics']
const activeFields = computed(() => ALL_KEYS.filter((k) => modes[k] !== 'keep'))

function buildPatch(): TagPatch {
  // 动态键赋值，最后统一 cast：TagPatch 的每个字段类型不同，逐字段分支已在下面写清
  const patch: Record<string, unknown> = {}
  for (const field of TAG_FIELDS) {
    const mode = modes[field.key]
    if (!mode || mode === 'keep') continue
    const raw = values[field.key] ?? ''

    switch (field.kind) {
      case 'multi':
        patch[field.key] = mode === 'clear' ? [] : splitMulti(raw)
        break
      case 'pair':
        // 数字对清空只认 null（docs/api.md D27）
        patch[field.key] = mode === 'clear' ? null : raw.trim()
        break
      case 'select':
        patch[field.key] = mode === 'clear' ? '' : (raw as never)
        break
      default:
        patch[field.key] = mode === 'clear' ? '' : raw
    }
  }
  if (modes.lyrics && modes.lyrics !== 'keep') {
    patch.lyrics = modes.lyrics === 'clear' ? '' : values.lyrics
  }
  return patch as TagPatch
}

function buildBody(dryRun: boolean): BatchWriteRequest {
  const patch = buildPatch()
  const filename = renameTemplate.value.trim()
  if (rename.value && filename) patch.filename = filename
  return {
    paths: props.paths,
    patch,
    cover: coverRef.value,
    sidecar: { lrc: sidecarLrc.value, cover: sidecarCover.value },
    rename: rename.value,
    dry_run: dryRun,
    on_error: onError.value,
    recursive: recursive.value,
  }
}

const bodyKey = computed(() => JSON.stringify(buildBody(false)))
const preview = ref<BatchWriteSyncResult | null>(null)
const previewKey = ref<string | null>(null)
const jobCreated = ref<Job | null>(null)
const previewRef = ref<HTMLElement | null>(null)

/** 预览结果在滚动区底部，出结果后滚过去，否则用户以为没反应 */
function revealPreview() {
  void nextTick(() => previewRef.value?.scrollIntoView({ block: 'nearest', behavior: 'smooth' }))
}

const canPreview = computed(() => activeFields.value.length > 0 || coverRef.value.kind !== 'keep' || sidecarLrc.value || sidecarCover.value || rename.value)

const tooManyForSync = computed(() => props.paths.length > syncMax.value)

/** 预览必须是同步的，才能逐条列出结果（> sync_batch_max 只能直接转作业） */
function runPreview() {
  preview.value = null
  previewKey.value = null
  batch.mutate(
    { body: buildBody(true), async: tooManyForSync.value ? 'auto' : 'never' },
    {
      onSuccess: (res) => {
        if (isJob(res)) {
          jobCreated.value = res.job
          emit('createdJob', res.job)
          return
        }
        preview.value = res
        previewKey.value = bodyKey.value
        revealPreview()
      },
    },
  )
}

function runApply() {
  // 超过同步阈值时后端自动转作业（async=auto）
  batch.mutate(
    { body: buildBody(false), async: 'auto' },
    {
      onSuccess: (res) => {
        if (isJob(res)) {
          jobCreated.value = res.job
          emit('createdJob', res.job)
          return
        }
        preview.value = res
        previewKey.value = null
        emit('done')
      },
    },
  )
}

function isJob(res: BatchWriteSyncResult | { job: Job }): res is { job: Job } {
  return 'job' in res
}

const canApply = computed(() => {
  if (tooManyForSync.value) return canPreview.value
  return preview.value !== null && previewKey.value === bodyKey.value
})

const statusStyle: Record<string, string> = {
  ok: 'text-emerald-400',
  failed: 'text-rose-400',
  conflict: 'text-amber-400',
}

function itemStatus(item: BatchItemResult): string {
  return item.ok ? 'ok' : 'failed'
}

const errorText = computed(() => {
  const err = batch.error.value
  if (!err) return null
  if (err instanceof ApiError) return `${err.code}: ${err.message}`
  return (err as Error).message
})
</script>

<template>
  <Modal
    v-model:open="open"
    title="批量写标签"
    :description="`${paths.length} 个路径（目录会按需展开）`"
  >
    <div class="space-y-3">
      <p class="rounded border border-zinc-800 bg-zinc-900/60 p-2 text-[11px] text-zinc-500">
        每个字段都要显式选择：<span class="text-zinc-300">不改</span> / 设为某个值 /
        <span class="text-rose-300">清空</span>。默认全部「不改」，只写你动过的那几个字段。
      </p>

      <div class="grid grid-cols-[4.5rem_5.5rem_1fr] items-center gap-x-2 gap-y-1">
        <template
          v-for="field in [...TAG_FIELDS, { key: 'lyrics', label: '歌词', kind: 'lyrics', placeholder: '' }]"
          :key="field.key"
        >
          <span class="text-right text-[11px] text-zinc-500">{{ field.label }}</span>
          <select v-model="modes[field.key]" class="input h-7 py-0 text-[11px]">
            <option value="keep">不改</option>
            <option value="set">设为</option>
            <option value="clear">清空</option>
          </select>
          <textarea
            v-if="field.kind === 'lyrics'"
            v-model="values[field.key]"
            rows="2"
            class="input resize-y font-mono text-[11px]"
            :disabled="modes[field.key] !== 'set'"
            placeholder="设为时的歌词文本"
            spellcheck="false"
          />
          <select
            v-else-if="field.kind === 'select'"
            v-model="values[field.key]"
            class="input h-7 py-0 text-[11px]"
            :disabled="modes[field.key] !== 'set'"
          >
            <option value="">（空）</option>
            <option v-for="opt in RELEASE_TYPES" :key="opt" :value="opt">{{ opt }}</option>
          </select>
          <input
            v-else
            v-model="values[field.key]"
            class="input h-7 text-[11px]"
            :disabled="modes[field.key] !== 'set'"
            :placeholder="('placeholder' in field ? field.placeholder : '') ?? ''"
            spellcheck="false"
          />
        </template>
      </div>

      <div class="space-y-1.5 rounded border border-zinc-800 p-2">
        <CoverPicker v-model="coverRef" :current="null" />
      </div>

      <fieldset class="space-y-1 rounded border border-zinc-800 p-2">
        <legend class="px-1 text-[11px] text-zinc-500">选项</legend>
        <label class="flex items-center gap-1.5 text-[11px] text-zinc-400">
          <input v-model="recursive" type="checkbox" class="accent-sky-600" />
          paths 里的目录递归展开
        </label>
        <label class="flex items-center gap-1.5 text-[11px] text-zinc-400">
          <input v-model="sidecarLrc" type="checkbox" class="accent-sky-600" />
          写同名 <code>.lrc</code>
        </label>
        <label class="flex items-center gap-1.5 text-[11px] text-zinc-400">
          <input v-model="sidecarCover" type="checkbox" class="accent-sky-600" />
          写 <code>cover-&lt;专辑&gt;</code> 图片
        </label>
        <label class="flex items-center gap-1.5 text-[11px] text-zinc-400">
          <input v-model="rename" type="checkbox" class="accent-sky-600" />
          按模板重命名（冲突拒绝，不覆盖）
        </label>
        <input
          v-if="rename"
          v-model="renameTemplate"
          class="input h-7 font-mono text-[11px]"
          spellcheck="false"
        />
        <div class="flex items-center gap-3 pt-1 text-[11px] text-zinc-400">
          <span>出错时</span>
          <label class="flex items-center gap-1">
            <input v-model="onError" type="radio" value="continue" class="accent-sky-600" /> 继续
          </label>
          <label class="flex items-center gap-1">
            <input v-model="onError" type="radio" value="abort" class="accent-sky-600" /> 中止
          </label>
        </div>
      </fieldset>

      <p v-if="errorText" class="text-[11px] text-rose-400">{{ errorText }}</p>

      <div
        v-if="jobCreated"
        class="rounded border border-sky-900/60 bg-sky-950/30 p-2 text-[11px] text-sky-300"
      >
        已转为作业 <code>{{ jobCreated.id }}</code
        >（{{ jobCreated.progress.total }} 个文件），进度去「作业」页看。
      </div>

      <!-- 预览结果 -->
      <div v-if="preview" ref="previewRef" class="space-y-1">
        <p class="text-[11px] text-zinc-500">
          预览（未落盘）：{{ preview.ok }} 成功 / {{ preview.failed }} 失败
        </p>
        <ul class="max-h-48 overflow-auto rounded border border-zinc-800">
          <li
            v-for="item in preview.results"
            :key="item.path"
            class="flex items-start gap-2 border-b border-zinc-800/60 px-2 py-1 text-[11px] last:border-0"
          >
            <span class="shrink-0" :class="statusStyle[itemStatus(item)]">
              {{ item.ok ? '✓' : '✗' }}
            </span>
            <span class="min-w-0 flex-1 truncate font-mono text-zinc-400">{{ item.path }}</span>
            <span v-if="item.renamed_to" class="shrink-0 text-zinc-500">
              → {{ item.renamed_to }}
            </span>
            <span v-if="item.error" class="shrink-0 text-rose-400">{{ item.error.code }}</span>
          </li>
        </ul>
      </div>
    </div>

    <template #footer>
      <div class="flex items-center gap-1.5">
        <span class="text-[11px] text-zinc-500">
          {{ activeFields.length }} 个字段 + {{ coverRef.kind !== 'keep' ? '封面' : '封面不改' }}
        </span>
        <button
          class="btn ml-auto h-7"
          :disabled="!canPreview || batch.isPending.value"
          @click="runPreview"
        >
          预览
        </button>
        <button
          class="btn btn-primary h-7"
          :disabled="!canApply || batch.isPending.value"
          :title="canApply ? '' : tooManyForSync ? '先预览' : '先预览当前这份改动'"
          @click="runApply"
        >
          {{ batch.isPending.value ? '处理中…' : tooManyForSync ? '提交作业' : '执行' }}
        </button>
      </div>
    </template>
  </Modal>
</template>
