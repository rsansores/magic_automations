// A run as its log tells it: what set it off, each row it decided — the
// facts read, the condition, the AI's answer and what it cost, the guard
// that held it back, the firing — what became of each job, and how the run
// ended. The entries are the crate's (`Engine::log`, `Engine::rule_log`),
// in the order of their ids.

import type { Cause, Cost, Delivery, Entry, Guard, LogEntry, Outcome, RunOutcome } from './contract/types.js'
import { keyId } from './backtest.js'
import { parseMoment } from './time.js'

/** What became of one job: each outcome logged, in order. */
export interface JobView {
  job: number
  /** The action's place in the rule: `actions[0].then[1]`. */
  step: string
  /** Its kind: `send`, `notify`… */
  action: string
  outcomes: Outcome[]
  /** The last of them: where the job stands. */
  outcome: Outcome | null
  /** When a message of it waits for the quiet hours to end. */
  quietUntil: string | null
  /** How far the message it sent has got, as its provider told: the
   * furthest status logged, which never goes back. */
  delivery: DeliveryView | null
  /** Each entry about it that is no delivery, in order: when it waited for
   * the quiet hours and each outcome, with the moment of each — for a view
   * that lays a row's jobs out on one line of time. */
  history: JobMoment[]
}

/** An entry of the log about a job: a wait for the quiet hours, or an
 * outcome. */
export interface JobMoment {
  /** The entry's id: a run's entries are in its order. */
  id: number
  /** When it was logged. */
  at: string
  /** The outcome; null for a wait for the quiet hours. */
  outcome: Outcome | null
  /** Until when its message waits for the quiet hours; null for an outcome. */
  quietUntil: string | null
}

/** How far a job's message has got. */
export interface DeliveryView {
  status: Delivery
  /** The provider's id of the message. */
  messageId: string
  /** When it got there, as the provider says, where it does. */
  at: string | null
  /** Why it failed, in the provider's words. */
  reason: string | null
}

/** The statuses in the order a message goes through them: the crate's
 * order, which a job's status never goes back in. */
const deliveryOrder: Delivery[] = ['sent', 'failed', 'delivered', 'read']

/** What the AI said of a row. */
export interface AiView {
  holds: boolean
  answer: boolean
  confidence: number
  threshold: number
  fields: Record<string, string>
  cost: Cost
}

/** One row of a run, decided. */
export interface RowView {
  key: unknown[]
  id: string
  /** The facts read, by path. */
  facts: Record<string, unknown>
  /** Whether the condition held; null before it was evaluated. */
  holds: boolean | null
  /** Why it could not be evaluated. */
  error: string | null
  /** That it could not be read: the rule's reader may not see it, or it is
   * gone. Its condition was not evaluated. */
  notReadable: boolean
  ai: AiView | null
  /** That what the AI said in this window stands, and whether it held. */
  askedBefore: boolean | null
  /** Why the AI could not be asked. */
  askFailed: string | null
  /** The guard that held it back. */
  held: Guard | null
  /** The firing: its window and jobs. */
  fired: { window: string; jobs: number[] } | null
  /** That another sweep found it first. */
  entered: boolean
  /** That it fired in this window already. */
  repeated: string | null
  jobs: JobView[]
}

/** A run, as its log tells it. */
export interface RunView {
  run: number
  rule: number
  version: number
  cause: Cause | null
  /** When it started and when it ended, in ms since the epoch. */
  started: number | null
  finished: number | null
  /** How it ended; null while it runs. */
  outcome: RunOutcome | null
  evaluated: number | null
  /** How many rows it names it could not read. */
  notReadable: number | null
  fired: number | null
  rows: RowView[]
  /** What the AI cost, its condition and its answers together. */
  cost: Cost
  /** Entries that are about no row and are no start or end. */
  other: LogEntry[]
  /** Whether the entries hold only what was logged after its start — what
   * became of its jobs, a page of a rule's log later than the run: it is
   * not known to be running. */
  partial: boolean
}

function row(key: unknown[]): RowView {
  return {
    key,
    id: keyId(key),
    facts: {},
    holds: null,
    error: null,
    notReadable: false,
    ai: null,
    askedBefore: null,
    askFailed: null,
    held: null,
    fired: null,
    entered: false,
    repeated: null,
    jobs: [],
  }
}

function add(cost: Cost, more: Cost): Cost {
  return {
    input_tokens: cost.input_tokens + more.input_tokens,
    output_tokens: cost.output_tokens + more.output_tokens,
    amount: cost.amount + more.amount,
  }
}

function job(row: RowView, id: number): JobView {
  let found = row.jobs.find((j) => j.job === id)
  if (!found) {
    found = {
      job: id,
      step: '',
      action: '',
      outcomes: [],
      outcome: null,
      quietUntil: null,
      delivery: null,
      history: [],
    }
    row.jobs.push(found)
  }
  return found
}

