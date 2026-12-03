<script setup lang="ts">
// What is wrong that no field shows beside it, listed.
import type { Said } from './useRuleEditor.js'

defineProps<{ problems: Said[] }>()
</script>

<template>
  <ul v-if="problems.length > 0" class="ma-problems" role="alert">
    <li v-for="p in problems" :key="p.part" :data-part="p.part">{{ p.message }}</li>
  </ul>
</template>
