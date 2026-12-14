<script setup lang="ts">
// The rule editor: its four contiguous steps in order — when, only if (which
// holds conditions, collapsible calculated facts, and the optional yes-or-no
// AI gate), do this, limits — each drawn by its own component, and every one
// a slot a host fills its own way. Where the steps sit, and what is beside
// them (the sentence, a backtest, a box that asks the AI to write the steps),
// is the host's: `describe` comes before the steps, `aside` after them.
//
//   <RuleEditor :definition="saved" :catalogue="catalogue" :invalid="refusal"
//               @change="draft = $event">
//     <template #runs-as>Runs as {{ agent }}</template>
//     <template #aside="{ editor }"><RuleSentence :sentence="editor.sentence.value" /></template>
//   </RuleEditor>
//
// It saves nothing: the host saves what `saving` last said — the draft
// `change` says, and the shared facts it makes or changes — and hands the
// refusal back as `invalid`.
import { watch } from 'vue'
import type { Catalogue } from '../core/catalogue.js'
import type { Definition, EventKey, Invalid, ListedSubject, Saving } from '../core/contract/types.js'
import type { Messages } from '../core/i18n.js'
import type { Names } from '../core/names.js'
import type { ActionPath } from '../core/rule.js'
import DoStep from './DoStep.vue'
import LimitsStep from './LimitsStep.vue'
import OnlyIfStep from './OnlyIfStep.vue'
import WhenStep from './WhenStep.vue'
import { useRuleEditor, type RuleEditor } from './useRuleEditor.js'

const props = defineProps<{
  definition: Definition
  catalogue: Catalogue
  invalid?: Invalid | null
  locale?: string
  messages?: Messages
  names?: Partial<Names>
  /** Where the application's events name their rows (`useRuleEditor`'s
   * `eventKey`). */
  eventKey?: EventKey
}>()
const emit = defineEmits<{ change: [draft: Definition]; saving: [saving: Saving] }>()

const editor = useRuleEditor({
  definition: () => props.definition,
  catalogue: () => props.catalogue,
  invalid: () => props.invalid,
  locale: () => props.locale,
  messages: () => props.messages,
  names: () => props.names,
  eventKey: () => props.eventKey,
})
watch(editor.draft, (draft) => emit('change', draft), { deep: true })
watch(editor.saving, (saving) => emit('saving', saving), { deep: true })

defineSlots<{
  describe?: (props: { editor: RuleEditor }) => unknown
  when?: (props: { editor: RuleEditor }) => unknown
  subject?: (props: {
    value: string
    subjects: ListedSubject[]
    names: Names
    update: (subject: string) => void
    problem: string | null
    editor: RuleEditor
  }) => unknown
  'time-zone'?: (props: {
    value: string
    update: (timeZone: string) => void
    problem: string | null
    editor: RuleEditor
  }) => unknown
  'only-if'?: (props: { editor: RuleEditor }) => unknown
  facts?: (props: { editor: RuleEditor }) => unknown
  ask?: (props: { editor: RuleEditor }) => unknown
  do?: (props: { editor: RuleEditor }) => unknown
  'email-preview'?: (props: {
    subject: string
    text: string
    html: string | null
    path: ActionPath
    update: (change: { subject?: string | null; text?: string; html?: string | null }) => void
  }) => unknown
  limits?: (props: { editor: RuleEditor }) => unknown
  'runs-as'?: (props: { editor: RuleEditor }) => unknown
  aside?: (props: { editor: RuleEditor }) => unknown
}>()
defineExpose({ editor })
</script>

<template>
  <div class="ma-editor">
    <slot name="describe" :editor="editor" />
    <ol class="ma-steps">
      <li :data-problems="editor.problemsByStep.value.when || undefined">
        <slot name="when" :editor="editor">
          <WhenStep :editor="editor">
            <template v-if="$slots.subject" #subject="slotProps">
              <slot name="subject" v-bind="slotProps" />
            </template>
            <template v-if="$slots['time-zone']" #time-zone="slotProps">
              <slot name="time-zone" v-bind="slotProps" />
            </template>
          </WhenStep>
        </slot>
      </li>
      <li :data-problems="editor.problemsByStep.value.only_if + editor.problemsByStep.value.ask || undefined">
        <slot name="only-if" :editor="editor">
          <OnlyIfStep :editor="editor">
            <template v-if="$slots.facts" #facts="slotProps">
              <slot name="facts" v-bind="slotProps" />
            </template>
            <template v-if="$slots.ask" #ask="slotProps">
              <slot name="ask" v-bind="slotProps" />
            </template>
          </OnlyIfStep>
        </slot>
      </li>
      <li :data-problems="editor.problemsByStep.value.do || undefined">
        <slot name="do" :editor="editor">
          <DoStep :editor="editor">
            <template v-if="$slots['email-preview']" #email-preview="slotProps">
              <slot name="email-preview" v-bind="slotProps" />
            </template>
          </DoStep>
        </slot>
      </li>
      <li :data-problems="editor.problemsByStep.value.limits || undefined">
        <slot name="limits" :editor="editor">
          <LimitsStep :editor="editor">
            <template #runs-as><slot name="runs-as" :editor="editor" /></template>
          </LimitsStep>
        </slot>
      </li>
    </ol>
    <slot name="aside" :editor="editor" />
  </div>
</template>
