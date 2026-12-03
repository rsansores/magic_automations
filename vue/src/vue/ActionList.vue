<script setup lang="ts">
// The actions under one place of the rule — its own, or what runs after an
// action — each drawn with what runs after it inside it, and a picker that
// adds one more.
import { computed } from 'vue'
import { ACTION_KINDS, actionAt, thenOf, type ActionKind, type ActionPath } from '../core/rule.js'
import ActionItem from './ActionItem.vue'
import type { RuleEditor } from './useRuleEditor.js'

const props = defineProps<{ editor: RuleEditor; parent: ActionPath }>()
const actions = computed(() => {
  const draft = props.editor.draft.value
  if (props.parent.length === 0) return draft.actions
  const parent = actionAt(draft, props.parent)
  return parent ? thenOf(parent) : []
})

function add(event: Event) {
  const select = event.target as HTMLSelectElement
  if (select.value) props.editor.add(props.parent, select.value as ActionKind)
  select.value = ''
}
</script>

<template>
  <ol class="ma-actions" :data-depth="parent.length">
    <li v-for="(_, index) in actions" :key="`${parent.join('.')}.${index}`">
      <ActionItem :editor="editor" :path="[...parent, index]" :count="actions.length" />
    </li>
  </ol>
  <select
    class="ma-add"
    :aria-label="editor.t(parent.length === 0 ? 'action.add' : 'action.add_after')"
    @change="add"
  >
    <option value="">{{ editor.t(parent.length === 0 ? 'action.add' : 'action.add_after') }}</option>
    <option v-for="kind in ACTION_KINDS" :key="kind" :value="kind">{{ editor.t(`action.${kind}`) }}</option>
  </select>
</template>
