<script setup lang="ts">
// A box that asks the AI to write the steps: the person says what the rule
// should do, the host's `describe` drafts it (`Engine::describe`), and the
// editor is filled with the draft, what it left missing marked beside each
// step. Nothing is saved. It sits in the editor's `describe` slot:
//
//   <RuleEditor …>
//     <template #describe="{ editor }">
//       <DescribeBox :editor="editor" :describe="(text) => api.describe(text)" />
//     </template>
//   </RuleEditor>
import { computed } from 'vue'
import type { Drafted } from '../core/contract/types.js'
import { stepOf } from '../core/rule.js'
import { useDescribe } from './useDescribe.js'
import type { RuleEditor } from './useRuleEditor.js'

const props = defineProps<{ editor: RuleEditor; describe: (text: string) => Promise<Drafted> }>()
/** What the person wrote: a host may hold it (`v-model:text`). */
const model = defineModel<string>('text', { default: '' })
const e = props.editor
const box = useDescribe({ describe: (text) => props.describe(text), fill: e.fill, text: model })
const { text, busy, error, drafted, canDescribe, submit } = box
const cost = computed(() =>
  drafted.value && drafted.value.cost.amount > 0
    ? e.t('describe.cost', {
        amount: new Intl.NumberFormat(e.locale.value, { maximumSignificantDigits: 3 }).format(
          drafted.value.cost.amount,
        ),
      })
    : null,
)
defineExpose({ box })
</script>

<template>
  <section class="ma-describe" :aria-busy="busy">
    <h3 class="ma-describe-title">{{ e.t('describe.title') }}</h3>
    <form @submit.prevent="submit()">
      <label class="ma-field">
        <span class="ma-label">{{ e.t('describe.label') }}</span>
        <textarea
          v-model="text"
          rows="3"
          :placeholder="e.t('describe.placeholder')"
          @keydown.enter.ctrl.prevent="submit()"
          @keydown.enter.meta.prevent="submit()"
        />
      </label>
      <p class="ma-hint">{{ e.t('describe.hint') }}</p>
      <button type="submit" :disabled="!canDescribe">
        {{ e.t(busy ? 'describe.busy' : 'describe.submit') }}
      </button>
    </form>
    <p v-if="error" class="ma-problem" role="alert">{{ e.t('describe.failed', { reason: error }) }}</p>
    <div v-else-if="drafted" class="ma-drafted" role="status">
      <p>
        {{ e.t('describe.done') }}
        <template v-if="e.gaps.value.length > 0">{{
          e.t('describe.left', { n: e.gaps.value.length })
        }}</template>
        <span v-if="cost" class="ma-cost">{{ cost }}</span>
      </p>
      <ul v-if="e.gaps.value.length > 0" class="ma-gaps">
        <li v-for="gap in e.gaps.value" :key="gap.part" :data-part="gap.part" :data-kind="gap.kind">
          <span class="ma-label">{{ e.t(`step.${stepOf(gap.part)}`) }}</span>
          {{ e.t(`describe.${gap.kind}`, { detail: gap.detail }) }}
        </li>
      </ul>
    </div>
  </section>
</template>
