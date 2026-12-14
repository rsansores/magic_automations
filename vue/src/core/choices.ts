// What an editor offers to pick, shaped for one picker however a host draws
// it: the subjects a rule can be about, in the host's groups; from a
// subject, its own fields, the fields of the records its relations reach
// and its calculated facts — the rule's own and the shared, each marked;
// and the actions, by what they are for, the operations among them offered
// as what they do to a record.

import {
  factsOf,
  operationsOf,
  ruleSubjects,
  type Catalogue,
  type FactOption,
  type Method,
  type Operation,
} from './catalogue.js'
import type { Listing } from './contract/types.js'
import type { Translate } from './i18n.js'
import type { Names } from './names.js'
import type { ActionKind } from './rule.js'

/** A group of the subjects a rule can be about: one of the host's, or —
 * `name` null — the subjects no group of the host's holds. */
export interface SubjectGroup {
  name: string | null
  label: string | null
  description: string | null
  subjects: string[]
}

/** The subjects a rule can be about, in the host's groups (`Catalogue.groups`)
 * and in its order; a group that holds none of them is left out, and those
 * no group holds come last, in a group of no name. */
export function subjectGroups(catalogue: Catalogue): SubjectGroup[] {
  const subjects = ruleSubjects(catalogue.facts).map((s) => s.name)
  const groups: SubjectGroup[] = (catalogue.groups ?? [])
    .map((g) => ({
      name: g.name,
      label: g.label ?? null,
      description: g.description ?? null,
      subjects: g.subjects.filter((s) => subjects.includes(s)),
    }))
    .filter((g) => g.subjects.length > 0)
  const grouped = new Set(groups.flatMap((g) => g.subjects))
  const rest = subjects.filter((s) => !grouped.has(s))
  return rest.length > 0
    ? [...groups, { name: null, label: null, description: null, subjects: rest }]
    : groups
}

/** The facts of a record a relation reaches from the subject. */
export interface RelatedBranch {
  /** The relations walked, as a fact's path starts: `customer.district`. */
  path: string
  via: string[]
  /** The subject of the record reached. */
  subject: string
  facts: FactOption[]
}

/** A calculated fact a picker offers: the rule's own, or one the owner
 * shares among its rules. */
export interface CalculatedChoice {
  fact: FactOption
  shared: boolean
}

/** What a picker offers from one subject. */
export interface FactTree {
  subject: string
  /** Its own fields, and the facts the application defines on it (its
   * calculated ones among them). */
  fields: FactOption[]
  /** The records its many-to-one relations reach, breadth first. */
  related: RelatedBranch[]
  /** The calculated facts made by its owner's people: the rule's own, and
   * those shared among its rules. */
  calculated: CalculatedChoice[]
}

export interface FactTreeOptions {
  /** How many relations a path walks, at most. Default 2. */
  depth?: number
  /** The names of the rule's own calculated facts. */
  own?: readonly string[]
  /** The names of the shared calculated facts of `subject`. */
  shared?: readonly string[]
}

/** The facts a path from `subject` reaches, as one tree: its own fields
 * and the application's facts, the calculated facts of the rule (`own`)
 * and of its owner (`shared`) — as `withRuleFacts` and `withSharedFacts`
 * add them to the listing — and for each record a relation reaches, its
 * facts. */
export function factTree(listing: Listing, subject: string, options: FactTreeOptions = {}): FactTree {
  const own = options.own ?? []
  const shared = options.shared ?? []
  const tree: FactTree = { subject, fields: [], related: [], calculated: [] }
  const branches = new Map<string, RelatedBranch>()
  for (const fact of factsOf(listing, subject, { depth: options.depth })) {
    if (fact.via.length === 0) {
      const made = fact.kind === 'calculated' && (own.includes(fact.name) || shared.includes(fact.name))
      if (made) tree.calculated.push({ fact, shared: !own.includes(fact.name) })
      else tree.fields.push(fact)
      continue
    }
    const path = fact.via.join('.')
    let branch = branches.get(path)
    if (!branch) {
      branch = { path, via: fact.via, subject: fact.owner, facts: [] }
      branches.set(path, branch)
      tree.related.push(branch)
    }
    branch.facts.push(fact)
  }
  return tree
}

/** What an action is for: telling someone, changing the application's
 * data, or waiting and deciding. */
export type Intent = 'communicate' | 'change' | 'decide'

export const INTENTS: readonly Intent[] = ['communicate', 'change', 'decide']

/** The intent each kind of action serves. */
export const INTENT_OF: Readonly<Record<ActionKind, Intent>> = {
  notify: 'communicate',
  send: 'communicate',
  document: 'communicate',
  execute: 'change',
  ask: 'decide',
  follow_up: 'decide',
  approval: 'decide',
}

/** An action a person can add. */
export interface ActionChoice {
  kind: ActionKind
  /** The operation it runs, for an `execute` offered by operation. */
  operation?: string
  /** What that operation does, as the host says. */
  method?: Method
  /** The subject that operation acts on. */
  subject?: string
  label: string
  description: string | null
}

export interface ActionGroup {
  intent: Intent
  label: string
  choices: ActionChoice[]
}

export interface ActionCatalogueOptions {
  t: Translate
  names: Names
  /** The kinds to leave out (one the host offers nothing of). */
  without?: readonly ActionKind[]
}

/** An operation, offered by its method: a `create` that names its subject
 * as "Create a {that subject}", an `update` as "Change this {the rule's
 * subject}"; its own label otherwise. */
function operationChoice(op: Operation, subject: string, { t, names }: ActionCatalogueOptions): ActionChoice {
  const own = op.label ?? names.operation(op.name)
  const of = op.method === 'update' ? subject : op.subject
  const label =
    op.method != null && of != null ? t(`action.execute.${op.method}`, { subject: names.record(of) }) : own
  return {
    kind: 'execute',
    operation: op.name,
    ...(op.method ? { method: op.method } : {}),
    ...(of != null ? { subject: of } : {}),
    label,
    description: op.description ?? (label === own ? null : own),
  }
}

/** The actions a rule about `subject` can add, grouped by intent in order:
 * each kind with its label and description, but `execute` where the host
 * lists the operations (`Catalogue.operations`), offered as each of the
 * subject's — none when it has none. A group with nothing in it is left
 * out. */
export function actionCatalogue(
  catalogue: Catalogue,
  subject: string,
  options: ActionCatalogueOptions,
): ActionGroup[] {
  const { t } = options
  const without = options.without ?? []
  const choices: ActionChoice[] = []
  for (const kind of Object.keys(INTENT_OF) as ActionKind[]) {
    if (without.includes(kind)) continue
    if (kind === 'execute' && catalogue.operations != null)
      for (const op of operationsOf(catalogue, subject)) choices.push(operationChoice(op, subject, options))
    else choices.push({ kind, label: t(`action.${kind}`), description: t(`action.${kind}.detail`) })
  }
  return INTENTS.map((intent) => ({
    intent,
    label: t(`intent.${intent}`),
    choices: choices.filter((c) => INTENT_OF[c.kind] === intent),
  })).filter((g) => g.choices.length > 0)
}
