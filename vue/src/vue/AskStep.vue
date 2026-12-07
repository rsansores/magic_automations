<script setup lang="ts">
// Step 3, ask the AI: a yes-or-no question, asked only of the rows the
// conditions hold of, the facts it is told, what a yes extracts, and the
// least confidence that fires.
import { computed } from 'vue'
import ProblemList from './ProblemList.vue'
import TextField from './TextField.vue'
import type { RuleEditor } from './useRuleEditor.js'
import NumberInput from './NumberInput.vue'

const props = defineProps<{ editor: RuleEditor }>()
const e = props.editor
const ask = computed(() => e.draft.value.ask)
/** The parts drawn beside their field; the rest of the step's are listed. */
const SHOWN = ['ask.question', 'ask.threshold']
</script>

<template>
  <section class="ma-step" data-step="ask">
    <h3 class="ma-step-title">{{ e.t('step.ask') }}</h3>
    <template v-if="ask">
      <TextField
        :model-value="ask.question"
        :label="e.t('ask.question')"
        multiline
        :placeholders="{
          facts: e.facts.value.map((f) => f.path),
          context: [],
          formats: e.formatsByFact.value,
        }"
        :problem="e.problemAt('ask.question')"
        :t="e.t"
        :fact-name="(path) => e.names.value.fact(e.draft.value.subject, path)"
        @update:model-value="e.updateAsk({ question: $event })"
      />
      <fieldset class="ma-field">
        <legend class="ma-label">{{ e.t('ask.facts') }}</legend>
        <label v-for="fact in e.facts.value" :key="fact.path">
          <input
            type="checkbox"
            :checked="ask.facts.includes(fact.path)"
            @change="e.toggleAskFact(fact.path, ($event.target as HTMLInputElement).checked)"
          />
          {{ e.names.value.fact(e.draft.value.subject, fact.path) }}
        </label>
      </fieldset>
      <label class="ma-field">
        <span class="ma-label">{{ e.t('ask.fields') }}</span>
        <input
          type="text"
          :value="ask.fields.join(', ')"
          @change="e.setAskFields(($event.target as HTMLInputElement).value)"
        />
      </label>
      <label class="ma-field" :data-invalid="e.problemAt('ask.threshold') ? '' : undefined">
        <span class="ma-label">{{ e.t('ask.threshold') }}</span>
        <NumberInput
          min="0"
          max="1"
          step="0.05"
          :model-value="ask.threshold"
          @update:model-value="e.setThreshold($event)"
        />
        <span v-if="e.problemAt('ask.threshold')" class="ma-problem" role="alert">
          {{ e.problemAt('ask.threshold') }}
        </span>
      </label>
      <p class="ma-hint">{{ e.t('ask.detail') }}</p>
      <button type="button" class="ma-remove" @click="e.setAsk(null)">{{ e.t('ask.remove') }}</button>
    </template>
    <template v-else>
      <p class="ma-empty">{{ e.t('ask.none') }}</p>
      <button type="button" class="ma-add" @click="e.startAsk()">{{ e.t('ask.add') }}</button>
    </template>
    <ProblemList :problems="e.problemsLeft('ask', SHOWN)" />
    <slot name="after" />
  </section>
</template>
