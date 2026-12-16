// What an editor offers to pick, step by step: the subjects a rule can be
// about, the facts of each — its own and those of the rows its many-to-one
// relations reach — the events, the operations and their inputs, the
// documents, audiences and templates.
//
// The facts are the crate's (`Facts::listing`). The rest is the host's: the
// crate knows no operation, document or audience of the application, nor
// the facts its owners share among their rules, so the host lists them in
// the same answer, as it knows them — the event types too, those it
// registered with the engine (`Engine::events`) among them.

import type {
  EventKey,
  FactKind,
  FieldKind,
  Listing,
  ListedFact,
  ListedSubject,
  SharedFact,
  Thresholds,
  ValueType,
} from './contract/types.js'
import { fold } from './rules.js'

/** An event type a rule can listen to. */
export interface EventType {
  /** Its `ce-type`, as `order.placed.v1`. */
  type: string
  /** The subject whose rows it is about, if the host knows: an editor offers
   * it on that subject's rules alone. None offers it on every subject. */
  subject?: string
  /** What a person calls it; the type when none. */
  label?: string
  description?: string
  /** Where it names the rows of its subject, when the application
   * registered it so with the engine: a rule listening to it is keyed
   * there, whatever the editor's `eventKey`. */
  key?: EventKey
  /** Where it names its owner, when the application registered it so: the
   * engine's, which an editor does not read. */
  owner?: OwnerAt
}

/** Where an event names its owner: its `ce-owner` attribute, or a JSON
 * pointer into its body. */
export type OwnerAt = 'attribute' | { body: string }

/** A JSON Schema, as far as an editor draws a form from it: an object's
 * properties, each a string, a number, an integer, a boolean or one of an
 * `enum`. */
export interface JsonSchema {
  type?: string | string[]
  properties?: Record<string, JsonSchema>
  required?: string[]
  enum?: unknown[]
  title?: string
  description?: string
  default?: unknown
}

/** What an operation does, as its host says: makes a record of its
 * subject, from a rule about any subject; or changes the record the rule is
 * about. */
export type Method = 'create' | 'update'

/** A write of the application an `execute` action runs, as its
 * `ActionExecutor` knows it. */
export interface Operation {
  /** The name the executor knows it by. */
  name: string
  /** The subject it acts on, if the host knows: offered on that subject's
   * rules alone — but a `create`, which makes a record of it from a rule
   * about any subject. None offers it on every subject. */
  subject?: string
  /** What it does, if the host says: an editor offers a `create` as
   * "Create a {its subject}", an `update` as "Change this {the rule's
   * subject}". */
  method?: Method
  label?: string
  description?: string
  /** What its input is. */
  input?: JsonSchema
}

/** Subjects a host groups under one heading, for a picker of subjects. */
export interface ListedGroup {
  name: string
  label?: string
  description?: string
  /** The subjects it holds, by name, in order. */
  subjects: string[]
}

/** Something named the host knows: a document kind, an audience. */
export interface Named {
  name: string
  label?: string
  description?: string
}

/** A template a message provider holds. */
export interface Template {
  name: string
  /** The channel it is of; none for any. */
  channel?: 'email' | 'whatsapp' | 'chat'
  language?: string
  /** Its variables, in its order (`1`, `2`, or names). */
  variables: string[]
  label?: string
  description?: string
}

/** Everything an editor picks from: the crate's facts and the host's lists. */
export interface Catalogue {
  facts: Listing
  events?: EventType[]
  operations?: Operation[]
  /** The documents: none listed (absent) any name, an empty list none. */
  documents?: Named[]
  audiences?: Named[]
  /** The templates: none listed (absent) any name, typed; listed, a
   * message's only those of its channel, and an empty list none. */
  templates?: Template[]
  /** The channels the owner has set: an editor offers no other. None offers
   * all three. */
  channels?: ('email' | 'whatsapp' | 'chat')[]
  /** The calculated facts the owner shares among its rules, as the host
   * keeps them, each with how many rules name it (`rules`): offered beside
   * the fields of their subject in every rule, and changed or made from
   * inside one. */
  shared?: SharedFact[]
  /** The subjects in the host's groups, for a picker of subjects; those no
   * group holds are offered apart. */
  groups?: ListedGroup[]
}

