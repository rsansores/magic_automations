<script setup lang="ts">
// Step 2, only if: the rule's own calculated facts, and the conditions
// every row it fires for meets.
import CalculatedFacts from './CalculatedFacts.vue'
import ConditionClauses from './ConditionClauses.vue'
import type { RuleEditor } from './useRuleEditor.js'

defineProps<{ editor: RuleEditor }>()
</script>

<template>
  <section class="ma-step" data-step="only_if">
    <h3 class="ma-step-title">{{ editor.t('step.only_if') }}</h3>
    <slot name="facts" :editor="editor"><CalculatedFacts :editor="editor" /></slot>
    <ConditionClauses
      :condition="editor.condition"
      :facts="editor.facts.value"
      :subject="editor.draft.value.subject"
      :t="editor.t"
      :names="editor.names.value"
      :problem="editor.problemAt('condition')"
    />
    <slot name="after" />
  </section>
</template>