function apply(run: RunView, rowOf: () => RowView | null, entry: LogEntry) {
  const e: Entry = entry.entry
  const r = rowOf()
  switch (e.kind) {
    case 'triggered':
      run.cause = e.by
      run.started = parseMoment(entry.at)
      return
    case 'finished':
      run.finished = parseMoment(entry.at)
      run.outcome = e.outcome
      run.evaluated = e.evaluated
      run.notReadable = e.not_readable
      run.fired = e.fired
      return
  }
  if (!r) {
    run.other.push(entry)
    return
  }
  switch (e.kind) {
    case 'evaluated':
      r.holds = e.holds
      r.facts = e.facts
      r.error = e.error ?? null
      break
    case 'not_readable':
      r.notReadable = true
      break
    case 'asked':
      r.ai = {
        holds: e.holds,
        answer: e.answer,
        confidence: e.confidence,
        threshold: e.threshold,
        fields: e.fields,
        cost: e.cost,
      }
      run.cost = add(run.cost, e.cost)
      break
    case 'asked_before':
      r.askedBefore = e.holds
      break
    case 'ask_failed':
      r.askFailed = e.reason
      break
    case 'held':
      r.held = e.guard
      break
    case 'fired':
      r.fired = { window: e.window, jobs: e.jobs }
      for (const id of e.jobs) job(r, id)
      break
    case 'entered':
      r.entered = true
      break
    case 'repeated':
      r.repeated = e.window
      break
    case 'quiet': {
      const j = job(r, e.job)
      j.quietUntil = e.until
      // An entry logged before 0.26 names the job alone: its step is empty.
      j.step ||= e.step
      j.action ||= e.action
      j.history.push({ id: entry.id, at: entry.at, outcome: null, quietUntil: e.until })
      break
    }
    case 'delivery': {
      const j = job(r, e.job)
      j.step ||= e.step
      const now = j.delivery ? deliveryOrder.indexOf(j.delivery.status) : -1
      if (deliveryOrder.indexOf(e.status) > now)
        j.delivery = { status: e.status, messageId: e.message_id, at: e.at ?? null, reason: e.reason ?? null }
      break
    }
    case 'action': {
      const j = job(r, e.job)
      j.step = e.step
      j.action = e.action
      j.outcomes.push(e.outcome)
      j.outcome = e.outcome
      j.history.push({ id: entry.id, at: entry.at, outcome: e.outcome, quietUntil: null })
      // Retried by hand (attempt 0): it sends a new message, whose status
      // starts afresh, as the crate's does.
      if (e.outcome.outcome === 'retrying' && e.outcome.attempt === 0) j.delivery = null
      if (e.outcome.outcome === 'done' && e.outcome.cost) run.cost = add(run.cost, e.outcome.cost)
      break
    }
  }
}

/** Each run of `entries`, in the order its first entry comes: a page of a
 * rule's log holds several, the latest first, and a run's entries in the
 * order of their ids. */
export function runsOf(entries: LogEntry[]): RunView[] {
  const runs = new Map<number, { view: RunView; rows: Map<string, RowView> }>()
  for (const entry of [...entries].sort((a, b) => a.id - b.id)) {
    let run = runs.get(entry.run)
    if (!run) {
      run = {
        view: {
          run: entry.run,
          rule: entry.rule,
          version: entry.version,
          cause: null,
          started: null,
          finished: null,
          outcome: null,
          evaluated: null,
          notReadable: null,
          fired: null,
          rows: [],
          cost: { input_tokens: 0, output_tokens: 0, amount: 0 },
          other: [],
          partial: false,
        },
        rows: new Map(),
      }
      runs.set(entry.run, run)
    }
    const { view, rows } = run
    apply(
      view,
      () => {
        if (!entry.key) return null
        const id = keyId(entry.key)
        let r = rows.get(id)
        if (!r) {
          r = row(entry.key)
          rows.set(id, r)
          view.rows.push(r)
        }
        return r
      },
      entry,
    )
  }
  for (const { view } of runs.values()) view.partial = view.started == null && view.outcome == null
  const order = new Map<number, number>()
  entries.forEach((e, i) => order.has(e.run) || order.set(e.run, i))
  return [...runs.values()].map((r) => r.view).sort((a, b) => order.get(a.run)! - order.get(b.run)!)
}

/** One run of `entries`: the first there is. */
export function runOf(entries: LogEntry[]): RunView | null {
  return runsOf(entries)[0] ?? null
}

/** How a job stands, in a word: what a badge says. */
export type JobState = 'done' | 'waiting' | 'failed' | 'cancelled' | 'pending'

export function jobStateOf(job: JobView): JobState {
  // Its message did not get through, however its action ended.
  if (job.delivery?.status === 'failed') return 'failed'
  const outcome = job.outcome?.outcome
  switch (outcome) {
    case 'done':
    case 'approved':
    case 'still_holds':
      return 'done'
    case 'retrying':
    case 'asked':
      return 'waiting'
    case 'dead':
      return 'failed'
    case 'cancelled':
    case 'rejected':
    case 'expired':
    case 'no_longer_holds':
    case 'not_readable':
      return 'cancelled'
    default:
      return job.quietUntil ? 'waiting' : 'pending'
  }
}
