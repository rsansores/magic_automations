// What keeps a draft from being saved, found before it is sent: the
// checks the crate makes that need nothing but the catalogue, each naming
// the part of the rule as the crate names it (`condition`,
// `actions[0].then[1].to`). The server checks the rest — the CEL itself,
// the operations' inputs, the time zone — and its refusal (`Invalid`) is
// shown the same way.

import type { Action, Content, Definition, Format, Interval, Invalid, InvalidCode } from './contract/types.js'
import { factAt, subjectOf, thresholdsOf, type Catalogue } from './catalogue.js'
import { readConditionGroup, clauseProblem } from './condition.js'
import type { Aggregation, CalculatedFact, Formula, Listing } from './contract/types.js'
import { parseInterval, parseSchedule, parseTimeOfDay } from './durations.js'
import {
  MOST_FACTS,
  MOST_TERMS,
  columnOf,
  NAME,
  isFactName,
  isTime,
  nameTaken,
  parseWindow,
  rowField,
  sidesOf,
  termPart,
  termsOf,
  valueTypeOf,
  walkList,
  withRuleFacts,
} from './formula.js'
import { FORMATS, formatTakes, formattedIn, holdsThen, placeholdersAt, thenOf } from './rule.js'
import { withSharedFacts } from './shared.js'
import type { Translate } from './i18n.js'

/** The codes the package finds that say more than the crate's, each with
 * the crate's code it refines: a clause that lacks a value of its fact's
 * type is a condition that does not check; more actions than the most, more
 * of something than the most. */
export const REFINED = {
  clause_value: 'condition',
  too_many_actions: 'too_many',
} as const satisfies Record<string, InvalidCode>

/** What is wrong with a part, as a code: the crate's (`Invalid.code`), or
 * one that says more of it (`REFINED`). */
export type ProblemCode = InvalidCode | keyof typeof REFINED

/** The crate's code of `code`: itself, or the one it refines. */
export const crateCode = (code: ProblemCode): InvalidCode =>
  code in REFINED ? REFINED[code as keyof typeof REFINED] : (code as InvalidCode)

/** Something wrong with a part of the draft. `code` is a message key
 * (`problem.<code>`); `params` what it says. */
export interface Problem {
  part: string
  code: ProblemCode
  params?: Record<string, string | number>
}

/** The most actions a rule has, nested ones included. */
export const MOST_ACTIONS = 64
/** How deep actions nest, at most. */
export const DEEPEST = 4
/** The longest text, in characters. */
export const LONGEST_TEXT = 10_000
/** The most items of a list a rule holds: event types, the facts the AI is
 * told, the fields it extracts, a template's variables. */
export const MOST_LISTED = 64

/** Whether `url` is a link a button may go to: `https://`, `http://` or
 * `mailto:`, any case, and more than that. */
export function isLink(url: string): boolean {
  const lower = url.trimStart().toLowerCase()
  return ['https://', 'http://', 'mailto:'].some(
    (scheme) => lower.startsWith(scheme) && lower.length > scheme.length,
  )
}

/** The texts of a message's or a notice's content, by the part the crate
 * names them by. */
function contentTexts(content: Content): [string, string][] {
  if ('template' in content) return content.template.variables.map((v) => ['content', v.value])
  const subject: [string, string][] =
    ('text' in content ? content.text.subject : content.blocks.subject) != null
      ? [['content.subject', ('text' in content ? content.text.subject : content.blocks.subject)!]]
      : []
  if ('text' in content)
    return [
      ...subject,
      ['content.text', content.text.text],
      ...(content.text.html != null ? [['content.html', content.text.html] as [string, string]] : []),
    ]
  return [
    ...subject,
    ...content.blocks.body.flatMap((block, i): [string, string][] => {
      const here = `content.body[${i}]`
      switch (block.block) {
        case 'heading':
        case 'paragraph':
          return [[`${here}.text`, block.text]]
        case 'table':
          return block.rows.flatMap((row, j): [string, string][] => [
            [`${here}.rows[${j}].label`, row.label],
            [`${here}.rows[${j}].value`, row.value],
          ])
        case 'button':
          return [
            [`${here}.label`, block.label],
            [`${here}.url`, block.url],
          ]
      }
    }),
  ]
}

