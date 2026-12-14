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
import { gapMessage, LONGEST_DESCRIPTION } from '../core/describe.js'
import { amount } from '../core/format.js'
import { stepOf } from '../core/rule.js'
import { useDescribe, type Describe, type DescribeContext } from './useDescribe.js'
import type { RuleEditor } from './useRuleEditor.js'

type DescribeBoxProps =
  | {
      editor: RuleEditor
      describe: (text: string, context: DescribeContext) => Promise<Drafted>
      /** An external `useDescribe` state, when the host owns it. */
      state?: undefined
    }
  | {
      editor: RuleEditor
      /** An external `useDescribe` state, when the host owns it. */
      state: Describe
      describe?: (text: string, context: DescribeContext) => Promise<Drafted>
    }

const props = defineProps<DescribeBoxProps>()
/** What the person wrote: a host may hold it (`v-model:text`). */
const model = defineModel<string>('text', { default: '' })
const e = props.editor
const box =
  props.state ??
  useDescribe({
    describe: (text, context) => {
      if (!props.describe) throw new Error('DescribeBox requires either `describe` or `state`.')
      return props.describe(text, context)
    },
    fill: e.fill,
    current: () => e.draft.value,
    holds: () => e.holdsDraft.value,
    text: model,
  })
const { text, busy, error, drafted, stale, tooLong, canDescribe, submit, cancel, fillAnyway } = box
const cost = computed(() =>
  drafted.value && drafted.value.cost.amount > 0
    ? e.t('describe.cost', { amount: amount(drafted.value.cost.amount, e.locale.value) })
    : null,
)
defineSlots<{
  busy?: (props: { busy: boolean; cancel: () => void }) => unknown
}>()
defineExpose({ box })
</script>

<template>
  <section class="ma-describe" :aria-busy="busy">
    <h3 class="ma-describe-title">{{ e.t('describe.title') }}</h3>
    <div class="ma-describe-body">
      <label class="ma-field">
        <span class="ma-label">{{ e.t('describe.label') }}</span>
        <textarea
          v-model="text"
          rows="3"
          :disabled="busy"
          :placeholder="e.t('describe.placeholder')"
          :aria-invalid="tooLong || undefined"
          @keydown.enter.ctrl.prevent="submit()"
          @keydown.enter.meta.prevent="submit()"
        />
      </label>
      <p v-if="tooLong" class="ma-problem" role="alert">
        {{ e.t('describe.too_long', { most: LONGEST_DESCRIPTION }) }}
      </p>
      <p class="ma-hint">{{ e.t('describe.hint') }}</p>
      <button type="button" class="ma-describe-submit" :disabled="!canDescribe" @click="submit()">
        {{ e.t(busy ? 'describe.busy' : 'describe.submit') }}
      </button>
    </div>
    <div v-if="busy" class="ma-describe-busy" role="status" aria-live="polite">
      <slot name="busy" :busy="busy" :cancel="cancel">
        <span>{{ e.t('describe.busy') }}</span>
        <button type="button" class="ma-describe-cancel" @click="cancel()">
          {{ e.t('describe.cancel') }}
        </button>
      </slot>
    </div>
    <p v-if="error" class="ma-problem" role="alert">{{ e.t('describe.failed', { reason: error }) }}</p>
    <p v-else-if="stale" class="ma-drafted" role="status">
      {{ e.t('describe.stale') }}
      <button type="button" @click="fillAnyway()">{{ e.t('describe.fill_anyway') }}</button>
    </p>
    <div v-else-if="drafted" class="ma-drafted" role="status">
      <p>
        {{ e.t('describe.done') }}
        <template v-if="e.gaps.value.length > 0">{{
          e.t('describe.left', { n: e.gaps.value.length })
        }}</template>
        <span v-if="cost" class="ma-cost">{{ cost }}</span>
      </p>
      <ul v-if="e.gaps.value.length > 0" class="ma-gaps">
        <li v-for="(gap, i) in e.gaps.value" :key="i" :data-part="gap.part" :data-kind="gap.kind">
          <span class="ma-label">{{ e.t(`step.${stepOf(gap.part)}`) }}</span>
          {{ gapMessage(e.t, gap) }}
        </li>
      </ul>
    </div>
  </section>
</template>
