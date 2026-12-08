<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'

import Modal from '@/components/Modal.vue'
import { useTidy } from '@/queries'
import { ApiError } from '@/api/client'
import type { TidyGroupField, TidyMove, TidyRequest } from '@/api/types'

const props = defineProps<{
  paths: string[]
  /** 目标根目录的默认值（一般填当前浏览的目录） */
  defaultRoot?: string
}>()

const emit = defineEmits<{ done: [] }>()

const open = defineModel<boolean>('open', { required: true })

const GROUP_FIELDS: Array<{ value: TidyGroupField; label: string }> = [
  { value: 'albumartist', label: '专辑艺术家' },
  { value: 'artist', label: '艺术家' },
  { value: 'album', label: '专辑' },
  { value: 'release_type', label: '发行类型' },
  { value: 'genre', label: '风格' },
  { value: 'language', label: '语言' },
  { value: 'year', label: '年份' },
  { value: 'title', label: '标题' },
  { value: 'comment', label: '备注' },
]

const root = ref(props.defaultRoot ?? '/')
const levels = ref<Array<TidyGroupField | ''>>(['albumartist', 'album', ''])
const unknown = ref('未知')
const recursive = ref(false)
const onConflict = ref<'skip' | 'suffix' | 'fail'>('suffix')

const tidy = useTidy()

watch(open, (isOpen) => {
  if (!isOpen) return
  root.value = props.defaultRoot ?? '/'
  levels.value = ['albumartist', 'album', '']
  preview.value = null
  previewKey.value = null
  done.value = null
})

const groupBy = computed(() => levels.value.filter((v): v is TidyGroupField => v !== ''))

function buildBody(dryRun: boolean): TidyRequest {
  return {
    paths: props.paths,
    root: root.value,
    group_by: groupBy.value,
    unknown: unknown.value,
    recursive: recursive.value,
    dry_run: dryRun,
    on_conflict: onConflict.value,
  }
}

const bodyKey = computed(() => JSON.stringify(buildBody(false)))
const preview = ref<{ moves: TidyMove[]; created_dirs: string[] } | null>(null)
const previewKey = ref<string | null>(null)
const done = ref<{ moved: number; created: string[] } | null>(null)
const previewRef = ref<HTMLElement | null>(null)

function revealPreview() {
  void nextTick(() => previewRef.value?.scrollIntoView({ block: 'nearest', behavior: 'smooth' }))
}

const canRun = computed(() => groupBy.value.length > 0 && root.value.trim() !== '')

function runPreview() {
  done.value = null
  tidy.mutate(buildBody(true), {
    onSuccess: (res) => {
      preview.value = { moves: res.moves, created_dirs: res.created_dirs }
      previewKey.value = bodyKey.value
      revealPreview()
    },
  })
}

function runApply() {
  tidy.mutate(buildBody(false), {
    onSuccess: (res) => {
      preview.value = { moves: res.moves, created_dirs: res.created_dirs }
      previewKey.value = null
      done.value = {
        moved: res.moves.filter((m) => m.status === 'ok').length,
        created: res.created_dirs,
      }
      emit('done')
    },
  })
}

const canApply = computed(() => preview.value !== null && previewKey.value === bodyKey.value)

const statusLabel: Record<string, string> = {
  ok: '将移动',
  conflict: '冲突',
  skipped: '跳过',
  rolled_back: '已回滚',
  failed: '失败',
}

const statusStyle: Record<string, string> = {
  ok: 'text-emerald-400',
  conflict: 'text-amber-400',
  skipped: 'text-zinc-500',
  rolled_back: 'text-rose-400',
  failed: 'text-rose-400',
}

const conflicts = computed(() => preview.value?.moves.filter((m) => m.status === 'conflict').length ?? 0)

const errorText = computed(() => {
  const err = tidy.error.value
  if (!err) return null
  if (err instanceof ApiError) return `${err.code}: ${err.message}`
  return (err as Error).message
})
</script>

