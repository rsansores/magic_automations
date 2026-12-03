<script setup lang="ts">
// A condition, drawn as its clauses — a fact, an operator, a value, each
// that must hold — or as its text when it is more than clauses.
import { computed } from 'vue'
import type { FactOption } from '../core/catalogue.js'
import { operandOf, type Clause, type Literal } from '../core/condition.js'
import type { Translate } from '../core/i18n.js'
import type { Names } from '../core/names.js'
import IntervalInput from './IntervalInput.vue'
import type { ConditionEditor } from './useCondition.js'

const props = defineProps<{
  condition: ConditionEditor
  facts: FactOption[]
  subject: string
  t: Translate
  names: Names
  problem?: string | null
}>()

const usable = computed(() => props.facts.filter((f) => f.valueType != null))
const clauses = computed(() => props.condition.clauses.value ?? [])

/** A typed value as its fact takes it. */
function parse(text: string, fact: FactOption | undefined): Literal {
  if (fact?.valueType === 'int') return Number.parseInt(text, 10)
  if (fact?.valueType === 'double') return Number.parseFloat(text)
  return text
}
const valuesOf = (clause: Clause) => (clause.values ?? []).map(String)
function toggle(index: number, clause: Clause, value: string, on: boolean) {
  const values = valuesOf(clause).filter((v) => v !== value)
  props.condition.update(index, { values: on ? [...values, value] : values })
}
function list(index: number, clause: Clause, text: string) {
  const fact = props.condition.factOf(clause.fact)
  props.condition.update(index, {
    values: text
      .split(',')
      .map((v) => v.trim())
      .filter(Boolean)
      .map((v) => parse(v, fact)),
  })
}
const momentOf = (value: Literal | undefined) => (typeof value === 'string' ? value.slice(0, 16) : '')
</script>

<template>
  <div class="ma-condition" :data-invalid="problem ? '' : undefined">
    <template v-if="condition.asClauses.value">
      <p v-if="clauses.length === 0" class="ma-empty">{{ t('condition.none') }}</p>
      <div
        v-for="(clause, index) in clauses"
        :key="index"
        class="ma-clause"
        :data-incomplete="condition.incomplete.value.includes(index) ? '' : undefined"
      >
        <span v-if="index > 0" class="ma-and">{{ t('condition.and') }}</span>
        <select
          :aria-label="t('condition.fact')"
          :value="clause.fact"
          @change="condition.update(index, { fact: ($event.target as HTMLSelectElement).value })"
        >
          <option v-if="!usable.some((f) => f.path === clause.fact)" :value="clause.fact">
            {{ clause.fact }}
          </option>
          <option v-for="fact in usable" :key="fact.path" :value="fact.path">
            {{ names.fact(subject, fact.path) }}
          </option>
        </select>
        <select
          :aria-label="t('condition.operator')"
          :value="clause.op"
          @change="
            condition.update(index, { op: ($event.target as HTMLSelectElement).value as Clause['op'] })
          "
        >
          <option v-for="op in condition.operatorsFor(clause.fact)" :key="op" :value="op">
            {{ t(`op.${op}`) }}
          </option>
        </select>
        <template v-if="operandOf(clause.op) === 'one'">
          <select
            v-if="(condition.factOf(clause.fact)?.values.length ?? 0) > 0"
            :aria-label="t('condition.value')"
            :value="clause.value"
            @change="condition.update(index, { value: ($event.target as HTMLSelectElement).value })"
          >
            <option value="" disabled />
            <option v-for="v in condition.factOf(clause.fact)?.values" :key="v" :value="v">
              {{ names.value(subject, clause.fact, v) }}
            </option>
          </select>
          <input
            v-else
            :type="
              ['int', 'double'].includes(condition.factOf(clause.fact)?.valueType ?? '') ? 'number' : 'text'
            "
            :aria-label="t('condition.value')"
            :value="clause.value"
            @input="
              condition.update(index, {
                value: parse(($event.target as HTMLInputElement).value, condition.factOf(clause.fact)),
              })
            "
          />
        </template>
        <template v-else-if="operandOf(clause.op) === 'many'">
          <span
            v-if="(condition.factOf(clause.fact)?.values.length ?? 0) > 0"
            class="ma-choices"
            role="group"
            :aria-label="t('condition.value')"
          >
            <label v-for="v in condition.factOf(clause.fact)?.values" :key="v">
              <input
                type="checkbox"
                :checked="valuesOf(clause).includes(v)"
                @change="toggle(index, clause, v, ($event.target as HTMLInputElement).checked)"
              />
              {{ names.value(subject, clause.fact, v) }}
            </label>
          </span>
          <input
            v-else
            type="text"
            :aria-label="t('condition.value')"
            :value="valuesOf(clause).join(', ')"
            @change="list(index, clause, ($event.target as HTMLInputElement).value)"
          />
        </template>
        <IntervalInput
          v-else-if="operandOf(clause.op) === 'interval'"
          :model-value="typeof clause.value === 'string' ? clause.value : ''"
          :label="t('condition.value')"
          :t="t"
          @update:model-value="condition.update(index, { value: $event })"
        />
        <input
          v-else-if="operandOf(clause.op) === 'moment'"
          type="datetime-local"
          :aria-label="t('condition.value')"
          :value="momentOf(clause.value)"
          @input="condition.update(index, { value: `${($event.target as HTMLInputElement).value}:00Z` })"
        />
        <button type="button" class="ma-remove" @click="condition.remove(index)">
          {{ t('condition.remove') }}
        </button>
      </div>
      <button type="button" class="ma-add" :disabled="usable.length === 0" @click="condition.add()">
        {{ t('condition.add') }}
      </button>
    </template>
    <label v-else class="ma-field">
      <span class="ma-label">{{ t('condition.raw') }}</span>
      <textarea
        :value="condition.text.value"
        @change="condition.setText(($event.target as HTMLTextAreaElement).value)"
      />
      <span class="ma-hint">{{ t('condition.raw.detail') }}</span>
    </label>
    <span v-if="problem" class="ma-problem" role="alert">{{ problem }}</span>
  </div>
</template>
