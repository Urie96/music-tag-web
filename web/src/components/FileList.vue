<script setup lang="ts">
import { computed, ref } from 'vue'
import { useVirtualizer } from '@tanstack/vue-virtual'

import RecordBadge from '@/components/RecordBadge.vue'
import { coverUrl } from '@/api/endpoints'
import type { FileEntry } from '@/api/types'
import { formatBytes, formatDateTime, relativeDir } from '@/lib/format'
import { STATE_FILTERS, type StateFilter } from '@/lib/fileFilter'

export type SortField = 'name' | 'mtime' | 'size'

const props = defineProps<{
  entries: FileEntry[]
  /** 正在右侧编辑的文件 */
  active: string | null
  /** 多选的路径集合（批量/作业/整理的对象） */
  selectedPaths: string[]
  /** 当前排序：点表头列名切换，方向箭头也在列名后面 */
  sort?: SortField
  order?: 'asc' | 'desc'
  /** 刮削状态筛选（表头「状态」列里） */
  stateFilter?: StateFilter
  /** 显示内嵌封面缩略图（大目录会触发 N 次 /cover 请求，默认关） */
  showCover?: boolean
  /** 空列表时的提示文案（默认「此目录没有可显示的文件」，被筛选掏空时换成别的） */
  emptyHint?: string
  /** 平铺模式：在文件名前带上相对目录，否则同名文件分不清在哪 */
  showPath?: boolean
  /** 平铺的根（`showPath` 时用来算相对目录） */
  rootPath?: string
}>()

const emit = defineEmits<{
  select: [entry: FileEntry]
  openDir: [path: string]
  toggle: [entry: FileEntry, shift: boolean]
  toggleAll: []
  'sort-change': [payload: { sort: SortField; order: 'asc' | 'desc' }]
  'update:stateFilter': [value: StateFilter]
}>()

/** 点列名：同一列切升降序，换列则从升序开始 */
function toggleSort(field: SortField) {
  const same = props.sort === field
  emit('sort-change', {
    sort: field,
    order: same && props.order === 'asc' ? 'desc' : 'asc',
  })
}

/** 平铺模式下文件名所在的相对目录（不含文件名）；空串表示就在根上 */
function relDir(entry: FileEntry) {
  return relativeDir(entry.path, props.rootPath ?? '')
}

/** 当前列的方向箭头：未激活的列不显示 */
function arrow(field: SortField) {
  if (props.sort !== field) return ''
  return props.order === 'desc' ? '↓' : '↑'
}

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
      <span class="min-w-0 max-w-[32rem] flex-1">
        <button
          class="inline-flex items-center gap-0.5 rounded px-1 py-0.5 transition-colors duration-100 hover:bg-sunken hover:text-ink"
          :title="sort === 'name' && order === 'asc' ? '按名称降序' : '按名称升序'"
          @click="toggleSort('name')"
        >名称<span v-if="arrow('name')" class="text-[10px] leading-none">{{ arrow('name') }}</span></button>
      </span>
      <button
        class="ml-auto inline-flex w-24 shrink-0 items-center justify-end gap-0.5 rounded px-1 py-0.5 transition-colors duration-100 hover:bg-sunken hover:text-ink"
        :title="sort === 'size' && order === 'asc' ? '按大小降序' : '按大小升序'"
        @click="toggleSort('size')"
      >大小<span v-if="arrow('size')" class="text-[10px] leading-none">{{ arrow('size') }}</span></button>
      <button
        class="inline-flex w-36 shrink-0 items-center justify-end gap-0.5 rounded px-1 py-0.5 transition-colors duration-100 hover:bg-sunken hover:text-ink"
        :title="sort === 'mtime' && order === 'asc' ? '按修改时间降序' : '按修改时间升序'"
        @click="toggleSort('mtime')"
      >修改时间<span v-if="arrow('mtime')" class="text-[10px] leading-none">{{ arrow('mtime') }}</span></button>
      <span class="flex w-24 shrink-0 items-center justify-end gap-1">
        <span class="shrink-0">状态</span>
        <select
          :value="stateFilter ?? ''"
          class="input h-6 w-full min-w-0 px-1 py-0 text-2xs font-normal"
          :class="stateFilter ? 'border-primary text-primary' : ''"
          title="按刮削状态筛选（纯前端过滤）"
          aria-label="按刮削状态筛选"
          @change="
            emit('update:stateFilter', ($event.target as HTMLSelectElement).value as StateFilter)
          "
        >
          <option value="">全部</option>
          <option v-for="f in STATE_FILTERS" :key="f.value" :value="f.value">{{ f.label }}</option>
        </select>
      </span>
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
        <p class="text-sm text-ink-faint">{{ emptyHint ?? '此目录没有可显示的文件' }}</p>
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
              <span v-if="showPath && relDir(entries[item.index]!)" class="text-ink-faint"
                >{{ relDir(entries[item.index]!) }}/</span
              >{{ entries[item.index]!.name }}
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
            <span class="flex w-24 shrink-0 justify-end">
              <RecordBadge :record="entries[item.index]!.record" />
            </span>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
