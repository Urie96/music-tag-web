<script setup lang="ts">
import { computed, ref } from 'vue'
import { useVirtualizer } from '@tanstack/vue-virtual'

import RecordBadge from '@/components/RecordBadge.vue'
import { coverUrl } from '@/api/endpoints'
import type { FileEntry } from '@/api/types'
import { formatBytes, formatDateTime } from '@/lib/format'

const props = defineProps<{
  entries: FileEntry[]
  /** 正在右侧编辑的文件 */
  active: string | null
  /** 多选的路径集合（批量/作业/整理的对象） */
  selectedPaths: string[]
  /** 显示内嵌封面缩略图（大目录会触发 N 次 /cover 请求，默认关） */
  showCover?: boolean
}>()

const emit = defineEmits<{
  select: [entry: FileEntry]
  openDir: [path: string]
  toggle: [entry: FileEntry, shift: boolean]
  toggleAll: []
}>()

const scrollRef = ref<HTMLDivElement | null>(null)
/** 与模板里的行高保持一致（44px = 14px 正文 + 舒适点击区） */
const ROW_HEIGHT = 44

const virtualizer = useVirtualizer(
  computed(() => ({
    count: props.entries.length,
    getScrollElement: () => scrollRef.value,
    estimateSize: () => ROW_HEIGHT,
    overscan: 16,
    getItemKey: (index: number) => props.entries[index]?.path ?? index,
  })),
)

const virtualItems = computed(() => virtualizer.value.getVirtualItems())
const totalSize = computed(() => virtualizer.value.getTotalSize())

/** 没有封面 / 404 的路径记下来，避免一直显示破图 */
const coverFailed = ref<Set<string>>(new Set())
function onCoverError(path: string) {
  coverFailed.value = new Set(coverFailed.value).add(path)
}

const selectedSet = computed(() => new Set(props.selectedPaths))
const allSelected = computed(
  () => props.entries.length > 0 && props.entries.every((e) => selectedSet.value.has(e.path)),
)

function activate(entry: FileEntry) {
  if (entry.kind === 'dir') emit('openDir', entry.path)
  else emit('select', entry)
}

function rowClass(entry: FileEntry) {
  const editable = entry.supported || entry.kind === 'dir'
  if (props.active === entry.path)
    return [
      'bg-primary-soft text-ink font-medium shadow-[inset_2px_0_0_var(--color-primary)]',
      editable ? '' : 'opacity-60',
    ]
  if (selectedSet.value.has(entry.path))
    return ['bg-sunken text-ink', editable ? '' : 'opacity-60']
  return [
    'text-ink hover:bg-sunken/70',
    editable ? '' : 'opacity-45',
  ]
}
</script>

<template>
  <div class="flex h-full min-h-0 flex-col">
    <div
      class="flex h-9 shrink-0 items-center gap-3 border-b border-line px-3 text-2xs font-medium text-ink-muted"
    >
      <input
        type="checkbox"
        class="h-4 w-4 shrink-0 accent-primary"
        :checked="allSelected"
        title="全选本页"
        aria-label="全选本页"
        @change="emit('toggleAll')"
      />
      <span class="min-w-0 max-w-[32rem] flex-1">名称</span>
      <span class="ml-auto w-24 text-right">大小</span>
      <span class="w-36 text-right">修改时间</span>
      <span class="w-20 text-right">状态</span>
    </div>

    <div ref="scrollRef" class="min-h-0 flex-1 overflow-auto">
      <div v-if="entries.length === 0" class="flex flex-col items-center gap-2 py-16">
        <svg
          viewBox="0 0 24 24"
          class="h-8 w-8 text-line-strong"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
          aria-hidden="true"
        >
          <path d="M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v9a2 2 0 01-2 2H5a2 2 0 01-2-2z" />
        </svg>
        <p class="text-sm text-ink-faint">此目录没有可显示的文件</p>
      </div>

      <div v-else :style="{ height: `${totalSize}px`, position: 'relative' }">
        <div
          v-for="item in virtualItems"
          :key="String(item.key)"
          :style="{
            position: 'absolute',
            top: '0',
            left: '0',
            width: '100%',
            height: `${item.size}px`,
            transform: `translateY(${item.start}px)`,
          }"
        >
          <div
            class="flex h-full items-center gap-3 border-b border-line/60 px-3 text-sm select-none transition-colors duration-100"
            :class="rowClass(entries[item.index]!)"
            :title="
              entries[item.index]!.supported || entries[item.index]!.kind === 'dir'
                ? entries[item.index]!.path
                : '不支持的格式，只能查看不能修改'
            "
            @click="
              ($event as MouseEvent).shiftKey
                ? emit('toggle', entries[item.index]!, true)
                : activate(entries[item.index]!)
            "
          >
            <input
              type="checkbox"
              class="h-4 w-4 shrink-0 accent-primary"
              :checked="selectedSet.has(entries[item.index]!.path)"
              :aria-label="`选择 ${entries[item.index]!.name}`"
              title="选中（Shift 连选）"
              @click.stop="emit('toggle', entries[item.index]!, ($event as MouseEvent).shiftKey)"
            />

            <img
              v-if="
                showCover &&
                entries[item.index]!.kind === 'file' &&
                !coverFailed.has(entries[item.index]!.path)
              "
              :src="coverUrl(entries[item.index]!.path, 'thumb')"
              alt=""
              class="h-8 w-8 shrink-0 rounded-md border border-line object-cover"
              loading="lazy"
              @error="onCoverError(entries[item.index]!.path)"
            />
            <svg
              v-else-if="entries[item.index]!.kind === 'dir'"
              viewBox="0 0 24 24"
              class="h-5 w-5 shrink-0 text-primary/80"
              fill="none"
              stroke="currentColor"
              stroke-width="1.6"
              aria-hidden="true"
            >
              <path d="M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v9a2 2 0 01-2 2H5a2 2 0 01-2-2z" />
            </svg>
            <svg
              v-else
              viewBox="0 0 24 24"
              class="h-5 w-5 shrink-0 text-ink-faint"
              fill="none"
              stroke="currentColor"
              stroke-width="1.6"
              aria-hidden="true"
            >
              <path d="M13 3H6a1 1 0 00-1 1v16a1 1 0 001 1h12a1 1 0 001-1V9z" />
              <path d="M13 3v6h6" />
            </svg>

            <span class="min-w-0 max-w-[32rem] flex-1 truncate">
              {{ entries[item.index]!.name }}
              <span
                v-if="entries[item.index]!.has_sidecar_lrc"
                class="chip ml-1 bg-sunken text-ink-faint"
                title="同目录存在同名 .lrc"
                >lrc</span
              >
            </span>

            <span class="ml-auto w-24 shrink-0 text-right text-2xs tabular-nums text-ink-faint">
              {{
                entries[item.index]!.kind === 'dir'
                  ? '—'
                  : formatBytes(entries[item.index]!.size_bytes)
              }}
            </span>
            <span class="w-36 shrink-0 text-right text-2xs tabular-nums text-ink-faint">
              {{ formatDateTime(entries[item.index]!.mtime) }}
            </span>
            <span class="flex w-20 shrink-0 justify-end">
              <RecordBadge :record="entries[item.index]!.record" />
            </span>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
