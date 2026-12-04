// A rule's draft as its editor holds it, step by step: when it runs, only if
// what, what the AI is asked, what it does, and its limits — each step's
// pickers filled from the catalogue, every change a new draft made here
// from what a person typed, what keeps it from being saved found as it is
// made, and the sentence it reads as. A view only binds these.
//
// It saves nothing: the host sends `draft` to its own handler (which calls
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
  inputFields,
  operationsOf,
  ruleSubjects,
  subjectOf,
  templatesOf,
  type Catalogue,
  type FactOption,
  type InputField,
} from '../core/catalogue.js'
import { problemsOf, type Problem } from '../core/check.js'
import type {
  Action,
  AiCondition,
  Content,
  Definition,
  Drafted,
  EventKey,
  Guards,
  Invalid,
  Missing,
  Trigger,
} from '../core/contract/types.js'
import { gapsLeft } from '../core/describe.js'
import { parseSchedule, parseTimeOfDay, scheduleOf, type Unit } from '../core/durations.js'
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
  pathOf,
  placeholdersAt,
  removeAction,
  replaceAction,
  sameDefinition,
  stepOf,
  type ActionKind,
  type ActionPath,
  type Step,
  type TriggerKind,
} from '../core/rule.js'
import { sentenceOf } from '../core/sentence.js'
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
}

/** A problem, said, and the part it is about. */
export interface Said {
  part: string
  message: string
}

const clone = (definition: Definition): Definition => JSON.parse(JSON.stringify(definition)) as Definition

