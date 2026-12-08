<script setup lang="ts">
import { computed, ref, watch } from 'vue'

import { useDirList } from '@/queries'

const props = defineProps<{
  /** 该节点代表的目录（相对 library_root） */
  path: string
  label: string
  currentPath: string
}>()

const emit = defineEmits<{ navigate: [path: string] }>()

const expanded = ref(false)

// 当前目录在本节点之下时自动展开（含自身首次渲染）
watch(
  () => props.currentPath,
  (cur) => {
    if (cur === props.path || cur.startsWith(props.path === '/' ? '/' : props.path + '/')) {
      if (cur !== props.path) expanded.value = true
    }
  },
  { immediate: true },
)

const query = computed(() => ({
  path: props.path,
  sort: 'name' as const,
  order: 'asc' as const,
  with_record: false,
}))

// 只在展开后拉子目录：目录树按需加载，避免一次 readdir 整库
const { data, isFetching, error } = useDirList(query, computed(() => expanded.value))

const children = computed(() => (data.value?.entries ?? []).filter((e) => e.kind === 'dir'))

const isActive = computed(() => props.currentPath === props.path)

function toggle() {
  expanded.value = !expanded.value
}
</script>

<template>
  <div>
    <div
      class="group flex items-center gap-0.5 rounded pr-1 text-[13px]"
      :class="isActive ? 'bg-sky-500/10 text-sky-300' : 'text-zinc-300 hover:bg-zinc-800/60'"
    >
      <button
        class="flex h-5 w-5 shrink-0 items-center justify-center rounded text-zinc-500 hover:text-zinc-200"
        :title="expanded ? '收起' : '展开'"
        @click.stop="toggle"
      >
        <svg
          viewBox="0 0 16 16"
          class="h-3 w-3 transition-transform"
          :class="{ 'rotate-90': expanded }"
          fill="currentColor"
        >
          <path d="M6 4l4 4-4 4z" />
        </svg>
      </button>
      <button
        class="flex min-w-0 flex-1 items-center gap-1 py-1 text-left"
        @click="emit('navigate', path)"
      >
        <svg viewBox="0 0 16 16" class="h-3.5 w-3.5 shrink-0 text-amber-500/80" fill="currentColor">
          <path d="M1.5 3.5A1 1 0 012.5 2.5h3l1 1.5h6a1 1 0 011 1v7a1 1 0 01-1 1h-11a1 1 0 01-1-1z" />
        </svg>
        <span class="truncate">{{ label }}</span>
        <span v-if="isFetching" class="text-[10px] text-zinc-600">…</span>
      </button>
    </div>

    <div v-if="expanded" class="ml-3 border-l border-zinc-800 pl-1">
      <p v-if="error" class="py-1 pl-5 text-[11px] text-rose-400">
        {{ (error as Error).message }}
      </p>
      <p
        v-else-if="!isFetching && children.length === 0"
        class="py-1 pl-5 text-[11px] text-zinc-600"
      >
        空目录
      </p>
      <DirTree
        v-for="child in children"
        :key="child.path"
        :path="child.path"
        :label="child.name"
        :current-path="currentPath"
        @navigate="emit('navigate', $event)"
      />
    </div>
  </div>
</template>
