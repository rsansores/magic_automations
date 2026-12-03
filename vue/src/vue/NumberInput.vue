<script setup lang="ts">
// A number field that leaves what is being typed as it is: `1.0` on the way
// to `1.05` already reads as 1, and is not written over with "1". It says
// the text typed; the editor reads it.
import { ref, watch } from 'vue'
import { showsNumber } from '../core/values.js'

const props = defineProps<{ modelValue: unknown }>()
const emit = defineEmits<{ 'update:modelValue': [text: string] }>()

const shown = (value: unknown) =>
  value === undefined || value === null || (typeof value === 'number' && Number.isNaN(value))
    ? ''
    : String(value)
const text = ref(shown(props.modelValue))
watch(
  () => props.modelValue,
  (value) => {
    if (!showsNumber(text.value, value)) text.value = shown(value)
  },
)

function input(event: Event) {
  text.value = (event.target as HTMLInputElement).value
  emit('update:modelValue', text.value)
}
</script>

<template>
  <input type="number" :value="text" @input="input" />
</template>
