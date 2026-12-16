// A rule's condition as a person builds it: clauses, each a fact, an
// operator and a value, joined by `&&` (all must hold) or `||` (any must
// hold) — and the CEL the crate checks and runs, written from them and read
// back into them.
//
// Only a condition that is such clauses joined by one combinator (`&&` or
// `||`) reads back; any other (mixed `&&`/`||`, an arithmetic, a function)
// is kept as the CEL it is, and an editor shows it as text. No condition is
// ever rewritten into another that means something else.

import type { FactOption } from './catalogue.js'
import { intervalOf, parseInterval, secondsOf, type Length } from './durations.js'
import { parseMoment } from './time.js'

export type Operator =
  | 'eq'
  | 'ne'
  | 'gt'
  | 'ge'
  | 'lt'
  | 'le'
  | 'in'
  | 'not_in'
  | 'is_true'
  | 'is_false'
  | 'is_null'
  | 'is_not_null'
  | 'contains'
  | 'starts_with'
  | 'ends_with'
  /** A moment longer ago than an interval: `x < now - duration("72h")`. */
  | 'older_than'
  /** A moment within the last interval: `x >= now - duration("72h")`. */
  | 'within_last'
  /** A moment before another: `x < timestamp("…")`. */
  | 'before'
  /** A moment after another: `x > timestamp("…")`. */
  | 'after'

/** A value a clause compares with. An integer too large for a number to
 * hold exactly is a bigint. */
export type Literal = string | number | bigint | boolean

/** One thing that must hold of a row. */
export interface Clause {
  /** The fact's path, from the rule's subject. */
  fact: string
  op: Operator
  /** The value it is compared with: a string, number or boolean; an
   * interval (`3d`) for `older_than` and `within_last`; an RFC 3339 moment
   * for `before` and `after`. None for an operator that takes none. */
  value?: Literal
  /** The values of `in` and `not_in`. */
  values?: Literal[]
}

/** How a group of clauses combines: every one (`&&`) or any one (`||`). */
export type Combinator = 'all' | 'any'

/** A condition group read from or written to CEL. */
export interface ConditionGroup {
  match: Combinator
  clauses: Clause[]
}

/** What an operator takes after the fact. */
export type Operand = 'none' | 'one' | 'many' | 'interval' | 'moment'

export function operandOf(op: Operator): Operand {
  switch (op) {
    case 'is_true':
    case 'is_false':
    case 'is_null':
    case 'is_not_null':
      return 'none'
    case 'in':
    case 'not_in':
      return 'many'
    case 'older_than':
    case 'within_last':
      return 'interval'
    case 'before':
    case 'after':
      return 'moment'
    default:
      return 'one'
  }
}

/** The operators a fact takes, by its type: a picker offers these. */
export function operatorsOf(fact: Pick<FactOption, 'valueType' | 'values' | 'nullable'>): Operator[] {
  const nulls: Operator[] = fact.nullable ? ['is_null', 'is_not_null'] : []
  switch (fact.valueType) {
    case 'bool':
      return ['is_true', 'is_false', ...nulls]
    case 'string':
      return fact.values.length > 0
        ? ['eq', 'ne', 'in', 'not_in', ...nulls]
        : ['eq', 'ne', 'in', 'not_in', 'contains', 'starts_with', 'ends_with', ...nulls]
    case 'int':
    case 'double':
      return ['eq', 'ne', 'gt', 'ge', 'lt', 'le', ...nulls]
    case 'timestamp':
      return ['older_than', 'within_last', 'before', 'after', ...nulls]
    default:
      return []
  }
}

// ---------------------------------------------------------------- writing

const COMPARE: Partial<Record<Operator, string>> = {
  eq: '==',
  ne: '!=',
  gt: '>',
  ge: '>=',
  lt: '<',
  le: '<=',
}

/** How CEL writes a duration: whole hours, minutes or seconds — it has no
 * days. */
function celDuration(length: Length): string {
  const seconds = secondsOf(length)
  const unit = seconds % 3_600 === 0 ? 'h' : seconds % 60 === 0 ? 'm' : 's'
  const n = seconds / { h: 3_600, m: 60, s: 1 }[unit]
  return `duration("${n}${unit}")`
}

/** A literal, written for a fact of `type`: a double always with its point,
 * since CEL compares an int with an int and a double with a double. */
function literal(value: Literal, type: string | null | undefined): string {
  if (typeof value === 'string') return JSON.stringify(value)
  if (typeof value === 'boolean' || typeof value === 'bigint') return String(value)
  if (type === 'double' && Number.isInteger(value)) return `${value}.0`
  return String(value)
}

