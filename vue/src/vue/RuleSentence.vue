<script setup lang="ts">
// The sentence a rule reads as, its when set apart: what a person reads to
// know what the rule does before it is active.
import type { Sentence } from '../core/sentence.js'

defineProps<{ sentence: Sentence; title?: string }>()
</script>

<template>
  <section class="ma-sentence">
    <h3 v-if="title" class="ma-sentence-title">{{ title }}</h3>
    <p v-if="sentence.text.startsWith(sentence.when)">
      <strong>{{ sentence.when }}</strong
      >{{ sentence.text.slice(sentence.when.length) }}
    </p>
    <p v-else>{{ sentence.text }}</p>
  </section>
</template>
