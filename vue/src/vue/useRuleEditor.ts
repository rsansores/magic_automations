// A rule's draft as its editor holds it, step by step: when it runs, only if
// what, what the AI is asked, what it does, and its limits — each step's
// pickers filled from the catalogue, every change a new draft, what keeps
// it from being saved found as it is made, and the sentence it reads as.
//
// It saves nothing: the host sends `draft` to its own handler (which calls
// `Engine::create` or `Engine::edit`) and hands back the refusal, if any,
// as `invalid`, which is shown beside the part it names.

import { computed, ref, toValue, watch, type MaybeRefOrGetter } from 'vue'
import {
  channelsOf,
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
} from '../core/catalogue.js'
import { problemsOf, type Problem } from '../core/check.js'
import type {
  Action,
  AiCondition,
  Definition,
  EventKey,
  Guards,
  Invalid,
  Trigger,
} from '../core/contract/types.js'
import { parseSchedule, scheduleOf, type When } from '../core/durations.js'
import {
  STEPS,
  actionAt,
  addAction,
  moveAction,
  newAction,
  newTrigger,
  pathOf,
  placeholdersAt,
  removeAction,
  replaceAction,
  stepOf,
  type ActionKind,
  type ActionPath,
  type Step,
  type TriggerKind,
} from '../core/rule.js'
import { sentenceOf } from '../core/sentence.js'
import { useCondition } from './useCondition.js'
import { useSpeech, type Speech } from './i18n.js'

export interface RuleEditorOptions extends Speech {
  /** The rule as it is saved: the draft starts from it, and starts over
   * whenever it changes (another version, the AI's proposal). */
  definition: MaybeRefOrGetter<Definition>
  catalogue: MaybeRefOrGetter<Catalogue>
  /** Why the server refused the last save, if it did. */
  invalid?: MaybeRefOrGetter<Invalid | null | undefined>
  /** How many relations a fact's path walks, at most. Default 2. */
  depth?: MaybeRefOrGetter<number | undefined>
}

const clone = (definition: Definition): Definition => JSON.parse(JSON.stringify(definition)) as Definition

