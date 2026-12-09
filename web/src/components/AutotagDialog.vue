<script setup lang="ts">
import { computed, ref, watch } from 'vue'

import Modal from '@/components/Modal.vue'
import { useMeta, useStartAutotagJob } from '@/queries'
import { ApiError } from '@/api/client'
import type { AutotagJobRequest, Job } from '@/api/types'

const props = defineProps<{ paths: string[] }>()
const emit = defineEmits<{ createdJob: [job: Job] }>()

const open = defineModel<boolean>('open', { required: true })

const meta = useMeta()
const start = useStartAutotagJob()

const lookupSources = computed(() =>
  (meta.data.value?.sources ?? []).filter((s) => s.can_lookup && s.id !== 'smart'),
)

const sources = ref<string[]>([])
const recursive = ref(false)
const mode = ref<'strict' | 'loose'>('strict')
const onlyEmpty = ref(false)
const writeLyrics = ref(true)
const writeCover = ref(true)
const lrcFile = ref(false)
const coverFile = ref(false)
const rename = ref(false)
const renameTemplate = ref('${artist}/${album}/${tracknumber}. ${title}')
const onConflict = ref<'skip' | 'suffix' | 'fail'>('skip')

watch(open, (isOpen) => {
  if (!isOpen) return
  if (sources.value.length === 0) sources.value = lookupSources.value.map((s) => s.id)
})

watch(lookupSources, (list) => {
  if (sources.value.length === 0 && list.length) sources.value = list.map((s) => s.id)
})

function toggleSource(id: string) {
  sources.value = sources.value.includes(id)
    ? sources.value.filter((s) => s !== id)
    : [...sources.value, id]
}

const errorText = computed(() => {
  const err = start.error.value
  if (!err) return null
  if (err instanceof ApiError) return `${err.code}: ${err.message}`
  return (err as Error).message
})

function submit() {
  const body: AutotagJobRequest = {
    paths: props.paths,
    recursive: recursive.value,
    sources: sources.value,
    mode: mode.value,
    only_empty: onlyEmpty.value,
    write: {
      lyrics: writeLyrics.value,
      cover: writeCover.value,
      lrc_file: lrcFile.value,
      cover_file: coverFile.value,
    },
    rename: rename.value,
    rename_template: renameTemplate.value,
    on_conflict: onConflict.value,
  }
  start.mutate(body, {
    onSuccess: (res) => {
      emit('createdJob', res.job)
      open.value = false
    },
  })
}
</script>

<template>
  <Modal
    v-model:open="open"
    title="批量在线刮削"
    :description="`${paths.length} 个路径 · 始终异步，创建后可看 SSE 进度`"
  >
    <div class="space-y-4 text-sm">
      <p class="rounded border border-warn/30 bg-warn-soft p-2 leading-relaxed text-warn">
        没有标签的文件会用<b>文件名</b>当标题去搜，<code>strict</code> 也可能命中同名但无关的歌。
        结果一定要看作业明细；只想补空字段就勾「只填空字段」。
      </p>

      <div class="flex flex-wrap items-center gap-1">
        <span class="mr-1 text-ink-muted">音源</span>
        <button
          v-for="s in lookupSources"
          :key="s.id"
          class="chip border px-2 py-1"
          :class="
            sources.includes(s.id)
              ? 'border-primary bg-primary-soft text-primary'
              : 'border-line bg-surface text-ink-muted'
          "
          @click="toggleSource(s.id)"
        >
          {{ s.name }}
        </button>
      </div>

      <div class="flex flex-wrap items-center gap-3">
        <label class="flex items-center gap-1.5 text-ink-muted">
          匹配模式
          <select v-model="mode" class="btn btn-sm py-0 text-xs">
            <option value="strict">strict（标题须完全一致）</option>
            <option value="loose">loose（更宽松）</option>
          </select>
        </label>
        <label class="flex items-center gap-1.5 text-ink-muted">
          重命名冲突
          <select v-model="onConflict" class="btn btn-sm py-0 text-xs">
            <option value="skip">skip</option>
            <option value="suffix">suffix（加 (2)）</option>
            <option value="fail">fail</option>
          </select>
        </label>
      </div>

      <fieldset class="space-y-1 rounded border border-line p-2">
        <legend class="px-1 text-ink-muted">选项</legend>
        <label class="flex items-center gap-1.5 text-ink-muted">
          <input v-model="recursive" type="checkbox" class="accent-primary" />
          目录递归展开
        </label>
        <label class="flex items-center gap-1.5 text-ink-muted">
          <input v-model="onlyEmpty" type="checkbox" class="accent-primary" />
          只填空字段（不覆盖已有标签）
        </label>
        <label class="flex items-center gap-1.5 text-ink-muted">
          <input v-model="writeLyrics" type="checkbox" class="accent-primary" />
          写歌词到标签
        </label>
        <label class="flex items-center gap-1.5 text-ink-muted">
          <input v-model="writeCover" type="checkbox" class="accent-primary" />
          写封面
        </label>
        <label class="flex items-center gap-1.5 text-ink-muted">
          <input v-model="lrcFile" type="checkbox" class="accent-primary" />
          同时写 <code>.lrc</code> 文件
        </label>
        <label class="flex items-center gap-1.5 text-ink-muted">
          <input v-model="coverFile" type="checkbox" class="accent-primary" />
          同时写封面文件
        </label>
        <label class="flex items-center gap-1.5 text-ink-muted">
          <input v-model="rename" type="checkbox" class="accent-primary" />
          命中后按模板重命名
        </label>
        <template v-if="rename">
          <input v-model="renameTemplate" class="input font-mono text-xs" spellcheck="false" />
          <p class="text-xs text-ink-faint">
            变量：${title} ${artist} ${albumartist} ${album} ${genre} ${year} ${tracknumber}
            ${discnumber} ${filename} ${ext}
          </p>
        </template>
      </fieldset>

      <p v-if="errorText" class="text-danger">{{ errorText }}</p>
    </div>

    <template #footer>
      <div class="flex items-center gap-1.5">
        <span class="text-ink-muted text-xs">{{ sources.length }} 个音源</span>
        <button
          class="btn btn-primary btn-sm ml-auto"
          :disabled="start.isPending.value || sources.length === 0"
          @click="submit"
        >
          {{ start.isPending.value ? '创建中…' : '创建作业' }}
        </button>
      </div>
    </template>
  </Modal>
</template>
