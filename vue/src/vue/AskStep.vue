<script setup lang="ts">
// Step 3, ask the AI: a yes-or-no question, asked only of the rows the
// conditions hold of, the facts it is told — chips, and a search that adds
// one — what a yes extracts, chips too, and the least confidence that
// fires, a slider over the thresholds the application allows.
import { computed, useId } from 'vue'
import { confidence } from '../core/format.js'
import FactPicker from './FactPicker.vue'
import ProblemList from './ProblemList.vue'
import TextField from './TextField.vue'
import type { RuleEditor } from './useRuleEditor.js'

const props = defineProps<{ editor: RuleEditor; embedded?: boolean }>()
const e = props.editor
const ask = computed(() => e.draft.value.ask)
const factName = (path: string) => e.names.value.fact(e.draft.value.subject, path)
const threshold = useId()
/** The threshold as the slider says it: two decimals. */
const shown = computed(() => confidence(ask.value?.threshold ?? 0, e.locale.value))
/** Adds what was typed as a field a yes extracts, and empties the box. */
function addField(event: Event) {
  const input = event.target as HTMLInputElement
  if (input.value.trim() !== '') e.addAskField(input.value)
  input.value = ''
}
/** The parts drawn beside their field; the rest of the step's are listed. */
const SHOWN = ['ask.question', 'ask.facts', 'ask.threshold']
</script>

<template>
  <component
    :is="embedded ? 'div' : 'section'"
    :class="embedded ? 'ma-ask-gate' : 'ma-step'"
    :data-step="embedded ? undefined : 'ask'"
    :data-part="embedded ? 'ask' : undefined"
    :data-active="ask ? '' : undefined"
  >
    <h4 v-if="embedded" class="ma-ask-title">{{ e.t('step.ask') }}</h4>
    <h3 v-else class="ma-step-title">{{ e.t('step.ask') }}</h3>
    <template v-if="ask">
      <TextField
        :model-value="ask.question"
        :label="e.t('ask.question')"
        multiline
        :placeholders="{
          facts: ask.facts,
          context: [],
          formats: e.formatsByFact.value,
        }"
        :problem="e.problemAt('ask.question')"
        :t="e.t"
        :fact-name="factName"
        @update:model-value="e.updateAsk({ question: $event })"
      />
      <FactPicker
        :chosen="ask.facts"
        :offered="e.tellable.value"
        :label="e.t('ask.facts')"
        :t="e.t"
        :fact-name="factName"
        :problem="e.problemAt('ask.facts')"
        @add="e.toggleAskFact($event, true)"
        @remove="e.toggleAskFact($event, false)"
      />
      <fieldset class="ma-field ma-ask-fields">
        <legend class="ma-label">{{ e.t('ask.fields') }}</legend>
        <ul v-if="ask.fields.length > 0" class="ma-chips">
          <li
            v-for="(name, index) in ask.fields"
            :key="`${index}-${name}`"
            class="ma-chip"
            :data-invalid="e.problemAt(`ask.fields[${index}]`) ? '' : undefined"
          >
            <span class="ma-chip-label">{{ name }}</span>
            <button
              type="button"
              class="ma-chip-remove"
              :aria-label="e.t('tell.remove', { name })"
              @click="e.removeAskField(index)"
            >
              {{ e.t('tell.remove.mark') }}
            </button>
          </li>
        </ul>
        <input
          type="text"
          :aria-label="e.t('ask.fields.add')"
          :placeholder="e.t('ask.fields.add')"
          @keydown.enter.prevent="addField"
          @change="addField"
        />
      </fieldset>
      <div class="ma-field ma-threshold" :data-invalid="e.problemAt('ask.threshold') ? '' : undefined">
        <label class="ma-label" :for="threshold">{{ e.t('ask.threshold') }}</label>
        <input
          :id="threshold"
          type="range"
          :min="e.thresholdScale.value.min"
          :max="e.thresholdScale.value.max"
          step="0.01"
          :value="ask.threshold"
          :aria-valuetext="shown"
          @input="e.slideThreshold(($event.target as HTMLInputElement).value)"
        />
        <output class="ma-threshold-value" :for="threshold">{{ shown }}</output>
        <span v-if="e.problemAt('ask.threshold')" class="ma-problem" role="alert">
          {{ e.problemAt('ask.threshold') }}
        </span>
      </div>
      <p class="ma-hint">{{ e.t('ask.detail') }}</p>
      <button type="button" class="ma-remove" @click="e.setAsk(null)">{{ e.t('ask.remove') }}</button>
    </template>
    <template v-else>
      <p class="ma-empty">{{ e.t('ask.none') }}</p>
      <button type="button" class="ma-add" @click="e.startAsk()">{{ e.t('ask.add') }}</button>
    </template>
    <p v-if="e.draft.value.ask" class="ma-step-sentence">{{ e.stepSentence.value.ask }}</p>
    <ProblemList :problems="e.problemsLeft('ask', SHOWN)" />
    <slot name="after" />
  </component>
</template>
