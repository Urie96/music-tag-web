<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'

import FileList from '@/components/FileList.vue'
import DirTree from '@/components/DirTree.vue'
import EditPanel from '@/components/EditPanel.vue'
import BatchDialog from '@/components/BatchDialog.vue'
import AutotagDialog from '@/components/AutotagDialog.vue'
import TidyDialog from '@/components/TidyDialog.vue'
import Modal from '@/components/Modal.vue'
import { useDirList, useMeta } from '@/queries'
import { ApiError } from '@/api/client'
import type { FileEntry } from '@/api/types'
import { breadcrumbs, formatBytes, normalizePath, parentPath } from '@/lib/format'
import {
  STATE_FILTERS,
  filterByRecordState,
  stateFilterLabel,
  type StateFilter,
} from '@/lib/fileFilter'

const route = useRoute()
const router = useRouter()
const meta = useMeta()

const rootLabel = computed(() => meta.data.value?.root_label ?? '曲库')

/** 目录放在 query 里（/?path=/music/x），刷新/分享都能还原 */
const path = computed(() => normalizePath(String(route.query.path ?? '/')))

const pathInput = ref(path.value)
watch(path, (p) => {
  pathInput.value = p
  q.value = ''
  selected.value = null
  selectedPaths.value = []
  anchorPath.value = null
})

/* ---- 未保存改动保护：切文件/切目录前确认 ---- */
const pendingEdit = ref(false)
const guardOpen = ref(false)
let pendingAction: (() => void) | null = null

function guard(action: () => void) {
  if (!pendingEdit.value) {
    action()
    return
  }
  pendingAction = action
  guardOpen.value = true
}

function discardAndContinue() {
  guardOpen.value = false
  const action = pendingAction
  pendingAction = null
  action?.()
}

function keepEditing() {
  guardOpen.value = false
  pendingAction = null
}

/** 关标签页/刷新时也让浏览器拦一下 */
function onBeforeUnload(event: BeforeUnloadEvent) {
  if (!pendingEdit.value) return
  event.preventDefault()
  event.returnValue = ''
}
onMounted(() => window.addEventListener('beforeunload', onBeforeUnload))
onUnmounted(() => window.removeEventListener('beforeunload', onBeforeUnload))

function go(target: string) {
  const next = normalizePath(target)
  if (next === path.value) return
  guard(() => router.push({ name: 'browse', query: { ...route.query, path: next } }))
}

/* ---- 列表参数 ---- */
const sort = ref<'name' | 'mtime' | 'size'>('name')
const order = ref<'asc' | 'desc'>('asc')
const includeUnsupported = ref(false)
const showCover = ref(false)
/** 按刮削状态筛（纯前端：record 已随 fs/list 返回） */
const stateFilter = ref<StateFilter>('')
const q = ref('')
const qDebounced = ref('')
let debounceTimer: ReturnType<typeof setTimeout> | undefined
watch(q, (value) => {
  clearTimeout(debounceTimer)
  debounceTimer = setTimeout(() => {
    qDebounced.value = value
  }, 250)
})

const listingQuery = computed(() => ({
  path: path.value,
  sort: sort.value,
  order: order.value,
  q: qDebounced.value || undefined,
  include_unsupported: includeUnsupported.value,
}))

const { data, isFetching, error, refetch } = useDirList(listingQuery)

const allEntries = computed(() => data.value?.entries ?? [])
const entries = computed(() => filterByRecordState(allEntries.value, stateFilter.value))
const summary = computed(() => data.value?.summary)
const crumbs = computed(() => breadcrumbs(path.value, rootLabel.value))

const selected = ref<FileEntry | null>(null)

/** 多选（批量写标签 / 刮削 / 整理的对象），与「右栏正在编辑的文件」是两件事 */
const selectedPaths = ref<string[]>([])
const anchorPath = ref<string | null>(null)

function selectEntry(entry: FileEntry) {
  if (entry.path === selected.value?.path) return
  guard(() => {
    selected.value = entry
  })
}

function toggleEntry(entry: FileEntry, shift: boolean) {
  const current = selectedPaths.value
  if (shift && anchorPath.value) {
    const from = entries.value.findIndex((e) => e.path === anchorPath.value)
    const to = entries.value.findIndex((e) => e.path === entry.path)
    if (from >= 0 && to >= 0) {
      const [lo, hi] = from <= to ? [from, to] : [to, from]
      const range = entries.value.slice(lo, hi + 1).map((e) => e.path)
      selectedPaths.value = Array.from(new Set([...current, ...range]))
      return
    }
  }
  selectedPaths.value = current.includes(entry.path)
    ? current.filter((p) => p !== entry.path)
    : [...current, entry.path]
  anchorPath.value = entry.path
}

