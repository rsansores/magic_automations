// A rule's own calculated facts as an editor builds them: each a name and a
// formula — an aggregation of the rows of a related list (how many, their
// sum, average, least, greatest or latest value of a field), of the rows a
// filter keeps, within a window of their time; a field of the subject's own
// row; a number; or arithmetic of two formulas. What a picker offers is what the crate takes
// (`Facts::define`), and every function here returns a new value and leaves
// the one it was given as it was.

import { factAt, factsOf, subjectOf, type FactOption } from './catalogue.js'
import { readConditionGroup, writeCondition } from './condition.js'
import type {
  Action,
  AggregateFunction,
  Aggregation,
  CalculatedFact,
  Definition,
  Formula,
  ListedFact,
  Listing,
  TimeWindow,
  ValueType,
} from './contract/types.js'
import { pieceText, pieces } from './rule.js'

/** What an aggregation makes of the rows, in the order a picker offers. */
export const FUNCTIONS: readonly AggregateFunction[] = ['count', 'sum', 'avg', 'min', 'max', 'last']

/** Arithmetic between two formulas, as the crate's JSON names it. */
export type Arithmetic = 'add' | 'subtract' | 'multiply' | 'divide'
export const ARITHMETIC: readonly Arithmetic[] = ['add', 'subtract', 'multiply', 'divide']

/** The most calculated facts a rule has of its own. */
export const MOST_FACTS = 16
/** The most aggregations, fields and numbers one formula has. */
export const MOST_TERMS = 16

/** An ASCII letter or `_`, then letters, digits and `_`. */
export const NAME = /^[A-Za-z_][A-Za-z0-9_]*$/

/** The words CEL reserves, which name no fact. */
export const RESERVED: readonly string[] = [
  'as',
  'break',
  'const',
  'continue',
  'else',
  'false',
  'for',
  'function',
  'if',
  'import',
  'in',
  'let',
  'loop',
  'namespace',
  'null',
  'package',
  'return',
  'true',
  'var',
  'void',
  'while',
]

/** Whether `name` can name a calculated fact: an ASCII letter or `_`, then
 * letters, digits and `_`, no reserved word, and not `now`. */
export function isFactName(name: string): boolean {
  return NAME.test(name) && name !== 'now' && !RESERVED.includes(name)
}

/** A list of rows a calculated fact can aggregate: a path of relations
 * from the rule's subject, at least one of which leads to many rows. */
export interface ListOption {
  /** The path: `invoices_by_customer`, `customer.invoices_by_customer`. */
  path: string
  /** The subject of its rows. */
  element: string
  description: string | null
}

/** The lists a calculated fact of `subject` can aggregate, nearest first:
 * every path of relations as far as `depth` (2 by default) whose last
 * relation leads to many rows. */
export function listsOf(listing: Listing, subject: string, options: { depth?: number } = {}): ListOption[] {
  const depth = options.depth ?? 2
  const found: ListOption[] = []
  let level = [{ at: subject, via: [] as string[] }]
  for (let hops = 0; hops < depth && level.length > 0; hops++) {
    const next: typeof level = []
    for (const { at, via } of level)
      for (const relation of subjectOf(listing, at)?.relations ?? []) {
        const path = [...via, relation.name]
        if (relation.many)
          found.push({ path: path.join('.'), element: relation.target, description: relation.description })
        next.push({ at: relation.target, via: path })
      }
    level = next
  }
  return found
}

/** What `path` walks from `subject`: the subject of the rows it reaches and
 * whether it is a list — one relation of it leads to many rows; or why it
 * is none. */
export function walkList(
  listing: Listing,
  subject: string,
  path: string,
): { element: string } | 'unknown_list' | 'not_a_list' {
  let at = subject
  let many = false
  for (const name of path.split('.')) {
    const relation = subjectOf(listing, at)?.relations.find((r) => r.name === name)
    if (!relation) return 'unknown_list'
    many ||= relation.many
    at = relation.target
  }
  return many ? { element: at } : 'not_a_list'
}