/** The texts of an action, by the field the crate names them by. */
function texts(action: Action): [string, string][] {
  switch (action.do) {
    case 'notify':
      return [['audience', action.audience], ...contentTexts(action.content)]
    case 'send':
      return [['to', action.to], ...contentTexts(action.content)]
    case 'execute': {
      const found: [string, string][] = []
      const walk = (value: unknown) => {
        if (typeof value === 'string') found.push(['input', value])
        else if (Array.isArray(value)) value.forEach(walk)
        else if (value && typeof value === 'object') Object.values(value).forEach(walk)
      }
      walk(action.input)
      return found
    }
    case 'ask':
      return [['question', action.question]]
    case 'approval':
      return [
        ['audience', action.audience],
        ['title', action.title],
        ['message', action.message],
      ]
    default:
      return []
  }
}

/** What an editor knows of a draft's own facts besides the draft: which
 * are to be shared, and the version it follows. */
export interface Sharing {
  /** By the index of each of the draft's own facts: whether it is to be
   * shared, the name of the catalogue's shared fact it changes, if it
   * changes one, and that fact's subject when it is another's than the
   * rule's. None is the rule's alone. */
  facts?: readonly ({ shared: boolean; changes?: string; subject?: string } | undefined)[]
  /** The rule as it was saved: a fact of its own it had keeps a name a
   * shared fact has taken since, and its AI condition the threshold it
   * had, which the application's thresholds may have left out since. */
  previous?: Definition
}

/** Whether `body` is a JSON pointer: empty (the whole body) or from `/`. */
export function isPointer(body: string): boolean {
  return body === '' || body.startsWith('/')
}

/** What is wrong with `definition`, as far as the catalogue says, every
 * part once, in the order of the steps. The catalogue's shared facts are
 * facts of their subjects, but those a fact of the rule's own takes the
 * place of; `sharing` says which of its own are to be shared. */
