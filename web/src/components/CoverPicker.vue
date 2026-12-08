<script setup lang="ts">
import { computed, ref } from 'vue'

import { deleteCover, uploadCover } from '@/api/endpoints'
import { useMeta } from '@/queries'
import type { CoverInfo, CoverRef } from '@/api/types'
import { formatBytes } from '@/lib/format'
import { ApiError } from '@/api/client'

const props = defineProps<{
  /** 文件当前的内嵌封面（GET /tags） */
  current: CoverInfo | null
  /** 之后用于 cache-busting，写入封面后父组件换值 */
  cacheKey?: string
}>()

const coverRef = defineModel<CoverRef>({ required: true })

const meta = useMeta()
const uploading = ref(false)
const error = ref<string | null>(null)
const uploadedPreview = ref<string | null>(null)
const fileInput = ref<HTMLInputElement | null>(null)

const maxBytes = computed(() => meta.data.value?.limits.upload_max_bytes ?? 20 * 1024 * 1024)

const previewSrc = computed(() => {
  if (uploadedPreview.value) return uploadedPreview.value
  if (!props.current) return null
  const sep = props.current.thumb_url.includes('?') ? '&' : '?'
  return props.cacheKey ? `${props.current.thumb_url}${sep}v=${props.cacheKey}` : props.current.thumb_url
})

const badge = computed(() => {
  switch (coverRef.value.kind) {
    case 'remove':
      return { text: '保存后删除封面', cls: 'bg-rose-500/10 text-rose-400' }
    case 'upload':
      return { text: '保存后写入新图', cls: 'bg-sky-500/10 text-sky-400' }
    case 'url':
      return { text: '保存后下载该 URL', cls: 'bg-sky-500/10 text-sky-400' }
    default:
      return null
  }
})

async function onFile(event: Event) {
  const input = event.target as HTMLInputElement
  const file = input.files?.[0]
  input.value = ''
  if (!file) return
  error.value = null

  if (file.size > maxBytes.value) {
    error.value = `图片超过上限（${formatBytes(maxBytes.value)}）`
    return
  }

  uploading.value = true
  try {
    const uploaded = await uploadCover(file)
    // 上传成功即可丢弃上一张暂存图
    if (coverRef.value.kind === 'upload') {
      void deleteCover(coverRef.value.id).catch(() => {})
    }
    coverRef.value = { kind: 'upload', id: uploaded.id }
    uploadedPreview.value = uploaded.url
  } catch (err) {
    error.value = err instanceof ApiError ? `${err.code}: ${err.message}` : '上传失败'
  } finally {
    uploading.value = false
  }
}

function markRemove() {
  uploadedPreview.value = null
  coverRef.value = { kind: 'remove' }
}

function reset() {
  uploadedPreview.value = null
  coverRef.value = { kind: 'keep' }
}
</script>

<template>
  <div class="flex gap-3">
    <div
      class="flex h-24 w-24 shrink-0 items-center justify-center overflow-hidden rounded-md border border-zinc-800 bg-zinc-900"
    >
      <img
        v-if="previewSrc"
        :src="previewSrc"
        alt="封面"
        class="h-full w-full object-cover"
        referrerpolicy="no-referrer"
      />
      <span v-else class="text-[11px] text-zinc-600">无封面</span>
    </div>

    <div class="flex min-w-0 flex-col gap-1.5">
      <div class="flex flex-wrap items-center gap-1.5">
        <button class="btn h-7" :disabled="uploading" @click="fileInput?.click()">
          {{ uploading ? '上传中…' : '上传图片' }}
        </button>
        <button class="btn h-7" @click="markRemove">删除封面</button>
        <button v-if="coverRef.kind !== 'keep'" class="btn h-7" @click="reset">还原</button>
        <input ref="fileInput" type="file" accept="image/*" class="hidden" @change="onFile" />
      </div>

      <p v-if="current" class="text-[11px] text-zinc-500">
        {{ current.format }} {{ current.width }}×{{ current.height }} ·
        {{ formatBytes(current.bytes) }}
      </p>
      <p v-else class="text-[11px] text-zinc-600">文件里没有内嵌封面</p>

      <span v-if="badge" class="chip w-fit" :class="badge.cls">{{ badge.text }}</span>
      <p v-if="error" class="text-[11px] text-rose-400">{{ error }}</p>
    </div>
  </div>
</template>