/** The fields of a row of `element`, its own and those of the rows its
 * many-to-one relations reach, as far as `depth`: what a calculated fact's
 * field, time and filter name — the database reads them, keyed values
 * among them. A calculated or computed fact is none of them. */
export function rowFieldsOf(listing: Listing, element: string, depth = 2): FactOption[] {
  return factsOf(listing, element, { depth }).filter((f) => f.kind === 'field' || f.kind === 'keyed')
}

/** Whether a field is a moment a window and `last` go by: a column, never a
 * keyed value. */
export const isTime = (f: FactOption) =>
  f.kind === 'field' && (f.fieldType === 'timestamp' || f.fieldType === 'date')

/** The times a row of `list` is dated by: its timestamp and date fields. */
export function timesOf(listing: Listing, subject: string, list: string, depth = 2): FactOption[] {
  const walked = walkList(listing, subject, list)
  return typeof walked === 'string' ? [] : rowFieldsOf(listing, walked.element, depth).filter(isTime)
}

/** The fields `fn` takes of a row of `list`: none for a count, a number for
 * a sum or an average, any that has a value for the rest — for `last`,
 * when the rows have a time to go by. */
export function fieldsFor(
  listing: Listing,
  subject: string,
  list: string,
  fn: AggregateFunction,
  depth = 2,
): FactOption[] {
  const walked = walkList(listing, subject, list)
  if (typeof walked === 'string' || fn === 'count') return []
  const fields = rowFieldsOf(listing, walked.element, depth)
  if (fn === 'sum' || fn === 'avg')
    return fields.filter((f) => f.valueType === 'int' || f.valueType === 'double')
  if (fn === 'last' && !fields.some(isTime)) return []
  return fields.filter((f) => f.valueType != null)
}

/** A field of a row of `list`, by its path from the row; undefined when it
 * is no field there. */
export function rowField(
  listing: Listing,
  subject: string,
  list: string,
  path: string,
): FactOption | undefined {
  const walked = walkList(listing, subject, list)
  if (typeof walked === 'string') return undefined
  return rowFieldsOf(listing, walked.element, path.split('.').length - 1).find((f) => f.path === path)
}

/** The fields of the subject's own row a formula can name: its columns
 * that have a value — no relation, no keyed value, no fact defined — and,
 * where arithmetic takes them, only numbers. */
export function columnsOf(listing: Listing, subject: string, numbers = false): FactOption[] {
  return factsOf(listing, subject, { depth: 0 }).filter(
    (f) => f.kind === 'field' && (!numbers || f.valueType === 'int' || f.valueType === 'double'),
  )
}

/** The column `name` of the subject's own row; undefined when it is none. */
export function columnOf(listing: Listing, subject: string, name: string): FactOption | undefined {
  return columnsOf(listing, subject).find((f) => f.path === name)
}

// ---------------------------------------------------------------- windows

/** A window's unit: hours, days, or the same weekday of weeks. */
export type WindowUnit = 'h' | 'd' | 'sw'
export const WINDOW_UNITS: readonly WindowUnit[] = ['h', 'd', 'sw']

/** A window, read. */
export interface WindowLength {
  n: number
  unit: WindowUnit
}

const WINDOW_BOUNDS: Record<WindowUnit, [number, number]> = {
  h: [1, 876_000],
  d: [0, 36_500],
  sw: [1, 5_200],
}

/** `30d` read; null for what the crate takes as no window: `<n>h`, `<n>d` or
 * `<n>sw`, `n` from 1 (0 for days) to a hundred years. */
export function parseWindow(text: string | null | undefined): WindowLength | null {
  const match = /^(0|[1-9]\d*)(h|d|sw)$/.exec(text ?? '')
  if (!match) return null
  const window = { n: Number(match[1]), unit: match[2] as WindowUnit }
  const [least, most] = WINDOW_BOUNDS[window.unit]
  return window.n >= least && window.n <= most ? window : null
}