export function problemsOf(definition: Definition, catalogue: Catalogue, sharing: Sharing = {}): Problem[] {
  const problems: Problem[] = []
  const add = (part: string, code: ProblemCode, params?: Problem['params']) => {
    if (!problems.some((p) => p.part === part)) problems.push({ part, code, ...(params ? { params } : {}) })
  }
  const subject = subjectOf(catalogue.facts, definition.subject)
  if (!subject) add('subject', 'unknown_subject', { subject: definition.subject })
  else if (subject.key == null) add('subject', 'unkeyed_subject', { subject: definition.subject })
  // The rule's own facts that check are facts of its subject, as any other.
  const own = definition.facts ?? []
  const checks: boolean[] = []
  if (subject && own.length > MOST_FACTS) add('facts', 'too_many_facts', { most: MOST_FACTS })
  const shared = catalogue.shared ?? []
  const kept = (name: string) => (sharing.previous?.facts ?? []).some((f) => f.name === name)
  if (subject)
    own.slice(0, MOST_FACTS).forEach((fact, i) => {
      const scope = sharing.facts?.[i]
      const taken = (name: string) =>
        nameTaken(catalogue.facts, { ...definition, facts: own.filter((_, j) => j < i && checks[j]) }, name)
      const sharedTaken = (name: string) =>
        shared.some((s) => s.name === name && s.name !== scope?.changes) &&
        (scope?.shared === true || !kept(name))
      // A shared fact changed here keeps its name: only its formula is new.
      const changes = scope?.changes != null
      const wrong =
        factProblem(
          catalogue.facts,
          scope?.subject ?? definition.subject,
          fact,
          (n) => !changes && taken(n),
        ) ??
        (!changes && sharedTaken(fact.name)
          ? { at: '.name', code: 'shared_name_taken', params: { name: fact.name } }
          : null)
      checks.push(wrong === null)
      if (wrong) add(`facts[${i}]${wrong.at}`, wrong.code, wrong.params)
    })
  const listing = withRuleFacts(
    withSharedFacts(catalogue.facts, definition, shared),
    definition,
    (i) => checks[i] === true && sharing.facts?.[i]?.subject == null,
  )
  const known = (path: string) => !subject || factAt(listing, definition.subject, path) !== undefined
  /** A `{{name | format}}`'s format: one there is, and one that writes
   * what `name` fills a text with — a fact of its type, or what the AI or
   * an action said, which is text. */
  const formatted = (part: string, name: string, format: string, context: boolean) => {
    if (!(FORMATS as readonly string[]).includes(format))
      add(part, 'unknown_format', { name, format, formats: FORMATS.join(', ') })
    else if (!subject && !context) return
    else if (
      !formatTakes(
        format as Format,
        context ? 'string' : factAt(listing, definition.subject, name)?.valueType,
      )
    )
      add(part, 'format_type', { name, format })
  }
  const interval = (part: string, value: Interval) => {
    if (!parseInterval(value)) add(part, 'interval', { value })
  }
  const text = (part: string, value: string) => {
    if (value.trim() === '') add(part, 'empty')
    else if ([...value].length > LONGEST_TEXT) add(part, 'too_long', { most: LONGEST_TEXT })
  }

  const trigger = definition.trigger
  /** What of an operation's input is too big, as the crate walks it: a
   * text, or a key, longer than the longest, a list or an object of more
   * items than the most. */
  const oversized = (part: string, value: unknown): void => {
    if (typeof value === 'string') {
      if ([...value].length > LONGEST_TEXT) add(part, 'too_long', { most: LONGEST_TEXT })
    } else if (Array.isArray(value)) {
      if (value.length > MOST_LISTED) add(part, 'too_many', { most: MOST_LISTED })
      else value.forEach((item, i) => oversized(`${part}[${i}]`, item))
    } else if (value && typeof value === 'object') {
      const entries = Object.entries(value)
      if (entries.length > MOST_LISTED) add(part, 'too_many', { most: MOST_LISTED })
      else if (entries.some(([key]) => [...key].length > LONGEST_TEXT))
        add(part, 'too_long', { most: LONGEST_TEXT })
      else entries.forEach(([key, item]) => oversized(`${part}.${key}`, item))
    }
  }
  /** A list longer than the most. */
  const listed = (part: string, items: readonly unknown[]) => {
    if (items.length > MOST_LISTED) add(part, 'too_many', { most: MOST_LISTED })
  }

  if (trigger.on === 'event') {
    listed('trigger.types', trigger.types)
    if (trigger.types.length === 0) add('trigger.types', 'no_event')
    trigger.types.forEach((type, i) => {
      if (!/^[!-~]{1,255}$/.test(type)) add(`trigger.types[${i}]`, 'event_type', { type })
    })
    if (subject?.key && subject.key.length !== 1)
      add('trigger.key', 'composite_key', { subject: subject.name })
    if (typeof trigger.key === 'object' && !isPointer(trigger.key.body))
      add('trigger.key.body', 'pointer', { pointer: trigger.key.body })
  } else if (trigger.on === 'sweep' && !parseSchedule(trigger.schedule)) {
    add('trigger.schedule', 'schedule', { schedule: trigger.schedule })
  }

  /** The clauses of a condition, each about a fact there is, with a value
   * of its type. */
  const condition = (part: string, cel: string | null | undefined) =>
    readConditionGroup(cel)?.clauses.forEach((clause) => {
      const fact = subject ? factAt(listing, definition.subject, clause.fact) : undefined
      if (subject && !fact) add(part, 'unknown_fact', { fact: clause.fact })
      else if (clauseProblem(clause, fact?.valueType)) add(part, 'clause_value', { fact: clause.fact })
    })
  condition('condition', definition.condition)

  const ask = definition.ask
  if (ask) {
    text('ask.question', ask.question)
    const { least, most } = thresholdsOf(listing)
    const keeps =
      ask.threshold >= 0 && ask.threshold <= 1 && ask.threshold === sharing.previous?.ask?.threshold
    if (!keeps && !(ask.threshold >= least && ask.threshold <= most))
      add('ask.threshold', 'threshold', { least, most })
    listed('ask.facts', ask.facts)
    listed('ask.fields', ask.fields)
    ask.facts.forEach((path, i) => {
      if (!known(path)) add(`ask.facts[${i}]`, 'unknown_fact', { fact: path })
    })
    ask.fields.forEach((name, i) => {
      if (!NAME.test(name) || ask.fields.slice(0, i).includes(name))
        add(`ask.fields[${i}]`, 'field_name', { name })
    })
    formattedIn(ask.question).forEach(({ name, format }) => {
      if (name.startsWith('ai.') || name.startsWith('document.') || !known(name))
        add('ask.question', 'placeholder', { name })
      else if (!ask.facts.includes(name)) add('ask.question', 'untold_fact', { name })
      else if (format !== undefined) formatted('ask.question', name, format, false)
    })
  }

  if (definition.actions.length === 0) add('actions', 'no_action')
  let count = 0
  const actions = (list: Action[], at: number[], part: string) => {
    if (at.length >= DEEPEST && list.length > 0) add(part, 'too_deep', { most: DEEPEST })
    list.forEach((action, i) => {
      const path = [...at, i]
      const here = `${part}[${i}]`
      if (++count > MOST_ACTIONS) add(here, 'too_many_actions', { most: MOST_ACTIONS })
      const allowed = placeholdersAt(definition, path)
      for (const [field, value] of texts(action)) {
        const fieldPart = `${here}.${field}`
        if (field !== 'input') text(fieldPart, value)
        for (const { name, format } of formattedIn(value)) {
          const context = name.startsWith('ai.') || name.startsWith('document.')
          if (context ? !allowed.includes(name) : !known(name)) add(fieldPart, 'placeholder', { name })
          else if (!context && action.do === 'ask' && !action.facts.includes(name))
            add(fieldPart, 'untold_fact', { name })
          else if (format !== undefined) formatted(fieldPart, name, format, context)
        }
      }
      const blocks = (content: Content) => {
        if (!('blocks' in content)) return
        const body = content.blocks.body
        if (body.length === 0) add(`${here}.content.body`, 'no_blocks')
        listed(`${here}.content.body`, body)
        body.forEach((block, j) => {
          const at = `${here}.content.body[${j}]`
          if (block.block === 'table') {
            if (block.rows.length === 0) add(`${at}.rows`, 'no_blocks')
            listed(`${at}.rows`, block.rows)
          }
          if (block.block === 'button' && !block.url.trimStart().startsWith('{{') && !isLink(block.url))
            add(`${at}.url`, 'link')
        })
      }
      switch (action.do) {
        case 'notify': {
          const content = action.content
          if ('template' in content) add(`${here}.content`, 'notice')
          else if (('text' in content ? content.text.subject : content.blocks.subject) == null)
            add(`${here}.content`, 'notice')
          blocks(content)
          break
        }
        case 'send':
          blocks(action.content)
          if ('template' in action.content) {
            const template = action.content.template
            text(`${here}.content.name`, template.name)
            listed(`${here}.content.template.variables`, template.variables)
            template.variables.forEach((v, j) => {
              if (v.name.trim() === '' || template.variables.slice(0, j).some((w) => w.name === v.name))
                add(`${here}.content.variables[${j}]`, 'variable_name', { name: v.name })
            })
          }
          break
        case 'execute':
          text(`${here}.operation`, action.operation)
          oversized(`${here}.input`, action.input)
          break
        case 'document':
          text(`${here}.kind`, action.kind)
          break
        case 'ask':
          listed(`${here}.facts`, action.facts)
          action.facts.forEach((path, j) => {
            if (!known(path)) add(`${here}.facts[${j}]`, 'unknown_fact', { fact: path })
          })
          break
        case 'follow_up':
          interval(`${here}.after`, action.after)
          if (action.recheck != null && action.recheck.trim() === '') add(`${here}.recheck`, 'empty')
          condition(`${here}.recheck`, action.recheck)
          if (action.then.length === 0) add(`${here}.then`, 'no_follow_up_action')
          break
        case 'approval':
          interval(`${here}.expires`, action.expires)
          if (action.then.length === 0) add(`${here}.then`, 'no_approved_action')
          break
      }
      if (holdsThen(action)) actions(thenOf(action), path, `${here}.then`)
    })
  }
  actions(definition.actions, [], 'actions')

  const guards = definition.guards
  if (guards.cooldown != null) interval('guards.cooldown', guards.cooldown)
  for (const name of ['max_per_hour', 'max_per_run'] as const) {
    const most = guards[name]
    if (most != null && !(Number.isInteger(most) && most >= 1 && most <= 4_294_967_295))
      add(`guards.${name}`, 'most')
  }
  const quiet = guards.quiet_hours
  if (quiet) {
    const [from, to] = [parseTimeOfDay(quiet.from), parseTimeOfDay(quiet.to)]
    if (from == null || to == null || from === to) add('guards.quiet_hours', 'quiet_hours')
  }
  return problems
}

