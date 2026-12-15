// The sentence a rule reads as — "Every day at 09:00, for each row of
// customers where vip is true, once each time that becomes true: email
// accounts@example.com, and after 3 days, if it still holds, notify sales."
// — written from its steps, every part a message a host words its own way,
// every name one it calls things by.

import type { Action, Aggregation, Definition, Formula, Interval, Listing } from './contract/types.js'
import { readConditionGroup, type Clause, type Combinator, type Literal } from './condition.js'
import { parseInterval, parseSchedule, WEEKDAYS } from './durations.js'
import { arithmeticOf, parseWindow, sidesOf, walkList } from './formula.js'
import { count, normalizeLocale } from './format.js'
import type { Translate } from './i18n.js'
import type { Names } from './names.js'
import { FORMATS, pieceText, pieces, type Piece, type Step } from './rule.js'

/** How a sentence is said: the words, the locale, and what things are
 * called; and the facts, which say what subject the rows of a list are,
 * whose fields a calculated fact names. */
export interface Say {
  t: Translate
  locale: string
  names: Names
  /** Needed to name the fields of a calculated fact's rows: without it,
   * they are said as their paths. */
  listing?: Listing
}

/** A rule's sentence, part by part, and whole. */
export interface Sentence {
  /** When it runs: `Every day at 09:00`. */
  when: string
  /** What about: `for each row of customers`. */
  subject: string
  /** Each of its conditions, or one saying it has one that reads as no
   * clauses; none for every row. A calculated fact of its own is said with
   * what it is. */
  conditions: string[]
  /** Its conditions as one phrase — `vip is true and balance is more than
   * 100` — joined as the condition joins them; null for every row. */
  joined: string | null
  /** Each of its own calculated facts, and what it is: `open is the number
   * of orders_by_customer`. */
  facts: string[]
  /** How a sweep with a condition fires: once each time the condition
   * becomes true, or at every run while it holds; null for any other
   * trigger. */
  enters: string | null
  /** What the AI is asked; null when it is not. */
  ask: string | null
  /** What it does. */
  actions: string
  /** Its limits, each. */
  limits: string[]
  /** All of it, as one or two sentences. */
  text: string
}

function listFormat(items: string[], locale: string, type: 'conjunction' | 'disjunction'): string {
  return new Intl.ListFormat(normalizeLocale(locale), { type }).format(items)
}

/** `3 days`, for `3d`. */
export function sayInterval(interval: Interval, say: Pick<Say, 't'>): string {
  const length = parseInterval(interval)
  return length ? say.t(`interval.${length.unit}`, { n: length.n }) : interval
}

/** What `text`'s `{{…}}` stand for, said: each fact by its name, and as
 * its format writes it — `balance as money`. What the AI or an action
 * said, and a format there is not, are said as written. */
function sayText(text: string, subject: string, say: Say): string {
  const placeholder = (piece: Piece) => {
    if ('text' in piece || piece.name.startsWith('ai.') || piece.name.startsWith('document.'))
      return pieceText(piece)
    const fact = say.names.fact(subject, piece.name)
    if (piece.format === undefined) return fact
    return (FORMATS as readonly string[]).includes(piece.format)
      ? say.t(`sentence.format.${piece.format}`, { fact })
      : pieceText(piece)
  }
  return pieces(text).map(placeholder).join('')
}

function sayValue(clause: Clause, subject: string, say: Say): string {
  const one = (value: Literal) =>
    typeof value === 'number'
      ? count(value, normalizeLocale(say.locale))
      : say.names.value(subject, clause.fact, value)
  switch (clause.op) {
    case 'in':
    case 'not_in':
      return listFormat((clause.values ?? []).map(one), say.locale, 'disjunction')
    case 'older_than':
    case 'within_last':
      return sayInterval(String(clause.value), say)
    case 'contains':
    case 'starts_with':
    case 'ends_with':
    case 'before':
    case 'after':
      return String(clause.value)
    default:
      return clause.value === undefined ? '' : one(clause.value)
  }
}

/** One clause, said. */
export function sayClause(clause: Clause, subject: string, say: Say): string {
  return say.t(`sentence.clause.${clause.op}`, {
    fact: say.names.fact(subject, clause.fact),
    value: sayValue(clause, subject, say),
  })
}

/** What the rows of `list` are: the subject they are of, as far as the
 * listing says; none when it does not. */
function elementOf(subject: string, list: string, say: Say): string | null {
  const walked = say.listing ? walkList(say.listing, subject, list) : null
  return walked && typeof walked === 'object' ? walked.element : null
}