/** Whether `value` is one a fact of `type` (`int`, `double`, `string`,
 * `bool`, `timestamp`) is compared with; any value but a non-finite number
 * when the type is not known. */
export function literalFits(value: Literal, type?: string | null): boolean {
  switch (type) {
    // CEL as the crate checks it compares an int with a double, either way.
    case 'int':
    case 'double':
      return typeof value === 'bigint' || (typeof value === 'number' && Number.isFinite(value))
    case 'string':
      return typeof value === 'string'
    case 'bool':
      return typeof value === 'boolean'
    default:
      return typeof value !== 'number' || Number.isFinite(value)
  }
}

/** Why a clause cannot be written, or null: it lacks its value, or holds
 * one that is no value of its fact's `type`, when it is known. */
export function clauseProblem(clause: Clause, type?: string | null): 'value' | 'values' | null {
  switch (operandOf(clause.op)) {
    case 'none':
      return null
    case 'many':
      return clause.values && clause.values.length > 0 && clause.values.every((v) => literalFits(v, type))
        ? null
        : 'values'
    case 'interval':
      return typeof clause.value === 'string' && parseInterval(clause.value) ? null : 'value'
    case 'moment':
      return typeof clause.value === 'string' && parseMoment(clause.value) != null ? null : 'value'
    case 'one': {
      const text = ['contains', 'starts_with', 'ends_with'].includes(clause.op) ? 'string' : type
      return clause.value === undefined || !literalFits(clause.value, text) ? 'value' : null
    }
  }
}

/** One clause in CEL, its literals written for the type `typeOf` says the
 * fact is (`int`, `double`…); undefined when the clause lacks its value. */
export function writeClause(
  clause: Clause,
  typeOf?: (path: string) => string | null | undefined,
): string | undefined {
  const { fact, op, value, values } = clause
  const type = typeOf?.(fact)
  if (clauseProblem(clause, type)) return undefined
  const list = () => `[${(values ?? []).map((v) => literal(v, type)).join(', ')}]`
  switch (op) {
    case 'is_true':
      return `${fact} == true`
    case 'is_false':
      return `${fact} == false`
    case 'is_null':
      return `${fact} == null`
    case 'is_not_null':
      return `${fact} != null`
    case 'in':
      return `${fact} in ${list()}`
    case 'not_in':
      return `!(${fact} in ${list()})`
    case 'contains':
      return `${fact}.contains(${literal(value!, 'string')})`
    case 'starts_with':
      return `${fact}.startsWith(${literal(value!, 'string')})`
    case 'ends_with':
      return `${fact}.endsWith(${literal(value!, 'string')})`
    case 'older_than':
      return `${fact} < now - ${celDuration(parseInterval(String(value))!)}`
    case 'within_last':
      return `${fact} >= now - ${celDuration(parseInterval(String(value))!)}`
    case 'before':
      return `${fact} < timestamp(${JSON.stringify(value)})`
    case 'after':
      return `${fact} > timestamp(${JSON.stringify(value)})`
    default:
      return `${fact} ${COMPARE[op]} ${literal(value!, type)}`
  }
}

/** The clauses as one CEL condition, joined by `&&` (`all`, default) or
 * `||` (`any`); none for no clause. A clause that lacks its value is left
 * out. */
export function writeCondition(
  clauses: Clause[],
  typeOf?: (path: string) => string | null | undefined,
  match: Combinator = 'all',
): string | null {
  const written = clauses.map((c) => writeClause(c, typeOf)).filter((c): c is string => c !== undefined)
  return written.length > 0 ? written.join(match === 'any' ? ' || ' : ' && ') : null
}

// ---------------------------------------------------------------- reading

type Token =
  | { t: 'name'; v: string }
  | { t: 'string'; v: string }
  | { t: 'number'; v: number | bigint }
  | { t: 'op'; v: string }

