// The rules of an owner, as a list shows them — each its name, its subject,
// when it runs, what it does, whether it asks the AI, and whether it runs —
// and a rule's versions, each with the steps it changed.

import type { Action, Rule, Version } from './contract/types.js'
import { changedSteps, walkActions, type Step } from './rule.js'
import { parseMoment } from './time.js'

/** Whether a rule runs: active, inactive, active and halted by its kill
 * switch, or archived — inactive, and set apart until it is restored. */
export type RuleState = 'active' | 'inactive' | 'halted' | 'archived'

export function stateOf(
  rule: Pick<Rule, 'active' | 'halted'> & Partial<Pick<Rule, 'archived_at'>>,
): RuleState {
  if (rule.archived_at != null) return 'archived'
  return rule.halted ? 'halted' : rule.active ? 'active' : 'inactive'
}

/** Which rules a list shows: the live ones — active or not — or the
 * archived, as `Engine::rules` reads them apart. */
export type RuleStatus = 'live' | 'archived'

export function statusOf(rule: Pick<Rule, 'archived_at'>): RuleStatus {
  return rule.archived_at == null ? 'live' : 'archived'
}

export interface RuleRow {
  id: number
  name: string
  subject: string
  version: number
  state: RuleState
  trigger: Rule['definition']['trigger']
  /** The kinds of its actions, nested ones included, each once, in order. */
  actions: Action['do'][]
  /** Whether it asks the AI, as its condition or in an action. */
  asksAi: boolean
  rule: Rule
}

export function ruleRow(rule: Rule): RuleRow {
  const actions: Action['do'][] = []
  for (const { action } of walkActions(rule.definition))
    if (!actions.includes(action.do)) actions.push(action.do)
  return {
    id: rule.id,
    name: rule.name,
    subject: rule.definition.subject,
    version: rule.version,
    state: stateOf(rule),
    trigger: rule.definition.trigger,
    actions,
    asksAi: rule.definition.ask != null || actions.includes('ask'),
    rule,
  }
}

/** Text folded for a search: no case, no accents. */
export function fold(text: string): string {
  return text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
}

/** The rules whose name or subject — as the database names it, or as
 * `subjectName` says it — holds every word of `query`, case and accents
 * aside; every rule for no query. */
export function searchRules<T extends Pick<RuleRow, 'name' | 'subject'>>(
  rows: T[],
  query: string,
  subjectName: (subject: string) => string = (s) => s,
): T[] {
  const words = fold(query).split(/\s+/).filter(Boolean)
  if (words.length === 0) return rows
  return rows.filter((row) => {
    const text = fold(`${row.name} ${row.subject} ${subjectName(row.subject)}`)
    return words.every((w) => text.includes(w))
  })
}

/** A version of a rule, beside the one before it. */
export interface VersionRow {
  version: number
  by: string | null
  at: number | null
  /** The steps it changed from the version before; null for the first, or
   * when the one before is not among those given. */
  changed: Step[] | null
  /** Whether it is the rule's current version. */
  current: boolean
  definition: Version['definition']
}

/** The versions, the latest first, each with what it changed. */
export function versionRows(versions: Version[], current?: number): VersionRow[] {
  const sorted = [...versions].sort((a, b) => b.version - a.version)
  const latest = current ?? sorted[0]?.version
  return sorted.map((v) => {
    const before = sorted.find((w) => w.version === v.version - 1)
    return {
      version: v.version,
      by: v.created_by,
      at: parseMoment(v.created_at),
      changed: before ? changedSteps(before.definition, v.definition) : null,
      current: v.version === latest,
      definition: v.definition,
    }
  })
}
