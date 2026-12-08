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
const ROW_HEIGHT = 34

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
</script>

<template>
  <div class="flex h-full min-h-0 flex-col">
    <div
      class="flex h-8 shrink-0 items-center gap-2 border-b border-zinc-800 bg-zinc-900/40 px-2 text-[11px] text-zinc-500"
    >
      <input
        type="checkbox"
        class="accent-sky-600"
        :checked="allSelected"
        title="全选本页"
        @change="emit('toggleAll')"
      />
      <span class="min-w-0 flex-1 pl-1">名称</span>
      <span class="w-20 text-right">大小</span>
      <span class="w-32 text-right">修改时间</span>
      <span class="w-16 text-right">状态</span>
    </div>

    <div ref="scrollRef" class="min-h-0 flex-1 overflow-auto">
      <div v-if="entries.length === 0" class="p-8 text-center text-xs text-zinc-600">
        此目录没有可显示的文件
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
            class="flex h-full items-center gap-2 border-b border-zinc-900/60 px-2 text-[13px] select-none"
            :class="[
              active === entries[item.index]!.path
                ? 'bg-sky-500/10 text-sky-200'
                : selectedSet.has(entries[item.index]!.path)
                  ? 'bg-zinc-800/70 text-zinc-200'
                  : 'text-zinc-300 hover:bg-zinc-800/50',
              entries[item.index]!.supported || entries[item.index]!.kind === 'dir' ? '' : 'opacity-40',
            ]"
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
              class="shrink-0 accent-sky-600"
              :checked="selectedSet.has(entries[item.index]!.path)"
              :title="'选中（Shift 连选）'"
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
              class="h-6 w-6 shrink-0 rounded object-cover"
              loading="lazy"
              @error="onCoverError(entries[item.index]!.path)"
            />
            <svg
              v-else-if="entries[item.index]!.kind === 'dir'"
              viewBox="0 0 16 16"
              class="h-4 w-4 shrink-0 text-amber-500/80"
              fill="currentColor"
            >
              <path
                d="M1.5 3.5A1 1 0 012.5 2.5h3l1 1.5h6a1 1 0 011 1v7a1 1 0 01-1 1h-11a1 1 0 01-1-1z"
              />
            </svg>
            <svg v-else viewBox="0 0 16 16" class="h-4 w-4 shrink-0 text-zinc-500" fill="currentColor">
              <path d="M9 1.5H3.5a1 1 0 00-1 1v11a1 1 0 001 1h9a1 1 0 001-1V6zM9 2.8L12.2 6H9z" />
            </svg>

            <span class="min-w-0 flex-1 truncate">
              {{ entries[item.index]!.name }}
              <span
                v-if="entries[item.index]!.has_sidecar_lrc"
                class="ml-1 text-[10px] text-zinc-500"
                title="同目录存在同名 .lrc"
                >lrc</span
              >
            </span>

            <span class="w-20 shrink-0 text-right text-[11px] text-zinc-500">
              {{
                entries[item.index]!.kind === 'dir'
                  ? '—'
                  : formatBytes(entries[item.index]!.size_bytes)
              }}
            </span>
            <span class="w-32 shrink-0 text-right text-[11px] text-zinc-500">
              {{ formatDateTime(entries[item.index]!.mtime) }}
            </span>
            <span class="flex w-16 shrink-0 justify-end">
              <RecordBadge :record="entries[item.index]!.record" />
            </span>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
