<script setup lang="ts">
import { computed, ref } from 'vue'
import { useRouter } from 'vue-router'

import { useRecords } from '@/queries'
import { ApiError } from '@/api/client'
import type { RecordState } from '@/api/types'
import { formatDateTime, parentPath } from '@/lib/format'

const router = useRouter()

const prefix = ref('')
const prefixQuery = ref('')
const state = ref<RecordState | ''>('')
const page = ref(1)
const PAGE_SIZE = 100

const records = useRecords(
  computed(() => ({
    prefix: prefixQuery.value || undefined,
    state: state.value || undefined,
    page: page.value,
    page_size: PAGE_SIZE,
  })),
)

const items = computed(() => records.data.value?.items ?? [])
const total = computed(() => records.data.value?.total ?? 0)
const pages = computed(() => Math.max(1, Math.ceil(total.value / PAGE_SIZE)))

const stateStyle: Record<string, string> = {
  ok: 'text-emerald-400',
  failed: 'text-rose-400',
  skipped: 'text-amber-400',
}

function search() {
  prefixQuery.value = prefix.value.trim()
  page.value = 1
}

/** 记录里的 path 是相对路径，直接跳到它所在目录 */
function openDir(path: string) {
  void router.push({ name: 'browse', query: { path: parentPath(path) } })
}

const errorText = computed(() => {
  const err = records.error.value
  if (!err) return null
  if (err instanceof ApiError) return `${err.code}: ${err.message}`
  return (err as Error).message
})
</script>

<template>
  <div class="flex h-full min-h-0 flex-col">
    <div class="flex h-9 shrink-0 items-center gap-2 border-b border-zinc-800 px-3 text-[11px]">
      <form class="flex items-center gap-1.5" @submit.prevent="search">
        <input
          v-model="prefix"
          class="input h-7 w-64 font-mono text-[11px]"
          placeholder="目录前缀，如 /music/周杰伦"
          spellcheck="false"
        />
        <button class="btn h-7" type="submit">筛选</button>
      </form>

      <select v-model="state" class="btn h-7 py-0 text-[11px]" @change="page = 1">
        <option value="">全部状态</option>
        <option value="ok">ok</option>
        <option value="failed">failed</option>
        <option value="skipped">skipped</option>
      </select>

      <button class="btn h-7" :disabled="records.isFetching.value" @click="records.refetch()">
        刷新
      </button>
      <span class="ml-auto text-zinc-500">共 {{ total }} 条</span>
    </div>

    <p v-if="errorText" class="border-b border-rose-900/50 bg-rose-950/30 px-3 py-2 text-[11px] text-rose-300">
      {{ errorText }}
    </p>

    <div class="min-h-0 flex-1 overflow-auto">
      <table class="w-full border-collapse text-[11px]">
        <thead class="sticky top-0 bg-zinc-900/90 text-zinc-500">
          <tr class="text-left">
            <th class="px-3 py-1.5 font-normal">路径</th>
            <th class="w-20 px-2 py-1.5 font-normal">状态</th>
            <th class="w-24 px-2 py-1.5 font-normal">来源</th>
            <th class="w-80 px-2 py-1.5 font-normal">消息</th>
            <th class="w-36 px-2 py-1.5 font-normal">更新时间</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="row in items"
            :key="row.path"
            class="border-b border-zinc-800/50 hover:bg-zinc-800/30"
          >
            <td class="px-3 py-1.5">
              <button
                class="max-w-[42rem] truncate text-left font-mono text-zinc-300 hover:text-sky-300"
                :title="row.path"
                @click="openDir(row.path)"
              >
                {{ row.path }}
              </button>
              <span v-if="row.missing" class="chip ml-1 bg-rose-500/10 text-rose-400">文件不存在</span>
            </td>
            <td class="px-2 py-1.5" :class="stateStyle[row.state]">{{ row.state }}</td>
            <td class="px-2 py-1.5 text-zinc-500">{{ row.source ?? '—' }}</td>
            <td class="max-w-80 truncate px-2 py-1.5 text-zinc-500" :title="row.message ?? ''">
              {{ row.message ?? '' }}
            </td>
            <td class="px-2 py-1.5 text-zinc-500">{{ formatDateTime(row.updated_at) }}</td>
          </tr>
        </tbody>
      </table>

      <p v-if="items.length === 0" class="p-6 text-xs text-zinc-600">
        没有匹配的处理记录。刮削或写标签后这里才会有内容。
      </p>
    </div>

    <div class="flex h-8 shrink-0 items-center gap-2 border-t border-zinc-800 px-3 text-[11px] text-zinc-500">
      <button class="btn h-6" :disabled="page <= 1" @click="page -= 1">上一页</button>
      <span>{{ page }} / {{ pages }}</span>
      <button class="btn h-6" :disabled="page >= pages" @click="page += 1">下一页</button>
    </div>
  </div>
</template>
