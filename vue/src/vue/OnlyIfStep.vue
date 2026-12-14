<script setup lang="ts">
// Step 2, only if: the conditions every row it fires for meets, a collapsible
// section for the rule's own calculated facts, and the optional yes-or-no AI
// gate folded into the same step so step numbering stays contiguous.
import { computed, ref, watch } from 'vue'
import AskStep from './AskStep.vue'
import CalculatedFacts from './CalculatedFacts.vue'
import ConditionClauses from './ConditionClauses.vue'
import type { RuleEditor } from './useRuleEditor.js'

const props = defineProps<{ editor: RuleEditor }>()
defineSlots<{
  facts?: (props: { editor: RuleEditor }) => unknown
  ask?: (props: { editor: RuleEditor }) => unknown
  after?: () => unknown
}>()

const calculatedCount = computed(
  () => props.editor.ownFacts.value.length + props.editor.sharedNamed.value.length,
)
const hasFactProblems = computed(() =>
  props.editor.problems.value.some((p) => p.part === 'facts' || p.part.startsWith('facts[')),
)
const factsOpen = ref(calculatedCount.value > 0 || hasFactProblems.value)
watch(
  () => calculatedCount.value > 0 || hasFactProblems.value,
  (needed) => {
    if (needed) factsOpen.value = true
  },
)
</script>

<template>
  <section class="ma-step" data-step="only_if">
    <h3 class="ma-step-title">{{ editor.t('step.only_if') }}</h3>
    <ConditionClauses
      :condition="editor.condition"
      :facts="editor.facts.value"
      :subject="editor.draft.value.subject"
      :t="editor.t"
      :names="editor.names.value"
      :problem="editor.problemAt('condition')"
    />
    <details
      class="ma-calculated-section"
      :open="factsOpen"
      @toggle="factsOpen = ($event.target as HTMLDetailsElement).open"
    >
      <summary class="ma-calculated-summary">
        {{ editor.t('calculated.title') }}
        <span v-if="calculatedCount > 0" class="ma-count">{{ calculatedCount }}</span>
      </summary>
      <slot name="facts" :editor="editor"><CalculatedFacts :editor="editor" embedded /></slot>
    </details>
    <p class="ma-step-sentence">{{ editor.stepSentence.value.only_if }}</p>
    <slot name="ask" :editor="editor">
      <AskStep :editor="editor" embedded />
    </slot>
    <slot name="after" />
  </section>
</template>
