<script setup lang="ts">
// One term of a calculated fact's formula: related rows — what is made of
// them, of which list, of what field, the rows a filter keeps, within what
// time — a field of the subject's own row, or a number; or arithmetic
// between two terms, each drawn by this same view. Every change is the rule
// editor's.
import { computed } from 'vue'
import {
  ARITHMETIC,
  FUNCTIONS,
  WINDOW_UNITS,
  arithmeticOf,
  parseWindow,
  termPart,
  windowOf,
  type Arithmetic,
  type WindowUnit,
} from '../core/formula.js'
import type { AggregateFunction } from '../core/contract/types.js'
import ConditionClauses from './ConditionClauses.vue'
import NumberInput from './NumberInput.vue'
import type { RuleEditor } from './useRuleEditor.js'

const props = defineProps<{ editor: RuleEditor; index: number; path: readonly (0 | 1)[] }>()
const e = props.editor
const term = computed(() => e.term(props.index, props.path))
const op = computed(() => (term.value ? arithmeticOf(term.value) : null))
const aggregate = computed(() => (term.value && 'aggregate' in term.value ? term.value.aggregate : null))
const column = computed(() => (term.value && 'field' in term.value ? term.value.field : null))
const kind = computed(() => (aggregate.value ? 'aggregate' : column.value != null ? 'field' : 'number'))
const subject = computed(() => e.draft.value.subject)
const element = computed(() => e.elementAt(props.index, props.path))
/** Where this term is, as the crate names a part of the rule. */
const part = computed(() => {
  const fact = e.ownFacts.value[props.index]
  return fact ? `facts[${props.index}]${termPart(fact.formula, props.path)}` : ''
})
const problem = (field?: string) => e.problemAt(field ? `${part.value}.${field}` : part.value)
const window = computed(() => parseWindow(aggregate.value?.window))
/** The window's unit as picked, `''` for all time — kept whatever its count
 * says, so a count being typed never changes it — and its count as typed. */
const unit = computed(() => {
  const text = aggregate.value?.window
  if (text == null) return ''
  return (/(sw|h|d)$/.exec(text)?.[1] as WindowUnit | undefined) ?? 'd'
})
const count = computed(() => aggregate.value?.window?.replace(/(sw|h|d)$/, '') ?? '')
const setUnit = (value: string) =>
  e.setWindow(
    props.index,
    props.path,
    value === ''
      ? null
      : windowOf({
          n: window.value?.n ?? (value === 'h' ? 24 : value === 'sw' ? 4 : 30),
          unit: value as WindowUnit,
        }),
  )
const setCount = (text: string) => e.setWindow(props.index, props.path, `${text.trim()}${unit.value}`)
const side = (i: 0 | 1) => [...props.path, i]
</script>

