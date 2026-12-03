<script setup lang="ts">
// A text of a rule — a title, a message, a recipient — and the `{{…}}` it
// may name: the facts, and what the AI and the actions before it said.
// Picking one puts it at the end of the text.
import type { Translate } from '../core/i18n.js'

const props = defineProps<{
  modelValue: string
  label: string
  /** What it may name. */
  placeholders?: { facts: string[]; context: string[] }
  multiline?: boolean
  /** What is wrong with it, said. */
  problem?: string | null
  t: Translate
  factName?: (path: string) => string
}>()
const emit = defineEmits<{ 'update:modelValue': [value: string] }>()

function insert(event: Event) {
  const select = event.target as HTMLSelectElement
  if (select.value) emit('update:modelValue', `${props.modelValue}{{${select.value}}}`)
  select.value = ''
}
</script>

<template>
  <label class="ma-field" :data-invalid="problem ? '' : undefined">
    <span class="ma-label">{{ label }}</span>
    <textarea
      v-if="multiline"
      :value="modelValue"
      @input="emit('update:modelValue', ($event.target as HTMLTextAreaElement).value)"
    />
    <input
      v-else
      type="text"
      :value="modelValue"
      @input="emit('update:modelValue', ($event.target as HTMLInputElement).value)"
    />
    <select v-if="placeholders" class="ma-insert" :aria-label="t('text.insert')" @change="insert">
      <option value="">{{ t('text.insert') }}</option>
      <option v-for="name in placeholders.context" :key="name" :value="name">{{ name }}</option>
      <option v-for="path in placeholders.facts" :key="path" :value="path">
        {{ factName ? factName(path) : path }}
      </option>
    </select>
    <span v-if="problem" class="ma-problem" role="alert">{{ problem }}</span>
  </label>
</template>
