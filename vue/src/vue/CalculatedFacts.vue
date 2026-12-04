<script setup lang="ts">
// A rule's own calculated facts, in its "only if" step: each a name and a
// formula of related rows, used in the conditions like any other fact.
import { computed, ref } from 'vue'
import FormulaTerm from './FormulaTerm.vue'
import ProblemList from './ProblemList.vue'
import type { RuleEditor } from './useRuleEditor.js'

const props = defineProps<{ editor: RuleEditor }>()
const e = props.editor
const facts = computed(() => e.ownFacts.value)
/** The name a fact had when its field was entered: what names it says it. */
const started = ref<string>()
</script>

<template>
  <div class="ma-calculated">
    <h4 class="ma-calculated-title">{{ e.t('calculated.title') }}</h4>
    <p class="ma-hint">{{ e.t('calculated.hint') }}</p>
    <div
      v-for="(fact, index) in facts"
      :key="index"
      class="ma-calculated-fact"
      :data-invalid="e.problemsInFact(index).length > 0 ? '' : undefined"
    >
      <label class="ma-field" :data-invalid="e.problemAt(`facts[${index}].name`) ? '' : undefined">
        <span class="ma-label">{{ e.t('calculated.name') }}</span>
        <input
          type="text"
          :value="fact.name"
          @focus="started = fact.name"
          @input="e.setFactName(index, ($event.target as HTMLInputElement).value)"
          @change="e.renameFact(index, ($event.target as HTMLInputElement).value, started)"
        />
        <span v-if="e.problemAt(`facts[${index}].name`)" class="ma-problem" role="alert">
          {{ e.problemAt(`facts[${index}].name`) }}
        </span>
      </label>
      <FormulaTerm :editor="editor" :index="index" :path="[]" />
      <span v-if="e.problemAt(`facts[${index}].formula`)" class="ma-problem" role="alert">
        {{ e.problemAt(`facts[${index}].formula`) }}
      </span>
      <ProblemList :problems="e.problemsInFact(index)" />
      <button type="button" class="ma-remove" @click="e.removeFact(index)">
        {{ e.t('calculated.remove') }}
      </button>
    </div>
    <span v-if="e.problemAt('facts')" class="ma-problem" role="alert">{{ e.problemAt('facts') }}</span>
    <button type="button" class="ma-add" :disabled="e.lists.value.length === 0" @click="e.addFact()">
      {{ e.t('calculated.add') }}
    </button>
  </div>
</template>
