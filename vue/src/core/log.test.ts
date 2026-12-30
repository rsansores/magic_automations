import { describe, expect, it } from 'vitest'
import aiLog from './contract/fixtures/ai_log.js'
import aiRunView from './contract/fixtures/ai_run_view.js'
import baselineLog from './contract/fixtures/baseline_log.js'
import baselineRunView from './contract/fixtures/baseline_run_view.js'
import log from './contract/fixtures/log.js'
import page from './contract/fixtures/page.js'
import pageRuns from './contract/fixtures/page_runs.js'
import runView from './contract/fixtures/run_view.js'
import type { Delivery, LogEntry } from './contract/types.js'
import { jobStateOf, runOf, runsOf } from './log.js'

describe('a run’s log', () => {
  it('folds as the crate folds it, field for field', () => {
    expect(runOf(log)).toStrictEqual(runView)
    expect(runOf(aiLog)).toStrictEqual(aiRunView)
    expect(runOf(baselineLog)).toStrictEqual(baselineRunView)
    // A page of two runs: one partial, its delivery going back and reset
    // by a retry by hand; one with an entry about no row, and a key past
    // 2^53.
    expect(runsOf(page)).toStrictEqual(pageRuns)
  })

  it('lays each job’s waits and outcomes out in the order they were logged', () => {
    const [ann] = runOf(log)!.rows
    expect(ann!.jobs[2]!.history.map((m) => [m.id, m.outcome?.outcome ?? null, m.quietUntil])).toEqual([
      [9, null, '2026-12-02T08:00:00Z'],
      [10, 'retrying', null],
      [12, 'done', null],
    ])
    expect(ann!.jobs[2]!.step).toBe('actions[0].then[0]')
  })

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
      [9, 'actions[0].then[0]', 'send', 2, 'done'],
      [10, 'actions[0].then[1]', 'send', 1, 'failed'],
    ])
    expect(ann!.jobs[2]!.quietUntil).toBe('2026-12-02T08:00:00Z')
  })

  it('tells how far each message got, the furthest status its provider told', () => {
    const [ann] = runOf(log)!.rows
    expect(ann!.jobs.map((j) => j.delivery)).toEqual([
      null,
      null,
      { status: 'read', messageId: 'wamid.9', at: '2026-12-01T18:00:00Z', reason: null },
      { status: 'failed', messageId: 'wamid.10', at: null, reason: '131026: the number is not on WhatsApp' },
    ])
  })

  it('never takes a message’s status back, whatever order its entries come in', () => {
    const delivery = (id: number, status: Delivery): LogEntry => ({
      id,
      at: '2026-12-01T10:00:00Z',
      run: 41,
      rule: 1,
      version: 3,
      key: [1],
      entry: { kind: 'delivery', job: 9, step: 'actions[0]', status, message_id: 'wamid.9' },
    })
    const said = (...statuses: Delivery[]) =>
      runOf(statuses.map((s, i) => delivery(i + 1, s)))!.rows[0]!.jobs[0]!.delivery?.status
    expect(said('read', 'delivered')).toBe('read')
    expect(said('delivered', 'sent')).toBe('delivered')
    expect(said('sent', 'failed')).toBe('failed')
    expect(said('failed', 'delivered')).toBe('delivered')
    expect(said('delivered', 'failed')).toBe('delivered')
    // Retried by hand, the job sends a new message: its status starts afresh;
    // a retry of its own is no new message.
    const retried = (attempt: number): LogEntry => ({
      ...delivery(2, 'sent'),
      entry: {
        kind: 'action',
        job: 9,
        step: 'actions[0]',
        action: 'send',
        outcome: { outcome: 'retrying', attempt, at: '2026-12-01T10:00:00Z', reason: 'retried by hand' },
      },
    })
    const afresh = runOf([delivery(1, 'failed'), retried(0), { ...delivery(3, 'sent') }])!.rows[0]!.jobs[0]!
    expect([afresh.delivery?.status, jobStateOf(afresh)]).toEqual(['sent', 'waiting'])
    const again = runOf([delivery(1, 'failed'), retried(1), { ...delivery(3, 'sent') }])!.rows[0]!.jobs[0]!
    expect(again.delivery?.status).toBe('failed')
    // A job known only by its status still says where it is in the rule,
    // and its run, whose start is further back, is not said to be running.
    const late = runOf([delivery(1, 'sent')])!
    expect(late.rows[0]!.jobs[0]!.step).toBe('actions[0]')
    expect(late.partial).toBe(true)
    expect(runOf(log)!.partial).toBe(false)
    expect(runOf(log.filter((e) => e.entry.kind !== 'finished'))!.partial).toBe(false)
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
      [21, 'cancelled'],
    ])
    expect(order!.notReadable).toBe(true)
    expect(order!.jobs.at(-1)!.outcome).toEqual({ outcome: 'not_readable' })
    expect(run.notReadable).toBe(1)
    expect(order!.jobs[0]!.outcomes.map((o) => o.outcome)).toEqual(['asked', 'approved'])
  })

  it('of a page of several runs is each, in the order the page has them', () => {
    const page = [...aiLog, ...log].reverse()
    expect(runsOf(page).map((r) => r.run)).toEqual([41, 42])
    expect(runsOf([])).toEqual([])
    expect(runOf([])).toBeNull()
  })
})