/** A fact a path reaches from a subject. */
export interface FactOption {
  /** The path, from the rule's subject: `customer.district.name`. */
  path: string
  /** Its name, the path's last segment. */
  name: string
  /** The relations it walks, in order. */
  via: string[]
  /** The subject it is a fact of. */
  owner: string
  kind: FactKind
  /** The CEL type of its values; null for one no condition can use. */
  valueType: ValueType | null
  /** A field's type: `text`, `date`, `enum`…; null for a defined fact. */
  fieldType: FieldKind | null
  /** An enum's values. */
  values: string[]
  /** What a person calls each of `values`, in their order: a keyed
   * choice's labels; empty when the values are their own names. */
  labels: string[]
  nullable: boolean
  description: string | null
}

/** The subject named `name`. */
export function subjectOf(listing: Listing, name: string): ListedSubject | undefined {
  return listing.subjects.find((s) => s.name === name)
}

/** The subjects a rule can be about: those with a key that names a row. */
export function ruleSubjects(listing: Listing): ListedSubject[] {
  return listing.subjects.filter((s) => s.key != null)
}

/** Whether an event can name a row of `subject`: its key is one column. */
export function eventsName(listing: Listing, subject: string): boolean {
  return subjectOf(listing, subject)?.key?.length === 1
}

function option(fact: ListedFact, owner: string, via: string[]): FactOption {
  return {
    path: [...via, fact.name].join('.'),
    name: fact.name,
    via,
    owner,
    kind: fact.kind,
    valueType: fact.value_type,
    fieldType: fact.field_type,
    values: fact.values,
    labels: fact.labels ?? [],
    nullable: fact.nullable,
    description: fact.description,
  }
}

export interface FactsOptions {
  /** How many relations a path walks, at most. Default 2. */
  depth?: number
  /** Whether to leave out what no condition can use (JSON, arrays…).
   * Default true. */
  usable?: boolean
}

/** Every fact a path from `subject` reaches: its own first, then those of
 * the rows each many-to-one relation leads to, breadth first, as far as
 * `depth` relations — a relation back to a subject on the way (a row's
 * parent) included. A one-to-many relation is a list, which only a
 * calculated fact reads: none is walked. */
export function factsOf(listing: Listing, subject: string, options: FactsOptions = {}): FactOption[] {
  const depth = options.depth ?? 2
  const usable = options.usable ?? true
  const found: FactOption[] = []
  const root = subjectOf(listing, subject)
  let level: { subject: ListedSubject; via: string[] }[] = root ? [{ subject: root, via: [] }] : []
  for (let hops = 0; level.length > 0; hops++) {
    const next: typeof level = []
    for (const { subject: s, via } of level) {
      for (const fact of s.facts)
        if (!usable || fact.value_type != null) found.push(option(fact, s.name, via))
      if (hops === depth) continue
      for (const relation of s.relations) {
        if (relation.many) continue
        const target = subjectOf(listing, relation.target)
        if (target) next.push({ subject: target, via: [...via, relation.name] })
      }
    }
    level = next
  }
  return found
}

/** The fact `path` reaches from `subject`, walking many-to-one relations;
 * undefined when it reaches none. */
export function factAt(listing: Listing, subject: string, path: string): FactOption | undefined {
  const names = path.split('.')
  const via: string[] = []
  let at = subjectOf(listing, subject)
  for (const name of names.slice(0, -1)) {
    const relation = at?.relations.find((r) => r.name === name)
    if (!relation || relation.many) return undefined
    via.push(name)
    at = subjectOf(listing, relation.target)
  }
  const fact = at?.facts.find((f) => f.name === names[names.length - 1])
  return fact && at ? option(fact, at.name, via) : undefined
}

/** Whether the fact `name` of `subject` is an id: a number or a uuid that
 * names a row rather than says something of one — a column of its key, or
 * of a relation's to one row (a foreign key, `customer_id`). An id means
 * nothing to a person reading a row, nor to the AI; a key in words — a
 * code, a status a lookup lists — does, and is no id. */
export function namesARow(subject: ListedSubject, name: string): boolean {
  const type = subject.facts.find((f) => f.name === name && f.kind === 'field')?.field_type
  return (
    (type === 'integer' || type === 'uuid') &&
    ((subject.key?.includes(name) ?? false) ||
      subject.relations.some((r) => !r.many && r.columns.includes(name)))
  )
}

/** The facts the AI can be told of a row of `subject`: those a condition
 * can name (`factsOf`), but the ids — the numbers and uuids of a key's
 * columns and a foreign key's, of the subject or of a row a path reaches
 * (`namesARow`). */
