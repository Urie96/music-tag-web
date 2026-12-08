<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'

import { useCancelJob, useJob, useJobs } from '@/queries'
import { ApiError } from '@/api/client'
import { subscribeJob } from '@/api/sse'
import type { JobItem, JobItemState, JobKind, JobProgress, JobState } from '@/api/types'
import { formatDateTime, formatRelative } from '@/lib/format'

const route = useRoute()
const router = useRouter()

const jobId = computed(() => (route.query.id as string | undefined) || null)

const kind = ref<JobKind | ''>('')
const state = ref<JobState | ''>('')
const page = ref(1)
const PAGE_SIZE = 20

const list = useJobs(
  computed(() => ({
    kind: kind.value || undefined,
    state: state.value || undefined,
    page: page.value,
    page_size: PAGE_SIZE,
  })),
)

const itemsState = ref<JobItemState | ''>('')
const itemsPage = ref(1)

const detail = useJob(
  () => jobId.value,
  computed(() => ({
    items_page: itemsPage.value,
    items_page_size: 50,
    items_state: itemsState.value || undefined,
  })),
)

const cancel = useCancelJob()

/* ---- SSE：只在作业还在跑时订阅，done 之后必须断开（否则会反复重连拿快照） ---- */
const liveProgress = ref<JobProgress | null>(null)
const liveItems = ref<JobItem[]>([])
const streamError = ref<string | null>(null)
let unsubscribe: (() => void) | null = null

function stopStream() {
  unsubscribe?.()
  unsubscribe = null
}

function startStream(id: string) {
  stopStream()
  streamError.value = null
  unsubscribe = subscribeJob(id, {
    onProgress: (p) => {
      liveProgress.value = p
    },
    onItem: (item) => {
      liveItems.value = [item, ...liveItems.value].slice(0, 200)
    },
    onDone: () => {
      stopStream()
      void detail.refetch()
      void list.refetch()
    },
    onError: () => {
      streamError.value = 'SSE 连接中断，正在自动重连…'
    },
  })
}

watch(
  () => detail.data.value,
  (job) => {
    if (!job) {
      stopStream()
      return
    }
    if (job.state === 'queued' || job.state === 'running') {
      if (!unsubscribe) {
        liveProgress.value = job.progress
        startStream(job.id)
      }
    } else {
      stopStream()
    }
  },
  { immediate: true },
)

watch(jobId, () => {
  liveItems.value = []
  liveProgress.value = null
  itemsPage.value = 1
  itemsState.value = ''
  stopStream()
})

onUnmounted(stopStream)

/* ---- 展示 ---- */
const jobs = computed(() => list.data.value?.items ?? [])
const total = computed(() => list.data.value?.total ?? 0)
const pages = computed(() => Math.max(1, Math.ceil(total.value / PAGE_SIZE)))

const job = computed(() => detail.data.value ?? null)
const items = computed(() => job.value?.items?.items ?? [])
const itemsTotal = computed(() => job.value?.items?.total ?? 0)
const itemsPages = computed(() => Math.max(1, Math.ceil(itemsTotal.value / 50)))

const progress = computed(() => liveProgress.value ?? job.value?.progress ?? null)

const stateStyle: Record<string, string> = {
  queued: 'bg-zinc-800 text-zinc-400',
  running: 'bg-sky-500/10 text-sky-400',
  done: 'bg-emerald-500/10 text-emerald-400',
  failed: 'bg-rose-500/10 text-rose-400',
  canceled: 'bg-amber-500/10 text-amber-400',
}

const itemStateStyle: Record<string, string> = {
  ok: 'text-emerald-400',
  failed: 'text-rose-400',
  skipped: 'text-amber-400',
  canceled: 'text-zinc-500',
}

const kindLabel: Record<string, string> = {
  autotag: '自动刮削',
  batch_tags: '批量写标签',
  tidy: '整理',
}

function openJob(id: string) {
  void router.push({ name: 'jobs', query: { id } })
}

function closeJob() {
  void router.push({ name: 'jobs' })
}

const errorText = computed(() => {
  const err = list.error.value ?? detail.error.value ?? cancel.error.value
  if (!err) return null
  if (err instanceof ApiError) return `${err.code}: ${err.message}`
  return (err as Error).message
})
</script>

