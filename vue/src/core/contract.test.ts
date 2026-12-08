import { describe, expect, it } from 'vitest'
import aiLog from './contract/fixtures/ai_log.js'
import backtest from './contract/fixtures/backtest.js'
import invalid from './contract/fixtures/invalid.js'
import log from './contract/fixtures/log.js'
import rules from './contract/fixtures/rules.js'
import versions from './contract/fixtures/versions.js'
import waitingApprovals from './contract/fixtures/waiting_approvals.js'
import { parseMoment } from './time.js'
import { stepOf } from './rule.js'

// The fixtures are checked field for field against the generated types by
// the type-check (`satisfies`); here, what a type cannot say.

const MOMENT = /(^at|_at|^until|^tick)$/

function moments(value: unknown, key = ''): [string, unknown][] {
  if (Array.isArray(value)) return value.flatMap((v) => moments(v, key))
  if (value && typeof value === 'object') return Object.entries(value).flatMap(([k, v]) => moments(v, k))
  return MOMENT.test(key) && value != null ? [[key, value]] : []
}

describe('what the crate serializes', () => {
  it('writes every moment as RFC 3339, which the package reads', () => {
    const all = [aiLog, backtest, log, rules, versions, waitingApprovals]
    expect(moments(all).length).toBeGreaterThan(20)
    for (const [key, value] of moments(all))
      expect([key, parseMoment(String(value))]).not.toEqual([key, null])
  })

  it('writes a row’s key as the JSON of its values', () => {
    expect(log[1]!.key).toEqual([1])
    expect(log[0]!.key).toBeNull()
    expect(aiLog[1]!.key).toEqual(['0b0f5a52-3c5e-4f6e-9d43-0d1b2c3d4e5f'])
    expect(backtest.firings[0]!.facts).toMatchObject({ vip: true, orders_30d: 0, name: 'Ann' })
    expect(waitingApprovals.map((a) => a.key)).toEqual([[1], [2]])
  })

  it('names the part of a rule it refuses as a step names it', () => {
    expect(invalid.part).toBe('condition')
    expect(stepOf(invalid.part)).toBe('only_if')
  })
})

describe('a moment', () => {
  it('reads as RFC 3339, or as infinity', () => {
    expect(parseMoment('2026-12-01T09:00:00Z')).toBe(Date.UTC(2026, 11, 1, 9))
    expect(parseMoment('2026-12-01T09:00:00.5+01:00')).toBe(Date.UTC(2026, 11, 1, 8, 0, 0, 500))
    expect(parseMoment('infinity')).toBe(Infinity)
    expect(parseMoment('-infinity')).toBe(-Infinity)
    for (const no of ['', '2026-12-01', 'yesterday', null, undefined]) expect(parseMoment(no)).toBeNull()
  })
})
