<script setup lang="ts">
// A condition, drawn as its clauses — a fact, an operator, a value, each
// that must hold — or as its text when it is more than clauses. What a
// field gives is read by the condition editor; this only binds it.
import { computed } from 'vue'
import type { FactOption } from '../core/catalogue.js'
import { operandOf, type Clause } from '../core/condition.js'
import type { Translate } from '../core/i18n.js'
import type { Names } from '../core/names.js'
import { literalText } from '../core/values.js'
import IntervalInput from './IntervalInput.vue'
import type { ConditionEditor } from './useCondition.js'
import NumberInput from './NumberInput.vue'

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
const valuesOf = (clause: Clause) => (clause.values ?? []).map(literalText)
const isNumber = (clause: Clause) =>
  ['int', 'double'].includes(props.condition.factOf(clause.fact)?.valueType ?? '')
</script>

<template>
  <div class="ma-condition" :data-invalid="problem ? '' : undefined">
    <template v-if="condition.asClauses.value">
      <div v-if="clauses.length > 1" class="ma-combinator" role="group" :aria-label="t('condition.match')">
        <button
          type="button"
          class="ma-combinator-option"
          data-combinator="all"
          :aria-pressed="condition.combinator.value === 'all'"
          :data-active="condition.combinator.value === 'all' ? '' : undefined"
          @click="condition.setCombinator('all')"
        >
          {{ t('condition.match.all') }}
        </button>
        <button
          type="button"
          class="ma-combinator-option"
          data-combinator="any"
          :aria-pressed="condition.combinator.value === 'any'"
          :data-active="condition.combinator.value === 'any' ? '' : undefined"
          @click="condition.setCombinator('any')"
        >
          {{ t('condition.match.any') }}
        </button>
      </div>
      <p v-if="clauses.length === 0" class="ma-empty">{{ t('condition.none') }}</p>
      <div
        v-for="(clause, index) in clauses"
        :key="index"
        class="ma-clause"
        :data-incomplete="condition.incomplete.value.includes(index) ? '' : undefined"
      >
        <span v-if="index > 0" :class="condition.combinator.value === 'any' ? 'ma-or' : 'ma-and'">
          {{ t(condition.combinator.value === 'any' ? 'condition.or' : 'condition.and') }}
        </span>
        <select
          :aria-label="t('condition.fact')"
          :value="clause.fact"
          @change="condition.update(index, { fact: ($event.target as HTMLSelectElement).value })"
        >
          <option v-if="!usable.some((f) => f.path === clause.fact)" :value="clause.fact">
            {{ names.fact(subject, clause.fact) }}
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
            :value="literalText(clause.value)"
            @change="condition.setValue(index, ($event.target as HTMLSelectElement).value)"
          >
            <option value="" disabled />
            <option v-for="v in condition.factOf(clause.fact)?.values" :key="v" :value="v">
              {{ names.value(subject, clause.fact, v) }}
            </option>
          </select>
          <NumberInput
            v-else-if="isNumber(clause) && !['contains', 'starts_with', 'ends_with'].includes(clause.op)"
            :step="condition.factOf(clause.fact)?.valueType === 'int' ? 1 : 'any'"
            :aria-label="t('condition.value')"
            :model-value="clause.value"
            @update:model-value="condition.setValue(index, $event)"
          />
          <input
            v-else
            type="text"
            :aria-label="t('condition.value')"
            :value="literalText(clause.value)"
            @input="condition.setValue(index, ($event.target as HTMLInputElement).value)"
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
                @change="condition.toggle(index, v, ($event.target as HTMLInputElement).checked)"
              />
              {{ names.value(subject, clause.fact, v) }}
            </label>
          </span>
          <input
            v-else
            type="text"
            :aria-label="t('condition.value')"
            :value="valuesOf(clause).join(', ')"
            @change="condition.setValue(index, ($event.target as HTMLInputElement).value)"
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
          :value="condition.momentField(clause)"
          @input="condition.setValue(index, ($event.target as HTMLInputElement).value)"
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