/** `30d`. */
export function windowOf(window: WindowLength): TimeWindow {
  return `${window.n}${window.unit}`
}

// ---------------------------------------------------------------- the tree

/** Where a term is in a formula: from the top, the side of each arithmetic
 * on the way, 0 the left and 1 the right. */
export type TermPath = readonly (0 | 1)[]

/** A formula's arithmetic, or null for an aggregation, a field or a number. */
export function arithmeticOf(formula: Formula): Arithmetic | null {
  for (const op of ARITHMETIC) if (op in formula) return op
  return null
}

/** The two sides of an arithmetic; null for an aggregation, a field or a
 * number. */
export function sidesOf(formula: Formula): [Formula, Formula] | null {
  const op = arithmeticOf(formula)
  return op ? (formula as Record<Arithmetic, [Formula, Formula]>)[op] : null
}

/** The formula `op` makes of `left` and `right`. */
export function arithmetic(op: Arithmetic, left: Formula, right: Formula): Formula {
  return { [op]: [left, right] } as Formula
}

/** The term at `path`, if there is one. */
export function termAt(formula: Formula, path: TermPath): Formula | undefined {
  let at: Formula | undefined = formula
  for (const side of path) at = at && sidesOf(at)?.[side]
  return at
}

/** `formula` with the term at `path` replaced by `term`. */
export function replaceTerm(formula: Formula, path: TermPath, term: Formula): Formula {
  const [side, ...rest] = path
  if (side === undefined) return term
  const sides = sidesOf(formula)
  const op = arithmeticOf(formula)
  if (!sides || !op) return formula
  const next: [Formula, Formula] = [...sides]
  next[side] = replaceTerm(sides[side], rest, term)
  return arithmetic(op, ...next)
}

/** Where the term at `path` is, as the crate names a part of a calculated
 * fact: `.formula.divide[0].aggregate`, `.formula.field`, `.formula.number`. */
export function termPart(formula: Formula, path: TermPath): string {
  let part = '.formula'
  let at: Formula | undefined = formula
  for (const side of path) {
    const op = at && arithmeticOf(at)
    if (!op || !at) break
    part += `.${op}[${side}]`
    at = sidesOf(at)![side]
  }
  if (at && 'aggregate' in at) return `${part}.aggregate`
  if (at && 'field' in at) return `${part}.field`
  if (at && 'number' in at) return `${part}.number`
  return part
}

/** Every aggregation, field and number of a formula, each with its path,
 * left to right. */
export function termsOf(formula: Formula): { term: Formula; path: (0 | 1)[] }[] {
  const sides = sidesOf(formula)
  if (!sides) return [{ term: formula, path: [] }]
  return sides.flatMap((side, i) =>
    termsOf(side).map(({ term, path }) => ({ term, path: [i as 0 | 1, ...path] })),
  )
}

/** Every part of a calculated fact an editor draws a field for, as the
 * crate names them under `facts[<index>]`: its name, its formula, and each
 * term and part of an aggregation. */
export function factParts(fact: CalculatedFact): string[] {
  const parts = ['.name', '.formula']
  const walk = (formula: Formula, path: (0 | 1)[]) => {
    const sides = sidesOf(formula)
    if (sides) {
      sides.forEach((side, i) => walk(side, [...path, i as 0 | 1]))
      return
    }
    const part = termPart(fact.formula, path)
    parts.push(part)
    if (part.endsWith('.aggregate'))
      for (const field of ['list', 'field', 'filter', 'window', 'time']) parts.push(`${part}.${field}`)
  }
  walk(fact.formula, [])
  return parts
}

// ---------------------------------------------------------------- types