/** CEL's tokens, as far as clauses use them; null at anything else. */
function tokens(text: string): Token[] | null {
  const out: Token[] = []
  let i = 0
  while (i < text.length) {
    const c = text[i]!
    if (/\s/.test(c)) {
      i++
      continue
    }
    const two = text.slice(i, i + 2)
    if (['&&', '||', '==', '!=', '>=', '<='].includes(two)) {
      out.push({ t: 'op', v: two })
      i += 2
      continue
    }
    if ('()[],.!<>-'.includes(c)) {
      out.push({ t: 'op', v: c })
      i++
      continue
    }
    if (c === '"' || c === "'") {
      let value = ''
      let j = i + 1
      for (; j < text.length && text[j] !== c; j++) {
        if (text[j] !== '\\') {
          value += text[j]
          continue
        }
        const escaped = text[++j]
        const simple: Record<string, string> = { n: '\n', t: '\t', r: '\r', '\\': '\\', '"': '"', "'": "'" }
        if (escaped !== undefined && escaped in simple) value += simple[escaped]
        else if (escaped === 'u' && /^[0-9a-fA-F]{4}$/.test(text.slice(j + 1, j + 5))) {
          value += String.fromCharCode(parseInt(text.slice(j + 1, j + 5), 16))
          j += 4
        } else return null
      }
      if (j >= text.length) return null
      out.push({ t: 'string', v: value })
      i = j + 1
      continue
    }
    const number = /^\d+(\.\d+)?([eE][+-]?\d+)?/.exec(text.slice(i))
    if (number) {
      const n = Number(number[0])
      out.push({
        t: 'number',
        v: /^\d+$/.test(number[0]) && !Number.isSafeInteger(n) ? BigInt(number[0]) : n,
      })
      i += number[0].length
      continue
    }
    const name = /^[A-Za-z_][A-Za-z0-9_]*/.exec(text.slice(i))
    if (name) {
      out.push({ t: 'name', v: name[0] })
      i += name[0].length
      continue
    }
    return null
  }
  return out
}

const KEYWORDS = new Set(['true', 'false', 'null', 'in', 'now'])
const METHODS: Record<string, Operator> = {
  contains: 'contains',
  startsWith: 'starts_with',
  endsWith: 'ends_with',
}

/** Reads one clause from all of `ts`; null when they are not one. */
function clause(ts: Token[]): Clause | null {
  let i = 0
  const peek = (k = 0) => ts[i + k]
  const is = (v: string, k = 0) => {
    const tok = peek(k)
    return tok?.t === 'op' && tok.v === v
  }
  const done = () => i === ts.length

  // A path: names joined by dots, up to a method's name.
  const path = (): string | null => {
    const first = peek()
    if (first?.t !== 'name' || KEYWORDS.has(first.v)) return null
    const names = [first.v]
    i++
    while (is('.') && peek(1)?.t === 'name' && !is('(', 2)) {
      names.push((peek(1) as { v: string }).v)
      i += 2
    }
    return names.join('.')
  }
  const value = (): Literal | null => {
    const tok = peek()
    if (tok?.t === 'op' && tok.v === '-' && peek(1)?.t === 'number') {
      i += 2
      return -(ts[i - 1] as { v: number | bigint }).v
    }
    if (tok?.t === 'string' || tok?.t === 'number') {
      i++
      return tok.v
    }
    if (tok?.t === 'name' && (tok.v === 'true' || tok.v === 'false')) {
      i++
      return tok.v === 'true'
    }
    return null
  }
  const list = (): Literal[] | null => {
    if (!is('[')) return null
    i++
    const values: Literal[] = []
    while (!is(']')) {
      const v = value()
      if (v === null) return null
      values.push(v)
      if (is(',')) i++
      else if (!is(']')) return null
    }
    i++
    return values
  }
  // `name("text")`: a call of one string.
  const call = (name: string): string | null => {
    const tok = peek()
    if (tok?.t !== 'name' || tok.v !== name || !is('(', 1) || peek(2)?.t !== 'string' || !is(')', 3))
      return null
    i += 4
    return (ts[i - 2] as { v: string }).v
  }

  // !(path in [..]), !path
  if (is('!')) {
    i++
    if (is('(')) {
      i++
      const fact = path()
      if (!fact || !(peek()?.t === 'name' && peek()?.v === 'in')) return null
      i++
      const values = list()
      if (!values || !is(')')) return null
      i++
      return done() ? { fact, op: 'not_in', values } : null
    }
    const fact = path()
    return fact && done() ? { fact, op: 'is_false' } : null
  }
  // ( clause )
  if (is('(') && is(')', ts.length - 1)) return clause(ts.slice(1, -1))

  const fact = path()
  if (!fact) return null
  if (done()) return { fact, op: 'is_true' }
  // path.method("text")
  if (is('.') && peek(1)?.t === 'name') {
    const method = METHODS[(peek(1) as { v: string }).v]
    if (!method || !is('(', 2) || peek(3)?.t !== 'string' || !is(')', 4)) return null
    i += 5
    return done() ? { fact, op: method, value: (ts[i - 2] as { v: string }).v } : null
  }
  // path in [..]
  if (peek()?.t === 'name' && peek()?.v === 'in') {
    i++
    const values = list()
    return values && done() ? { fact, op: 'in', values } : null
  }
  const op = peek()
  if (op?.t !== 'op' || !['==', '!=', '>', '>=', '<', '<='].includes(op.v)) return null
  i++
  // path == null, path == true
  if (peek()?.t === 'name' && peek()?.v === 'null' && (op.v === '==' || op.v === '!=')) {
    i++
    return done() ? { fact, op: op.v === '==' ? 'is_null' : 'is_not_null' } : null
  }
  if (peek()?.t === 'name' && (peek()?.v === 'true' || peek()?.v === 'false') && op.v === '==') {
    const yes = peek()?.v === 'true'
    i++
    return done() ? { fact, op: yes ? 'is_true' : 'is_false' } : null
  }
  // path < now - duration("72h"), path >= now - duration("72h")
  if (peek()?.t === 'name' && peek()?.v === 'now' && is('-', 1)) {
    i += 2
    const text = call('duration')
    const length = text && fromCelDuration(text)
    if (!length || !done()) return null
    if (op.v === '<') return { fact, op: 'older_than', value: intervalOf(length) }
    if (op.v === '>=') return { fact, op: 'within_last', value: intervalOf(length) }
    return null
  }
  // path < timestamp("…"), path > timestamp("…")
  const moment = call('timestamp')
  if (moment !== null) {
    if (!done() || parseMoment(moment) == null) return null
    if (op.v === '<') return { fact, op: 'before', value: moment }
    if (op.v === '>') return { fact, op: 'after', value: moment }
    return null
  }
  const v = value()
  if (v === null || !done()) return null
  const ops: Record<string, Operator> = {
    '==': 'eq',
    '!=': 'ne',
    '>': 'gt',
    '>=': 'ge',
    '<': 'lt',
    '<=': 'le',
  }
  return { fact, op: ops[op.v]!, value: v }
}

