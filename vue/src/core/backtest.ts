// What a backtest comes to: how often the rule would have fired, for which
// rows, and what each of its actions would have done — every firing runs
// the rule's own actions, and what runs after a follow-up or an approval
// would have run at most as often, on what nobody can know in the past.

import type { Action, Backtest, Definition } from './contract/types.js'
import { parseMoment } from './time.js'
import { thenOf } from './rule.js'

/** A row the rule would have fired for, and how often. */
export interface BacktestRow {
  /** Its key, as the crate writes it: the JSON of its values. */
  key: unknown[]
  /** The key as one text: what tells two rows apart, and what a table keys
   * by. */
  id: string
  /** How many times it would have fired for it. */
  times: number
  /** When, the first time and the last, in ms since the epoch. */
  first: number | null
  last: number | null
  /** The facts read of it the last time. */
  facts: Record<string, unknown>
}

/** What an action would have done over the period. */
export interface ActionCount {
  /** Where it is in the rule. */
  path: number[]
  action: Action
  /** How many times it would have run, or at most. */
  times: number
  /** Whether it waits on what a backtest cannot know — a follow-up's
   * second look, an approval, a document, an answer — so `times` is a
   * most. */
  atMost: boolean
}

export interface BacktestSummary {
  firings: number
  rows: BacktestRow[]
  moments: number
  actions: ActionCount[]
  asksAi: boolean
  asOf: boolean
  /** Whether the firings hold the rows the condition held of before the
   * period too, which activating the rule at its start would have recorded
   * without firing: a sweep that fires on entering, its rows read as they
   * are now. */
  existing: boolean
}

/** A row key as one text. */
export function keyId(key: unknown[] | null | undefined): string {
  return JSON.stringify(key ?? [])
}

/** What `backtest` of `definition` comes to; rows by how often they would
 * have fired, most first. */
export function backtestSummary(backtest: Backtest, definition?: Definition): BacktestSummary {
  const rows = new Map<string, BacktestRow>()
  for (const firing of backtest.firings) {
    const id = keyId(firing.key)
    const at = parseMoment(firing.at)
    const row = rows.get(id)
    if (row) {
      row.times++
      row.first = row.first == null || (at != null && at < row.first) ? at : row.first
      if (at != null && (row.last == null || at >= row.last)) {
        row.last = at
        row.facts = firing.facts
      }
    } else rows.set(id, { key: firing.key, id, times: 1, first: at, last: at, facts: firing.facts })
  }
  const firings = backtest.firings.length
  const actions: ActionCount[] = []
  const walk = (list: Action[], at: number[], waits: boolean) =>
    list.forEach((action, i) => {
      actions.push({ path: [...at, i], action, times: firings, atMost: waits })
      walk(thenOf(action), [...at, i], true)
    })
  if (definition) walk(definition.actions, [], backtest.asks_ai)
  const trigger = definition?.trigger
  return {
    firings,
    rows: [...rows.values()].sort((a, b) => b.times - a.times || (a.first ?? 0) - (b.first ?? 0)),
    moments: backtest.moments,
    actions,
    asksAi: backtest.asks_ai,
    asOf: backtest.as_of,
    existing: firings > 0 && !backtest.as_of && trigger?.on === 'sweep' && trigger.fires !== 'every_run',
  }
}