/** The type of a formula's values, as the crate types it: a count an `int`,
 * a sum an `int` over integers and a `double` otherwise, an average a
 * `double`, the rest their field's type, a field of the row its own, and
 * arithmetic and numbers a `double`; null when it does not type. */
export function valueTypeOf(listing: Listing, subject: string, formula: Formula): ValueType | null {
  if ('field' in formula) return columnOf(listing, subject, formula.field)?.valueType ?? null
  if (!('aggregate' in formula)) return 'double'
  const a = formula.aggregate
  if (a.function === 'count') return 'int'
  const field = a.field ? rowField(listing, subject, a.list, a.field)?.valueType : null
  if (field == null) return null
  if (a.function === 'sum') return field === 'int' ? 'int' : 'double'
  if (a.function === 'avg') return 'double'
  return field
}

/** The listing with the rule's own calculated facts on its subject, each
 * as the crate lists a calculated fact: what its conditions, questions and
 * texts can name. `only` keeps those whose index it holds. */
export function withRuleFacts(
  listing: Listing,
  definition: Definition,
  only?: (index: number) => boolean,
): Listing {
  const own = (definition.facts ?? []).filter((_, i) => only?.(i) ?? true)
  if (own.length === 0) return listing
  return {
    ...listing,
    subjects: listing.subjects.map((s) =>
      s.name !== definition.subject
        ? s
        : {
            ...s,
            facts: [
              ...s.facts,
              ...own.map((f): ListedFact => ({
                name: f.name,
                kind: 'calculated',
                value_type: valueTypeOf(listing, definition.subject, f.formula),
                field_type: null,
                values: [],
                nullable: true,
                description: null,
              })),
            ],
          },
    ),
  }
}

// ---------------------------------------------------------------- building

/** A count of the first list `subject` has, or of none: what an editor
 * starts a term with. */
export function newAggregation(listing: Listing, subject: string): Formula {
  return { aggregate: { function: 'count', list: listsOf(listing, subject)[0]?.path ?? '' } }
}

/** Whether `name` is taken on the rule's subject: by a field, a relation or
 * a fact of the catalogue, or by another of its own facts. */
export function nameTaken(listing: Listing, definition: Definition, name: string, except?: number): boolean {
  const subject = subjectOf(listing, definition.subject)
  return (
    (subject?.facts.some((f) => f.name === name) ?? false) ||
    (subject?.relations.some((r) => r.name === name) ?? false) ||
    (definition.facts ?? []).some((f, i) => i !== except && f.name === name)
  )
}

/** The first number of the subject's own row, else its first field, or
 * none: what a term that is a field starts with. */
export function newField(listing: Listing, subject: string, numbers = false): Formula {
  const first = columnsOf(listing, subject, true)[0] ?? (numbers ? undefined : columnsOf(listing, subject)[0])
  return { field: first?.path ?? '' }
}

/** A name for a new fact that nothing of the subject has: `fact_1`,
 * `fact_2`… */
export function freeName(listing: Listing, definition: Definition, base = 'fact'): string {
  for (let n = 1; ; n++) if (!nameTaken(listing, definition, `${base}_${n}`)) return `${base}_${n}`
}

/** The aggregation `a` as it is once its function is `fn`: a count takes no
 * field, and another function the field it had if it takes it, else the
 * first it takes; `last` goes by a time. */
export function withFunction(
  listing: Listing,
  subject: string,
  a: Aggregation,
  fn: AggregateFunction,
): Aggregation {
  const fields = fieldsFor(listing, subject, a.list, fn)
  const next: Aggregation = { ...a, function: fn }
  if (fn === 'count') delete next.field
  else if (!fields.some((f) => f.path === a.field)) {
    // A key says little summed or picked: another field first.
    const key = (f: FactOption) => f.name === 'id' || f.name.endsWith('_id')
    const first = fields.find((f) => !key(f)) ?? fields[0]
    if (first) next.field = first.path
    else delete next.field
  }
  if (fn === 'last' && !next.time) {
    const time = timesOf(listing, subject, a.list)[0]
    if (time) next.time = time.path
  }
  return next
}

