// A condition as clauses a person edits: each a fact, an operator and a
// value. The CEL is written from the clauses whole — one that still lacks
// its value is kept here and left out of it — and read back into them
// when it changes from outside (another version, the AI's proposal). A
// condition that is more than clauses is edited as its text.

import { computed, ref, toValue, watch, type MaybeRefOrGetter } from 'vue'
import type { FactOption } from '../core/catalogue.js'
import {
  clauseProblem,
  operandOf,
  operatorsOf,
  readCondition,
  writeCondition,
  type Clause,
  type Operator,
} from '../core/condition.js'

export interface ConditionOptions {
  /** The condition, as the rule holds it. */
  condition: MaybeRefOrGetter<string | null | undefined>
  /** Called with the condition to hold: none for no clause. */
  set: (condition: string | null) => void
  /** The facts a clause may be about. */
  facts: MaybeRefOrGetter<FactOption[]>
}

export function useCondition(options: ConditionOptions) {
  const facts = computed(() => toValue(options.facts))
  const factOf = (path: string) => facts.value.find((f) => f.path === path)
  const clauses = ref<Clause[] | null>(readCondition(toValue(options.condition)))
  let written: string | null | undefined = toValue(options.condition) ?? null

  watch(
    () => toValue(options.condition) ?? null,
    (condition) => {
      if (condition === written) return
      written = condition
      clauses.value = readCondition(condition)
    },
  )

  function write(next: Clause[]) {
    clauses.value = next
    written = writeCondition(next, (path) => factOf(path)?.valueType)
    options.set(written)
  }

  /** The condition is clauses an editor draws; false while it is text. */
  const asClauses = computed(() => clauses.value !== null)
  /** The condition's text, as the rule holds it. */
  const text = computed(() => toValue(options.condition) ?? '')

  /** The operators a fact takes. */
  const operatorsFor = (path: string): Operator[] => {
    const fact = factOf(path)
    return fact ? operatorsOf(fact) : []
  }

  /** A clause about `path` — the first fact when none — with its first
   * operator, and no value yet. */
  function add(path?: string) {
    const fact = path ? factOf(path) : facts.value.find((f) => f.valueType != null)
    if (!fact) return
    write([...(clauses.value ?? []), { fact: fact.path, op: operatorsOf(fact)[0] ?? 'eq' }])
  }

  /** The clause at `index`, changed: a new fact starts over with its first
   * operator; a new operator keeps a value only of the same kind. */
  function update(index: number, change: Partial<Clause>) {
    const list = [...(clauses.value ?? [])]
    const old = list[index]
    if (!old) return
    let next: Clause = { ...old, ...change }
    if (change.fact !== undefined && change.fact !== old.fact)
      next = { fact: change.fact, op: operatorsFor(change.fact)[0] ?? 'eq' }
    else if (change.op !== undefined && !('value' in change) && !('values' in change))
      next = operandOf(change.op) === operandOf(old.op) ? next : { fact: next.fact, op: change.op }
    list[index] = next
    write(list)
  }

  function remove(index: number) {
    write((clauses.value ?? []).filter((_, i) => i !== index))
  }

  /** The condition as text: read into clauses when it is such. */
  function setText(condition: string) {
    const trimmed = condition.trim() === '' ? null : condition
    written = trimmed
    clauses.value = readCondition(trimmed)
    options.set(trimmed)
  }

  /** The clauses that lack their value: kept here, and out of the rule. */
  const incomplete = computed(() => (clauses.value ?? []).flatMap((c, i) => (clauseProblem(c) ? [i] : [])))

  return { clauses, asClauses, text, factOf, operatorsFor, add, update, remove, setText, incomplete }
}

export type ConditionEditor = ReturnType<typeof useCondition>