export function factsToTell(listing: Listing, subject: string, options: FactsOptions = {}): FactOption[] {
  return factsOf(listing, subject, options).filter((fact) => {
    const owner = subjectOf(listing, fact.owner)
    return !(owner && namesARow(owner, fact.name))
  })
}

/** The facts of `facts` whose name — as `name` says it — or path holds
 * every word of `query`, case and accents aside; every one for no query. */
export function searchFacts(
  facts: FactOption[],
  query: string,
  name: (path: string) => string = (path) => path,
): FactOption[] {
  const words = fold(query).split(/\s+/).filter(Boolean)
  if (words.length === 0) return facts
  return facts.filter((fact) => {
    const text = fold(`${name(fact.path)} ${fact.path}`)
    return words.every((w) => text.includes(w))
  })
}

/** The thresholds an AI condition may be saved with: the listing's, which
 * `Engine::listing` gives as the application set them; from 0 to 1 for a
 * listing that says none. */
export function thresholdsOf(listing: Listing): Thresholds {
  return (listing as Partial<Listing>).thresholds ?? { least: 0, most: 1 }
}

/** `threshold` within `thresholds`: the nearest of them. */
export function withinThresholds(threshold: number, thresholds: Thresholds): number {
  return Math.min(thresholds.most, Math.max(thresholds.least, threshold))
}

/** The event types a rule about `subject` can listen to. */
export function eventsOf(catalogue: Catalogue, subject: string): EventType[] {
  return (catalogue.events ?? []).filter((e) => e.subject == null || e.subject === subject)
}

/** The operations a rule about `subject` can run: those of its subject, of
 * none, and those that create a record of another. */
export function operationsOf(catalogue: Catalogue, subject: string): Operation[] {
  return (catalogue.operations ?? []).filter(
    (o) => o.subject == null || o.subject === subject || o.method === 'create',
  )
}

/** The templates of `channel`. */
export function templatesOf(catalogue: Catalogue, channel: string): Template[] {
  return (catalogue.templates ?? []).filter((t) => t.channel == null || t.channel === channel)
}

/** The channels an editor offers. */
export function channelsOf(catalogue: Catalogue): ('email' | 'whatsapp' | 'chat')[] {
  return catalogue.channels ?? ['email', 'whatsapp', 'chat']
}

/** A field of an operation's input form. */
export interface InputField {
  name: string
  /** `string`, `number`, `integer`, `boolean`, or `json` for what a form
   * does not draw (an object, an array): its value is written as JSON. */
  type: 'string' | 'number' | 'integer' | 'boolean' | 'json'
  required: boolean
  /** The values it takes, when it takes only some. */
  values: unknown[]
  title: string | null
  description: string | null
  default: unknown
}

function typeOf(schema: JsonSchema): InputField['type'] {
  const types = (Array.isArray(schema.type) ? schema.type : [schema.type]).filter((t) => t !== 'null')
  const [one] = types
  return types.length === 1 &&
    (one === 'string' || one === 'number' || one === 'integer' || one === 'boolean')
    ? one
    : schema.enum && schema.enum.every((v) => typeof v === 'string')
      ? 'string'
      : 'json'
}

/** The fields of an operation's input, in the schema's order: an object's
 * properties. An input with no properties to draw — no schema, or one that
 * is no object — is one `json` field named `''`, the whole input. */
export function inputFields(schema: JsonSchema | undefined): InputField[] {
  if (!schema?.properties)
    return [
      {
        name: '',
        type: 'json',
        required: false,
        values: [],
        title: schema?.title ?? null,
        description: schema?.description ?? null,
        default: schema?.default,
      },
    ]
  const required = new Set(schema.required ?? [])
  return Object.entries(schema.properties).map(([name, property]) => ({
    name,
    type: typeOf(property),
    required: required.has(name),
    values: property.enum ?? [],
    title: property.title ?? null,
    description: property.description ?? null,
    default: property.default,
  }))
}

/** What a person calls `value` of `fact` — a fact option, or a fact as
 * the listing has it: its label, when the fact is a keyed choice; else
 * none. */
export function valueLabel(fact: { values: string[]; labels?: string[] }, value: string): string | undefined {
  const at = fact.values.indexOf(value)
  return at >= 0 ? fact.labels?.[at] : undefined
}
