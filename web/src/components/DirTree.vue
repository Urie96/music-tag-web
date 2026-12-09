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
      class="group flex items-center gap-0.5 rounded-md pr-1 transition-colors duration-100"
      :class="isActive ? 'bg-primary-soft text-primary' : 'text-ink hover:bg-sunken'"
    >
      <button
        class="flex h-6 w-6 shrink-0 items-center justify-center rounded text-ink-faint hover:text-ink"
        :title="expanded ? '收起' : '展开'"
        :aria-label="expanded ? '收起目录' : '展开目录'"
        :aria-expanded="expanded"
        @click.stop="toggle"
      >
        <svg
          viewBox="0 0 16 16"
          class="h-3.5 w-3.5 transition-transform duration-150"
          :class="{ 'rotate-90': expanded }"
          fill="currentColor"
          aria-hidden="true"
        >
          <path d="M6 4l4 4-4 4z" />
        </svg>
      </button>
      <button
        class="flex min-w-0 flex-1 items-center gap-1.5 py-1.5 text-left text-sm"
        @click="emit('navigate', path)"
      >
        <svg
          viewBox="0 0 24 24"
          class="h-4 w-4 shrink-0"
          :class="isActive ? 'text-primary' : 'text-ink-faint'"
          fill="none"
          stroke="currentColor"
          stroke-width="1.6"
          aria-hidden="true"
        >
          <path d="M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v9a2 2 0 01-2 2H5a2 2 0 01-2-2z" />
        </svg>
        <span class="truncate" :class="{ 'font-medium': isActive }">{{ label }}</span>
        <span v-if="isFetching" class="text-2xs text-ink-faint">…</span>
      </button>
    </div>

    <div v-if="expanded" class="ml-3.5 border-l border-line pl-1">
      <p v-if="error" class="py-1 pl-5 text-2xs text-danger">
        {{ (error as Error).message }}
      </p>
      <p v-else-if="!isFetching && children.length === 0" class="py-1 pl-5 text-2xs text-ink-faint">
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
