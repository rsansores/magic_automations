<script setup lang="ts">
// A length of time: a whole number and a unit, as the crate writes it.
// What is typed is shown as typed, so clearing the number keeps the unit.
import { computed } from 'vue'
import { UNITS, type Unit } from '../core/durations.js'
import type { Translate } from '../core/i18n.js'
import { lengthText, readLength } from '../core/values.js'

const props = defineProps<{ modelValue: string | null | undefined; label?: string; t: Translate }>()
const emit = defineEmits<{ 'update:modelValue': [value: string] }>()

const length = computed(() => readLength(props.modelValue))
const set = (n: number, unit: Unit) => emit('update:modelValue', lengthText(n, unit))
</script>

<template>
  <span class="ma-interval">
    <input
      type="number"
      min="1"
      step="1"
      :aria-label="label"
      :value="Number.isNaN(length.n) ? '' : length.n"
      @input="set(($event.target as HTMLInputElement).valueAsNumber, length.unit)"
    />
    <select :value="length.unit" @change="set(length.n, ($event.target as HTMLSelectElement).value as Unit)">
      <option v-for="unit in UNITS" :key="unit" :value="unit">{{ t(`unit.${unit}`) }}</option>
    </select>
  </span>
</template>
