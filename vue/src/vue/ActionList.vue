<script setup lang="ts">
// The actions under one place of the rule — its own, or what runs after an
// action — each drawn as a numbered step card with what runs after it inside
// it, and a picker that adds one more, its choices grouped by what they are
// for (the editor's `actionChoices`).
import { computed } from 'vue'
import { actionAt, thenOf, type ActionPath } from '../core/rule.js'
import ActionItem from './ActionItem.vue'
import type { RuleEditor } from './useRuleEditor.js'

const props = defineProps<{ editor: RuleEditor; parent: ActionPath }>()
defineSlots<{
  'email-preview'?: (props: {
    subject: string
    text: string
    html: string | null
    path: ActionPath
    update: (change: { subject?: string | null; text?: string; html?: string | null }) => void
  }) => unknown
}>()

const actions = computed(() => {
  const draft = props.editor.draft.value
  if (props.parent.length === 0) return draft.actions
  const parent = actionAt(draft, props.parent)
  return parent ? thenOf(parent) : []
})

const groups = computed(() => props.editor.actionChoices.value)

/** Adds the choice the option's value names: `group.choice`. */
function add(event: Event) {
  const select = event.target as HTMLSelectElement
  const [g, c] = select.value.split('.').map(Number)
  const choice = groups.value[g!]?.choices[c!]
  if (choice) props.editor.addChoice(props.parent, choice)
  select.value = ''
}
</script>

<template>
  <ol class="ma-actions" :data-depth="parent.length">
    <li v-for="(_, index) in actions" :key="`${parent.join('.')}.${index}`" class="ma-action-step">
      <ActionItem :editor="editor" :path="[...parent, index]" :count="actions.length">
        <template v-if="$slots['email-preview']" #email-preview="slotProps">
          <slot name="email-preview" v-bind="slotProps" />
        </template>
      </ActionItem>
    </li>
  </ol>
  <select
    class="ma-add"
    :aria-label="editor.t(parent.length === 0 ? 'action.add' : 'action.add_after')"
    @change="add"
  >
    <option value="">{{ editor.t(parent.length === 0 ? 'action.add' : 'action.add_after') }}</option>
    <optgroup v-for="(group, g) in groups" :key="group.intent" :label="group.label">
      <option
        v-for="(choice, c) in group.choices"
        :key="`${choice.kind}.${choice.operation ?? ''}`"
        :value="`${g}.${c}`"
        :title="choice.description ?? undefined"
      >
        {{ choice.label }}
      </option>
    </optgroup>
  </select>
</template>
