// A rule's draft as its editor holds it, step by step: when it runs, only if
// what, what the AI is asked, what it does, and its limits — each step's
// pickers filled from the catalogue, every change a new draft made here
// from what a person typed, what keeps it from being saved found as it is
// made, and the sentence it reads as. A view only binds these.
//
// It saves nothing: the host sends `saving` — the draft, and the shared
// facts it makes or changes — to its own handler (which calls
// `Engine::check_saving`, stores the shared facts, then calls
// `Engine::create` or `Engine::edit`) and hands back the refusal, if any,
// as `invalid`, which is shown beside the part it names.

import {
  computed,
  effectScope,
  onScopeDispose,
  ref,
  shallowRef,
  toValue,
  watch,
  type EffectScope,
  type MaybeRefOrGetter,
  type Ref,
} from 'vue'
import {
  channelsOf,
  eventsName,
  eventsOf,
  factAt,
  factsOf,
  factsToTell,
  inputFields,
  operationsOf,
  ruleSubjects,
  subjectOf,
  templatesOf,
  thresholdsOf,
  withinThresholds,
  type Catalogue,
  type FactOption,
  type InputField,
} from '../core/catalogue.js'
import { isPointer, problemsOf, refusalMessage, type Problem } from '../core/check.js'
import type {
  Action,
  AggregateFunction,
  Aggregation,
  AiCondition,
  CalculatedFact,
  Content,
  Definition,
  Drafted,
  EventKey,
  Format,
  Guards,
  Invalid,
  Formula,
  Missing,
  NoticeContent,
  Saving,
  SharedFact,
  SweepFires,
  TimeWindow,
} from '../core/contract/types.js'
import { draftedRule, gapMessage, gapsLeft } from '../core/describe.js'
import {
  arithmetic,
  columnsOf,
  factParts,
  fieldsFor,
  listsOf,
  nameTaken,
  newAggregation,
  newField,
  renameFact as renamed,
  replaceTerm,
  rowField,
  rowFieldsOf,
  sidesOf,
  termAt,
  termPart,
  timesOf,
  walkList,
  withFunction,
  withList,
  withRuleFacts,
  withWindow,
  type Arithmetic,
  type TermPath,
} from '../core/formula.js'
import {
  parseSchedule,
  parseTimeOfDay,
  scheduleOf,
  WEEKDAYS,
  type Unit,
  type Weekday,
} from '../core/durations.js'
import {
  STEPS,
  actionAt,
  addAction,
  holdsThen,
  moveAction,
  newAction,
  newTrigger,
  partIn,
  partOf,
  formatsOf,
  pathOf,
  placeholdersAt,
  removeAction,
  replaceAction,
  same,
  sameDefinition,
  stepOf,
  type ActionKind,
  type ActionPath,
  type Step,
  type TriggerKind,
} from '../core/rule.js'
import { asBlocks } from '../core/blocks.js'
import { actionSentence, sentenceOf, stepSentences } from '../core/sentence.js'
import {
  actionCatalogue,
  factTree,
  subjectGroups,
  type ActionChoice,
  type ActionGroup,
  type FactTree,
} from '../core/choices.js'
import { renameUses, sharedUses, withSharedFacts } from '../core/shared.js'
import { lengthText, readWhen } from '../core/values.js'
import { useCondition, type ConditionEditor } from './useCondition.js'
import { useSpeech, type Speech } from './i18n.js'

export interface RuleEditorOptions extends Speech {
  /** The rule as it is saved: the draft starts from it, and starts over
   * whenever it changes to say something the draft does not (another
   * version, the AI's proposal). */
  definition: MaybeRefOrGetter<Definition>
  catalogue: MaybeRefOrGetter<Catalogue>
  /** Why the server refused the last save, if it did. */
  invalid?: MaybeRefOrGetter<Invalid | null | undefined>
  /** How many relations a fact's path walks, at most. Default 2. */
  depth?: MaybeRefOrGetter<number | undefined>
  /** Where the application's events name the rows they are about: their
   * subject (the default), or a JSON pointer into their body. It is the
   * application's, never a person's: every event rule the editor makes or
   * opens carries it — but one listening to an event type the catalogue
   * lists with a `key` of its own, which carries that one — and a body
   * that is no JSON pointer throws. */
  eventKey?: MaybeRefOrGetter<EventKey | undefined>
}

/** A problem, said, and the part it is about. */
export interface Said {
  part: string
  message: string
}

const clone = (definition: Definition): Definition => JSON.parse(JSON.stringify(definition)) as Definition

/** Whether a fact being edited is to be shared, and the catalogue's shared
 * fact it changes, if it changes one. */
export interface FactScope {
  shared: boolean
  changes?: string
  /** The subject of a shared fact changed here that is another's than the
   * rule's, which it is a fact of and its formula is about. */
  subject?: string
}

/** `definition`, an event rule's key `key`. */
const keyed = (definition: Definition, key: EventKey): Definition =>
  definition.trigger.on === 'event' && !same(definition.trigger.key, key)
    ? { ...definition, trigger: { ...definition.trigger, key } }
    : definition

const privateScopes = (definition: Definition): FactScope[] =>
  (definition.facts ?? []).map(() => ({ shared: false }))

