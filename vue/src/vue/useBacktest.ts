// A backtest, as a panel shows it: run on demand over a period through the
// host's handler (`Engine::backtest`), or handed in when the host runs it
// its own way, and what it comes to.

import { computed, ref, shallowRef, toValue, type MaybeRefOrGetter } from 'vue'
import { backtestSummary } from '../core/backtest.js'
import type { Backtest, Definition } from '../core/contract/types.js'
import { useSpeech, type Speech } from './i18n.js'

export interface BacktestOptions extends Speech {
  /** The rule tested: what its actions would have done is counted. */
  definition?: MaybeRefOrGetter<Definition | null | undefined>
  /** A backtest the host has: shown as it is. */
  backtest?: MaybeRefOrGetter<Backtest | null | undefined>
  /** Runs one over a period, through the host's handler. */
  run?: (from: Date, to: Date) => Promise<Backtest>
  /** How many days back `start` tests, up to now. Default 30. */
  days?: MaybeRefOrGetter<number | undefined>
}

export function useBacktest(options: BacktestOptions = {}) {
  const { t, locale } = useSpeech(options)
  const ran = shallowRef<Backtest | null>(null)
  const running = ref(false)
  /** Why the last run failed. */
  const error = ref<string | null>(null)
  const result = computed(() => toValue(options.backtest) ?? ran.value)
  const summary = computed(() =>
    result.value ? backtestSummary(result.value, toValue(options.definition) ?? undefined) : null,
  )

  /** Tests the rule over the last `days` days, or from `from` to `to`. */
  async function start(from?: Date, to?: Date): Promise<void> {
    if (!options.run || running.value) return
    const end = to ?? new Date()
    const begin = from ?? new Date(end.getTime() - (toValue(options.days) ?? 30) * 86_400_000)
    running.value = true
    error.value = null
    try {
      ran.value = await options.run(begin, end)
    } catch (e) {
      error.value = e instanceof Error ? e.message : String(e)
    } finally {
      running.value = false
    }
  }

  return { result, summary, running, error, start, t, locale }
}

export type BacktestPanelState = ReturnType<typeof useBacktest>