/** Something wrong with a part of a calculated fact: the part under the
 * fact (`.name`, `.formula.aggregate.list`), a message's code, and what it
 * says. */
interface FactProblem {
  at: string
  code: ProblemCode
  params?: Problem['params']
}

/** What the crate refuses first of `fact`, a fact of a rule about
 * `subject`, as far as the catalogue says; `taken` says whether a name is
 * another's. A filter is checked as far as it reads as clauses. */
function factProblem(
  listing: Listing,
  subject: string,
  fact: CalculatedFact,
  taken: (name: string) => boolean,
): FactProblem | null {
  const terms = termsOf(fact.formula)
  if (terms.length > MOST_TERMS)
    return { at: '.formula', code: 'too_many_terms', params: { most: MOST_TERMS } }
  const texts = terms.flatMap(({ term }) =>
    'aggregate' in term
      ? [term.aggregate.list, term.aggregate.field, term.aggregate.filter, term.aggregate.time]
      : 'field' in term
        ? [term.field]
        : [],
  )
  if (texts.some((t) => t != null && [...t].length > LONGEST_TEXT))
    return { at: '.formula', code: 'too_long', params: { most: LONGEST_TEXT } }
  if (!isFactName(fact.name)) return { at: '.name', code: 'fact_name', params: { name: fact.name } }
  if (taken(fact.name)) return { at: '.name', code: 'fact_name_taken', params: { name: fact.name } }

  const aggregation = (a: Aggregation): FactProblem | null => {
    const walked = walkList(listing, subject, a.list)
    if (typeof walked === 'string') return { at: '.list', code: walked, params: { list: a.list } }
    const field = (path: string) => rowField(listing, subject, a.list, path)
    if (a.function === 'count') {
      if (a.field != null) return { at: '.field', code: 'count_field' }
    } else {
      if (a.field == null) return { at: '.field', code: 'missing_field' }
      const ty = field(a.field)?.valueType
      if (ty == null) return { at: '.field', code: 'unknown_field', params: { field: a.field } }
      if ((a.function === 'sum' || a.function === 'avg') && ty !== 'int' && ty !== 'double')
        return { at: '.field', code: 'field_type', params: { field: a.field } }
    }
    if (a.window != null && !parseWindow(a.window))
      return { at: '.window', code: 'window', params: { window: a.window } }
    if (a.time != null) {
      const time = field(a.time)
      if (time?.valueType == null) return { at: '.time', code: 'unknown_field', params: { field: a.time } }
      if (!isTime(time)) return { at: '.time', code: 'time_type', params: { field: a.time } }
    } else if (a.window != null || a.function === 'last') return { at: '.time', code: 'missing_time' }
    if (a.filter != null) {
      if (a.filter.trim() === '') return { at: '.filter', code: 'empty' }
      for (const clause of readConditionGroup(a.filter)?.clauses ?? []) {
        const of = field(clause.fact)
        if (!of) return { at: '.filter', code: 'unknown_fact', params: { fact: clause.fact } }
        if (clauseProblem(clause, of.valueType))
          return { at: '.filter', code: 'clause_value', params: { fact: clause.fact } }
      }
    }
    return null
  }

  const walk = (formula: Formula, path: (0 | 1)[]): FactProblem | null => {
    const at = termPart(fact.formula, path)
    if ('number' in formula) return Number.isFinite(formula.number) ? null : { at, code: 'number' }
    if ('field' in formula)
      return columnOf(listing, subject, formula.field)
        ? null
        : { at, code: 'unknown_field', params: { field: formula.field } }
    if ('aggregate' in formula) {
      const wrong = aggregation(formula.aggregate)
      return wrong ? { ...wrong, at: `${at}${wrong.at}` } : null
    }
    for (const [i, side] of (sidesOf(formula) ?? []).entries()) {
      const here = [...path, i as 0 | 1]
      const wrong = walk(side, here)
      if (wrong) return wrong
      const ty = valueTypeOf(listing, subject, side)
      if (('aggregate' in side || 'field' in side) && ty !== 'int' && ty !== 'double')
        return { at: termPart(fact.formula, here), code: 'not_a_number' }
    }
    return null
  }
  return walk(fact.formula, [])
}

/** A refusal of the crate's, said: the host's message `refusal.<code>` —
 * `reason` and `part` what the crate says, and `name` and `kind` what it
 * names that is not there, when it names one — else the crate's reason, in
 * English. */
export function refusalMessage(t: Translate, refusal: Invalid): string {
  const { code, reason, part, unlisted } = refusal
  const key = `refusal.${code}`
  const params: Record<string, string> = { reason, part }
  if (unlisted) Object.assign(params, { name: unlisted.name, kind: unlisted.kind })
  const message = t(key, params)
  return message === key ? reason : message
}