function sayAggregation(a: Aggregation, subject: string, say: Say): string {
  const { t, names } = say
  const element = elementOf(subject, a.list, say)
  // A field of a row of a list no listing says the subject of is said as
  // its path, and a value as written: no name is asked of a subject guessed.
  const rows: Say = element
    ? say
    : { ...say, names: { ...names, fact: (_, path) => path, value: (_, __, value) => String(value) } }
  const of = element ?? subject
  const group = a.filter ? readConditionGroup(a.filter) : { match: 'all' as Combinator, clauses: [] }
  const conditions = group === null ? [t('sentence.raw')] : group.clauses.map((c) => sayClause(c, of, rows))
  const listed = names.list(subject, a.list)
  const list =
    conditions.length > 0
      ? t('sentence.list.where', {
          list: listed,
          conditions: listFormat(
            conditions,
            say.locale,
            group?.match === 'any' ? 'disjunction' : 'conjunction',
          ),
        })
      : listed
  const field = a.field ? rows.names.fact(of, a.field) : ''
  const said = t(`sentence.aggregate.${a.function}`, { list, field })
  const time = a.time ? rows.names.fact(of, a.time) : ''
  const window = parseWindow(a.window)
  if (window && window.unit === 'd' && window.n === 0)
    return t('sentence.window.today', { aggregate: said, time })
  if (window) return t(`sentence.window.${window.unit}`, { aggregate: said, time, n: window.n })
  return a.function === 'last' && a.time ? t('sentence.last.by', { aggregate: said, time }) : said
}

/** A calculated fact's formula, said: what it aggregates, of which rows,
 * within what time, the fields of the row it names, and the arithmetic
 * between. */
export function sayFormula(formula: Formula, subject: string, say: Say): string {
  if ('aggregate' in formula) return sayAggregation(formula.aggregate, subject, say)
  if ('field' in formula) return say.names.fact(subject, formula.field)
  if ('number' in formula) return count(formula.number, normalizeLocale(say.locale))
  const op = arithmeticOf(formula)!
  const [left, right] = sidesOf(formula)!.map((side) =>
    arithmeticOf(side)
      ? say.t('sentence.group', { formula: sayFormula(side, subject, say) })
      : sayFormula(side, subject, say),
  )
  return say.t(`sentence.arithmetic.${op}`, { left: left!, right: right! })
}

/** A condition, said as its clauses and combinator, or as one that holds
 * when it is more than simple clauses. */
function sayConditionGroup(
  condition: string | null | undefined,
  subject: string,
  say: Say,
): { clauses: string[]; match: Combinator } {
  const group = readConditionGroup(condition)
  if (group === null) return { clauses: [say.t('sentence.raw')], match: 'all' }
  return { clauses: group.clauses.map((c) => sayClause(c, subject, say)), match: group.match }
}

/** A condition, said as its clauses, or as one that holds when it is more
 * than clauses. */
export function sayCondition(condition: string | null | undefined, subject: string, say: Say): string[] {
  return sayConditionGroup(condition, subject, say).clauses
}

function sayAction(action: Action, subject: string, say: Say): string {
  const { t, names } = say
  const own = (() => {
    switch (action.do) {
      case 'notify':
        return t('sentence.action.notify', {
          audience: names.audience(sayText(action.audience, subject, say)),
        })
      case 'send': {
        const sent = t(`sentence.action.send.${action.channel}`, { to: sayText(action.to, subject, say) })
        return 'template' in action.content
          ? t('sentence.action.template', {
              action: sent,
              template: names.template(action.content.template.name),
            })
          : sent
      }
      case 'execute':
        return t('sentence.action.execute', { operation: names.operation(action.operation) })
      case 'document':
        return t('sentence.action.document', { document: names.document(action.kind) })
      case 'ask':
        return t('sentence.action.ask')
      case 'follow_up': {
        const after = sayInterval(action.after, say)
        const recheck =
          action.recheck == null || action.recheck.trim() === ''
            ? null
            : sayConditionGroup(action.recheck, subject, say)
        return recheck === null
          ? t('sentence.action.follow_up', { after })
          : t('sentence.action.follow_up.recheck', {
              after,
              recheck: listFormat(
                recheck.clauses,
                say.locale,
                recheck.match === 'any' ? 'disjunction' : 'conjunction',
              ),
            })
      }
      case 'approval':
        return t('sentence.action.approval', {
          audience: names.audience(sayText(action.audience, subject, say)),
        })
    }
  })()
  if (!('then' in action) || action.then.length === 0) return own
  return t(`sentence.then.${action.do}`, { action: own, then: sayActions(action.then, subject, say) })
}

/** What runs after an action, as one list; the rule's own actions, each a
 * clause of its own, apart (`; `), so that what one nests reads as its. */
function sayActions(actions: Action[], subject: string, say: Say, top = false): string {
  if (actions.length === 0) return say.t('sentence.action.nothing')
  const said = actions.map((a) => sayAction(a, subject, say))
  return top ? said.join(say.t('sentence.separator')) : listFormat(said, say.locale, 'conjunction')
}

const capital = (text: string, locale: string) =>
  text.charAt(0).toLocaleUpperCase(normalizeLocale(locale)) + text.slice(1)