function toggleAll() {
  const all = entries.value.map((e) => e.path)
  selectedPaths.value = selectedPaths.value.length === all.length ? [] : all
  anchorPath.value = null
}

/* ---- 批量/作业/整理 ---- */
const batchOpen = ref(false)
const autotagOpen = ref(false)
const tidyOpen = ref(false)

/** 没有多选时，批量操作以「当前目录」为对象 */
const targets = computed(() =>
  selectedPaths.value.length ? selectedPaths.value : [path.value],
)

function onJobCreated(job: { id: string }) {
  batchOpen.value = false
  autotagOpen.value = false
  void router.push({ name: 'jobs', query: { id: job.id } })
}

function afterBulk() {
  selectedPaths.value = []
  // 文件可能被移动/重命名，右栏不能再指着旧路径
  selected.value = null
  toast.value = '批量操作完成，列表已刷新'
  setTimeout(() => (toast.value = null), 5000)
}

/** 重命名后文件可能落到别的目录：跳到它的父目录并清掉选中 */
const toast = ref<string | null>(null)
function onRenamed(newPath: string) {
  selected.value = null
  toast.value = `已重命名为 ${newPath}`
  go(parentPath(newPath))
  setTimeout(() => (toast.value = null), 6000)
}

const errorInfo = computed(() => {
  const err = error.value
  if (!err) return null
  if (err instanceof ApiError) return { code: err.code, message: err.message }
  return { code: 'UNKNOWN', message: (err as Error).message }
})

const fileCount = computed(() => entries.value.filter((e) => e.kind === 'file').length)
const dirCount = computed(() => entries.value.filter((e) => e.kind === 'dir').length)
/** 筛选前的文件数，状态栏用来说明「筛掉了多少」 */
const totalFileCount = computed(() => allEntries.value.filter((e) => e.kind === 'file').length)
const filtered = computed(() => Boolean(stateFilter.value))
</script>

