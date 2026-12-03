<script setup lang="ts">
// Step 4, do this: the rule's actions, and inside each what runs after it.
// The only branching is a follow-up's — after a while, if it still holds —
// and an approval's: no flow diagram.
import ActionList from './ActionList.vue'
import type { RuleEditor } from './useRuleEditor.js'

defineProps<{ editor: RuleEditor }>()
</script>

<template>
  <section class="ma-step" data-step="do">
    <h3 class="ma-step-title">{{ editor.t('step.do') }}</h3>
    <p v-if="editor.draft.value.actions.length === 0" class="ma-empty">{{ editor.t('action.none') }}</p>
    <ActionList :editor="editor" :parent="[]" />
    <span v-if="editor.problemAt('actions')" class="ma-problem" role="alert">{{
      editor.problemAt('actions')
    }}</span>
    <slot name="after" />
  </section>
</template>
