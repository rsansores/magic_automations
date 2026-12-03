import { describe, expect, it } from 'vitest'
import backtest from './contract/fixtures/backtest.js'
import rules from './contract/fixtures/rules.js'
import { backtestSummary } from './backtest.js'

describe('a backtest', () => {
  it('comes to its firings, by row, most first', () => {
    const summary = backtestSummary(backtest, rules[0]!.definition)
    expect(summary.firings).toBe(3)
    expect(summary.moments).toBe(30)
    expect(summary.rows.map((r) => [r.key, r.times])).toEqual([
      [[1], 2],
      [[2], 1],
    ])
    const ann = summary.rows[0]!
    expect(ann.first).toBe(Date.parse('2026-12-01T09:00:00Z'))
    expect(ann.last).toBe(Date.parse('2026-12-11T09:00:00Z'))
    expect(ann.facts.name).toBe('Ann')
    expect(summary.asOf).toBe(true)
  })

  it('says what each action would have done: what runs after another, at most as often', () => {
    const summary = backtestSummary(backtest, rules[0]!.definition)
    expect(summary.actions.map((a) => [a.action.do, a.times, a.atMost])).toEqual([
      ['document', 3, false],
      ['send', 3, true],
      ['follow_up', 3, false],
      ['notify', 3, true],
    ])
    const asking = backtestSummary({ ...backtest, asks_ai: true }, rules[0]!.definition)
    expect(asking.actions.every((a) => a.atMost)).toBe(true)
    expect(backtestSummary(backtest).actions).toEqual([])
  })

  it('of nothing fired has no row', () => {
    expect(backtestSummary({ ...backtest, firings: [] }).rows).toEqual([])
  })
})
