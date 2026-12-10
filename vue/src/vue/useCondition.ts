// A condition as clauses a person edits: each a fact, an operator and a
// value. The CEL is written from the clauses whole — one that still lacks
// its value, or holds one of another type, is kept here and left out of it
// — and read back into them when it changes from outside (another version,
// the AI's proposal). A condition that is more than clauses is edited as
// its text.

import { computed, ref, toValue, watch, type MaybeRefOrGetter } from 'vue'
import type { FactOption } from '../core/catalogue.js'
import {
  clauseProblem,
  operandOf,
  operatorsOf,
  readConditionGroup,
  writeCondition,
  type Clause,
  type Combinator,
  type Operator,
} from '../core/condition.js'
import { momentFromInput, momentToInput, parseList, parseLiteral } from '../core/values.js'

export interface ConditionOptions {
  /** The condition, as the rule holds it. */
  condition: MaybeRefOrGetter<string | null | undefined>
  /** Called with the condition to hold: none for no clause. */
  set: (condition: string | null) => void
  /** The facts a clause may be about: what a picker offers. */
  facts: MaybeRefOrGetter<FactOption[]>
  /** The fact a path reaches, whether a picker offers it or not: what a
   * clause's literals are written for. The offered ones by default. */
  factOf?: (path: string) => FactOption | undefined
  /** The time zone a moment is typed in: the rule's. UTC by default. */
  timeZone?: MaybeRefOrGetter<string | undefined>
}

export function useCondition(options: ConditionOptions) {
  const facts = computed(() => toValue(options.facts))
  const factOf = (path: string) => options.factOf?.(path) ?? facts.value.find((f) => f.path === path)
  const typeOf = (path: string) => factOf(path)?.valueType
  const zone = () => toValue(options.timeZone) ?? 'UTC'
  const initial = readConditionGroup(toValue(options.condition))
  const clauses = ref<Clause[] | null>(initial ? initial.clauses : null)
  const combinator = ref<Combinator>(initial?.match ?? 'all')
  let written: string | null | undefined = toValue(options.condition) ?? null

  watch(
    () => toValue(options.condition) ?? null,
    (condition) => {
      if (condition === written) return
      written = condition
      const group = readConditionGroup(condition)
      clauses.value = group ? group.clauses : null
      if (group) combinator.value = group.match
    },
  )

  function write(next: Clause[], match: Combinator = combinator.value) {
    clauses.value = next
    combinator.value = next.length === 0 ? 'all' : match
    written = writeCondition(next, typeOf, combinator.value)
    options.set(written)
  }

  /** Switches how clauses combine (`all` = `&&`, `any` = `||`). */
  function setCombinator(next: Combinator) {
    if (combinator.value === next) return
    combinator.value = next
    if (clauses.value) write(clauses.value, next)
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

  /** The clause's value, as typed in its field: read for its fact's type.
   * A value that does not read is kept as typed, and named a problem. */
  function setValue(index: number, raw: string) {
    const clause = clauses.value?.[index]
    if (!clause) return
    if (operandOf(clause.op) === 'moment') update(index, { value: momentFromInput(raw, zone()) ?? raw })
    else if (operandOf(clause.op) === 'many') update(index, { values: parseList(raw, typeOf(clause.fact)) })
    else update(index, { value: parseLiteral(raw, typeOf(clause.fact)) })
  }

  /** One of an enum's values put in or taken out of the clause's list. */
  function toggle(index: number, value: string, on: boolean) {
    const clause = clauses.value?.[index]
    if (!clause) return
    const values = (clause.values ?? []).filter((v) => v !== value)
    update(index, { values: on ? [...values, value] : values })
  }

  /** A clause's moment, as the rule's time zone's wall time a field shows. */
  const momentField = (clause: Clause) =>
    momentToInput(typeof clause.value === 'string' ? clause.value : undefined, zone())

  function remove(index: number) {
    write((clauses.value ?? []).filter((_, i) => i !== index))
  }

  /** The condition as text: read into clauses when it is such. */
  function setText(condition: string) {
    const trimmed = condition.trim() === '' ? null : condition
    written = trimmed
    const group = readConditionGroup(trimmed)
    clauses.value = group ? group.clauses : null
    if (group) combinator.value = group.match
    options.set(trimmed)
  }

  /** The clauses that lack their value, or hold one of another type: kept
   * here, and out of the rule. */
  const incomplete = computed(() =>
    (clauses.value ?? []).flatMap((c, i) => (clauseProblem(c, typeOf(c.fact)) ? [i] : [])),
  )

  return {
    clauses,
    combinator,
    setCombinator,
    asClauses,
    text,
    factOf,
    operatorsFor,
    add,
    update,
    setValue,
    toggle,
    momentField,
    remove,
    setText,
    incomplete,
  }
}

export type ConditionEditor = ReturnType<typeof useCondition>
