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
  queued: 'bg-sunken text-ink-muted',
  running: 'bg-primary-soft text-primary',
  done: 'bg-ok-soft text-ok',
  failed: 'bg-danger-soft text-danger',
  canceled: 'bg-warn-soft text-warn',
}

const itemStateStyle: Record<string, string> = {
  ok: 'text-ok',
  failed: 'text-danger',
  skipped: 'text-warn',
  canceled: 'text-ink-muted',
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
    <section class="flex min-w-0 flex-1 flex-col bg-surface">
      <div class="flex h-9 shrink-0 items-center gap-2 border-b border-line px-3 text-2xs">
        <select v-model="kind" class="btn btn-sm py-0 text-2xs" @change="page = 1">
          <option value="">全部类型</option>
          <option value="autotag">自动刮削</option>
          <option value="batch_tags">批量写标签</option>
          <option value="tidy">整理</option>
        </select>
        <select v-model="state" class="btn btn-sm py-0 text-2xs" @change="page = 1">
          <option value="">全部状态</option>
          <option value="running">运行中</option>
          <option value="queued">排队</option>
          <option value="done">完成</option>
          <option value="failed">失败</option>
          <option value="canceled">已取消</option>
        </select>
        <button class="btn btn-sm" :disabled="list.isFetching.value" @click="list.refetch()">刷新</button>
        <span class="ml-auto text-ink-muted">共 {{ total }} 个作业</span>
      </div>

      <p v-if="errorText" class="border-b border-danger/30 bg-danger-soft px-3 py-2 text-2xs text-danger">
        {{ errorText }}
      </p>

      <div class="min-h-0 flex-1 overflow-auto">
        <p v-if="jobs.length === 0" class="p-6 text-xs text-ink-faint">还没有作业记录。</p>
        <button
          v-for="j in jobs"
          :key="j.id"
          class="flex w-full items-center gap-3 border-b border-line px-3 py-2 text-left hover:bg-sunken"
          :class="jobId === j.id ? 'bg-primary-soft' : ''"
          @click="openJob(j.id)"
        >
          <span class="chip shrink-0" :class="stateStyle[j.state]">{{ j.state }}</span>
          <span class="w-20 shrink-0 text-2xs text-ink-muted">{{ kindLabel[j.kind] ?? j.kind }}</span>
          <span class="w-24 shrink-0 font-mono text-2xs text-ink-faint">{{ j.id.slice(0, 10) }}</span>

          <span class="flex min-w-0 flex-1 items-center gap-2">
            <span class="h-1.5 min-w-16 flex-1 overflow-hidden rounded bg-sunken">
              <span
                class="block h-full rounded bg-primary transition-[width]"
                :style="{
                  width: `${j.progress.total ? Math.round((j.progress.done / j.progress.total) * 100) : 0}%`,
                }"
              />
            </span>
            <span class="shrink-0 font-mono text-2xs text-ink-muted">
              {{ j.progress.done }}/{{ j.progress.total }}
            </span>
          </span>

          <span class="w-16 shrink-0 text-right text-2xs text-ok">
            {{ j.progress.ok }} ok
          </span>
          <span class="w-16 shrink-0 text-right text-2xs" :class="j.progress.failed ? 'text-danger' : 'text-ink-faint'">
            {{ j.progress.failed }} fail
          </span>
          <span class="w-14 shrink-0 text-right text-2xs text-ink-muted">
            {{ j.progress.skipped }} skip
          </span>
          <span class="w-28 shrink-0 text-right text-2xs text-ink-muted" :title="j.created_at">
            {{ formatRelative(j.created_at) }}
          </span>
        </button>
      </div>

      <div class="flex h-8 shrink-0 items-center gap-2 border-t border-line px-3 text-2xs text-ink-muted">
        <button class="btn btn-sm" :disabled="page <= 1" @click="page -= 1">上一页</button>
        <span>{{ page }} / {{ pages }}</span>
        <button class="btn btn-sm" :disabled="page >= pages" @click="page += 1">下一页</button>
      </div>
    </section>

    <!-- 作业详情 -->
    <aside class="flex w-[24rem] shrink-0 flex-col border-l border-line bg-bg xl:w-[40rem]">
      <div v-if="!job" class="p-4 text-xs text-ink-faint">选一个作业看明细</div>

      <template v-else>
        <div class="shrink-0 border-b border-line p-3">
          <div class="flex items-center gap-2">
            <span class="chip" :class="stateStyle[job.state]">{{ job.state }}</span>
            <span class="text-xs text-ink">{{ kindLabel[job.kind] ?? job.kind }}</span>
            <span class="font-mono text-2xs text-ink-faint">{{ job.id }}</span>
            <button class="btn btn-sm ml-auto text-2xs" @click="closeJob">关闭</button>
            <button
              v-if="job.state === 'queued' || job.state === 'running'"
              class="btn btn-sm text-2xs text-danger"
              :disabled="cancel.isPending.value"
              @click="cancel.mutate(job.id)"
            >
              取消
            </button>
          </div>

          <p v-if="job.error" class="mt-2 rounded border border-danger/30 bg-danger-soft p-1.5 text-2xs text-danger">
            {{ job.error.code }}：{{ job.error.message }}
          </p>
          <p v-if="streamError" class="mt-1 text-2xs text-warn">{{ streamError }}</p>

          <div v-if="progress" class="mt-2 space-y-1">
            <div class="flex items-center gap-2 text-2xs text-ink-muted">
              <span class="h-2 flex-1 overflow-hidden rounded bg-sunken">
                <span
                  class="block h-full rounded bg-primary transition-[width]"
                  :style="{
                    width: `${progress.total ? Math.round((progress.done / progress.total) * 100) : 0}%`,
                  }"
                />
              </span>
              <span class="font-mono">{{ progress.done }}/{{ progress.total }}</span>
            </div>
            <p class="flex gap-3 text-2xs">
              <span class="text-ok">ok {{ progress.ok }}</span>
              <span class="text-danger">failed {{ progress.failed }}</span>
              <span class="text-warn">skipped {{ progress.skipped }}</span>
              <span class="ml-auto text-ink-faint">
                {{ formatDateTime(job.started_at) }} → {{ job.finished_at ? formatDateTime(job.finished_at) : '…' }}
              </span>
            </p>
          </div>
        </div>

        <!-- 明细 -->
        <div class="flex h-8 shrink-0 items-center gap-2 border-b border-line px-3 text-2xs">
          <select v-model="itemsState" class="btn btn-sm py-0 text-2xs" @change="itemsPage = 1">
            <option value="">全部条目</option>
            <option value="ok">ok</option>
            <option value="failed">failed</option>
            <option value="skipped">skipped</option>
            <option value="canceled">canceled</option>
          </select>
          <span class="text-ink-muted">{{ itemsTotal }} 条</span>
          <button
            class="btn btn-sm ml-auto"
            :disabled="itemsPage <= 1"
            aria-label="上一页"
            @click="itemsPage -= 1"
          >
            <svg viewBox="0 0 16 16" class="h-3.5 w-3.5" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><path d="M10 4L6 8l4 4" /></svg>
          </button>
          <span class="text-ink-muted">{{ itemsPage }}/{{ itemsPages }}</span>
          <button
            class="btn btn-sm"
            :disabled="itemsPage >= itemsPages"
            aria-label="下一页"
            @click="itemsPage += 1"
          >
            <svg viewBox="0 0 16 16" class="h-3.5 w-3.5" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><path d="M6 4l4 4-4 4" /></svg>
          </button>
        </div>

        <div class="min-h-0 flex-1 overflow-auto">
          <div v-if="liveItems.length" class="border-b border-line px-3 py-1.5">
            <p class="mb-1 text-2xs text-primary">实时（{{ liveItems.length }}）</p>
            <ul class="space-y-0.5">
              <li
                v-for="item in liveItems.slice(0, 20)"
                :key="`live-${item.path}`"
                class="flex items-center gap-1.5 text-2xs"
              >
                <span :class="itemStateStyle[item.state]">{{ item.state }}</span>
                <span class="min-w-0 flex-1 truncate font-mono text-ink-muted">{{ item.path }}</span>
                <span v-if="item.matched?.title" class="max-w-40 truncate text-ink-muted">
                  {{ item.matched.title }}
                </span>
              </li>
            </ul>
          </div>

          <ul>
            <li
              v-for="item in items"
              :key="item.path"
              class="border-b border-line px-3 py-1.5 text-2xs"
            >
              <div class="flex items-center gap-2">
                <span class="w-14 shrink-0" :class="itemStateStyle[item.state]">{{ item.state }}</span>
                <span class="min-w-0 flex-1 truncate font-mono text-ink-muted">{{ item.path }}</span>
                <span v-if="item.source" class="chip shrink-0 bg-sunken text-ink-muted">{{ item.source }}</span>
                <span
                  v-if="typeof item.score === 'number'"
                  class="chip shrink-0"
                  :class="item.score >= 5 ? 'bg-ok-soft text-ok' : 'bg-sunken text-ink-muted'"
                  >{{ item.score }}</span
                >
              </div>
              <p v-if="item.matched || item.renamed_to || item.message" class="mt-0.5 pl-16 text-ink-muted">
                <span v-if="item.matched?.title">
                  → {{ item.matched.title }}
                  <template v-if="item.matched.artist?.length"> / {{ item.matched.artist.join(' & ') }}</template>
                  <template v-if="item.matched.album"> · {{ item.matched.album }}</template>
                </span>
                <span v-if="item.renamed_to" class="text-primary"> 重命名 → {{ item.renamed_to }}</span>
                <span v-if="item.message" class="text-warn"> {{ item.message }}</span>
              </p>
            </li>
          </ul>

          <p v-if="items.length === 0" class="p-4 text-xs text-ink-faint">
            {{ itemsState ? '该状态没有条目' : '还没有条目' }}
          </p>
        </div>
      </template>
    </aside>
  </div>
</template>
