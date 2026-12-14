<script setup lang="ts">
// Step 3, do this: the rule's actions as numbered vertical step cards, and
// inside each what runs after it. The only branching is a follow-up's —
// after a while, if it still holds — and an approval's: no flow diagram.
import type { ActionPath } from '../core/rule.js'
import ActionList from './ActionList.vue'
import type { RuleEditor } from './useRuleEditor.js'

defineProps<{ editor: RuleEditor }>()
defineSlots<{
  'email-preview'?: (props: {
    subject: string
    text: string
    html: string | null
    path: ActionPath
    update: (change: { subject?: string | null; text?: string; html?: string | null }) => void
  }) => unknown
  after?: () => unknown
}>()
</script>

<template>
  <section class="ma-step" data-step="do">
    <h3 class="ma-step-title">{{ editor.t('step.do') }}</h3>
    <p v-if="editor.draft.value.actions.length === 0" class="ma-empty">{{ editor.t('action.none') }}</p>
    <p v-else class="ma-actions-summary">
      {{ editor.t('action.count', { n: editor.draft.value.actions.length }) }}
    </p>
    <ActionList :editor="editor" :parent="[]">
      <template v-if="$slots['email-preview']" #email-preview="slotProps">
        <slot name="email-preview" v-bind="slotProps" />
      </template>
    </ActionList>
    <span v-if="editor.problemAt('actions')" class="ma-problem" role="alert">{{
      editor.problemAt('actions')
    }}</span>
    <p class="ma-step-sentence">{{ editor.stepSentence.value.do }}</p>
    <slot name="after" />
  </section>
</template>
