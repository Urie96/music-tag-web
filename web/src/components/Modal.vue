<script setup lang="ts">
import {
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogOverlay,
  DialogPortal,
  DialogRoot,
  DialogTitle,
} from 'reka-ui'

const open = defineModel<boolean>('open', { required: true })

withDefaults(
  defineProps<{
    title: string
    description?: string
  }>(),
  { description: undefined },
)
</script>

<template>
  <DialogRoot v-model:open="open">
    <DialogPortal>
      <DialogOverlay class="fixed inset-0 z-40 bg-black/70 backdrop-blur-[1px]" />
      <DialogContent
        class="fixed left-1/2 top-1/2 z-50 flex max-h-[85vh] w-[min(46rem,94vw)] -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-lg border border-zinc-700 bg-zinc-900 shadow-2xl focus:outline-none"
      >
        <header class="flex shrink-0 items-baseline gap-2 border-b border-zinc-800 px-3 py-2">
          <DialogTitle class="text-sm font-medium text-zinc-100">{{ title }}</DialogTitle>
          <DialogDescription v-if="description" class="truncate text-[11px] text-zinc-500">
            {{ description }}
          </DialogDescription>
          <DialogClose
            class="ml-auto shrink-0 rounded px-1.5 text-zinc-500 hover:bg-zinc-800 hover:text-zinc-200"
            aria-label="关闭"
          >
            ✕
          </DialogClose>
        </header>

        <div class="min-h-0 flex-1 overflow-auto p-3">
          <slot />
        </div>

        <footer v-if="$slots.footer" class="shrink-0 border-t border-zinc-800 p-2">
          <slot name="footer" />
        </footer>
      </DialogContent>
    </DialogPortal>
  </DialogRoot>
</template>
