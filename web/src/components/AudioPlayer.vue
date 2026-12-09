<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'

import { activeLyricIndex, parseLyrics, type LyricLine } from '@/lib/lrc'

const props = defineProps<{
  /** /api/v1/stream?... 的 URL（§3.19） */
  src: string
  /** 当前草稿里的歌词（LRC 优先；纯文本只能看、不能对齐） */
  lyrics?: string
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

/* ---------- 歌词对齐 ---------- */

const lines = computed<LyricLine[]>(() => parseLyrics(props.lyrics ?? ''))
const timed = computed(() => lines.value.some((l) => l.timeMs !== null))
const activeIndex = computed(() =>
  timed.value ? activeLyricIndex(lines.value, current.value * 1000) : -1,
)

const lyricList = ref<HTMLDivElement | null>(null)

/**
 * 当前句滚到列表中间。
 *
 * 用 `getBoundingClientRect()` 算相对位置，而不是 `offsetTop`：列表容器没有 `position`，
 * `offsetTop` 是相对更上层的定位祖先算的（可能是整页），拿它当 `scrollTop` 会被 clamp 到底部，
 * 高亮行反而跑到可视区外面。差值法不依赖 offsetParent，再显式 clamp 一次防越界。
 */
watch(activeIndex, async (idx) => {
  if (idx < 0) return
  await nextTick()
  const box = lyricList.value
  const row = box?.children[idx] as HTMLElement | undefined
  if (!box || !row) return

  const rowRect = row.getBoundingClientRect()
  const boxRect = box.getBoundingClientRect()
  const offsetInBox = rowRect.top - boxRect.top // 相对可视区顶部的偏移（已含当前滚动）
  const centered = box.scrollTop + offsetInBox - (box.clientHeight - rowRect.height) / 2
  const max = Math.max(0, box.scrollHeight - box.clientHeight)
  box.scrollTop = Math.min(Math.max(0, centered), max)
})

/** 点一句 = 跳到那句（暂停中也开始放，方便对轴） */
function seekToLine(line: LyricLine) {
  const el = audio.value
  if (!el || line.timeMs === null) return
  el.currentTime = line.timeMs / 1000
  current.value = el.currentTime
  if (el.paused) void el.play().catch(() => (error.value = '播放失败'))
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
    class="rounded-lg border border-line bg-bg p-3 focus:border-primary"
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
        class="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-primary text-on-primary transition-colors hover:bg-primary-hover disabled:opacity-40"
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

      <span class="w-10 shrink-0 text-right font-mono text-xs text-ink-muted">
        {{ fmt(current) }}
      </span>

      <div class="relative min-w-0 flex-1">
        <div class="pointer-events-none absolute inset-x-0 top-1/2 h-1 -translate-y-1/2 rounded bg-line-strong">
          <div class="h-1 rounded bg-primary" :style="{ width: `${percent}%` }" />
        </div>
        <input
          type="range"
          min="0"
          :max="duration || 0"
          step="0.1"
          :value="current"
          class="relative w-full cursor-pointer appearance-none bg-transparent accent-primary [&::-webkit-slider-runnable-track]:h-1 [&::-webkit-slider-runnable-track]:rounded [&::-webkit-slider-runnable-track]:bg-transparent [&::-webkit-slider-thumb]:mt-[-3px] [&::-webkit-slider-thumb]:h-3 [&::-webkit-slider-thumb]:w-3 [&::-webkit-slider-thumb]:appearance-none [&::-webkit-slider-thumb]:rounded-full [&::-webkit-slider-thumb]:bg-primary"
          aria-label="播放进度"
          :disabled="!duration"
          @input="onSeekInput"
          @change="onSeekCommit"
          @pointerup="onSeekCommit"
          @keyup="onSeekCommit"
        />
      </div>

      <span class="w-10 shrink-0 font-mono text-xs text-ink-muted">{{ fmt(duration) }}</span>

      <button class="btn btn-sm px-1.5 text-xs" title="后退 10 秒" @click="nudge(-10)">-10s</button>
      <button class="btn btn-sm px-1.5 text-xs" title="前进 30 秒" @click="nudge(30)">+30s</button>

      <button
        class="shrink-0 text-ink-muted hover:text-ink"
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
        class="w-16 accent-primary"
        aria-label="音量"
        @input="setVolume(Number(($event.target as HTMLInputElement).value))"
      />
    </div>

    <p v-if="loading && !error" class="mt-1 text-xs text-ink-faint">加载中…</p>
    <p v-else class="mt-1 text-xs text-ink-faint">点这里聚焦后：空格 播放/暂停 · ←/→ ±5 秒</p>
    <p v-if="error" class="mt-1 text-xs text-danger">{{ error }}</p>

    <!-- 歌词对齐：验证时间轴是否跟声音同步 -->
    <div v-if="lines.length" class="mt-2 border-t border-line pt-2">
      <div v-if="timed" class="mb-1 flex items-center justify-between text-2xs text-ink-faint">
        <span>歌词</span>
        <span>点一句可跳转</span>
      </div>
      <div
        v-else
        class="mb-1 text-2xs text-ink-faint"
        title="没有 [mm:ss.xx] 时间轴，只能看文本，无法验证是否和声音对齐"
      >
        歌词（无时间轴，不能对齐）
      </div>

      <div
        ref="lyricList"
        class="max-h-44 overflow-auto rounded bg-surface px-2 py-1.5 text-xs leading-relaxed select-none"
      >
        <p
          v-for="(line, i) in lines"
          :key="`${i}-${line.timeMs ?? 'x'}`"
          class="rounded px-1 py-0.5 transition-colors"
          :class="[
            line.timeMs !== null ? 'cursor-pointer hover:bg-sunken' : '',
            i === activeIndex ? 'bg-primary-soft font-medium text-primary' : 'text-ink-muted',
          ]"
          :title="line.timeMs !== null ? `跳到 ${fmt(line.timeMs / 1000)}` : undefined"
          @click="seekToLine(line)"
        >
          {{ line.text || '♪' }}
        </p>
      </div>
    </div>
  </div>
</template>
