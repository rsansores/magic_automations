// One run's log, as a page tells it: what set it off, each row it decided
// and what became of its jobs, each said as a sentence. The host reads the
// entries (`Engine::log` of the run) through its own handler.

import { computed, toValue, type MaybeRefOrGetter } from 'vue'
import type { Cause, Entry, Guard, LogEntry, Outcome, RunOutcome } from '../core/contract/types.js'
import { amount, moment } from '../core/format.js'
import { runOf, type AiView, type DeliveryView } from '../core/log.js'
import { parseMoment } from '../core/time.js'
import { useSpeech, type Speech } from './i18n.js'

export function useRunLog(entries: MaybeRefOrGetter<LogEntry[] | null | undefined>, options: Speech = {}) {
  const { t, locale } = useSpeech(options)
  const run = computed(() => runOf(toValue(entries) ?? []))

  const when = (at: string) => {
    const ms = parseMoment(at)
    return ms == null || !Number.isFinite(ms) ? at : moment(ms, locale.value)
  }
  const percent = (n: number) =>
    new Intl.NumberFormat(locale.value, { style: 'percent', maximumFractionDigits: 1 }).format(n)

  const sayCause = (cause: Cause): string => {
    switch (cause.trigger) {
      case 'event':
        return t('log.cause.event', { type: cause.type, id: cause.id })
      case 'sweep':
        return t('log.cause.sweep', { tick: when(cause.tick) })
      case 'manual':
        return cause.by ? t('log.cause.manual', { by: cause.by }) : t('log.cause.manual.anonymous')
      case 'baseline':
        return cause.since == null
          ? t('log.cause.baseline')
          : t('log.cause.baseline.since', { since: cause.since })
    }
  }
  const sayGuard = (guard: Guard): string =>
    guard.name === 'cooldown'
      ? t('log.held.cooldown', { until: when(guard.until) })
      : t('log.held.max_per_hour', { most: guard.most })
  const sayAi = (ai: AiView): string =>
    t('log.asked', {
      answer: t(ai.answer ? 'log.asked.yes' : 'log.asked.no'),
      confidence: percent(ai.confidence),
      threshold: percent(ai.threshold),
    })
  const sayOutcome = (outcome: Outcome): string => {
    switch (outcome.outcome) {
      case 'retrying':
        return t('log.outcome.retrying', {
          attempt: outcome.attempt,
          reason: outcome.reason,
          at: when(outcome.at),
        })
      case 'dead':
        return t('log.outcome.dead', { reason: outcome.reason })
      case 'cancelled': {
        const cause = t(`log.outcome.cancelled.${outcome.cause}`)
        return outcome.detail ? t('log.outcome.cancelled.detail', { cause, detail: outcome.detail }) : cause
      }
      case 'asked':
        return t('log.outcome.asked', { until: when(outcome.until) })
      case 'approved':
      case 'rejected':
        return t(`log.outcome.${outcome.outcome}`, { by: outcome.by })
      default:
        return t(`log.outcome.${outcome.outcome}`)
    }
  }
  const sayDelivery = (delivery: DeliveryView): string =>
    delivery.status === 'failed' && delivery.reason
      ? t('log.delivery.failed.reason', { reason: delivery.reason })
      : t(`log.delivery.${delivery.status}`)
  const sayFinished = (outcome: RunOutcome | null): string => {
    if (outcome == null) return t('log.running')
    switch (outcome.outcome) {
      case 'recorded': {
        const recorded = t('log.finished.recorded', { n: outcome.rows })
        return outcome.unread
          ? t('log.finished.recorded.unread', { recorded, reason: outcome.unread })
          : recorded
      }
      case 'failed':
        return t('log.finished.failed', { reason: outcome.reason })
      default:
        return t(`log.finished.${outcome.outcome}`)
    }
  }
  /** An entry about no row nor the run's start or end, said. */
  const sayEntry = (entry: Entry): string => {
    switch (entry.kind) {
      case 'evaluated':
        // A row whose key the log does not say: one that took too long to
        // read, of which its rule may see nothing.
        return entry.error ? t('log.error', { error: entry.error }) : t('log.evaluated', { n: 1 })
      case 'held':
        return sayGuard(entry.guard)
      case 'ask_failed':
        return t('log.ask_failed', { reason: entry.reason })
      case 'action':
        return sayOutcome(entry.outcome)
      case 'delivery':
        return sayDelivery({
          status: entry.status,
          messageId: entry.message_id,
          at: entry.at ?? null,
          reason: entry.reason ?? null,
        })
      default:
        return t(`log.${entry.kind}`)
    }
  }
  /** What the AI cost the run, in the currency the host bills it in. */
  const cost = computed(() =>
    run.value && run.value.cost.amount > 0
      ? t('log.cost', { amount: amount(run.value.cost.amount, locale.value) })
      : null,
  )

  return {
    run,
    cost,
    when,
    sayCause,
    sayGuard,
    sayAi,
    sayOutcome,
    sayDelivery,
    sayFinished,
    sayEntry,
    t,
    locale,
  }
}

export type RunLog = ReturnType<typeof useRunLog>
