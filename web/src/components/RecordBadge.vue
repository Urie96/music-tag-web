<script setup lang="ts">
import type { RecordBadge } from '@/api/types'

defineProps<{ record: RecordBadge | null }>()

const style: Record<string, string> = {
  ok: 'bg-emerald-500/10 text-emerald-400',
  failed: 'bg-rose-500/10 text-rose-400',
  skipped: 'bg-amber-500/10 text-amber-400',
}

const label: Record<string, string> = {
  ok: '已刮削',
  failed: '失败',
  skipped: '已跳过',
}
</script>

<template>
  <span
    v-if="record"
    class="chip"
    :class="style[record.state]"
    :title="`${label[record.state]}${record.source ? ' · ' + record.source : ''}`"
  >
    {{ label[record.state] }}
  </span>
</template>
