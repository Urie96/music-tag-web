<script setup lang="ts">
import { computed } from 'vue'
import { RouterLink, RouterView, useRoute } from 'vue-router'

import { useMeta } from '@/queries'

const meta = useMeta()
const route = useRoute()

const nav = [
  { name: 'browse', label: '浏览', to: { name: 'browse' } },
  { name: 'jobs', label: '作业', to: { name: 'jobs' } },
  { name: 'records', label: '记录', to: { name: 'records' } },
] as const

const fps = computed(() => meta.data.value?.features.fingerprint ?? false)
</script>

<template>
  <div class="flex h-full flex-col">
    <header
      class="flex h-12 shrink-0 items-center gap-4 border-b border-zinc-800 bg-zinc-900/60 px-4"
    >
      <div class="flex items-baseline gap-2">
        <span class="text-sm font-semibold text-zinc-100">
          {{ meta.data.value?.root_label ?? '音乐标签管理' }}
        </span>
        <span v-if="meta.data.value" class="text-[11px] text-zinc-500">
          v{{ meta.data.value.version }}
        </span>
      </div>

      <nav class="flex items-center gap-1">
        <RouterLink
          v-for="item in nav"
          :key="item.name"
          :to="item.to"
          class="rounded-md px-2.5 py-1 text-xs text-zinc-400 transition-colors hover:bg-zinc-800 hover:text-zinc-200"
          :class="{ 'bg-zinc-800 text-zinc-100': route.name === item.name }"
        >
          {{ item.label }}
        </RouterLink>
      </nav>

      <div class="ml-auto flex items-center gap-2 text-[11px] text-zinc-500">
        <span
          class="chip"
          :class="fps ? 'bg-emerald-500/10 text-emerald-400' : 'bg-zinc-800 text-zinc-500'"
          :title="fps ? 'fpcalc 可用，可做声学指纹识别' : '未找到 fpcalc，指纹识别不可用'"
        >
          指纹 {{ fps ? '可用' : '不可用' }}
        </span>
      </div>
    </header>

    <main class="min-h-0 flex-1">
      <RouterView />
    </main>
  </div>
</template>