export function useRuleEditor(options: RuleEditorOptions) {
  const catalogue = computed(() => toValue(options.catalogue))
  const { t, locale, names, say } = useSpeech(options, catalogue)
  const draft = ref<Definition>(clone(toValue(options.definition)))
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
  // A host that hands back what `draft` says — a v-model — starts nothing
  // over.
  /** A draft the AI made, and the gaps it left. */
  const drafted = shallowRef<{ definition: Definition; missing: Missing[] } | null>(null)
  watch(
    saved,
    (definition) => {
      if (sameDefinition(definition, draft.value)) return
      forgetRechecks()
      drafted.value = null
      draft.value = clone(definition)
    },
    { deep: true },
  )

  /** Whether the draft says something other than what is saved. */
  const dirty = computed(() => !sameDefinition(draft.value, saved.value))
  /** The draft starts over: from what is saved, or from `definition`. */
  const reset = (definition?: Definition) => {
    forgetRechecks()
    drafted.value = null
    draft.value = clone(definition ?? saved.value)
  }
  /** The draft starts over from one the AI made (`Engine::describe`), each
   * part it left missing marked until it is filled. */
  const fill = (made: Drafted) => {
    reset(made.definition)
    drafted.value = { definition: clone(made.definition), missing: made.missing }
  }
  /** What the AI's draft left missing that the draft still lacks. */
  const gaps = computed<Missing[]>(() =>
    drafted.value ? gapsLeft(drafted.value.missing, drafted.value.definition, draft.value) : [],
  )
  const change = (patch: Partial<Definition>) => (draft.value = { ...draft.value, ...patch })

  // ------------------------------------------------------------ when
  const listing = computed(() => catalogue.value.facts)
  /** The subjects a rule can be about. */
  const subjects = computed(() => ruleSubjects(listing.value))
  const subject = computed(() => subjectOf(listing.value, draft.value.subject))
  const setSubject = (name: string) => change({ subject: name })
  /** The facts a condition, a question or a text can name. */
  const facts = computed<FactOption[]>(() =>
    factsOf(listing.value, draft.value.subject, { depth: toValue(options.depth) ?? 2 }),
  )
  /** The fact a path reaches, however far. */
  const factOf = (path: string) => factAt(listing.value, draft.value.subject, path)

  const trigger = computed(() => draft.value.trigger)
  const setTrigger = (kind: TriggerKind) => {
    if (kind !== draft.value.trigger.on) change({ trigger: newTrigger(kind) })
  }
  /** Whether an event can name a row of the subject: its key is one column. */
  const canListen = computed(() => eventsName(listing.value, draft.value.subject))
  /** The event types a rule of this subject can listen to. */
  const events = computed(() => eventsOf(catalogue.value, draft.value.subject))
  const setEvents = (types: string[]) => {
    const now = draft.value.trigger
    if (now.on === 'event') change({ trigger: { ...now, types } })
  }
  /** One event type listened to, or not. */
  const toggleEvent = (type: string, on: boolean) => {
    const now = draft.value.trigger
    if (now.on !== 'event') return
    const rest = now.types.filter((x) => x !== type)
    setEvents(on ? [...rest, type] : rest)
  }
  /** Where an event names its rows: its subject, or a JSON pointer into its
   * body, which starts at the key's column (`/customer_id`). */
  const setKeyKind = (kind: 'subject' | 'body') =>
    setEventKey(kind === 'subject' ? 'subject' : { body: `/${subject.value?.key?.[0] ?? 'id'}` })
  const setEventKey = (key: EventKey) => {
    const now = draft.value.trigger
    if (now.on === 'event') change({ trigger: { ...now, key } })
  }
  /** A sweep's schedule as its fields show it, as typed; null for another
   * trigger. */
  const schedule = computed(() =>
    draft.value.trigger.on === 'sweep' ? readWhen(draft.value.trigger.schedule) : null,
  )
  const setSchedule = (text: string) => {
    if (draft.value.trigger.on !== 'sweep') return
    const read = parseSchedule(text)
    change({ trigger: { on: 'sweep', schedule: read ? scheduleOf(read) : text } as Trigger })
  }
  /** A daily sweep at the times typed, by spaces or commas: in order when
   * they read, as typed when they do not. */
  const setDailyTimes = (text: string) => {
    if (draft.value.trigger.on !== 'sweep') return
    const times = text.split(/[\s,]+/).filter(Boolean)
    if (times.every((x) => parseTimeOfDay(x) != null)) setSchedule(['daily', ...times].join(' '))
    else change({ trigger: { on: 'sweep', schedule: ['daily', ...times].join(' ') } })
  }
  /** A sweep of `kind`, as it starts: daily at 09:00, or every 15 minutes. */
  const setScheduleKind = (kind: 'daily' | 'every') =>
    setSchedule(kind === 'daily' ? 'daily 09:00' : 'every 15m')
  /** A sweep every `n` `unit`s; the unit kept when there is no number. */
  const setEvery = (n: number, unit: Unit) => setSchedule(`every ${lengthText(n, unit)}`)
  const setTimeZone = (zone: string) => change({ time_zone: zone })

  // ------------------------------------------------------------ only if
  const condition = useCondition({
    condition: () => draft.value.condition,
    set: (text) => change({ condition: text }),
    facts,
    factOf,
    timeZone: () => draft.value.time_zone,
  })

  // ------------------------------------------------------------ ask the AI
  const setAsk = (ask: AiCondition | null) => change({ ask })
  /** The AI is asked: an empty question, at 80 % at least. */
  const startAsk = () => setAsk({ question: '', facts: [], fields: [], threshold: 0.8 })
  const updateAsk = (patch: Partial<AiCondition>) => {
    if (draft.value.ask) setAsk({ ...draft.value.ask, ...patch })
  }
  /** The fields a yes extracts, typed by spaces or commas. */
  const setAskFields = (text: string) => updateAsk({ fields: text.split(/[\s,]+/).filter(Boolean) })
  /** The least confidence, as typed: no number is none, which a check
   * names. */
  const setThreshold = (raw: string) => updateAsk({ threshold: raw.trim() === '' ? Number.NaN : Number(raw) })
  /** One fact told the AI, or not. */
  const toggleAskFact = (path: string, on: boolean) => {
    const told = (draft.value.ask?.facts ?? []).filter((f) => f !== path)
    updateAsk({ facts: on ? [...told, path] : told })
  }

  // ------------------------------------------------------------ do this
  const action = (path: ActionPath) => actionAt(draft.value, path)
  /** The actions under `parent`: the rule's own for `[]`. */
  const under = (parent: ActionPath) => {
    if (parent.length === 0) return draft.value.actions
    const at = action(parent)
    return at && holdsThen(at) ? at.then : []
  }
  /** Adds an action of `kind` under `parent` (`[]` for the rule's own), at
   * `index` or last. */
  const add = (parent: ActionPath, kind: ActionKind, index?: number) => {
    const at = index ?? under(parent).length
    reindex(parent, (i) => (i >= at ? i + 1 : i))
    draft.value = addAction(draft.value, parent, newAction(kind), at)
  }
  const replace = (path: ActionPath, next: Action) => (draft.value = replaceAction(draft.value, path, next))
  /** The action at `path`, some of its fields changed. */
  const patch = (path: ActionPath, fields: Record<string, unknown>) => {
    const old = action(path)
    if (old) replace(path, { ...old, ...fields } as Action)
  }
  const remove = (path: ActionPath) => {
    const k = path[path.length - 1]
    if (k === undefined) return
    reindex(path.slice(0, -1), (i) => (i === k ? undefined : i > k ? i - 1 : i))
    draft.value = removeAction(draft.value, path)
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
    draft.value = moveAction(draft.value, path, by)
  }
  /** What a text of the action at `path` may name: the facts, and what the
   * AI and the actions before it said. */
  const placeholders = (path: ActionPath) => ({
    facts: facts.value.map((f) => f.path),
    context: placeholdersAt(draft.value, path),
  })
  const operations = computed(() => operationsOf(catalogue.value, draft.value.subject))
  /** The fields of an operation's input form. */
  const inputOf = (operation: string): InputField[] =>
    inputFields(operations.value.find((o) => o.name === operation)?.input)
  const templates = (channel: string) => templatesOf(catalogue.value, channel)
  const channels = computed(() => channelsOf(catalogue.value))
  const documents = computed(() => catalogue.value.documents ?? [])
  const audiences = computed(() => catalogue.value.audiences ?? [])

  /** A message's content of `kind`, empty. */
  const setContentKind = (path: ActionPath, kind: 'text' | 'template') =>
    patch(path, {
      content: kind === 'text' ? { text: { text: '' } } : { template: { name: '', variables: [] } },
    })
  const setContent = (path: ActionPath, content: Content) => patch(path, { content })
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
          timeZone: () => draft.value.time_zone,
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
        if (draft.value.condition) return patch(entry.at.value, { recheck: draft.value.condition })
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
    const guards: Guards = { ...draft.value.guards, ...patch }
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
    const quiet = draft.value.guards.quiet_hours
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
    const found = problemsOf(draft.value, catalogue.value)
    const incomplete = (part: string, editor: ConditionEditor) => {
      const index = editor.incomplete.value[0]
      if (index === undefined || found.some((p) => p.part === part)) return
      found.push({ part, code: 'clause_value', params: { fact: editor.clauses.value?.[index]?.fact ?? '' } })
    }
    incomplete('condition', condition)
    void rechecksChanged.value
    for (const r of rechecks) if (hasOwn(r)) incomplete(`${partOf(r.at.value)}.recheck`, r.editor)
    return found
  })
  /** The server's refusal of the last save: the host clears it as it sees
   * fit. */
  const invalid = computed(() => toValue(options.invalid) ?? null)
  /** Every problem, said: the server's refusal first, then what the AI's
   * draft left missing. */
  const said = computed<Said[]>(() => [
    ...(invalid.value ? [{ part: invalid.value.part, message: invalid.value.reason }] : []),
    ...gaps.value.map((g) => ({ part: g.part, message: t(`describe.${g.kind}`, { detail: g.detail }) })),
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

  const sentence = computed(() => sentenceOf(draft.value, say.value))

  return {
    draft,
    dirty,
    reset,
    fill,
    gaps,
    t,
    locale,
    names,
    // when
    subjects,
    subject,
    setSubject,
    facts,
    factOf,
    trigger,
    setTrigger,
    canListen,
    events,
    setEvents,
    toggleEvent,
    setEventKey,
    setKeyKind,
    schedule,
    setScheduleKind,
    setSchedule,
    setDailyTimes,
    setEvery,
    setTimeZone,
    // only if
    condition,
    // ask the AI
    setAsk,
    startAsk,
    updateAsk,
    setAskFields,
    setThreshold,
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
    channels,
    documents,
    audiences,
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
  }
}

export type RuleEditor = ReturnType<typeof useRuleEditor>
