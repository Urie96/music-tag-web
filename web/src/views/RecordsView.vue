<script setup lang="ts">
import { computed, ref } from 'vue'
import { useRouter } from 'vue-router'

import { useRecords, useReconcileRecords } from '@/queries'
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
  ok: 'text-ok',
  failed: 'text-danger',
  skipped: 'text-warn',
}

function search() {
  prefixQuery.value = prefix.value.trim()
  page.value = 1
}

/** 记录里的 path 是相对路径，直接跳到它所在目录 */
function openDir(path: string) {
  void router.push({ name: 'browse', query: { path: parentPath(path) } })
}

/* ---- 认领：文件被 mv/改名后，按身份把旧记录搬回新路径（§3.20） ---- */
const reconcile = useReconcileRecords()
const reconcileNotice = ref<string | null>(null)

async function runReconcile() {
  reconcileNotice.value = null
  try {
    const r = await reconcile.mutateAsync({ paths: ['/'], recursive: true, dry_run: false })
    reconcileNotice.value = r.adopted.length
      ? `已认领 ${r.adopted.length} 条 / 扫描 ${r.scanned} 个文件`
      : `没有可认领的记录（扫描 ${r.scanned} 个文件，${r.candidates} 个待匹配）`
  } catch (e) {
    reconcileNotice.value = `认领失败：${(e as Error).message}`
  }
}

const errorText = computed(() => {
  const err = records.error.value
  if (!err) return null
  if (err instanceof ApiError) return `${err.code}: ${err.message}`
  return (err as Error).message
})
</script>

<template>
  <div class="flex h-full min-h-0 flex-col bg-surface">
    <div class="flex h-9 shrink-0 items-center gap-2 border-b border-line px-3 text-2xs">
      <form class="flex items-center gap-1.5" @submit.prevent="search">
        <input
          v-model="prefix"
          class="input w-64 font-mono text-2xs"
          placeholder="目录前缀，如 /music/周杰伦"
          spellcheck="false"
        />
        <button class="btn btn-sm" type="submit">筛选</button>
      </form>

      <select v-model="state" class="btn btn-sm py-0 text-2xs" @change="page = 1">
        <option value="">全部状态</option>
        <option value="ok">ok</option>
        <option value="failed">failed</option>
        <option value="skipped">skipped</option>
      </select>

      <button class="btn btn-sm" :disabled="records.isFetching.value" @click="records.refetch()">
        刷新
      </button>

      <button
        class="btn btn-sm"
        :disabled="reconcile.isPending.value"
        title="文件被 mv/改名后，按文件身份（inode 或 大小+mtime）把旧记录认领到新路径；会递归扫描全库"
        @click="runReconcile"
      >
        {{ reconcile.isPending.value ? '认领中…' : '认领移动过的文件' }}
      </button>
      <span v-if="reconcileNotice" class="text-2xs text-ok">{{ reconcileNotice }}</span>

      <span class="ml-auto text-ink-muted">共 {{ total }} 条</span>
    </div>

    <p v-if="errorText" class="border-b border-danger/30 bg-danger-soft px-3 py-2 text-2xs text-danger">
      {{ errorText }}
    </p>

    <div class="min-h-0 flex-1 overflow-auto">
      <table class="w-full border-collapse text-2xs">
        <thead class="sticky top-0 bg-surface text-ink-muted">
          <tr class="text-left">
            <th class="px-3 py-2.5 font-normal">路径</th>
            <th class="w-20 px-2 py-2.5 font-normal">状态</th>
            <th class="w-24 px-2 py-2.5 font-normal">来源</th>
            <th class="w-80 px-2 py-2.5 font-normal">消息</th>
            <th class="w-36 px-2 py-2.5 font-normal">更新时间</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="row in items"
            :key="row.path"
            class="border-b border-line hover:bg-sunken"
          >
            <td class="px-3 py-2.5">
              <button
                class="max-w-[42rem] truncate text-left font-mono text-ink hover:text-primary"
                :title="row.path"
                @click="openDir(row.path)"
              >
                {{ row.path }}
              </button>
              <span v-if="row.missing" class="chip ml-1 bg-danger-soft text-danger">文件不存在</span>
            </td>
            <td class="px-2 py-2.5" :class="stateStyle[row.state]">{{ row.state }}</td>
            <td class="px-2 py-1.5 text-ink-muted">{{ row.source ?? '—' }}</td>
            <td class="max-w-80 truncate px-2 py-2.5 text-ink-muted" :title="row.message ?? ''">
              {{ row.message ?? '' }}
            </td>
            <td class="px-2 py-1.5 text-ink-muted">{{ formatDateTime(row.updated_at) }}</td>
          </tr>
        </tbody>
      </table>

      <p v-if="items.length === 0" class="p-6 text-xs text-ink-faint">
        没有匹配的处理记录。刮削或写标签后这里才会有内容。
      </p>
    </div>

    <div class="flex h-8 shrink-0 items-center gap-2 border-t border-line px-3 text-2xs text-ink-muted">
      <button class="btn btn-sm" :disabled="page <= 1" @click="page -= 1">上一页</button>
      <span>{{ page }} / {{ pages }}</span>
      <button class="btn btn-sm" :disabled="page >= pages" @click="page += 1">下一页</button>
    </div>
  </div>
</template>