<template>
  <div class="flex h-full min-h-0">
    <!-- 左：目录树 + 路径输入 -->
    <aside class="hidden w-60 shrink-0 flex-col border-r border-line bg-bg lg:flex">
      <div class="border-b border-line p-3">
        <form @submit.prevent="go(pathInput)">
          <input
            v-model="pathInput"
            class="input h-9 font-mono text-2xs"
            placeholder="/music/周杰伦"
            aria-label="跳转到目录"
            spellcheck="false"
          />
        </form>
      </div>
      <div class="min-h-0 flex-1 overflow-auto p-2">
        <DirTree :path="'/' as string" :label="rootLabel" :current-path="path" @navigate="go" />
      </div>
    </aside>

    <!-- 中：文件列表 -->
    <section class="flex min-w-0 flex-1 flex-col bg-surface">
      <!-- 面包屑 + 工具栏（一行，次要项收进 ⋯） -->
      <div class="flex h-12 shrink-0 items-center gap-3 border-b border-line px-4">
        <nav class="hidden min-w-0 items-center gap-0.5 text-sm sm:flex" aria-label="面包屑">
          <template v-for="(crumb, i) in crumbs" :key="crumb.path">
            <svg
              v-if="i > 0"
              viewBox="0 0 16 16"
              class="h-3.5 w-3.5 shrink-0 text-line-strong"
              fill="none"
              stroke="currentColor"
              stroke-width="1.6"
              aria-hidden="true"
            >
              <path d="M6 4l4 4-4 4" />
            </svg>
            <button
              class="truncate rounded px-1.5 py-1 transition-colors duration-100 hover:bg-sunken"
              :class="i === crumbs.length - 1 ? 'font-medium text-ink' : 'text-ink-muted hover:text-ink'"
              :aria-current="i === crumbs.length - 1 ? 'page' : undefined"
              @click="go(crumb.path)"
            >
              {{ crumb.name }}
            </button>
          </template>
        </nav>

        <div class="ml-auto flex shrink-0 items-center gap-2">
          <div class="relative">
            <svg
              viewBox="0 0 24 24"
              class="pointer-events-none absolute top-1/2 left-2.5 h-4 w-4 -translate-y-1/2 text-ink-faint"
              fill="none"
              stroke="currentColor"
              stroke-width="1.8"
              aria-hidden="true"
            >
              <circle cx="11" cy="11" r="7" />
              <path d="M20 20l-4.5-4.5" />
            </svg>
            <input
              v-model="q"
              class="input h-9 w-52 pr-3 pl-8 text-sm"
              placeholder="筛选文件名"
              aria-label="筛选文件名"
              spellcheck="false"
            />
          </div>

          <select
            v-model="stateFilter"
            class="input hidden h-9 w-auto text-xs md:block"
            :class="filtered ? 'border-primary text-primary' : ''"
            title="按最近一次刮削结果筛列表（纯前端过滤）"
            aria-label="按刮削状态筛选"
          >
            <option value="">全部状态</option>
            <option v-for="f in STATE_FILTERS" :key="f.value" :value="f.value">{{ f.label }}</option>
          </select>

          <select
            v-model="sort"
            class="input hidden h-9 w-auto text-xs xl:block"
            aria-label="排序字段"
          >
            <option value="name">名称</option>
            <option value="mtime">时间</option>
            <option value="size">大小</option>
          </select>

          <button
            class="btn hidden h-9 w-9 px-0 xl:inline-flex"
            :title="order === 'asc' ? '升序' : '降序'"
            :aria-label="order === 'asc' ? '当前升序，点击改为降序' : '当前降序，点击改为升序'"
            @click="order = order === 'asc' ? 'desc' : 'asc'"
          >
            <svg
              viewBox="0 0 16 16"
              class="h-4 w-4"
              fill="none"
              stroke="currentColor"
              stroke-width="1.6"
              aria-hidden="true"
            >
              <path v-if="order === 'asc'" d="M8 13V3M4 7l4-4 4 4" />
              <path v-else d="M8 3v10M4 9l4 4 4-4" />
            </svg>
          </button>

          <details class="relative">
            <summary
              class="btn h-9 w-9 list-none px-0 [&::-webkit-details-marker]:hidden"
              title="显示选项与刷新"
              aria-label="显示选项与刷新"
            >
              <svg
                viewBox="0 0 16 16"
                class="h-4 w-4"
                fill="currentColor"
                aria-hidden="true"
              >
                <circle cx="3.5" cy="8" r="1.3" />
                <circle cx="8" cy="8" r="1.3" />
                <circle cx="12.5" cy="8" r="1.3" />
              </svg>
            </summary>

            <div
              class="absolute right-0 z-20 mt-1.5 w-60 rounded-xl border border-line bg-surface p-2 shadow-lg"
            >
              <label
                class="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-xs text-ink hover:bg-sunken"
                title="显示 wma/tta/图片等不支持的文件"
              >
                <input v-model="includeUnsupported" type="checkbox" class="h-4 w-4 accent-primary" />
                显示不支持的格式
              </label>
              <label
                class="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-xs text-ink hover:bg-sunken"
                title="显示内嵌封面缩略图；每个文件一次 /cover 请求，大目录会慢"
              >
                <input v-model="showCover" type="checkbox" class="h-4 w-4 accent-primary" />
                显示封面缩略图
              </label>
              <div class="my-1 h-px bg-line"></div>
              <button class="btn btn-sm w-full justify-start" :disabled="isFetching" @click="refetch()">
                {{ isFetching ? '加载中…' : '刷新列表' }}
              </button>
            </div>
          </details>

          <span class="mx-0.5 h-6 w-px bg-line" aria-hidden="true"></span>

          <button class="btn" title="对当前目录（或多选）批量刮削" @click="autotagOpen = true">
            刮削
          </button>
          <button class="btn" title="按标签整理当前目录（或多选）" @click="tidyOpen = true">
            整理
          </button>
        </div>
      </div>

      <!-- 错误 -->
      <div
        v-if="errorInfo"
        class="flex items-center gap-2 border-b border-danger/30 bg-danger-soft px-4 py-2.5 text-xs"
      >
        <span class="chip bg-surface font-mono text-danger">{{ errorInfo.code }}</span>
        <span class="text-danger">{{ errorInfo.message }}</span>
      </div>

      <!-- 截断提示 -->
      <div
        v-if="data?.truncated"
        class="border-b border-warn/30 bg-warn-soft px-4 py-2 text-2xs text-warn"
      >
        该目录条目超过 5000，已截断显示，请用筛选或直接输入子路径。
      </div>

      <!-- 多选工具条 -->
      <div
        v-if="selectedPaths.length"
        class="flex h-10 shrink-0 items-center gap-2 border-b border-primary/30 bg-primary-soft px-4 text-xs"
      >
        <span class="chip bg-surface font-semibold text-primary">已选 {{ selectedPaths.length }} 项</span>
        <button class="btn btn-sm" @click="batchOpen = true">批量写标签</button>
        <button class="btn btn-sm" @click="autotagOpen = true">批量刮削</button>
        <button class="btn btn-sm" @click="tidyOpen = true">整理</button>
        <button class="btn btn-sm btn-ghost ml-auto" @click="selectedPaths = []">清空选择</button>
      </div>

      <FileList
        :entries="entries"
        :active="selected?.path ?? null"
        :selected-paths="selectedPaths"
        :show-cover="showCover"
        :empty-hint="filtered ? `没有「${stateFilterLabel(stateFilter)}」的文件` : undefined"
        @select="selectEntry"
        @open-dir="go"
        @toggle="toggleEntry"
        @toggle-all="toggleAll"
      />

      <!-- 状态栏 -->
      <div
        class="flex h-8 shrink-0 items-center gap-3 border-t border-line bg-bg px-4 text-2xs text-ink-muted"
      >
        <span>{{ dirCount }} 个目录 / {{ fileCount }} 个文件</span>
        <span v-if="filtered" class="flex items-center gap-1 text-primary">
          只看「{{ stateFilterLabel(stateFilter) }}」· {{ totalFileCount - fileCount }} 个被筛掉
          <button
            class="rounded px-1 underline decoration-dotted hover:bg-primary-soft"
            title="清除刮削状态筛选"
            @click="stateFilter = ''"
          >
            清除
          </button>
        </span>
        <span v-if="summary">合计 {{ formatBytes(summary.bytes) }}</span>
        <span v-if="isFetching" class="text-primary">加载中…</span>
        <span v-if="toast" class="truncate text-ok">{{ toast }}</span>
        <span v-if="data" class="ml-auto font-mono text-ink-faint">{{ data.path }}</span>
      </div>
    </section>

    <!-- 右：编辑面板 -->
    <aside class="flex w-[22rem] shrink-0 flex-col border-l border-line bg-bg min-[1360px]:w-[34rem] min-[1600px]:w-[40rem] min-[1920px]:w-[44rem]">
      <div
        v-if="!selected"
        class="flex h-full flex-col items-center justify-center gap-3 p-8 text-center"
      >
        <svg
          viewBox="0 0 24 24"
          class="h-10 w-10 text-line-strong"
          fill="none"
          stroke="currentColor"
          stroke-width="1.4"
          aria-hidden="true"
        >
          <path d="M9 18V6l10-2v12" />
          <circle cx="6.5" cy="18" r="2.5" />
          <circle cx="16.5" cy="16" r="2.5" />
        </svg>
        <div>
          <p class="text-sm font-medium text-ink">未选择文件</p>
          <p class="mt-1 text-xs text-ink-muted">
            从左侧列表选一个文件，这里会显示标签、封面、歌词与试听。
          </p>
        </div>
      </div>
      <div v-else-if="!selected.supported" class="space-y-2 p-5 text-sm">
        <p class="font-medium text-danger">不支持的格式：.{{ selected.ext }}</p>
        <p class="text-xs leading-relaxed text-ink-muted">
          后端读不了也写不了这类容器（wma/tta 等，见 docs/api.md §7.2）。
        </p>
      </div>
      <EditPanel
        v-else
        :key="selected.path"
        :path="selected.path"
        @renamed="onRenamed"
        @pending-change="pendingEdit = $event"
      />
    </aside>

    <Modal
      v-model:open="guardOpen"
      title="还有未保存的改动"
      description="切换会丢弃当前文件的编辑"
    >
      <p class="text-xs leading-relaxed text-ink-muted">
        右侧表单里的改动还没写入磁盘。继续会丢掉这些编辑；也可以先回去点「预览 / 写入」。
      </p>
      <template #footer>
        <div class="flex justify-end gap-2">
          <button class="btn btn-sm" @click="keepEditing">继续编辑</button>
          <button class="btn btn-sm btn-danger" @click="discardAndContinue">放弃改动并继续</button>
        </div>
      </template>
    </Modal>

    <BatchDialog
      v-model:open="batchOpen"
      :paths="targets"
      @done="afterBulk"
      @created-job="onJobCreated"
    />
    <AutotagDialog v-model:open="autotagOpen" :paths="targets" @created-job="onJobCreated" />
    <TidyDialog
      v-model:open="tidyOpen"
      :paths="targets"
      :default-root="path"
      @done="afterBulk"
    />
  </div>
</template>
