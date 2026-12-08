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

const entries = computed(() => data.value?.entries ?? [])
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
</script>

<template>
  <div class="flex h-full min-h-0">
    <!-- 左：目录树 + 路径输入 -->
    <aside class="flex w-64 shrink-0 flex-col border-r border-zinc-800 bg-zinc-900/20">
      <div class="border-b border-zinc-800 p-2">
        <form @submit.prevent="go(pathInput)">
          <input
            v-model="pathInput"
            class="input text-xs"
            placeholder="输入路径后回车，如 /music/周杰伦"
            spellcheck="false"
          />
        </form>
      </div>
      <div class="min-h-0 flex-1 overflow-auto p-1.5">
        <DirTree :path="'/' as string" :label="rootLabel" :current-path="path" @navigate="go" />
      </div>
    </aside>

    <!-- 中：文件列表 -->
    <section class="flex min-w-0 flex-1 flex-col">
      <!-- 面包屑 + 工具栏 -->
      <div class="flex h-9 shrink-0 items-center gap-2 border-b border-zinc-800 px-3">
        <nav class="flex min-w-0 items-center gap-1 text-xs">
          <template v-for="(crumb, i) in crumbs" :key="crumb.path">
            <span v-if="i > 0" class="text-zinc-700">/</span>
            <button
              class="truncate rounded px-1 py-0.5 hover:bg-zinc-800"
              :class="i === crumbs.length - 1 ? 'text-zinc-200' : 'text-zinc-400'"
              @click="go(crumb.path)"
            >
              {{ crumb.name }}
            </button>
          </template>
        </nav>

        <div class="ml-auto flex shrink-0 items-center gap-1.5">
          <input
            v-model="q"
            class="input h-7 w-40 text-xs"
            placeholder="筛选文件名"
            spellcheck="false"
          />
          <select v-model="sort" class="btn h-7 py-0 text-xs">
            <option value="name">名称</option>
            <option value="mtime">时间</option>
            <option value="size">大小</option>
          </select>
          <button class="btn h-7" :title="order === 'asc' ? '升序' : '降序'" @click="order = order === 'asc' ? 'desc' : 'asc'">
            {{ order === 'asc' ? '↑' : '↓' }}
          </button>
          <label class="flex items-center gap-1 text-[11px] text-zinc-500" title="显示 wma/tta/图片等不支持的文件">
            <input v-model="includeUnsupported" type="checkbox" class="accent-sky-600" />
            全部
          </label>
          <label
            class="flex items-center gap-1 text-[11px] text-zinc-500"
            title="显示内嵌封面缩略图；每个文件一次 /cover 请求，大目录会慢"
          >
            <input v-model="showCover" type="checkbox" class="accent-sky-600" />
            封面
          </label>
          <button class="btn h-7" :disabled="isFetching" @click="refetch()">刷新</button>
          <button class="btn h-7" title="对当前目录（或多选）批量刮削" @click="autotagOpen = true">
            刮削
          </button>
          <button class="btn h-7" title="按标签整理当前目录（或多选）" @click="tidyOpen = true">
            整理
          </button>
        </div>
      </div>

      <!-- 错误 -->
      <div v-if="errorInfo" class="border-b border-rose-900/50 bg-rose-950/30 px-3 py-2 text-xs">
        <span class="font-mono text-rose-400">{{ errorInfo.code }}</span>
        <span class="ml-2 text-rose-300">{{ errorInfo.message }}</span>
      </div>

      <!-- 截断提示 -->
      <div
        v-if="data?.truncated"
        class="border-b border-amber-900/50 bg-amber-950/30 px-3 py-1.5 text-[11px] text-amber-300"
      >
        该目录条目超过 5000，已截断显示，请用筛选或直接输入子路径。
      </div>

      <!-- 多选工具条 -->
      <div
        v-if="selectedPaths.length"
        class="flex h-8 shrink-0 items-center gap-2 border-b border-sky-900/50 bg-sky-950/30 px-3 text-[11px]"
      >
        <span class="text-sky-300">已选 {{ selectedPaths.length }} 项</span>
        <button class="btn h-6 text-[11px]" @click="batchOpen = true">批量写标签</button>
        <button class="btn h-6 text-[11px]" @click="autotagOpen = true">批量刮削</button>
        <button class="btn h-6 text-[11px]" @click="tidyOpen = true">整理</button>
        <button class="btn ml-auto h-6 text-[11px]" @click="selectedPaths = []">清空选择</button>
      </div>

      <FileList
        :entries="entries"
        :active="selected?.path ?? null"
        :selected-paths="selectedPaths"
        :show-cover="showCover"
        @select="selectEntry"
        @open-dir="go"
        @toggle="toggleEntry"
        @toggle-all="toggleAll"
      />

      <!-- 状态栏 -->
      <div
        class="flex h-7 shrink-0 items-center gap-3 border-t border-zinc-800 px-3 text-[11px] text-zinc-500"
      >
        <span>{{ dirCount }} 个目录 / {{ fileCount }} 个文件</span>
        <span v-if="summary">合计 {{ formatBytes(summary.bytes) }}</span>
        <span v-if="isFetching" class="text-sky-400">加载中…</span>
        <span v-if="toast" class="truncate text-emerald-400">{{ toast }}</span>
        <span v-if="data" class="ml-auto font-mono text-zinc-600">{{ data.path }}</span>
      </div>
    </section>

    <!-- 右：编辑面板 -->
    <aside
      class="flex w-[26rem] shrink-0 flex-col border-l border-zinc-800 bg-zinc-900/20 xl:w-[32rem]"
    >
      <div v-if="!selected" class="p-4 text-xs text-zinc-600">从列表里选一个文件开始编辑</div>
      <div
        v-else-if="!selected.supported"
        class="p-4 text-xs text-zinc-500"
      >
        <p class="text-rose-400">不支持的格式：.{{ selected.ext }}</p>
        <p class="mt-1">后端只读不了也写不了这类容器（wma/tta 等，见 docs/api.md §7.2）。</p>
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
      <p class="text-xs leading-relaxed text-zinc-400">
        右侧表单里的改动还没写入磁盘。继续会丢掉这些编辑；也可以先回去点「预览 / 写入」。
      </p>
      <template #footer>
        <div class="flex justify-end gap-1.5">
          <button class="btn h-7" @click="keepEditing">继续编辑</button>
          <button class="btn h-7 text-rose-300" @click="discardAndContinue">放弃改动并继续</button>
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
