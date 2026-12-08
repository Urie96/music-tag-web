<script setup lang="ts">
import { computed } from 'vue'

import { LANGUAGE_SUGGESTIONS, TAG_FIELDS, type TagDraft } from '@/lib/tagFields'
import type { Tags } from '@/api/types'

const props = defineProps<{
  /** 直接改它：草稿由父组件持有 */
  draft: TagDraft
  /** 原始标签，只用于「推断值」这类提示 */
  tags: Tags
  disabled?: boolean
}>()

const languageDetected = computed(
  () => props.tags.language_detected && props.draft.language === (props.tags.language ?? ''),
)
</script>

<template>
  <div class="grid grid-cols-[5.5rem_1fr] items-center gap-x-3 gap-y-1.5">
    <template v-for="field in TAG_FIELDS" :key="field.key">
      <label :for="`tag-${field.key}`" class="text-right text-[11px] text-zinc-500">
        {{ field.label }}
      </label>

      <div class="flex min-w-0 items-center gap-1.5">
        <!-- 多值：逗号分隔 -->
        <input
          v-if="field.kind === 'multi'"
          :id="`tag-${field.key}`"
          v-model="draft[field.key]"
          class="input h-8 text-[13px]"
          :placeholder="field.placeholder"
          :disabled="disabled"
          spellcheck="false"
        />

        <!-- 发行类型 -->
        <select
          v-else-if="field.kind === 'select'"
          :id="`tag-${field.key}`"
          v-model="draft[field.key]"
          class="input h-8 text-[13px]"
          :disabled="disabled"
        >
          <option value="">（未设置）</option>
          <option v-for="opt in field.options ?? []" :key="opt" :value="opt">{{ opt }}</option>
        </select>

        <!-- 语言：自由文本 + 建议值 -->
        <template v-else-if="field.kind === 'language'">
          <input
            :id="`tag-${field.key}`"
            v-model="draft[field.key]"
            class="input h-8 text-[13px]"
            list="tag-language-options"
            placeholder="未设置"
            :disabled="disabled"
            spellcheck="false"
          />
          <datalist id="tag-language-options">
            <option v-for="opt in LANGUAGE_SUGGESTIONS" :key="opt" :value="opt" />
          </datalist>
          <span
            v-if="languageDetected"
            class="chip shrink-0 bg-zinc-800 text-zinc-500"
            title="该值是后端从歌词推断的，文件里并没有写"
            >推断</span
          >
        </template>

        <!-- 其余：文本 / 年份 / 日期 / 数字对 -->
        <input
          v-else
          :id="`tag-${field.key}`"
          v-model="draft[field.key]"
          class="input h-8 text-[13px]"
          :class="{ 'font-mono': field.kind === 'pair' || field.kind === 'date' }"
          :placeholder="field.placeholder"
          :disabled="disabled"
          spellcheck="false"
          :title="
            field.key === 'year' || field.key === 'date'
              ? '年份与日期写入同一个标签键（RecordingDate）；两个都填时以「日期」为准'
              : undefined
          "
        />
      </div>
    </template>
  </div>
</template>
