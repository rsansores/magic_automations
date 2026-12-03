<script setup lang="ts">
// The rules of an owner, one row each: its name and subject, whether it
// asks the AI, when it runs, what it did lately (the host's, in the
// `activity` slot) and whether it runs. Picking one says `open`.
import type { Catalogue } from '../core/catalogue.js'
import type { Rule } from '../core/contract/types.js'
import type { Messages } from '../core/i18n.js'
import type { Names } from '../core/names.js'
import type { RuleRow } from '../core/rules.js'
import { useRuleList } from './useRuleList.js'

const props = defineProps<{
  rules: Rule[] | null | undefined
  query?: string
  catalogue?: Catalogue
  locale?: string
  messages?: Messages
  names?: Partial<Names>
}>()
const emit = defineEmits<{ open: [rule: Rule] }>()
defineSlots<{
  name?: (props: { row: RuleRow & { when: string } }) => unknown
  activity?: (props: { row: RuleRow & { when: string } }) => unknown
  state?: (props: { row: RuleRow & { when: string } }) => unknown
  empty?: () => unknown
}>()

const { rows, t, names } = useRuleList(() => props.rules, {
  query: () => props.query,
  catalogue: () => props.catalogue,
  locale: () => props.locale,
  messages: () => props.messages,
  names: () => props.names,
})
</script>

<template>
  <table class="ma-rules">
    <thead>
      <tr>
        <th scope="col">{{ t('list.rule') }}</th>
        <th scope="col">{{ t('list.when') }}</th>
        <th scope="col">{{ t('list.activity') }}</th>
        <th scope="col">{{ t('list.state') }}</th>
      </tr>
    </thead>
    <tbody>
      <tr v-for="row in rows" :key="row.id" :data-state="row.state" @click="emit('open', row.rule)">
        <td>
          <slot name="name" :row="row">
            <button type="button" class="ma-rule-name" @click.stop="emit('open', row.rule)">
              {{ row.name }}
            </button>
            <span v-if="row.asksAi" class="ma-ai">{{ t('list.ai') }}</span>
            <span class="ma-rule-subject">{{ names.subject(row.subject) }}</span>
          </slot>
        </td>
        <td>{{ row.when }}</td>
        <td><slot name="activity" :row="row" /></td>
        <td>
          <slot name="state" :row="row"
            ><span class="ma-state" :data-state="row.state">{{ t(`state.${row.state}`) }}</span></slot
          >
        </td>
      </tr>
      <tr v-if="rows.length === 0">
        <td colspan="4">
          <slot name="empty">{{ t('list.none') }}</slot>
        </td>
      </tr>
    </tbody>
  </table>
</template>
