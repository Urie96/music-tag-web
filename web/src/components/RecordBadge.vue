<script setup lang="ts">
import type { RecordBadge } from '@/api/types'

defineProps<{ record: RecordBadge | null }>()

const style: Record<string, string> = {
  ok: 'bg-ok-soft text-ok',
  failed: 'bg-danger-soft text-danger',
  skipped: 'bg-warn-soft text-warn',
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