export function useRuleEditor(options: RuleEditorOptions) {
  const catalogue = computed(() => toValue(options.catalogue))
  const { t, locale, names, say } = useSpeech(options, catalogue)
  const draft = ref<Definition>(clone(toValue(options.definition)))
  const saved = computed(() => toValue(options.definition))
  watch(saved, (definition) => (draft.value = clone(definition)), { deep: true })

  /** Whether the draft differs from what is saved. */
  const dirty = computed(() => JSON.stringify(draft.value) !== JSON.stringify(saved.value))
  /** The draft starts over: from what is saved, or from `definition`. */
  const reset = (definition?: Definition) => (draft.value = clone(definition ?? saved.value))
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
  const factOf = (path: string) => factAt(listing.value, draft.value.subject, path)

  const trigger = computed(() => draft.value.trigger)
  const setTrigger = (kind: TriggerKind) => {
    if (kind !== draft.value.trigger.on) change({ trigger: newTrigger(kind) })
  }
  /** The event types a rule of this subject can listen to. */
  const events = computed(() => eventsOf(catalogue.value, draft.value.subject))
  const setEvents = (types: string[]) => {
    const now = draft.value.trigger
    if (now.on === 'event') change({ trigger: { ...now, types } })
  }
  const setEventKey = (key: EventKey) => {
    const now = draft.value.trigger
    if (now.on === 'event') change({ trigger: { ...now, key } })
  }
  /** A sweep's schedule, read; null for another trigger, or one that does
   * not read. */
  const schedule = computed<When | null>(() =>
    draft.value.trigger.on === 'sweep' ? parseSchedule(draft.value.trigger.schedule) : null,
  )
  const setSchedule = (when: When | string) => {
    if (draft.value.trigger.on !== 'sweep') return
    const text = typeof when === 'string' ? when : scheduleOf(when)
    change({ trigger: { on: 'sweep', schedule: text } as Trigger })
  }
  const setTimeZone = (zone: string) => change({ time_zone: zone })

  // ------------------------------------------------------------ only if
  const condition = useCondition({
    condition: () => draft.value.condition,
    set: (text) => change({ condition: text }),
    facts,
  })

  // ------------------------------------------------------------ ask the AI
  const setAsk = (ask: AiCondition | null) => change({ ask })
  /** The AI is asked: an empty question, at 80 % at least. */
  const startAsk = () => setAsk({ question: '', facts: [], fields: [], threshold: 0.8 })
  const updateAsk = (patch: Partial<AiCondition>) => {
    if (draft.value.ask) setAsk({ ...draft.value.ask, ...patch })
  }

  // ------------------------------------------------------------ do this
  const action = (path: ActionPath) => actionAt(draft.value, path)
  /** Adds an action of `kind` under `parent` (`[]` for the rule's own). */
  const add = (parent: ActionPath, kind: ActionKind, index?: number) =>
    (draft.value = addAction(draft.value, parent, newAction(kind), index))
  const replace = (path: ActionPath, next: Action) => (draft.value = replaceAction(draft.value, path, next))
  /** The action at `path`, some of its fields changed. */
  const patch = (path: ActionPath, fields: Record<string, unknown>) => {
    const old = action(path)
    if (old) replace(path, { ...old, ...fields } as Action)
  }
  const remove = (path: ActionPath) => (draft.value = removeAction(draft.value, path))
  const move = (path: ActionPath, by: number) => (draft.value = moveAction(draft.value, path, by))
  /** What a text of the action at `path` may name: the facts, and what the
   * AI and the actions before it said. */
  const placeholders = (path: ActionPath) => ({
    facts: facts.value.map((f) => f.path),
    context: placeholdersAt(draft.value, path),
  })
  const operations = computed(() => operationsOf(catalogue.value, draft.value.subject))
  const inputOf = (operation: string) =>
    inputFields(operations.value.find((o) => o.name === operation)?.input)
  const templates = (channel: string) => templatesOf(catalogue.value, channel)
  const channels = computed(() => channelsOf(catalogue.value))
  const documents = computed(() => catalogue.value.documents ?? [])
  const audiences = computed(() => catalogue.value.audiences ?? [])

  // ------------------------------------------------------------ limits
  const setGuards = (patch: Partial<Guards>) => {
    const guards: Guards = { ...draft.value.guards, ...patch }
    for (const key of Object.keys(guards) as (keyof Guards)[]) if (guards[key] == null) delete guards[key]
    change({ guards })
  }

  // ------------------------------------------------------------ what is wrong
  /** What keeps the draft from being saved, found here: the catalogue's
   * checks, and a clause that lacks its value. */
  const problems = computed<Problem[]>(() => {
    const found = problemsOf(draft.value, catalogue.value)
    if (condition.incomplete.value.length > 0 && !found.some((p) => p.part === 'condition')) {
      const clause = condition.clauses.value?.[condition.incomplete.value[0]!]
      found.push({ part: 'condition', code: 'clause_value', params: { fact: clause?.fact ?? '' } })
    }
    return found
  })
  /** The server's refusal of the last save: the host clears it as it
   * sees fit. */
  const invalid = computed(() => toValue(options.invalid) ?? null)
  /** What is wrong with `part` exactly, said: the server's refusal first. */
  const problemAt = (part: string): string | null => {
    if (invalid.value?.part === part) return invalid.value.reason
    const problem = problems.value.find((p) => p.part === part)
    return problem ? t(`problem.${problem.code}`, problem.params) : null
  }
  /** What is wrong in the action at `path` or a part of it, said. */
  const problemsIn = (path: ActionPath): { part: string; message: string }[] => {
    const at = (part: string) => {
      const p = pathOf(part)
      return p != null && p.length === path.length && p.every((index, i) => index === path[i])
    }
    const found = problems.value
      .filter((p) => at(p.part))
      .map((p) => ({ part: p.part, message: t(`problem.${p.code}`, p.params) }))
    if (invalid.value && at(invalid.value.part))
      found.unshift({ part: invalid.value.part, message: invalid.value.reason })
    return found
  }
  /** How many problems each step has. */
  const problemsByStep = computed(() => {
    const counts = Object.fromEntries(STEPS.map((s) => [s, 0])) as Record<Step, number>
    for (const p of problems.value) counts[stepOf(p.part)]++
    if (invalid.value) counts[stepOf(invalid.value.part)]++
    return counts
  })
  /** Whether the draft can be sent: nothing found wrong here. */
  const ready = computed(() => problems.value.length === 0)

  const sentence = computed(() => sentenceOf(draft.value, say.value))

  return {
    draft,
    dirty,
    reset,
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
    events,
    setEvents,
    setEventKey,
    schedule,
    setSchedule,
    setTimeZone,
    // only if
    condition,
    // ask the AI
    setAsk,
    startAsk,
    updateAsk,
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
    // limits
    setGuards,
    // what is wrong
    problems,
    invalid,
    problemAt,
    problemsIn,
    problemsByStep,
    ready,
    sentence,
  }
}

export type RuleEditor = ReturnType<typeof useRuleEditor>
