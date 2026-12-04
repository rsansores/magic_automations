<script setup lang="ts">
// The calculated facts of a rule, in its "only if" step: each a name and a
// formula of related rows, used in the conditions like any other fact —
// this rule's alone, or used in other rules too, which the host keeps; and
// the shared facts the rule names, each changed for every rule that uses
// it, or copied for this one alone.
import { computed, ref } from 'vue'
import { sayFormula } from '../core/sentence.js'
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
      :data-shared="e.factScope(index).shared ? '' : undefined"
      :data-invalid="e.problemsInFact(index).length > 0 ? '' : undefined"
    >
      <label class="ma-field" :data-invalid="e.problemAt(`facts[${index}].name`) ? '' : undefined">
        <span class="ma-label">{{ e.t('calculated.name') }}</span>
        <input
          type="text"
          :value="fact.name"
          :readonly="e.factScope(index).changes != null"
          @focus="started = fact.name"
          @input="e.setFactName(index, ($event.target as HTMLInputElement).value)"
          @change="e.renameFact(index, ($event.target as HTMLInputElement).value, started)"
        />
        <span v-if="e.problemAt(`facts[${index}].name`)" class="ma-problem" role="alert">
          {{ e.problemAt(`facts[${index}].name`) }}
        </span>
      </label>
      <label class="ma-check">
        <input
          type="checkbox"
          :checked="e.factScope(index).shared"
          :disabled="e.factScope(index).changes != null"
          @change="e.setShared(index, ($event.target as HTMLInputElement).checked)"
        />
        {{ e.t('calculated.share') }}
      </label>
      <p v-if="e.factScope(index).changes != null && e.others(fact.name) > 0" class="ma-hint">
        {{ e.t('calculated.changes_all', { n: e.others(fact.name) }) }}
      </p>
      <FormulaTerm :editor="editor" :index="index" :path="[]" />
      <span v-if="e.problemAt(`facts[${index}].formula`)" class="ma-problem" role="alert">
        {{ e.problemAt(`facts[${index}].formula`) }}
      </span>
      <ProblemList :problems="e.problemsInFact(index)" />
      <button type="button" class="ma-remove" @click="e.removeFact(index)">
        {{ e.t(e.factScope(index).changes != null ? 'calculated.discard' : 'calculated.remove') }}
      </button>
    </div>
    <span v-if="e.problemAt('facts')" class="ma-problem" role="alert">{{ e.problemAt('facts') }}</span>
    <button type="button" class="ma-add" :disabled="e.lists.value.length === 0" @click="e.addFact()">
      {{ e.t('calculated.add') }}
    </button>
    <template v-if="e.sharedNamed.value.length > 0">
      <h4 class="ma-calculated-title">{{ e.t('calculated.shared_title') }}</h4>
      <div
        v-for="fact in e.sharedNamed.value"
        :key="fact.name"
        class="ma-calculated-fact"
        data-shared=""
        :data-fact="fact.name"
      >
        <span class="ma-label">{{ e.names.value.fact(fact.subject, fact.name) }}</span>
        <span class="ma-hint">{{
          fact.description ?? sayFormula(fact.formula, fact.subject, e.say.value)
        }}</span>
        <div v-if="e.changing.value === fact.name" class="ma-confirm" role="alert">
          <p v-if="e.canCopy(fact.name)">
            {{ e.t('calculated.shared_warning', { n: e.others(fact.name), count: e.others(fact.name) + 1 }) }}
          </p>
          <p v-else>
            {{
              e.t('calculated.shared_warning_all', { n: e.others(fact.name), count: e.others(fact.name) + 1 })
            }}
          </p>
          <button type="button" data-answer="all" @click="e.answerChange('all')">
            {{ e.t('calculated.change_all') }}
          </button>
          <button
            v-if="e.canCopy(fact.name)"
            type="button"
            data-answer="copy"
            @click="e.answerChange('copy')"
          >
            {{ e.t('calculated.copy') }}
          </button>
          <button type="button" data-answer="cancel" @click="e.answerChange(null)">
            {{ e.t('calculated.cancel') }}
          </button>
        </div>
        <button v-else type="button" class="ma-edit" @click="e.editShared(fact.name)">
          {{ e.t('calculated.edit') }}
        </button>
      </div>
    </template>
  </div>
</template>