<template>
  <div v-if="op" class="ma-arithmetic">
    <template v-for="i in [0, 1] as const" :key="i">
      <select
        v-if="i === 1"
        class="ma-operator"
        :aria-label="e.t('calculated.combine')"
        :value="op"
        @change="e.setArithmetic(index, path, ($event.target as HTMLSelectElement).value as Arithmetic)"
      >
        <option v-for="o in ARITHMETIC" :key="o" :value="o">{{ e.t(`arithmetic.${o}`) }}</option>
      </select>
      <div class="ma-side">
        <FormulaTerm :key="`${index}:${side(i).join('')}`" :editor="editor" :index="index" :path="side(i)" />
        <button type="button" class="ma-remove" @click="e.keepSide(index, side(i))">
          {{ e.t('calculated.keep') }}
        </button>
      </div>
    </template>
  </div>
  <div v-else-if="term" class="ma-term" :data-invalid="problem() ? '' : undefined">
    <select
      :aria-label="e.t('calculated.term')"
      :value="kind"
      @change="
        e.setTermKind(
          index,
          path,
          ($event.target as HTMLSelectElement).value as 'aggregate' | 'field' | 'number',
        )
      "
    >
      <option value="aggregate">{{ e.t('calculated.term.aggregate') }}</option>
      <option value="field">{{ e.t('calculated.term.field') }}</option>
      <option value="number">{{ e.t('calculated.term.number') }}</option>
    </select>
    <template v-if="aggregate">
      <label class="ma-field">
        <span class="ma-label">{{ e.t('calculated.function') }}</span>
        <select
          :value="aggregate.function"
          @change="
            e.setFunction(index, path, ($event.target as HTMLSelectElement).value as AggregateFunction)
          "
        >
          <option v-for="fn in FUNCTIONS" :key="fn" :value="fn">{{ e.t(`function.${fn}`) }}</option>
        </select>
      </label>
      <label class="ma-field" :data-invalid="problem('list') ? '' : undefined">
        <span class="ma-label">{{ e.t('calculated.list') }}</span>
        <select
          :value="aggregate.list"
          @change="e.setList(index, path, ($event.target as HTMLSelectElement).value)"
        >
          <option v-if="!e.listsAt(index).some((l) => l.path === aggregate!.list)" :value="aggregate.list">
            {{ e.names.value.list(subject, aggregate.list) }}
          </option>
          <option v-for="list in e.listsAt(index)" :key="list.path" :value="list.path">
            {{ e.names.value.list(subject, list.path) }}
          </option>
        </select>
        <span v-if="problem('list')" class="ma-problem" role="alert">{{ problem('list') }}</span>
      </label>
      <label
        v-if="aggregate.function !== 'count' || aggregate.field != null"
        class="ma-field"
        :data-invalid="problem('field') ? '' : undefined"
      >
        <span class="ma-label">{{ e.t('calculated.field') }}</span>
        <select
          :value="aggregate.field ?? ''"
          @change="e.setField(index, path, ($event.target as HTMLSelectElement).value)"
        >
          <option
            v-if="!e.fieldsAt(index, path).some((f) => f.path === aggregate!.field)"
            :value="aggregate.field ?? ''"
          >
            {{ aggregate.field ? e.names.value.fact(element, aggregate.field) : '' }}
          </option>
          <option v-for="f in e.fieldsAt(index, path)" :key="f.path" :value="f.path">
            {{ e.names.value.fact(element, f.path) }}
          </option>
        </select>
        <span v-if="problem('field')" class="ma-problem" role="alert">{{ problem('field') }}</span>
      </label>
      <div class="ma-field ma-filter" :data-invalid="problem('filter') ? '' : undefined">
        <span class="ma-label">{{ e.t('calculated.filter') }}</span>
        <ConditionClauses
          :condition="e.filter(index, path)"
          :facts="e.filterFacts(index, path)"
          :subject="element"
          :t="e.t"
          :names="e.names.value"
          :problem="problem('filter')"
        />
      </div>
      <div class="ma-field ma-window" :data-invalid="problem('window') ? '' : undefined">
        <span class="ma-label">{{ e.t('calculated.window') }}</span>
        <NumberInput
          v-if="unit !== ''"
          :min="unit === 'd' ? 0 : 1"
          step="1"
          :aria-label="e.t('calculated.window.n')"
          :model-value="count"
          @update:model-value="setCount($event)"
        />
        <select
          :aria-label="e.t('calculated.window')"
          :value="unit"
          @change="setUnit(($event.target as HTMLSelectElement).value)"
        >
          <option value="">{{ e.t('calculated.window.all') }}</option>
          <option v-for="u in WINDOW_UNITS" :key="u" :value="u">{{ e.t(`window.${u}`) }}</option>
        </select>
        <span v-if="problem('window')" class="ma-problem" role="alert">{{ problem('window') }}</span>
      </div>
      <label
        v-if="aggregate.window != null || aggregate.function === 'last' || aggregate.time != null"
        class="ma-field"
        :data-invalid="problem('time') ? '' : undefined"
      >
        <span class="ma-label">{{ e.t('calculated.time') }}</span>
        <select
          :value="aggregate.time ?? ''"
          @change="e.setTime(index, path, ($event.target as HTMLSelectElement).value)"
        >
          <option
            v-if="!e.timesAt(index, path).some((f) => f.path === aggregate!.time)"
            :value="aggregate.time ?? ''"
          >
            {{ aggregate.time ? e.names.value.fact(element, aggregate.time) : '' }}
          </option>
          <option v-for="f in e.timesAt(index, path)" :key="f.path" :value="f.path">
            {{ e.names.value.fact(element, f.path) }}
          </option>
        </select>
        <span v-if="problem('time')" class="ma-problem" role="alert">{{ problem('time') }}</span>
      </label>
    </template>
    <label v-else-if="column != null" class="ma-field" :data-invalid="problem() ? '' : undefined">
      <span class="ma-label">{{ e.t('calculated.column') }}</span>
      <select :value="column" @change="e.setColumn(index, path, ($event.target as HTMLSelectElement).value)">
        <option v-if="!e.columnsAt(index, path).some((f) => f.path === column)" :value="column">
          {{ column ? e.names.value.fact(subject, column) : '' }}
        </option>
        <option v-for="f in e.columnsAt(index, path)" :key="f.path" :value="f.path">
          {{ e.names.value.fact(subject, f.path) }}
        </option>
      </select>
    </label>
    <label v-else class="ma-field">
      <span class="ma-label">{{ e.t('calculated.number') }}</span>
      <NumberInput
        step="any"
        :model-value="'number' in term ? term.number : undefined"
        @update:model-value="e.setNumber(index, path, $event)"
      />
    </label>
    <span v-if="problem()" class="ma-problem" role="alert">{{ problem() }}</span>
    <select
      class="ma-combine"
      :aria-label="e.t('calculated.combine')"
      value=""
      @change="
        (event) => {
          const select = event.target as HTMLSelectElement
          if (select.value) e.combine(index, path, select.value as Arithmetic)
          select.value = ''
        }
      "
    >
      <option value="">{{ e.t('calculated.combine') }}</option>
      <option v-for="o in ARITHMETIC" :key="o" :value="o">{{ e.t(`arithmetic.${o}`) }}</option>
    </select>
  </div>
</template>