export function useRuleEditor(options: RuleEditorOptions) {
  const catalogue = computed(() => toValue(options.catalogue))
  const { t, locale, names, say } = useSpeech(options, catalogue)
  const eventKey = computed<EventKey>(() => {
    const key = toValue(options.eventKey) ?? 'subject'
    // The key is the application's, not the person's: a malformed one is the
    // application's mistake, refused here rather than shown as a problem no
    // field can fix.
    if (typeof key === 'object' && !isPointer(key.body))
      throw new Error(`useRuleEditor: eventKey.body "${key.body}" is no JSON pointer, which starts with /`)
    return key
  })
  /** The key `definition` is keyed by: that of the first event type it
   * listens to that the catalogue lists with a key, else `eventKey`. */
  const keyOf = (definition: Definition): EventKey => {
    if (definition.trigger.on !== 'event') return eventKey.value
    const listed = catalogue.value.events ?? []
    const own = definition.trigger.types
      .map((type) => listed.find((e) => e.type === type)?.key)
      .find((key) => key != null)
    return own ?? eventKey.value
  }
  const keyedOwn = (definition: Definition): Definition => keyed(definition, keyOf(definition))
  const work = ref<Definition>(keyedOwn(clone(toValue(options.definition))))
  /** For each of `work`'s own facts, by index: whether it is to be shared,
   * and the catalogue's shared fact it changes, if it changes one. A fact
   * to be shared is one of the rule's while it is edited, and leaves it
   * once sent: the draft names it, and `saving` makes or changes it. */
  const scopes = ref<FactScope[]>(privateScopes(work.value))
  const saved = computed(() => toValue(options.definition))
  /** The follow-ups' conditions, each at the place of its action, which an
   * add, a move or a remove moves with the action. */
  type Recheck = { at: Ref<number[]>; scope: EffectScope; editor: ConditionEditor; custom: Ref<boolean> }
  let rechecks: Recheck[] = []
  /** Counts `rechecks` changing: what reads it is told so. */
  const rechecksChanged = ref(0)
  const forgetRechecks = () => {
    for (const { scope } of rechecks) scope.stop()
    rechecks = []
    rechecksChanged.value++
  }
  /** Each follow-up's condition under `parent` moved as its action is: the
   * one at index `i` to `place(i)`, dropped when that is none. */
  const reindex = (parent: ActionPath, place: (index: number) => number | undefined) => {
    rechecks = rechecks.filter((r) => {
      const at = r.at.value
      if (at.length <= parent.length || parent.some((index, i) => at[i] !== index)) return true
      const to = place(at[parent.length]!)
      if (to === undefined) r.scope.stop()
      else r.at.value = [...parent, to, ...at.slice(parent.length + 1)]
      return to !== undefined
    })
    rechecksChanged.value++
  }
  onScopeDispose(forgetRechecks)
  /** The filters of the calculated facts' aggregations, each by the fact's
   * index and the term's path; forgotten when the facts change shape. */
  let filters = new Map<string, { scope: EffectScope; editor: ConditionEditor }>()
  /** Counts `filters` changing: what reads it is told so. */
  const filtersChanged = ref(0)
  const forgetFilters = () => {
    for (const { scope } of filters.values()) scope.stop()
    filters = new Map()
    filtersChanged.value++
  }
  onScopeDispose(forgetFilters)
  // A host that hands back what `draft` says — a v-model — starts nothing
  // over.
  /** A draft the AI made, and the gaps it left. */
  const drafted = shallowRef<{ definition: Definition; missing: Missing[] } | null>(null)
  const catalogueShared = computed(() => catalogue.value.shared ?? [])
  /** The rule to save: its own facts, but those to be shared. */
  const draft = computed<Definition>(() => {
    const facts = (work.value.facts ?? []).filter((_, i) => !scopes.value[i]?.shared)
    const next: Definition = { ...work.value, facts }
    if (facts.length === 0) delete next.facts
    return next
  })
  /** The shared facts the draft makes, and those it changes, each with
   * its place among the facts edited. */
  const sharing = computed(() => {
    const create: SharedFact[] = []
    const update: SharedFact[] = []
    const at = { create: [] as number[], update: [] as number[] }
    ;(work.value.facts ?? []).forEach((fact, i) => {
      const scope = scopes.value[i]
      if (!scope?.shared) return
      const was = catalogueShared.value.find((s) => s.name === scope.changes)
      if (was && same(was.formula, fact.formula)) return
      const made: SharedFact = {
        subject: was?.subject ?? work.value.subject,
        name: fact.name,
        formula: fact.formula,
      }
      if (was?.description != null) made.description = was.description
      ;(was ? update : create).push(made)
      at[was ? 'update' : 'create'].push(i)
    })
    return { create, update, at }
  })
  /** What the host saves: the draft, and the shared facts it makes or
   * changes (`Engine::check_saving`). */
  const saving = computed<Saving>(() => ({
    definition: draft.value,
    ...(sharing.value.create.length > 0 ? { create: sharing.value.create } : {}),
    ...(sharing.value.update.length > 0 ? { update: sharing.value.update } : {}),
  }))
  const start = (definition: Definition) => {
    forgetRechecks()
    forgetFilters()
    drafted.value = null
    work.value = keyedOwn(clone(definition))
    scopes.value = privateScopes(definition)
    changing.value = null
  }
  watch(
    saved,
    (definition) => {
      if (!sameDefinition(definition, draft.value)) start(definition)
    },
    { deep: true },
  )
  watch([eventKey, () => catalogue.value.events], () => (work.value = keyedOwn(work.value)), { deep: true })
  // A shared fact made or changed here that the catalogue comes to have as
  // it is here was saved: it is the catalogue's, and leaves the rule's
  // facts. One opened and not changed, which the catalogue had already as
  // it is, stays open.
  watch(catalogueShared, (shared, before) => {
    const facts = work.value.facts ?? []
    const stored = facts.map((fact, i) => {
      const scope = scopes.value[i]
      const subject = scope?.subject ?? work.value.subject
      const as = (list: readonly SharedFact[]) =>
        list.some((s) => s.name === fact.name && s.subject === subject && same(s.formula, fact.formula))
      return scope?.shared === true && as(shared) && !as(before ?? [])
    })
    if (!stored.some(Boolean)) return
    forgetFilters()
    scopes.value = scopes.value.filter((_, i) => !stored[i])
    setOwnFacts(facts.filter((_, i) => !stored[i]))
  })

  /** Whether the draft says something other than what is saved, or makes
   * or changes a shared fact. */
  const dirty = computed(
    () =>
      !sameDefinition(draft.value, saved.value) ||
      sharing.value.create.length > 0 ||
      sharing.value.update.length > 0,
  )
  /** The draft starts over: from what is saved, or from `definition`. */
  const reset = (definition?: Definition) => start(definition ?? saved.value)
  /** The draft starts over from one the AI made (`Engine::describe`), each
   * part it left missing marked until it is filled: its limits and time
   * zone the draft's own where the description states none. */
  const fill = (made: Drafted) => {
    const definition = draftedRule(made.definition, work.value)
    start(definition)
    drafted.value = { definition: clone(definition), missing: made.missing }
  }
  /** Whether the draft is still one the AI made: a reset or another rule
   * drops it. */
  const holdsDraft = computed(() => drafted.value !== null)
  /** What the AI's draft left missing that the draft still lacks. */
  const gaps = computed<Missing[]>(() =>
    drafted.value ? gapsLeft(drafted.value.missing, drafted.value.definition, work.value) : [],
  )
  const change = (patch: Partial<Definition>) => (work.value = { ...work.value, ...patch })

  // ------------------------------------------------------------ when
  const listing = computed(() => catalogue.value.facts)
  /** The subjects a rule can be about. */
  const subjects = computed(() => ruleSubjects(listing.value))
  const subject = computed(() => subjectOf(listing.value, work.value.subject))
  const setSubject = (name: string) => change({ subject: name })
  /** The facts, the owner's shared facts and the rule's own calculated
   * facts among their subjects'. */
  const ruleListing = computed(() =>
    withRuleFacts(
      withSharedFacts(listing.value, work.value, catalogueShared.value),
      work.value,
      (i) => scopes.value[i]?.subject == null,
    ),
  )
  const depth = () => toValue(options.depth) ?? 2
  /** The facts a condition, a question or a text can name. */
  const facts = computed<FactOption[]>(() =>
    factsOf(ruleListing.value, work.value.subject, { depth: depth() }),
  )
  /** The facts the AI can be told — an ask's, or an `ask` action's: those
   * a condition can name, but the ids. */
  const tellable = computed<FactOption[]>(() =>
    factsToTell(ruleListing.value, work.value.subject, { depth: depth() }),
  )
  /** The thresholds an AI condition may be saved with: the application's,
   * as its listing says. */
  const thresholds = computed(() => thresholdsOf(listing.value))
  /** The fact a path reaches, however far. */
  const factOf = (path: string) => factAt(ruleListing.value, work.value.subject, path)
  /** The formats a text may write each fact as, by its path: those of its
   * type, for each that has any. */
  const formatsByFact = computed(() => {
    const by: Record<string, Format[]> = {}
    for (const fact of facts.value) {
      const formats = formatsOf(fact.valueType)
      if (formats.length > 0) by[fact.path] = formats
    }
    return by
  })

  const trigger = computed(() => work.value.trigger)
  const setTrigger = (kind: TriggerKind) => {
    if (kind !== work.value.trigger.on)
      change({ trigger: keyedOwn({ ...work.value, trigger: newTrigger(kind) }).trigger })
  }
  /** Whether an event can name a row of the subject: its key is one column. */
  const canListen = computed(() => eventsName(listing.value, work.value.subject))
  /** The event types a rule of this subject can listen to. */
  const events = computed(() => eventsOf(catalogue.value, work.value.subject))
  const setEvents = (types: string[]) => {
    const now = work.value.trigger
    if (now.on === 'event')
      change({ trigger: keyedOwn({ ...work.value, trigger: { ...now, types } }).trigger })
  }
  /** One event type listened to, or not. */
  const toggleEvent = (type: string, on: boolean) => {
    const now = work.value.trigger
    if (now.on !== 'event') return
    const rest = now.types.filter((x) => x !== type)
    setEvents(on ? [...rest, type] : rest)
  }
  /** A sweep's schedule as its fields show it, as typed; null for another
   * trigger. */
  const schedule = computed(() =>
    work.value.trigger.on === 'sweep' ? readWhen(work.value.trigger.schedule) : null,
  )
  /** A sweep's schedule `text`, written as the crate writes it when it
   * reads; which rows it fires for kept. */
  const setSchedule = (text: string) => {
    const now = work.value.trigger
    if (now.on !== 'sweep') return
    const read = parseSchedule(text)
    change({ trigger: { ...now, schedule: read ? scheduleOf(read) : text } })
  }
  /** The days of the week a daily schedule names, Monday first: none when
   * it runs on all of them. */
  const dayWords = () => {
    const when = schedule.value
    return when?.kind === 'daily' && when.days.length < 7 ? when.days : []
  }
  /** A daily sweep at the times typed, by spaces or commas, on its days:
   * in order when they read, as typed when they do not. */
  const setDailyTimes = (text: string) => {
    const now = work.value.trigger
    if (now.on !== 'sweep') return
    const times = text.split(/[\s,]+/).filter(Boolean)
    const written = ['daily', ...dayWords(), ...times].join(' ')
    if (times.every((x) => parseTimeOfDay(x) != null)) setSchedule(written)
    else change({ trigger: { ...now, schedule: written } })
  }
  /** A daily sweep on `day` too, or no longer: the last day is never taken
   * away, since a schedule runs on one at least. */
  const toggleWeekday = (day: Weekday, on: boolean) => {
    const now = work.value.trigger
    const when = schedule.value
    if (now.on !== 'sweep' || when?.kind !== 'daily') return
    const days = on ? [...new Set([...when.days, day])] : when.days.filter((d) => d !== day)
    if (days.length === 0) return
    const read = parseSchedule(['daily', ...when.times].join(' '))
    if (read?.kind === 'daily') setSchedule(scheduleOf({ ...read, days }))
    else
      change({
        trigger: {
          ...now,
          schedule: [
            'daily',
            ...(days.length === WEEKDAYS.length ? [] : WEEKDAYS.filter((d) => days.includes(d))),
            ...when.times,
          ].join(' '),
        },
      })
  }
  /** A sweep of `kind`, as it starts: daily at 09:00, or every 15 minutes. */
  const setScheduleKind = (kind: 'daily' | 'every') =>
    setSchedule(kind === 'daily' ? 'daily 09:00' : 'every 15m')
  /** Which rows a sweep fires for; null for another trigger. */
  const fires = computed<SweepFires | null>(() =>
    work.value.trigger.on === 'sweep' ? (work.value.trigger.fires ?? 'entering') : null,
  )
  /** A sweep that fires for the rows that entered the state, or for every
   * row in it at every run. A rule that fires on entering does not say so,
   * as the crate writes it. */
  const setFires = (to: SweepFires) => {
    const now = work.value.trigger
    if (now.on !== 'sweep') return
    const rest = { on: now.on, schedule: now.schedule }
    change({ trigger: to === 'entering' ? rest : { ...rest, fires: to } })
  }
  /** A sweep every `n` `unit`s; the unit kept when there is no number. */
  const setEvery = (n: number, unit: Unit) => setSchedule(`every ${lengthText(n, unit)}`)
  const setTimeZone = (zone: string) => change({ time_zone: zone })

  // ------------------------------------------------------------ only if
  const condition = useCondition({
    condition: () => work.value.condition,
    set: (text) => change({ condition: text }),
    facts,
    factOf,
    timeZone: () => work.value.time_zone,
  })

  // ------------------------------------------------------------ calculated facts
  /** The rule's own calculated facts. */
  const ownFacts = computed<CalculatedFact[]>(() => work.value.facts ?? [])
  const setOwnFacts = (list: CalculatedFact[]) => {
    const next: Definition = { ...work.value, facts: list }
    if (list.length === 0) delete next.facts
    work.value = next
  }
  /** The lists a calculated fact can aggregate. */
  const lists = computed(() => listsOf(listing.value, work.value.subject, { depth: depth() }))
  /** The subject the `index`th fact is of: the rule's, or a shared fact's
   * changed here. */
  const subjectAt = (index: number) => scopes.value[index]?.subject ?? work.value.subject
  /** The lists the `index`th fact can aggregate. */
  const listsAt = (index: number) =>
    scopes.value[index]?.subject == null
      ? lists.value
      : listsOf(listing.value, subjectAt(index), { depth: depth() })
  /** Adds a calculated fact, a count of the first list, named apart. */
  /** A name nothing of the subject and no shared fact has: `base_1`,
   * `base_2`… */
  const unusedName = (base: string) => {
    const shared = catalogueShared.value.map((s) => s.name)
    for (let n = 1; ; n++) {
      const name = `${base}_${n}`
      if (!shared.includes(name) && !nameTaken(listing.value, work.value, name)) return name
    }
  }
  /** Adds a calculated fact, a count of the first list, named apart. */
  const addFact = () => {
    forgetFilters()
    scopes.value = [...scopes.value, { shared: false }]
    setOwnFacts([
      ...ownFacts.value,
      { name: unusedName('fact'), formula: newAggregation(listing.value, work.value.subject) },
    ])
  }
  /** Takes a calculated fact out; one that changes a shared fact leaves it
   * as it is. */
  const removeFact = (index: number) => {
    forgetFilters()
    scopes.value = scopes.value.filter((_, i) => i !== index)
    setOwnFacts(ownFacts.value.filter((_, i) => i !== index))
  }
  /** Names a calculated fact, as typed: what names it is left as it is. A
   * shared fact changed here keeps its name: it is renamed where the host
   * keeps it. */
  const setFactName = (index: number, name: string) => {
    if (scopes.value[index]?.changes == null)
      work.value = renamed(listing.value, work.value, index, name, name)
  }
  /** Renames a calculated fact, and what names it `from` (its name by
   * default) with it: a field calls it once the name is typed, with the
   * name it started from. */
  const renameFact = (index: number, name: string, from?: string) => {
    if (scopes.value[index]?.changes == null)
      work.value = renamed(listing.value, work.value, index, name, from)
  }

  // ------------------------------------------------------------ shared facts
  /** Whether the `index`th fact is to be shared, and which shared fact it
   * changes. */
  const factScope = (index: number): FactScope => scopes.value[index] ?? { shared: false }
  /** The `index`th fact used in other rules, or this one's alone: one that
   * changes a shared fact stays shared. */
  const setShared = (index: number, shared: boolean) => {
    if (scopes.value[index] == null || scopes.value[index]!.changes != null) return
    scopes.value = scopes.value.map((s, i) => (i === index ? { shared } : s))
  }
  /** The owner's shared facts the draft names, but those it changes here. */
  const sharedNamed = computed<SharedFact[]>(() => {
    const named = sharedUses(listing.value, work.value, catalogueShared.value)
    const changed = scopes.value.map((s) => s.changes)
    return catalogueShared.value.filter((s) => named.includes(s.name) && !changed.includes(s.name))
  })
  /** The shared facts the rule as saved names. */
  const savedNamed = computed(() => sharedUses(listing.value, saved.value, catalogueShared.value))
  /** How many rules but this one name the shared fact `name`, as the host
   * counts them. */
  const others = (name: string): number => {
    const fact = catalogueShared.value.find((s) => s.name === name)
    return Math.max(0, (fact?.rules ?? 0) - (savedNamed.value.includes(name) ? 1 : 0))
  }
  /** The warning before the shared fact `name` is changed: how many other
   * rules use it (`{n}`) and how many do with this one (`{count}`), and,
   * when the host says it, how many of those the change switches off
   * (`{off}`, in the `_off` messages); whether it offers a copy. */
  const warning = (name: string): string => {
    const n = others(name)
    const off = catalogueShared.value.find((s) => s.name === name)?.switched_off
    const key = canCopy(name) ? 'calculated.shared_warning' : 'calculated.shared_warning_all'
    return off == null ? t(key, { n, count: n + 1 }) : t(`${key}_off`, { n, count: n + 1, off })
  }
  /** Whether a shared fact can be copied for this rule alone: it is a fact
   * of the rule's subject, as the rule's own facts are. */
  const canCopy = (name: string) =>
    catalogueShared.value.some((s) => s.name === name && s.subject === work.value.subject)
  /** The shared fact `name` changed from here, for every rule that names
   * it: it joins the rule's facts to be edited, its name kept. */
  const changeShared = (name: string) => {
    const fact = catalogueShared.value.find((s) => s.name === name)
    if (!fact || ownFacts.value.some((f) => f.name === name)) return
    forgetFilters()
    const subject = fact.subject === work.value.subject ? {} : { subject: fact.subject }
    scopes.value = [...scopes.value, { shared: true, changes: name, ...subject }]
    setOwnFacts([...ownFacts.value, { name, formula: JSON.parse(JSON.stringify(fact.formula)) as Formula }])
  }
  /** The shared fact a person asked to change that other rules use, while
   * the screen says so and asks how: for every rule, or as a copy for this
   * one alone. The host's API never asks. */
  const changing = ref<string | null>(null)
  /** Asks to change the shared fact `name`: at once when no other rule
   * uses it, else once the person says how (`answerChange`). */
  const editShared = (name: string) => {
    if (others(name) > 0) changing.value = name
    else changeShared(name)
  }
  /** How the shared fact asked about is changed: for every rule that uses
   * it, as a copy for this rule alone, or not at all. */
  const answerChange = (how: 'all' | 'copy' | null) => {
    const name = changing.value
    changing.value = null
    if (name != null && how === 'all') changeShared(name)
    if (name != null && how === 'copy') copyShared(name)
  }
  /** A copy of the shared fact `name` for this rule alone, named apart:
   * what named the shared one names the copy, and the shared one is as it
   * was for every other rule. */
  const copyShared = (name: string) => {
    const fact = catalogueShared.value.find((s) => s.name === name)
    if (!fact || !canCopy(name)) return
    const copy = unusedName(name)
    forgetFilters()
    const index = ownFacts.value.findIndex((f) => f.name === name)
    const facts = ownFacts.value.filter((_, i) => i !== index)
    scopes.value = [...scopes.value.filter((_, i) => i !== index), { shared: false }]
    const formula = index === -1 ? fact.formula : ownFacts.value[index]!.formula
    work.value = renameUses({ ...work.value, facts: [...facts, { name: copy, formula }] }, name, copy)
  }
  /** The term at `path` of the `index`th calculated fact's formula. */
  const term = (index: number, path: TermPath): Formula | undefined => {
    const fact = ownFacts.value[index]
    return fact && termAt(fact.formula, path)
  }
  const setTerm = (index: number, path: TermPath, next: Formula) =>
    setOwnFacts(
      ownFacts.value.map((f, i) => (i === index ? { ...f, formula: replaceTerm(f.formula, path, next) } : f)),
    )
  /** The aggregation at `path`, changed by `change`. */
  const changeAggregation = (index: number, path: TermPath, change: (a: Aggregation) => Aggregation) => {
    const now = term(index, path)
    if (now && 'aggregate' in now) setTerm(index, path, { aggregate: change(now.aggregate) })
  }
  /** What it makes of the rows: a field it does not take gives way to one
   * it does. */
  const setFunction = (index: number, path: TermPath, fn: AggregateFunction) =>
    changeAggregation(index, path, (a) => withFunction(listing.value, subjectAt(index), a, fn))
  /** Which rows: what named a row of the old list starts over. */
  const setList = (index: number, path: TermPath, list: string) => {
    filters.get(filterKey(index, path))?.scope.stop()
    filters.delete(filterKey(index, path))
    filtersChanged.value++
    changeAggregation(index, path, (a) => withList(listing.value, subjectAt(index), a, list))
  }
  const setField = (index: number, path: TermPath, field: string) =>
    changeAggregation(index, path, (a) => ({ ...a, field }))
  const setTime = (index: number, path: TermPath, time: string) =>
    changeAggregation(index, path, (a) => ({ ...a, time }))
  /** Within a window, or over all time for none. */
  const setWindow = (index: number, path: TermPath, window: TimeWindow | null) =>
    changeAggregation(index, path, (a) => withWindow(listing.value, subjectAt(index), a, window))
  /** The term is related rows, a field of the subject's own row, or a
   * number. */
  const setTermKind = (index: number, path: TermPath, kind: 'aggregate' | 'field' | 'number') => {
    const now = term(index, path)
    if (!now || kind in now) return
    forgetFilters()
    setTerm(
      index,
      path,
      kind === 'number'
        ? { number: 1 }
        : kind === 'field'
          ? newField(listing.value, subjectAt(index), path.length > 0)
          : newAggregation(listing.value, subjectAt(index)),
    )
  }
  /** The field of the subject's own row the term at `path` is. */
  const setColumn = (index: number, path: TermPath, field: string) => {
    const now = term(index, path)
    if (now && 'field' in now) setTerm(index, path, { field })
  }
  /** The fields of the subject's own row the term at `path` can be: numbers
   * when it is a side of arithmetic. */
  const columnsAt = (index: number, path: TermPath) =>
    columnsOf(listing.value, subjectAt(index), path.length > 0)
  /** A number, as typed: one that does not read is named a problem. */
  const setNumber = (index: number, path: TermPath, raw: string) =>
    setTerm(index, path, { number: raw.trim() === '' ? Number.NaN : Number(raw) })
  /** The term at `path`, `op` a new count. */
  const combine = (index: number, path: TermPath, op: Arithmetic) => {
    const now = term(index, path)
    if (!now) return
    forgetFilters()
    setTerm(index, path, arithmetic(op, now, newAggregation(listing.value, subjectAt(index))))
  }
  /** The arithmetic at `path` made another. */
  const setArithmetic = (index: number, path: TermPath, op: Arithmetic) => {
    const sides = sidesOf(term(index, path) ?? { number: 0 })
    if (sides) setTerm(index, path, arithmetic(op, ...sides))
  }
  /** The arithmetic one of whose sides `path` is, replaced by that side. */
  const keepSide = (index: number, path: TermPath) => {
    const side = term(index, path)
    if (!side || path.length === 0) return
    forgetFilters()
    setTerm(index, path.slice(0, -1), side)
  }
  /** The fields what the aggregation at `path` makes takes. */
  const fieldsAt = (index: number, path: TermPath) => {
    const now = term(index, path)
    return now && 'aggregate' in now
      ? fieldsFor(listing.value, subjectAt(index), now.aggregate.list, now.aggregate.function, depth())
      : []
  }
  /** The times the rows of the aggregation at `path` are dated by. */
  const timesAt = (index: number, path: TermPath) => {
    const now = term(index, path)
    return now && 'aggregate' in now
      ? timesOf(listing.value, subjectAt(index), now.aggregate.list, depth())
      : []
  }
  /** The subject of the rows the aggregation at `path` reads; the rule's
   * when its list leads nowhere. */
  const elementAt = (index: number, path: TermPath) => {
    const now = term(index, path)
    const walked =
      now && 'aggregate' in now ? walkList(listing.value, subjectAt(index), now.aggregate.list) : null
    return walked && typeof walked === 'object' ? walked.element : subjectAt(index)
  }
  /** The fields of the rows the aggregation at `path` reads: what its
   * filter's clauses are about. */
  const filterFacts = (index: number, path: TermPath) =>
    rowFieldsOf(listing.value, elementAt(index, path), depth())
  const filterKey = (index: number, path: TermPath) => `${index}:${path.join('')}`
  /** The filter of the aggregation at `path`, as clauses about the fields
   * of its rows. */
  const filter = (index: number, path: TermPath): ConditionEditor => {
    void filtersChanged.value
    const key = filterKey(index, path)
    let found = filters.get(key)
    if (!found) {
      const scope = effectScope(true)
      const at = [...path]
      const editor = scope.run(() =>
        useCondition({
          condition: () => {
            const now = term(index, at)
            return now && 'aggregate' in now ? now.aggregate.filter : null
          },
          set: (text) =>
            changeAggregation(index, at, (a) => {
              const next = { ...a }
              if (text == null) delete next.filter
              else next.filter = text
              return next
            }),
          facts: () => filterFacts(index, at),
          factOf: (p) => {
            const now = term(index, at)
            return now && 'aggregate' in now
              ? rowField(listing.value, subjectAt(index), now.aggregate.list, p)
              : undefined
          },
          timeZone: () => work.value.time_zone,
        }),
      )!
      found = { scope, editor }
      filters.set(key, found)
      filtersChanged.value++
    }
    return found.editor
  }
  /** What is wrong with the `index`th calculated fact that no field of it
   * shows, said. */
  const problemsInFact = (index: number): Said[] => {
    const fact = ownFacts.value[index]
    const shown = fact ? factParts(fact).map((p) => `facts[${index}]${p}`) : []
    const here = `facts[${index}]`
    return said.value.filter(
      (p) => (p.part === here || p.part.startsWith(`${here}.`)) && !shown.includes(p.part),
    )
  }

  // ------------------------------------------------------------ ask the AI
  const setAsk = (ask: AiCondition | null) => change({ ask })
  /** The AI is asked: an empty question, at 80 % at least — or the nearest
   * the application allows. */
  const startAsk = () =>
    setAsk({ question: '', facts: [], fields: [], threshold: withinThresholds(0.8, thresholds.value) })
  const updateAsk = (patch: Partial<AiCondition>) => {
    if (work.value.ask) setAsk({ ...work.value.ask, ...patch })
  }
  /** The fields a yes extracts, typed by spaces or commas. */
  const setAskFields = (text: string) => updateAsk({ fields: text.split(/[\s,]+/).filter(Boolean) })
  /** The least confidence, as typed: no number is none, which a check
   * names. */
  const setThreshold = (raw: string) => updateAsk({ threshold: raw.trim() === '' ? Number.NaN : Number(raw) })
  /** What a slider of the least confidence spans, in hundredths: the
   * thresholds, and as far as the threshold when the rule kept one
   * outside them, so that it shows where it is. */
  const thresholdScale = computed(() => {
    const { least, most } = thresholds.value
    const at = work.value.ask?.threshold ?? least
    const kept = at >= 0 && at <= 1 ? at : least
    const down = (n: number) => Math.floor(n * 100 + 1e-9) / 100
    const up = (n: number) => Math.ceil(n * 100 - 1e-9) / 100
    return { min: down(Math.min(least, kept)), max: up(Math.max(most, kept)) }
  })
  /** The least confidence a slider moved to: the nearest of the
   * thresholds. */
  const slideThreshold = (raw: string) =>
    updateAsk({ threshold: withinThresholds(Number(raw), thresholds.value) })
  /** What a yes extracts, one more field: the text typed, by spaces or
   * commas. */
  const addAskField = (text: string) => setAskFields([...(work.value.ask?.fields ?? []), text].join(' '))
  /** What a yes extracts, but the field at `index`. */
  const removeAskField = (index: number) =>
    updateAsk({ fields: (work.value.ask?.fields ?? []).filter((_, i) => i !== index) })
  /** One fact told the AI, or not. */
  const toggleAskFact = (path: string, on: boolean) => {
    const told = (work.value.ask?.facts ?? []).filter((f) => f !== path)
    updateAsk({ facts: on ? [...told, path] : told })
  }

  // ------------------------------------------------------------ do this
  const action = (path: ActionPath) => actionAt(work.value, path)
  /** The actions under `parent`: the rule's own for `[]`. */
  const under = (parent: ActionPath) => {
    if (parent.length === 0) return work.value.actions
    const at = action(parent)
    return at && holdsThen(at) ? at.then : []
  }
  /** Adds an action of `kind` under `parent` (`[]` for the rule's own), at
   * `index` or last. */
  const add = (parent: ActionPath, kind: ActionKind, index?: number) => {
    const at = index ?? under(parent).length
    reindex(parent, (i) => (i >= at ? i + 1 : i))
    work.value = addAction(work.value, parent, newAction(kind), at)
  }
  const replace = (path: ActionPath, next: Action) => (work.value = replaceAction(work.value, path, next))
  /** The action at `path`, some of its fields changed. */
  const patch = (path: ActionPath, fields: Record<string, unknown>) => {
    const old = action(path)
    if (old) replace(path, { ...old, ...fields } as Action)
  }
  const remove = (path: ActionPath) => {
    const k = path[path.length - 1]
    if (k === undefined) return
    reindex(path.slice(0, -1), (i) => (i === k ? undefined : i > k ? i - 1 : i))
    work.value = removeAction(work.value, path)
  }
  /** The action at `path` moved `by` places among its siblings, as far as
   * they go. */
  const move = (path: ActionPath, by: number) => {
    const k = path[path.length - 1]
    if (k === undefined) return
    const parent = path.slice(0, -1)
    const to = Math.max(0, Math.min(under(parent).length - 1, k + by))
    reindex(parent, (i) =>
      i === k ? to : k < to && i > k && i <= to ? i - 1 : to < k && i >= to && i < k ? i + 1 : i,
    )
    work.value = moveAction(work.value, path, by)
  }
  /** What a text of the action at `path` may name: the facts, the formats
   * each that has any may be written as, and what the AI and the actions
   * before it said. */
  const placeholders = (path: ActionPath) => ({
    facts: facts.value.map((f) => f.path),
    formats: formatsByFact.value,
    context: placeholdersAt(work.value, path),
  })
  const operations = computed(() => operationsOf(catalogue.value, work.value.subject))
  /** The fields of an operation's input form. */
  const inputOf = (operation: string): InputField[] =>
    inputFields(operations.value.find((o) => o.name === operation)?.input)
  const templates = (channel: string) => templatesOf(catalogue.value, channel)
  const channels = computed(() => channelsOf(catalogue.value))
  const documents = computed(() => catalogue.value.documents ?? [])
  /** Whether the catalogue lists the templates (an empty list: none), so
   * that a template is picked from them, not typed. */
  const templatesListed = computed(() => catalogue.value.templates != null)
  /** Whether the catalogue lists the documents (an empty list: none). */
  const documentsListed = computed(() => catalogue.value.documents != null)
  const audiences = computed(() => catalogue.value.audiences ?? [])

  /** A message's channel, picked: when switching a text message away from
   * `email`, email-only fields (`subject` and `html`) are dropped so they
   * cannot remain attached and uneditable. */
  const setChannel = (path: ActionPath, channel: string) => {
    const now = action(path)
    if (now?.do !== 'send') return
    if (channel !== 'email' && 'text' in now.content) {
      const next = { ...now.content.text }
      delete next.subject
      delete next.html
      patch(path, { channel, content: { text: next } })
    } else {
      patch(path, { channel })
    }
  }
  /** A message's or a notice's content. A notice is never a template, and
   * its title is always there: one left out is blank, and said missing. */
  const setContent = (path: ActionPath, content: Content | NoticeContent) => {
    if (action(path)?.do !== 'notify') return patch(path, { content })
    if ('template' in content) return
    patch(path, {
      content:
        'text' in content
          ? { text: { ...content.text, subject: content.text.subject ?? '' } }
          : { blocks: { ...content.blocks, subject: content.blocks.subject ?? '' } },
    })
  }
  /** A message's content as `kind`: a text becomes blocks keeping its
   * subject and its text as paragraphs (`asBlocks`), and is left as it is
   * when it has an HTML version, which blocks do not keep — `useBlocks`'
   * `start({ dropHtml: true })` drops it; anything else starts anew. A
   * notice keeps its title, and is never a template. */
  const setContentKind = (path: ActionPath, kind: 'text' | 'template' | 'blocks') => {
    const now = action(path)
    if (now?.do !== 'send' && now?.do !== 'notify') return
    if (kind === 'blocks') {
      if ('text' in now.content && now.content.text.html != null) return
      return setContent(path, asBlocks(now.content))
    }
    if (now.do === 'notify') {
      if (kind === 'template') return
      const { subject } = 'text' in now.content ? now.content.text : now.content.blocks
      return patch(path, { content: { text: { subject, text: '' } } })
    }
    patch(path, {
      content: kind === 'text' ? { text: { text: '' } } : { template: { name: '', variables: [] } },
    })
  }
  /** The value of a message template's `index`th variable. */
  const setVariable = (path: ActionPath, index: number, value: string) => {
    const now = action(path)
    if (now?.do !== 'send' || !('template' in now.content)) return
    const template = now.content.template
    setContent(path, {
      template: {
        ...template,
        variables: template.variables.map((v, i) => (i === index ? { ...v, value } : v)),
      },
    })
  }
  /** A message's template, picked: its language, and a variable for each of
   * its own, each keeping the value it had. */
  const setTemplate = (path: ActionPath, name: string) => {
    const now = action(path)
    if (now?.do !== 'send') return
    const old = 'template' in now.content ? now.content.template.variables : []
    const known = templates(now.channel).find((x) => x.name === name)
    setContent(path, {
      template: {
        name,
        ...(known?.language ? { language: known.language } : {}),
        variables: known
          ? known.variables.map((v) => ({ name: v, value: old.find((w) => w.name === v)?.value ?? '' }))
          : old,
      },
    })
  }
  /** An operation, picked: its input starts empty. */
  const setOperation = (path: ActionPath, operation: string) => patch(path, { operation, input: {} })
  /** A field of an operation's input, its value as the form gives it:
   * absent when empty; the whole input for the field named `''`. */
  const setInputField = (path: ActionPath, field: string, value: unknown) => {
    const now = action(path)
    if (now?.do !== 'execute') return
    const empty = value === '' || value === undefined
    if (field === '') return patch(path, { input: empty ? {} : value })
    const input = { ...((now.input ?? {}) as Record<string, unknown>) }
    if (empty) delete input[field]
    else input[field] = value
    patch(path, { input })
  }
  /** A number field of an operation's input, as typed: absent when empty. */
  const setInputNumber = (path: ActionPath, field: string, text: string) =>
    setInputField(path, field, text.trim() === '' ? undefined : Number(text))
  /** A field of an operation's input, typed as JSON: kept as text when it
   * does not read. */
  const setInputJson = (path: ActionPath, field: string, text: string) => {
    let value: unknown = text
    try {
      value = text.trim() === '' ? undefined : JSON.parse(text)
    } catch {
      // Kept as typed: the executor's check names it.
    }
    setInputField(path, field, value)
  }
  /** One fact told the AI of an `ask` action, or not. */
  const toggleActionFact = (path: ActionPath, fact: string, on: boolean) => {
    const now = action(path)
    if (now?.do !== 'ask') return
    const told = now.facts.filter((f) => f !== fact)
    patch(path, { facts: on ? [...told, fact] : told })
  }

  /** The condition the follow-up at `path` looks at again, as clauses; and
   * whether it has one of its own rather than the rule's, which it has as
   * soon as a person asks for one, before its first clause holds a value. */
  const recheck = (path: ActionPath) => {
    void rechecksChanged.value
    let found = rechecks.find((r) => r.at.value.join('.') === path.join('.'))
    if (!found) {
      const at = ref([...path])
      const scope = effectScope(true)
      const editor = scope.run(() =>
        useCondition({
          condition: () => {
            const now = action(at.value)
            return now?.do === 'follow_up' ? now.recheck : null
          },
          set: (text) => patch(at.value, { recheck: text }),
          facts,
          factOf,
          timeZone: () => work.value.time_zone,
        }),
      )!
      found = { at, scope, editor, custom: ref(false) }
      rechecks.push(found)
      rechecksChanged.value++
    }
    const entry = found
    return {
      editor: entry.editor,
      /** Whether it looks at a condition of its own. */
      own: () => hasOwn(entry),
      /** It looks at a condition of its own, starting from the rule's or
       * from one empty clause; or at the rule's. */
      setOwn(on: boolean) {
        entry.custom.value = on
        if (!on) return patch(entry.at.value, { recheck: null })
        if (work.value.condition) return patch(entry.at.value, { recheck: work.value.condition })
        entry.editor.setText('')
        entry.editor.add()
      },
    }
  }
  /** Whether a follow-up looks at a condition of its own: asked for, or
   * written. */
  const hasOwn = (r: Recheck) => {
    const now = action(r.at.value)
    return r.custom.value || (now?.do === 'follow_up' && now.recheck != null)
  }

  // ------------------------------------------------------------ limits
  const setGuards = (patch: Partial<Guards>) => {
    const guards: Guards = { ...work.value.guards, ...patch }
    for (const key of Object.keys(guards) as (keyof Guards)[]) if (guards[key] == null) delete guards[key]
    change({ guards })
  }
  /** A cooldown, or none: it starts at 7 days. */
  const setCooldown = (on: boolean) => setGuards({ cooldown: on ? '7d' : null })
  /** Quiet hours, or none: they start from 21:00 to 08:00. */
  const setQuietHours = (on: boolean) =>
    setGuards({ quiet_hours: on ? { from: '21:00', to: '08:00' } : null })
  /** When the quiet hours start or end. */
  const setQuietTime = (end: 'from' | 'to', time: string) => {
    const quiet = work.value.guards.quiet_hours
    if (quiet) setGuards({ quiet_hours: { ...quiet, [end]: time } })
  }
  /** A most, as typed: none when empty; a check names one that is no whole
   * number of 1 or more. */
  const setMost = (name: 'max_per_hour' | 'max_per_run', raw: string) =>
    setGuards({ [name]: raw.trim() === '' ? null : Number(raw) })

  // ------------------------------------------------------------ what is wrong
  /** What keeps the draft from being saved, found here: the catalogue's
   * checks, and a clause that lacks its value. */
  const problems = computed<Problem[]>(() => {
    const found = problemsOf(work.value, catalogue.value, { facts: scopes.value, previous: saved.value })
    const incomplete = (part: string, editor: ConditionEditor) => {
      const index = editor.incomplete.value[0]
      if (index === undefined || found.some((p) => p.part === part)) return
      found.push({ part, code: 'clause_value', params: { fact: editor.clauses.value?.[index]?.fact ?? '' } })
    }
    incomplete('condition', condition)
    void rechecksChanged.value
    for (const r of rechecks) if (hasOwn(r)) incomplete(`${partOf(r.at.value)}.recheck`, r.editor)
    void filtersChanged.value
    for (const [key, { editor }] of filters) {
      const [index, sides] = key.split(':') as [string, string]
      const fact = ownFacts.value[Number(index)]
      const path = [...sides].map(Number) as (0 | 1)[]
      if (fact && termAt(fact.formula, path))
        incomplete(`facts[${index}]${termPart(fact.formula, path)}.filter`, editor)
    }
    return found
  })
  /** The server's refusal of the last save: the host clears it as it sees
   * fit. */
  const invalid = computed(() => toValue(options.invalid) ?? null)
  /** Where in the draft as it is edited a part of what was sent is: the
   * rule's (`definition.condition`, or `condition` for a refusal of the
   * rule alone), and each fact sent apart — one of its own
   * (`definition.facts[1]`), one it makes (`create[0]`) or changes
   * (`update[0]`) — at its place among the facts edited. */
  const editedPart = (part: string): string => {
    const rule = part.startsWith('definition.') ? part.slice('definition.'.length) : part
    const match = /^(facts|create|update)\[(\d+)\](.*)$/.exec(rule)
    if (!match) return rule
    const [, list, n, rest] = match
    const places =
      list === 'facts'
        ? scopes.value.map((_, i) => i).filter((i) => !scopes.value[i]?.shared)
        : sharing.value.at[list as 'create' | 'update']
    const index = places[Number(n)]
    if (index === undefined) return rule
    const within = /^\.(subject|description)$/.test(rest ?? '') ? '' : rest
    return `facts[${index}]${within}`
  }
  /** Every problem, said: the server's refusal first, then what the AI's
   * draft left missing. */
  const said = computed<Said[]>(() => [
    ...(invalid.value
      ? [{ part: editedPart(invalid.value.part), message: refusalMessage(t, invalid.value) }]
      : []),
    ...gaps.value.map((g) => ({ part: g.part, message: gapMessage(t, g) })),
    ...problems.value.map((p) => ({ part: p.part, message: t(`problem.${p.code}`, p.params) })),
  ])
  /** What is wrong with `part` exactly, said. */
  const problemAt = (part: string): string | null => said.value.find((p) => p.part === part)?.message ?? null
  /** What is wrong in the action at `path` or a part of it, said. */
  const problemsIn = (path: ActionPath): Said[] => said.value.filter((p) => partIn(p.part, path))
  /** What is wrong in `step` but in an action, said, but for the parts a
   * view shows beside their field (`shown`): what no field claims, so a
   * view lists it and nothing goes unsaid. */
  const problemsLeft = (step: Step, shown: readonly string[] = []): Said[] =>
    said.value.filter((p) => stepOf(p.part) === step && pathOf(p.part) == null && !shown.includes(p.part))
  /** How many problems each step has. */
  const problemsByStep = computed(() => {
    const counts = Object.fromEntries(STEPS.map((s) => [s, 0])) as Record<Step, number>
    for (const p of said.value) counts[stepOf(p.part)]++
    return counts
  })
  /** Whether the draft can be sent: nothing found wrong here. */
  const ready = computed(() => problems.value.length === 0)

  /** The draft as it reads: its own facts, but a shared fact of another
   * subject changed here. */
  const readable = computed<Definition>(() => ({
    ...work.value,
    facts: (work.value.facts ?? []).filter((_, i) => scopes.value[i]?.subject == null),
  }))
  const sentence = computed(() => sentenceOf(readable.value, say.value))
  /** Each step, said on its own. */
  const stepSentence = computed(() => stepSentences(sentence.value, say.value))
  /** The action at `path`, and what runs after it, said on its own; null
   * where there is none. */
  const actionSaid = (path: ActionPath): string | null => {
    const at = action(path)
    return at ? actionSentence(at, work.value.subject, say.value) : null
  }
  /** What is wrong in `step`, its actions' included, said. */
  const problemsInStep = (step: Step): Said[] => said.value.filter((p) => stepOf(p.part) === step)

  // ------------------------------------------------------------ choices
  /** The subjects a rule can be about, in the host's groups. */
  const subjectChoices = computed(() => subjectGroups(catalogue.value))
  /** What a picker offers from `subject` (the rule's by default): its
   * fields, the related records' and its calculated facts, the rule's own
   * and the shared marked apart. */
  const factTreeOf = (at: string): FactTree => {
    const made = (shared: boolean) =>
      ownFacts.value
        .filter((_, i) => subjectAt(i) === at && (scopes.value[i]?.shared === true) === shared)
        .map((f) => f.name)
    return factTree(ruleListing.value, at, {
      depth: depth(),
      own: made(false),
      shared: [...catalogueShared.value.filter((s) => s.subject === at).map((s) => s.name), ...made(true)],
    })
  }
  const ruleFactTree = computed(() => factTreeOf(work.value.subject))
  const factChoices = (of?: string): FactTree =>
    of == null || of === work.value.subject ? ruleFactTree.value : factTreeOf(of)
  /** The actions that can be added, grouped by intent; a document only
   * when the host lists some, or lists none at all. */
  const actionChoices = computed<ActionGroup[]>(() =>
    actionCatalogue(catalogue.value, work.value.subject, {
      t,
      names: names.value,
      without: documentsListed.value && documents.value.length === 0 ? ['document'] : [],
    }),
  )
  /** Adds the action `choice` offers under `parent`, at `index` or last:
   * an operation's with its operation picked. */
  const addChoice = (parent: ActionPath, choice: ActionChoice, index?: number) => {
    const at = index ?? under(parent).length
    add(parent, choice.kind, at)
    if (choice.operation != null) setOperation([...parent, at], choice.operation)
  }

  return {
    draft,
    saving,
    dirty,
    reset,
    fill,
    gaps,
    holdsDraft,
    t,
    locale,
    names,
    say,
    // when
    subjects,
    subject,
    setSubject,
    facts,
    tellable,
    factOf,
    formatsByFact,
    trigger,
    setTrigger,
    canListen,
    events,
    setEvents,
    toggleEvent,
    schedule,
    setScheduleKind,
    toggleWeekday,
    fires,
    setFires,
    setSchedule,
    setDailyTimes,
    setEvery,
    setTimeZone,
    // only if
    ownFacts,
    lists,
    addFact,
    removeFact,
    setFactName,
    renameFact,
    term,
    setTerm,
    setFunction,
    setList,
    setField,
    setTime,
    setWindow,
    setTermKind,
    setColumn,
    columnsAt,
    setNumber,
    combine,
    setArithmetic,
    keepSide,
    fieldsAt,
    timesAt,
    elementAt,
    filterFacts,
    filter,
    problemsInFact,
    factScope,
    setShared,
    sharedNamed,
    others,
    warning,
    canCopy,
    changeShared,
    listsAt,
    copyShared,
    changing,
    editShared,
    answerChange,
    condition,
    // ask the AI
    setAsk,
    startAsk,
    updateAsk,
    setAskFields,
    thresholds,
    thresholdScale,
    setThreshold,
    slideThreshold,
    addAskField,
    removeAskField,
    toggleAskFact,
    // do this
    action,
    add,
    replace,
    patch,
    remove,
    move,
    placeholders,
    operations,
    inputOf,
    templates,
    templatesListed,
    channels,
    documents,
    documentsListed,
    audiences,
    setChannel,
    setContentKind,
    setContent,
    setVariable,
    setTemplate,
    setOperation,
    setInputField,
    setInputNumber,
    setInputJson,
    toggleActionFact,
    recheck,
    // limits
    setGuards,
    setCooldown,
    setQuietHours,
    setQuietTime,
    setMost,
    // what is wrong
    problems,
    invalid,
    problemAt,
    problemsIn,
    problemsLeft,
    problemsByStep,
    ready,
    sentence,
    stepSentence,
    actionSentence: actionSaid,
    problemsInStep,
    // choices
    eventKey,
    subjectChoices,
    factChoices,
    actionChoices,
    addChoice,
  }
}

export type RuleEditor = ReturnType<typeof useRuleEditor>