<template>
  <div class="flex h-full min-h-0">
    <!-- 作业列表 -->
    <section class="flex min-w-0 flex-1 flex-col">
      <div class="flex h-9 shrink-0 items-center gap-2 border-b border-zinc-800 px-3 text-[11px]">
        <select v-model="kind" class="btn h-7 py-0 text-[11px]" @change="page = 1">
          <option value="">全部类型</option>
          <option value="autotag">自动刮削</option>
          <option value="batch_tags">批量写标签</option>
          <option value="tidy">整理</option>
        </select>
        <select v-model="state" class="btn h-7 py-0 text-[11px]" @change="page = 1">
          <option value="">全部状态</option>
          <option value="running">运行中</option>
          <option value="queued">排队</option>
          <option value="done">完成</option>
          <option value="failed">失败</option>
          <option value="canceled">已取消</option>
        </select>
        <button class="btn h-7" :disabled="list.isFetching.value" @click="list.refetch()">刷新</button>
        <span class="ml-auto text-zinc-500">共 {{ total }} 个作业</span>
      </div>

      <p v-if="errorText" class="border-b border-rose-900/50 bg-rose-950/30 px-3 py-2 text-[11px] text-rose-300">
        {{ errorText }}
      </p>

      <div class="min-h-0 flex-1 overflow-auto">
        <p v-if="jobs.length === 0" class="p-6 text-xs text-zinc-600">还没有作业记录。</p>
        <button
          v-for="j in jobs"
          :key="j.id"
          class="flex w-full items-center gap-3 border-b border-zinc-800/60 px-3 py-2 text-left hover:bg-zinc-800/40"
          :class="jobId === j.id ? 'bg-sky-500/5' : ''"
          @click="openJob(j.id)"
        >
          <span class="chip shrink-0" :class="stateStyle[j.state]">{{ j.state }}</span>
          <span class="w-20 shrink-0 text-[11px] text-zinc-400">{{ kindLabel[j.kind] ?? j.kind }}</span>
          <span class="w-24 shrink-0 font-mono text-[10px] text-zinc-600">{{ j.id.slice(0, 10) }}</span>

          <span class="flex min-w-0 flex-1 items-center gap-2">
            <span class="h-1.5 min-w-16 flex-1 overflow-hidden rounded bg-zinc-800">
              <span
                class="block h-full rounded bg-sky-500 transition-[width]"
                :style="{
                  width: `${j.progress.total ? Math.round((j.progress.done / j.progress.total) * 100) : 0}%`,
                }"
              />
            </span>
            <span class="shrink-0 font-mono text-[10px] text-zinc-500">
              {{ j.progress.done }}/{{ j.progress.total }}
            </span>
          </span>

          <span class="w-16 shrink-0 text-right text-[11px] text-emerald-500/80">
            {{ j.progress.ok }} ok
          </span>
          <span class="w-16 shrink-0 text-right text-[11px]" :class="j.progress.failed ? 'text-rose-400' : 'text-zinc-600'">
            {{ j.progress.failed }} fail
          </span>
          <span class="w-14 shrink-0 text-right text-[11px] text-zinc-500">
            {{ j.progress.skipped }} skip
          </span>
          <span class="w-28 shrink-0 text-right text-[11px] text-zinc-500" :title="j.created_at">
            {{ formatRelative(j.created_at) }}
          </span>
        </button>
      </div>

      <div class="flex h-8 shrink-0 items-center gap-2 border-t border-zinc-800 px-3 text-[11px] text-zinc-500">
        <button class="btn h-6" :disabled="page <= 1" @click="page -= 1">上一页</button>
        <span>{{ page }} / {{ pages }}</span>
        <button class="btn h-6" :disabled="page >= pages" @click="page += 1">下一页</button>
      </div>
    </section>

    <!-- 作业详情 -->
    <aside class="flex w-[34rem] shrink-0 flex-col border-l border-zinc-800 bg-zinc-900/20 xl:w-[40rem]">
      <div v-if="!job" class="p-4 text-xs text-zinc-600">选一个作业看明细</div>

      <template v-else>
        <div class="shrink-0 border-b border-zinc-800 p-3">
          <div class="flex items-center gap-2">
            <span class="chip" :class="stateStyle[job.state]">{{ job.state }}</span>
            <span class="text-xs text-zinc-300">{{ kindLabel[job.kind] ?? job.kind }}</span>
            <span class="font-mono text-[10px] text-zinc-600">{{ job.id }}</span>
            <button class="btn ml-auto h-6 text-[11px]" @click="closeJob">关闭</button>
            <button
              v-if="job.state === 'queued' || job.state === 'running'"
              class="btn h-6 text-[11px] text-rose-300"
              :disabled="cancel.isPending.value"
              @click="cancel.mutate(job.id)"
            >
              取消
            </button>
          </div>

          <p v-if="job.error" class="mt-2 rounded border border-rose-900/60 bg-rose-950/30 p-1.5 text-[11px] text-rose-300">
            {{ job.error.code }}：{{ job.error.message }}
          </p>
          <p v-if="streamError" class="mt-1 text-[11px] text-amber-400">{{ streamError }}</p>

          <div v-if="progress" class="mt-2 space-y-1">
            <div class="flex items-center gap-2 text-[11px] text-zinc-400">
              <span class="h-2 flex-1 overflow-hidden rounded bg-zinc-800">
                <span
                  class="block h-full rounded bg-sky-500 transition-[width]"
                  :style="{
                    width: `${progress.total ? Math.round((progress.done / progress.total) * 100) : 0}%`,
                  }"
                />
              </span>
              <span class="font-mono">{{ progress.done }}/{{ progress.total }}</span>
            </div>
            <p class="flex gap-3 text-[11px]">
              <span class="text-emerald-400">ok {{ progress.ok }}</span>
              <span class="text-rose-400">failed {{ progress.failed }}</span>
              <span class="text-amber-400">skipped {{ progress.skipped }}</span>
              <span class="ml-auto text-zinc-600">
                {{ formatDateTime(job.started_at) }} → {{ job.finished_at ? formatDateTime(job.finished_at) : '…' }}
              </span>
            </p>
          </div>
        </div>

        <!-- 明细 -->
        <div class="flex h-8 shrink-0 items-center gap-2 border-b border-zinc-800 px-3 text-[11px]">
          <select v-model="itemsState" class="btn h-6 py-0 text-[11px]" @change="itemsPage = 1">
            <option value="">全部条目</option>
            <option value="ok">ok</option>
            <option value="failed">failed</option>
            <option value="skipped">skipped</option>
            <option value="canceled">canceled</option>
          </select>
          <span class="text-zinc-500">{{ itemsTotal }} 条</span>
          <button
            class="btn ml-auto h-6"
            :disabled="itemsPage <= 1"
            @click="itemsPage -= 1"
          >
            ‹
          </button>
          <span class="text-zinc-500">{{ itemsPage }}/{{ itemsPages }}</span>
          <button class="btn h-6" :disabled="itemsPage >= itemsPages" @click="itemsPage += 1">›</button>
        </div>

        <div class="min-h-0 flex-1 overflow-auto">
          <div v-if="liveItems.length" class="border-b border-zinc-800/60 px-3 py-1.5">
            <p class="mb-1 text-[10px] text-sky-400">实时（{{ liveItems.length }}）</p>
            <ul class="space-y-0.5">
              <li
                v-for="item in liveItems.slice(0, 20)"
                :key="`live-${item.path}`"
                class="flex items-center gap-1.5 text-[11px]"
              >
                <span :class="itemStateStyle[item.state]">{{ item.state }}</span>
                <span class="min-w-0 flex-1 truncate font-mono text-zinc-500">{{ item.path }}</span>
                <span v-if="item.matched?.title" class="max-w-40 truncate text-zinc-400">
                  {{ item.matched.title }}
                </span>
              </li>
            </ul>
          </div>

          <ul>
            <li
              v-for="item in items"
              :key="item.path"
              class="border-b border-zinc-800/40 px-3 py-1.5 text-[11px]"
            >
              <div class="flex items-center gap-2">
                <span class="w-14 shrink-0" :class="itemStateStyle[item.state]">{{ item.state }}</span>
                <span class="min-w-0 flex-1 truncate font-mono text-zinc-400">{{ item.path }}</span>
                <span v-if="item.source" class="chip shrink-0 bg-zinc-800 text-zinc-500">{{ item.source }}</span>
                <span
                  v-if="typeof item.score === 'number'"
                  class="chip shrink-0"
                  :class="item.score >= 5 ? 'bg-emerald-500/10 text-emerald-400' : 'bg-zinc-800 text-zinc-500'"
                  >{{ item.score }}</span
                >
              </div>
              <p v-if="item.matched || item.renamed_to || item.message" class="mt-0.5 pl-16 text-zinc-500">
                <span v-if="item.matched?.title">
                  → {{ item.matched.title }}
                  <template v-if="item.matched.artist?.length"> / {{ item.matched.artist.join(' & ') }}</template>
                  <template v-if="item.matched.album"> · {{ item.matched.album }}</template>
                </span>
                <span v-if="item.renamed_to" class="text-sky-400"> 重命名 → {{ item.renamed_to }}</span>
                <span v-if="item.message" class="text-amber-400"> {{ item.message }}</span>
              </p>
            </li>
          </ul>

          <p v-if="items.length === 0" class="p-4 text-xs text-zinc-600">
            {{ itemsState ? '该状态没有条目' : '还没有条目' }}
          </p>
        </div>
      </template>
    </aside>
  </div>
</template>