/** The sentence `definition` reads as. */
export function sentenceOf(definition: Definition, say: Say): Sentence {
  const { t, locale, names } = say
  const subject = definition.subject
  const trigger = definition.trigger
  let when: string
  if (trigger.on === 'event')
    when = t('sentence.when.event', {
      events: listFormat(trigger.types.map(names.event), locale, 'disjunction'),
    })
  else if (trigger.on === 'sweep') {
    const schedule = parseSchedule(trigger.schedule)
    when =
      schedule?.kind === 'every'
        ? t('sentence.when.every', {
            interval: sayInterval(`${schedule.every.n}${schedule.every.unit}`, say),
          })
        : schedule?.kind === 'daily'
          ? schedule.days.length === WEEKDAYS.length
            ? t('sentence.when.daily', { times: listFormat(schedule.times, locale, 'conjunction') })
            : t('sentence.when.weekdays', {
                days: listFormat(
                  schedule.days.map((d) => t(`weekday.${d}`)),
                  locale,
                  'conjunction',
                ),
                times: listFormat(schedule.times, locale, 'conjunction'),
              })
          : trigger.schedule
  } else when = t('sentence.when.manual')

  // A clause about a calculated fact of the rule's own says what it is.
  const own = new Map((definition.facts ?? []).map((f) => [f.name, sayFormula(f.formula, subject, say)]))
  const saying: Say = {
    ...say,
    names: {
      ...names,
      fact: (s, path) =>
        s === subject && own.has(path)
          ? t('sentence.calculated', { fact: names.fact(s, path), formula: own.get(path)! })
          : names.fact(s, path),
    },
  }
  const conditionGroup = sayConditionGroup(definition.condition, subject, saying)
  const conditions = conditionGroup.clauses
  const facts = [...own].map(([name, formula]) =>
    t('sentence.fact', { fact: names.fact(subject, name), formula }),
  )
  const enters =
    trigger.on === 'sweep' && definition.condition
      ? t(trigger.fires === 'every_run' ? 'sentence.every_run' : 'sentence.enters')
      : null
  const ask = definition.ask
    ? t('sentence.ask', {
        threshold: new Intl.NumberFormat(normalizeLocale(locale), { style: 'percent' }).format(
          definition.ask.threshold,
        ),
        question: sayText(definition.ask.question, subject, say),
      })
    : null
  const actions = sayActions(definition.actions, subject, say, true)

  const guards = definition.guards
  const limits: string[] = []
  if (guards.cooldown != null)
    limits.push(t('sentence.limit.cooldown', { interval: sayInterval(guards.cooldown, say) }))
  if (guards.max_per_hour != null) limits.push(t('sentence.limit.max_per_hour', { n: guards.max_per_hour }))
  if (guards.max_per_run != null) limits.push(t('sentence.limit.max_per_run', { n: guards.max_per_run }))
  if (guards.quiet_hours != null) limits.push(t('sentence.limit.quiet_hours', { ...guards.quiet_hours }))

  const joined =
    conditions.length > 0
      ? listFormat(conditions, locale, conditionGroup.match === 'any' ? 'disjunction' : 'conjunction')
      : null
  const about = [
    t('sentence.subject', { subject: names.subject(subject) }),
    joined === null ? null : t('sentence.where', { conditions: joined }),
  ]
    .filter((p): p is string => p !== null)
    .join(' ')
  const opening = [when, about, enters, ask].filter((p): p is string => p !== null).join(', ')
  const whole = t('sentence.whole', { opening, actions })
  const text =
    limits.length > 0
      ? `${whole} ${capital(t('sentence.limits', { limits: listFormat(limits, locale, 'conjunction') }), locale)}`
      : whole
  return {
    when,
    subject: t('sentence.subject', { subject: names.subject(subject) }),
    conditions,
    joined,
    facts,
    enters,
    ask,
    actions,
    limits,
    text,
  }
}

/** Each step of a rule, said on its own as a sentence: what a step's page
 * shows under its form. */
export type StepSentences = Record<Step, string>

const said = (key: string, params: Record<string, string>, say: Pick<Say, 't' | 'locale'>) =>
  capital(say.t(key, params), say.locale)

/** Each step of a rule said on its own, from its `sentence`: when it runs
 * and about what, which rows (every row when it has no condition), what the
 * AI is asked (that it is not), what it does, its limits (that it has
 * none). Each step has its message, its parts as parameters, so that a host
 * words a step apart from the whole sentence. */
export function stepSentences(sentence: Sentence, say: Pick<Say, 't' | 'locale'>): StepSentences {
  const { when, subject, enters, joined, ask, actions, limits } = sentence
  return {
    when:
      enters === null
        ? said('sentence.step.when', { when, subject }, say)
        : said('sentence.step.when.enters', { when, subject, enters }, say),
    only_if:
      joined === null
        ? said('sentence.step.every_row', {}, say)
        : said('sentence.step.only_if', { conditions: joined }, say),
    ask: ask === null ? said('sentence.step.no_ask', {}, say) : said('sentence.step.ask', { ask }, say),
    do: said('sentence.step.do', { actions }, say),
    limits:
      limits.length === 0
        ? said('sentence.step.no_limits', {}, say)
        : said('sentence.step.limits', { limits: listFormat(limits, say.locale, 'conjunction') }, say),
  }
}

/** One action, and what runs after it, said as a sentence of its own:
 * `Email {{email}}.` */
export function actionSentence(action: Action, subject: string, say: Say): string {
  return said('sentence.step.action', { action: sayAction(action, subject, say) }, say)
}