<template>
  <Modal
    v-model:open="open"
    title="整理文件夹"
    :description="`${paths.length} 个路径 · 只移动不改名 · 先预览再执行`"
  >
    <div class="space-y-3 text-[11px]">
      <div class="grid grid-cols-[5rem_1fr] items-center gap-x-2 gap-y-1.5">
        <span class="text-right text-zinc-500">目标根目录</span>
        <input v-model="root" class="input h-7 font-mono text-[11px]" spellcheck="false" />

        <span class="text-right text-zinc-500">分组</span>
        <div class="flex items-center gap-1">
          <select v-for="(_, i) in levels" :key="i" v-model="levels[i]" class="btn h-7 py-0 text-[11px]">
            <option value="">（不使用）</option>
            <option v-for="f in GROUP_FIELDS" :key="f.value" :value="f.value">{{ f.label }}</option>
          </select>
        </div>

        <span class="text-right text-zinc-500">空值占位</span>
        <input v-model="unknown" class="input h-7 w-32 text-[11px]" spellcheck="false" />

        <span class="text-right text-zinc-500">冲突策略</span>
        <select v-model="onConflict" class="btn h-7 w-40 py-0 text-[11px]">
          <option value="suffix">suffix（加 (2)）</option>
          <option value="skip">skip（跳过）</option>
          <option value="fail">fail（整批回滚）</option>
        </select>
      </div>

      <label class="flex items-center gap-1.5 text-zinc-400">
        <input v-model="recursive" type="checkbox" class="accent-sky-600" />
        目录递归展开
      </label>

      <p class="rounded border border-amber-900/50 bg-amber-950/20 p-2 leading-relaxed text-amber-300/90">
        移动不可逆（同盘 rename 没有回收站）。预览里的 <code>from → to</code> 请逐条确认。
      </p>

      <p v-if="errorText" class="text-rose-400">{{ errorText }}</p>

      <div v-if="done" class="rounded border border-emerald-900/60 bg-emerald-950/20 p-2 text-emerald-300">
        已移动 {{ done.moved }} 个文件，新建 {{ done.created.length }} 个目录。
      </div>

      <div v-if="preview" ref="previewRef" class="space-y-1">
        <p class="text-zinc-500">
          预览：{{ preview.moves.length }} 条移动 ·
          {{ preview.created_dirs.length }} 个新目录
          <span v-if="conflicts" class="text-amber-400"> · {{ conflicts }} 处冲突</span>
        </p>
        <ul class="max-h-56 overflow-auto rounded border border-zinc-800">
          <li
            v-for="move in preview.moves"
            :key="`${move.from}->${move.to}`"
            class="border-b border-zinc-800/60 px-2 py-1 last:border-0"
          >
            <div class="flex items-center gap-1.5">
              <span class="chip shrink-0" :class="statusStyle[move.status]">
                {{ statusLabel[move.status] ?? move.status }}
              </span>
              <span class="min-w-0 flex-1 truncate font-mono text-zinc-400">{{ move.from }}</span>
            </div>
            <div class="truncate pl-1 font-mono text-zinc-600">→ {{ move.to }}</div>
          </li>
        </ul>
      </div>
    </div>

    <template #footer>
      <div class="flex items-center gap-1.5">
        <span class="text-[11px] text-zinc-500">{{ groupBy.length }} 级分组</span>
        <button class="btn ml-auto h-7" :disabled="!canRun || tidy.isPending.value" @click="runPreview">
          预览
        </button>
        <button
          class="btn btn-primary h-7"
          :disabled="!canApply || tidy.isPending.value"
          :title="canApply ? '' : '先预览这份设置'"
          @click="runApply"
        >
          {{ tidy.isPending.value ? '处理中…' : '执行移动' }}
        </button>
      </div>
    </template>
  </Modal>
</template>