/** A CEL duration of whole hours, minutes or seconds, as the largest
 * interval unit it is a whole number of: `72h` is `3d`. */
function fromCelDuration(text: string): Length | null {
  const match = /^(\d+)([hms])$/.exec(text)
  if (!match) return null
  const seconds = Number(match[1]) * { h: 3_600, m: 60, s: 1 }[match[2] as 'h' | 'm' | 's']
  for (const [unit, size] of [
    ['d', 86_400],
    ['h', 3_600],
    ['m', 60],
    ['s', 1],
  ] as const)
    if (seconds % size === 0 && seconds > 0) return parseInterval(`${seconds / size}${unit}`)
  return null
}

/** The clauses and combinator (`all` for `&&`, `any` for `||`) a CEL
 * condition is; empty `all` for no condition; null when it mixes `&&` and
 * `||` or uses constructs beyond simple clauses — kept as the text it is. */
export function readConditionGroup(cel: string | null | undefined): ConditionGroup | null {
  if (cel == null || cel.trim() === '') return { match: 'all', clauses: [] }
  const ts = tokens(cel)
  if (!ts) return null
  const parts: Token[][] = [[]]
  let depth = 0
  let connector: '&&' | '||' | null = null
  for (const tok of ts) {
    if (tok.t === 'op' && (tok.v === '(' || tok.v === '[')) depth++
    if (tok.t === 'op' && (tok.v === ')' || tok.v === ']')) depth--
    if (depth === 0 && tok.t === 'op' && (tok.v === '&&' || tok.v === '||')) {
      if (connector !== null && connector !== tok.v) return null
      connector = tok.v
      parts.push([])
    } else {
      parts[parts.length - 1]!.push(tok)
    }
  }
  const clauses: Clause[] = []
  for (const part of parts) {
    const c = part.length > 0 ? clause(part) : null
    // One that writing would leave out (`x in []`, a number no double
    // holds) is kept as text, so the condition is never written without it.
    if (!c || clauseProblem(c)) return null
    clauses.push(c)
  }
  return { match: connector === '||' ? 'any' : 'all', clauses }
}

/** The clauses a CEL condition is, every one of which must hold; none for
 * no condition; null when it is no such clauses joined by `&&` — an `||`,
 * an arithmetic, a function — and is kept as the text it is. */
export function readCondition(cel: string | null | undefined): Clause[] | null {
  const group = readConditionGroup(cel)
  return group && group.match === 'all' ? group.clauses : null
}
