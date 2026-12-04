// What keeps a draft from being saved, found before it is sent: the
// checks the crate makes that need nothing but the catalogue, each naming
// the part of the rule as the crate names it (`condition`,
// `actions[0].then[1].to`). The server checks the rest — the CEL itself,
// the operations' inputs, the time zone — and its refusal (`Invalid`) is
// shown the same way.

import type { Action, Definition, Interval } from './contract/types.js'
import { factAt, subjectOf, type Catalogue } from './catalogue.js'
import { readCondition, clauseProblem } from './condition.js'
import { parseInterval, parseSchedule, parseTimeOfDay } from './durations.js'
import { holdsThen, placeholdersAt, placeholdersIn, thenOf } from './rule.js'

/** Something wrong with a part of the draft. `code` is a message key
 * (`problem.<code>`); `params` what it says. */
export interface Problem {
  part: string
  code: string
  params?: Record<string, string | number>
}

/** The most actions a rule has, nested ones included. */
export const MOST_ACTIONS = 64
/** How deep actions nest, at most. */
export const DEEPEST = 4
/** The longest text, in characters. */
export const LONGEST_TEXT = 10_000

const NAME = /^[A-Za-z_][A-Za-z0-9_]*$/

/** The texts of an action, by the field the crate names them by. */
function texts(action: Action): [string, string][] {
  switch (action.do) {
    case 'notify':
      return [
        ['audience', action.audience],
        ['title', action.title],
        ['body', action.body],
      ]
    case 'send': {
      const content = action.content
      const of: [string, string][] =
        'template' in content
          ? content.template.variables.map((v) => ['content', v.value])
          : [
              ...(content.text.subject != null
                ? [['content', content.text.subject] as [string, string]]
                : []),
              ['content', content.text.text],
            ]
      return [['to', action.to], ...of]
    }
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

/** What is wrong with `definition`, as far as the catalogue says, every
 * part once, in the order of the steps. */
export function problemsOf(definition: Definition, catalogue: Catalogue): Problem[] {
  const problems: Problem[] = []
  const add = (part: string, code: string, params?: Problem['params']) => {
    if (!problems.some((p) => p.part === part)) problems.push({ part, code, ...(params ? { params } : {}) })
  }
  const listing = catalogue.facts
  const subject = subjectOf(listing, definition.subject)
  if (!subject) add('subject', 'unknown_subject', { subject: definition.subject })
  else if (subject.key == null) add('subject', 'unkeyed_subject', { subject: definition.subject })
  const known = (path: string) => !subject || factAt(listing, definition.subject, path) !== undefined
  const interval = (part: string, value: Interval) => {
    if (!parseInterval(value)) add(part, 'interval', { value })
  }
  const text = (part: string, value: string) => {
    if (value.trim() === '') add(part, 'empty')
    else if ([...value].length > LONGEST_TEXT) add(part, 'too_long', { most: LONGEST_TEXT })
  }

  const trigger = definition.trigger
  if (trigger.on === 'event') {
    if (trigger.types.length === 0) add('trigger.types', 'no_event')
    trigger.types.forEach((type, i) => {
      if (!/^[!-~]{1,255}$/.test(type)) add(`trigger.types[${i}]`, 'event_type', { type })
    })
    if (subject?.key && subject.key.length !== 1)
      add('trigger.key', 'composite_key', { subject: subject.name })
    if (typeof trigger.key === 'object' && trigger.key.body !== '' && !trigger.key.body.startsWith('/'))
      add('trigger.key.body', 'pointer', { pointer: trigger.key.body })
  } else if (trigger.on === 'sweep' && !parseSchedule(trigger.schedule)) {
    add('trigger.schedule', 'schedule', { schedule: trigger.schedule })
  }

  /** The clauses of a condition, each about a fact there is, with a value
   * of its type. */
  const condition = (part: string, cel: string | null | undefined) =>
    readCondition(cel)?.forEach((clause) => {
      const fact = subject ? factAt(listing, definition.subject, clause.fact) : undefined
      if (subject && !fact) add(part, 'unknown_fact', { fact: clause.fact })
      else if (clauseProblem(clause, fact?.valueType)) add(part, 'clause_value', { fact: clause.fact })
    })
  condition('condition', definition.condition)

  const ask = definition.ask
  if (ask) {
    text('ask.question', ask.question)
    if (!(ask.threshold >= 0 && ask.threshold <= 1)) add('ask.threshold', 'threshold')
    ask.facts.forEach((path, i) => {
      if (!known(path)) add(`ask.facts[${i}]`, 'unknown_fact', { fact: path })
    })
    ask.fields.forEach((name, i) => {
      if (!NAME.test(name) || ask.fields.slice(0, i).includes(name))
        add(`ask.fields[${i}]`, 'field_name', { name })
    })
    placeholdersIn(ask.question).forEach((name) => {
      if (name.startsWith('ai.') || name.startsWith('document.') || !known(name))
        add('ask.question', 'placeholder', { name })
      else if (!ask.facts.includes(name)) add('ask.question', 'untold_fact', { name })
    })
  }

  if (definition.actions.length === 0) add('actions', 'no_action')
  let count = 0
  const actions = (list: Action[], at: number[], part: string) => {
    if (at.length >= DEEPEST && list.length > 0) add(part, 'too_deep', { most: DEEPEST })
    list.forEach((action, i) => {
      const path = [...at, i]
      const here = `${part}[${i}]`
      if (++count > MOST_ACTIONS) add(here, 'too_many', { most: MOST_ACTIONS })
      const allowed = placeholdersAt(definition, path)
      for (const [field, value] of texts(action)) {
        const fieldPart = `${here}.${field}`
        if (field !== 'input') text(fieldPart, value)
        for (const name of placeholdersIn(value)) {
          const context = name.startsWith('ai.') || name.startsWith('document.')
          if (context ? !allowed.includes(name) : !known(name)) add(fieldPart, 'placeholder', { name })
          else if (!context && action.do === 'ask' && !action.facts.includes(name))
            add(fieldPart, 'untold_fact', { name })
        }
      }
      switch (action.do) {
        case 'send':
          if ('template' in action.content) {
            const template = action.content.template
            text(`${here}.content.name`, template.name)
            template.variables.forEach((v, j) => {
              if (v.name.trim() === '' || template.variables.slice(0, j).some((w) => w.name === v.name))
                add(`${here}.content.variables[${j}]`, 'variable_name', { name: v.name })
            })
          }
          break
        case 'execute':
          text(`${here}.operation`, action.operation)
          break
        case 'document':
          text(`${here}.kind`, action.kind)
          break
        case 'ask':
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
