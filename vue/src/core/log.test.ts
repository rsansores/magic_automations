import { describe, expect, it } from 'vitest'
import aiLog from './contract/fixtures/ai_log.js'
import log from './contract/fixtures/log.js'
import { jobStateOf, runOf, runsOf } from './log.js'

describe('a run’s log', () => {
  it('tells what set it off, each row it decided, and how it ended', () => {
    const run = runOf(log)!
    expect(run).toMatchObject({ run: 41, rule: 1, version: 3, evaluated: 3, fired: 1 })
    expect(run.cause).toEqual({ trigger: 'sweep', tick: '2026-12-01T09:00:00Z' })
    expect(run.outcome).toEqual({ outcome: 'completed' })
    expect(run.started).toBe(Date.parse('2026-12-01T09:01:00Z'))
    expect(run.rows.map((r) => [r.key, r.holds, r.held?.name ?? null, r.fired?.jobs ?? null])).toEqual([
      [[1], true, null, [7, 8]],
      [[2], true, 'cooldown', null],
      [[3], false, null, null],
    ])
    expect(run.rows[0]!.facts['district.name']).toBe('North')
  })

  it('tells what became of each job of a row, its last outcome where it stands', () => {
    const [ann] = runOf(log)!.rows
    expect(ann!.jobs.map((j) => [j.job, j.step, j.action, j.outcomes.length, jobStateOf(j)])).toEqual([
      [7, 'actions[0]', 'document', 1, 'done'],
      [8, 'actions[1]', 'follow_up', 1, 'done'],
      [9, 'actions[0].then[0]', 'send', 1, 'waiting'],
    ])
    expect(ann!.jobs[2]!.quietUntil).toBe('2026-12-02T08:00:00Z')
  })

  it('tells the AI’s answer, what it cost, and every other outcome', () => {
    const run = runOf(aiLog)!
    expect(run.outcome).toEqual({ outcome: 'failed', reason: 'the database went away' })
    const [order] = run.rows
    expect(order!.ai).toMatchObject({
      holds: true,
      confidence: 0.93,
      fields: { reason: 'ten times the usual' },
    })
    expect(order!.askedBefore).toBe(true)
    expect(order!.askFailed).toBe('the provider timed out')
    expect(order!.held).toEqual({ name: 'max_per_hour', most: 20 })
    expect(order!.entered).toBe(true)
    expect(order!.repeated).toBe('e-1')
    expect(run.cost.input_tokens).toBe(1450 + 900)
    expect(run.cost.amount).toBeCloseTo(0.0003)
    expect(order!.jobs.map((j) => [j.job, jobStateOf(j)])).toEqual([
      [12, 'done'],
      [13, 'done'],
      [14, 'failed'],
      [15, 'cancelled'],
      [19, 'cancelled'],
      [20, 'cancelled'],
      [16, 'cancelled'],
      [17, 'cancelled'],
      [18, 'cancelled'],
    ])
    expect(order!.jobs[0]!.outcomes.map((o) => o.outcome)).toEqual(['asked', 'approved'])
  })

  it('of a page of several runs is each, in the order the page has them', () => {
    const page = [...aiLog, ...log].reverse()
    expect(runsOf(page).map((r) => r.run)).toEqual([41, 42])
    expect(runsOf([])).toEqual([])
    expect(runOf([])).toBeNull()
  })
})
