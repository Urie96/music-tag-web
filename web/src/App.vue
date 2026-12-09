<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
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

/* ---- 主题：默认浅色，手动切换后记住 ---- */
type Theme = 'light' | 'dark'
const theme = ref<Theme>('light')

function applyTheme(next: Theme) {
  theme.value = next
  document.documentElement.classList.toggle('dark', next === 'dark')
  document.documentElement.style.colorScheme = next
  localStorage.setItem('mtw-theme', next)
}

onMounted(() => {
  const saved = localStorage.getItem('mtw-theme')
  applyTheme(saved === 'dark' ? 'dark' : 'light')
})
</script>

<template>
  <div class="flex h-full flex-col bg-bg">
    <header
      class="flex h-14 shrink-0 items-center gap-4 border-b border-line bg-surface px-4"
    >
      <div class="flex items-baseline gap-2">
        <span class="text-base font-semibold tracking-tight text-ink">
          {{ meta.data.value?.root_label ?? '音乐标签管理' }}
        </span>
        <span v-if="meta.data.value" class="text-2xs text-ink-faint">
          v{{ meta.data.value.version }}
        </span>
      </div>

      <nav class="ml-2 flex items-center gap-0.5 rounded-lg bg-sunken p-0.5" aria-label="主导航">
        <RouterLink
          v-for="item in nav"
          :key="item.name"
          :to="item.to"
          class="rounded-md px-3 py-1.5 text-xs font-medium text-ink-muted transition-colors duration-150 hover:text-ink"
          :class="{ 'bg-surface text-ink shadow-sm': route.name === item.name }"
          :aria-current="route.name === item.name ? 'page' : undefined"
        >
          {{ item.label }}
        </RouterLink>
      </nav>

      <div class="ml-auto flex items-center gap-3 text-2xs text-ink-muted">
        <span
          class="inline-flex items-center gap-1.5"
          :title="fps ? 'fpcalc 可用，可做声学指纹识别' : '未找到 fpcalc，指纹识别不可用'"
        >
          <span class="h-1.5 w-1.5 rounded-full" :class="fps ? 'bg-ok' : 'bg-line-strong'" />
          指纹{{ fps ? '可用' : '不可用' }}
        </span>

        <button
          class="btn btn-ghost inline-flex h-8 items-center gap-1.5 px-2"
          :title="theme === 'dark' ? '切换到浅色' : '切换到深色'"
          :aria-label="theme === 'dark' ? '切换到浅色' : '切换到深色'"
          @click="applyTheme(theme === 'dark' ? 'light' : 'dark')"
        >
          <svg
            v-if="theme === 'dark'"
            viewBox="0 0 24 24"
            class="h-4 w-4"
            fill="none"
            stroke="currentColor"
            stroke-width="1.8"
            aria-hidden="true"
          >
            <circle cx="12" cy="12" r="4" />
            <path d="M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.5 1.5M17.5 17.5L19 19M19 5l-1.5 1.5M6.5 17.5L5 19" />
          </svg>
          <svg
            v-else
            viewBox="0 0 24 24"
            class="h-4 w-4"
            fill="none"
            stroke="currentColor"
            stroke-width="1.8"
            aria-hidden="true"
          >
            <path d="M21 12.8A8.5 8.5 0 1111.2 3a6.5 6.5 0 009.8 9.8z" />
          </svg>
          {{ theme === 'dark' ? '浅色' : '深色' }}
        </button>
      </div>
    </header>

    <main class="min-h-0 flex-1">
      <RouterView />
    </main>
  </div>
</template>