/** The aggregation `a` over another list: what named a row of the old one
 * — its field, its time, its filter — starts over. */
export function withList(listing: Listing, subject: string, a: Aggregation, list: string): Aggregation {
  const next: Aggregation = { function: a.function, list }
  if (a.window) next.window = a.window
  const time = a.window || a.function === 'last' ? timesOf(listing, subject, list)[0] : undefined
  if (time) next.time = time.path
  return withFunction(listing, subject, next, a.function)
}

/** The aggregation `a` within `window`, or over all time for none: a window
 * goes by a time, the first the rows have when it had none. */
export function withWindow(
  listing: Listing,
  subject: string,
  a: Aggregation,
  window: TimeWindow | null,
): Aggregation {
  const next: Aggregation = { ...a }
  if (window == null) {
    delete next.window
    if (a.function !== 'last') delete next.time
    return next
  }
  next.window = window
  if (!next.time) {
    const time = timesOf(listing, subject, a.list)[0]
    if (time) next.time = time.path
  }
  return next
}

/** The rule with its `index`th fact named `name`, and — when `from`, the
 * name its uses say (its name by default), and `name` are both its own to
 * have — what named it renamed with it: the clauses of its conditions, the
 * facts told the AI and every `{{…}}`. A condition that does not read as
 * clauses is left as written. A field that types a name a keystroke at a
 * time renames from the name it started with, so a name on the way that is
 * taken or no name cuts nothing loose. */
export function renameFact(
  listing: Listing,
  definition: Definition,
  index: number,
  name: string,
  from?: string,
): Definition {
  const facts = definition.facts ?? []
  const old = facts[index]
  if (!old) return definition
  const was = from ?? old.name
  const renamed: Definition = {
    ...definition,
    facts: facts.map((f, i) => (i === index ? { ...f, name } : f)),
  }
  const own = (n: string, d: Definition) => isFactName(n) && !nameTaken(listing, d, n, index)
  if (was === name || !own(was, renamed) || !own(name, renamed)) return renamed
  const types = withRuleFacts(listing, renamed)
  const typeOf = (path: string) => factAt(types, renamed.subject, path)?.valueType
  const condition = (cel: string | null | undefined) => {
    const group = readConditionGroup(cel)
    if (!group || !group.clauses.some((c) => c.fact === was)) return cel
    return writeCondition(
      group.clauses.map((c) => (c.fact === was ? { ...c, fact: name } : c)),
      typeOf,
      group.match,
    )
  }
  const text = (value: string) =>
    pieces(value).some((p) => 'name' in p && p.name === was)
      ? pieces(value)
          .map((p) => pieceText('name' in p && p.name === was ? { ...p, name } : p))
          .join('')
      : value
  const told = (list: string[]) => list.map((f) => (f === was ? name : f))
  const deep = (value: unknown): unknown =>
    typeof value === 'string'
      ? text(value)
      : Array.isArray(value)
        ? value.map(deep)
        : value && typeof value === 'object'
          ? Object.fromEntries(Object.entries(value).map(([k, v]) => [k, deep(v)]))
          : value
  const action = (a: Action): Action => {
    const next = deep(a) as Action
    if (next.do === 'ask') next.facts = told(a.do === 'ask' ? a.facts : [])
    if (next.do === 'follow_up' && a.do === 'follow_up') next.recheck = condition(a.recheck) ?? null
    if ('then' in next && 'then' in a) next.then = a.then.map(action)
    return next
  }
  return {
    ...renamed,
    condition: condition(renamed.condition) ?? null,
    ...(renamed.ask
      ? {
          ask: {
            ...renamed.ask,
            question: text(renamed.ask.question),
            facts: told(renamed.ask.facts),
          },
        }
      : {}),
    actions: renamed.actions.map(action),
  }
}
