<script setup lang="ts">
import { computed, ref, watch } from 'vue'

const props = defineProps<{
  /** /api/v1/stream?... 的 URL（§3.19） */
  src: string
}>()

const audio = ref<HTMLAudioElement | null>(null)
const playing = ref(false)
const current = ref(0)
const duration = ref(0)
const volume = ref(0.8)
const muted = ref(false)
const loading = ref(true)
const error = ref<string | null>(null)

/** 拖动进度条时先别被 timeupdate 抢回去 */
const scrubbing = ref(false)

const percent = computed(() =>
  duration.value > 0 ? Math.min(100, (current.value / duration.value) * 100) : 0,
)

function fmt(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return '--:--'
  const total = Math.floor(seconds)
  const m = Math.floor(total / 60)
  const s = total % 60
  return `${m}:${String(s).padStart(2, '0')}`
}

/** 只在播放器自己获得焦点时接管键盘，避免抢全局空格（页面滚动） */
function onKeydown(event: KeyboardEvent) {
  if (event.key === ' ' || event.key === 'k') {
    event.preventDefault()
    toggle()
  } else if (event.key === 'ArrowLeft') {
    event.preventDefault()
    nudge(-5)
  } else if (event.key === 'ArrowRight') {
    event.preventDefault()
    nudge(5)
  }
}

function toggle() {
  const el = audio.value
  if (!el) return
  if (el.paused) void el.play().catch(() => (error.value = '播放失败'))
  else el.pause()
}

function onTimeUpdate() {
  if (scrubbing.value) return
  current.value = audio.value?.currentTime ?? 0
}

function onLoaded() {
  loading.value = false
  duration.value = audio.value?.duration ?? 0
  if (audio.value) audio.value.volume = volume.value
}

function onSeekInput(event: Event) {
  scrubbing.value = true
  const value = Number((event.target as HTMLInputElement).value)
  if (audio.value) audio.value.currentTime = value
  current.value = value
}

function onSeekCommit() {
  scrubbing.value = false
}

function nudge(delta: number) {
  const el = audio.value
  if (!el) return
  el.currentTime = Math.min(Math.max(0, el.currentTime + delta), duration.value || 0)
}

function setVolume(value: number) {
  volume.value = value
  if (audio.value) {
    audio.value.volume = value
    audio.value.muted = value === 0
  }
  muted.value = value === 0
}

function toggleMute() {
  const el = audio.value
  if (!el) return
  muted.value = !muted.value
  el.muted = muted.value
}

function onError() {
  loading.value = false
  error.value = '浏览器无法解码这个文件（容器或编码不支持）'
}

// 换文件时完全重置（父组件按 path 重新挂载，这里再兜一层）
watch(
  () => props.src,
  () => {
    playing.value = false
    current.value = 0
    duration.value = 0
    loading.value = true
    error.value = null
  },
)
</script>

<template>
  <div
    class="rounded-md border border-zinc-800 bg-zinc-900/60 p-2 outline-none focus:border-sky-700"
    tabindex="0"
    role="group"
    aria-label="试听"
    @keydown="onKeydown"
  >
    <audio
      ref="audio"
      :src="src"
      preload="metadata"
      @play="playing = true"
      @pause="playing = false"
      @ended="playing = false"
      @timeupdate="onTimeUpdate"
      @loadedmetadata="onLoaded"
      @error="onError"
    />

    <div class="flex items-center gap-2">
      <button
        class="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-sky-600 text-white transition-colors hover:bg-sky-500 disabled:opacity-40"
        :disabled="!!error"
        :title="playing ? '暂停' : '播放'"
        @click="toggle"
      >
        <svg v-if="!playing" viewBox="0 0 16 16" class="ml-0.5 h-4 w-4" fill="currentColor">
          <path d="M4 2.5v11l9-5.5z" />
        </svg>
        <svg v-else viewBox="0 0 16 16" class="h-4 w-4" fill="currentColor">
          <path d="M4.5 2.5h2.5v11H4.5zM9 2.5h2.5v11H9z" />
        </svg>
      </button>

      <span class="w-10 shrink-0 text-right font-mono text-[11px] text-zinc-400">
        {{ fmt(current) }}
      </span>

      <div class="relative min-w-0 flex-1">
        <div class="pointer-events-none absolute inset-x-0 top-1/2 h-1 -translate-y-1/2 rounded bg-zinc-700">
          <div class="h-1 rounded bg-sky-500" :style="{ width: `${percent}%` }" />
        </div>
        <input
          type="range"
          min="0"
          :max="duration || 0"
          step="0.1"
          :value="current"
          class="relative w-full cursor-pointer appearance-none bg-transparent accent-sky-500 [&::-webkit-slider-runnable-track]:h-1 [&::-webkit-slider-runnable-track]:rounded [&::-webkit-slider-runnable-track]:bg-transparent [&::-webkit-slider-thumb]:mt-[-3px] [&::-webkit-slider-thumb]:h-3 [&::-webkit-slider-thumb]:w-3 [&::-webkit-slider-thumb]:appearance-none [&::-webkit-slider-thumb]:rounded-full [&::-webkit-slider-thumb]:bg-sky-400"
          aria-label="播放进度"
          :disabled="!duration"
          @input="onSeekInput"
          @change="onSeekCommit"
          @pointerup="onSeekCommit"
          @keyup="onSeekCommit"
        />
      </div>

      <span class="w-10 shrink-0 font-mono text-[11px] text-zinc-500">{{ fmt(duration) }}</span>

      <button class="btn h-6 px-1.5 text-[10px]" title="后退 10 秒" @click="nudge(-10)">-10s</button>
      <button class="btn h-6 px-1.5 text-[10px]" title="前进 30 秒" @click="nudge(30)">+30s</button>

      <button
        class="shrink-0 text-zinc-500 hover:text-zinc-300"
        :title="muted ? '取消静音' : '静音'"
        @click="toggleMute"
      >
        <svg v-if="!muted" viewBox="0 0 16 16" class="h-4 w-4" fill="currentColor">
          <path d="M8 2.5 4.5 5.5H2v5h2.5L8 13.5zM11 5.5a3.5 3.5 0 010 5" stroke="currentColor" fill="none" />
          <path d="M10.6 3.7a6 6 0 010 8.6" stroke="currentColor" fill="none" />
        </svg>
        <svg v-else viewBox="0 0 16 16" class="h-4 w-4" fill="currentColor">
          <path d="M8 2.5 4.5 5.5H2v5h2.5L8 13.5z" />
          <path d="M10.5 6l3.5 4M14 6l-3.5 4" stroke="currentColor" fill="none" />
        </svg>
      </button>
      <input
        type="range"
        min="0"
        max="1"
        step="0.05"
        :value="volume"
        class="w-16 accent-sky-500"
        aria-label="音量"
        @input="setVolume(Number(($event.target as HTMLInputElement).value))"
      />
    </div>

    <p v-if="loading && !error" class="mt-1 text-[10px] text-zinc-600">加载中…</p>
    <p v-else class="mt-1 text-[10px] text-zinc-700">点这里聚焦后：空格 播放/暂停 · ←/→ ±5 秒</p>
    <p v-if="error" class="mt-1 text-[10px] text-rose-400">{{ error }}</p>
  </div>
</template>
