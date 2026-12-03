// A backtest, as a panel shows it: run on demand through the host's
// handler (`Engine::backtest` of the saved rule), or handed in when the
// host runs it its own way, and what it comes to.
//
// A backtest tests the rule as it is saved, at `Backtest::version`: the
// definition handed in is that version's, so what each action would have
// done is counted for the actions that were tested. A result is dropped
// when the definition changes.

import { computed, ref, shallowRef, toValue, watch, type MaybeRefOrGetter } from 'vue'
import { backtestSummary } from '../core/backtest.js'
import type { Backtest, Definition } from '../core/contract/types.js'
import { useSpeech, type Speech } from './i18n.js'

export interface BacktestOptions extends Speech {
  /** The definition of the version tested: what its actions would have
   * done is counted. */
  definition?: MaybeRefOrGetter<Definition | null | undefined>
  /** A backtest the host has: shown as it is. */
  backtest?: MaybeRefOrGetter<Backtest | null | undefined>
  /** Runs one over the last `days` days, up to the server's now, through
   * the host's handler; called when `start` is, so it may read what is
   * current then. */
  run?: (days: number) => Promise<Backtest>
  /** Whether `run` can run now. Whether there is one, by default. */
  canRun?: MaybeRefOrGetter<boolean | undefined>
  /** How many days back `start` tests. Default 30. */
  days?: MaybeRefOrGetter<number | undefined>
}

export function useBacktest(options: BacktestOptions = {}) {
  const { t, locale } = useSpeech(options)
  const ran = shallowRef<Backtest | null>(null)
  const running = ref(false)
  /** Why the last run failed. */
  const error = ref<string | null>(null)
  const definition = computed(() => toValue(options.definition) ?? undefined)
  /** Counts the definitions tested: a run that answers after the
   * definition changed is of another version, and is dropped. */
  let generation = 0
  watch(definition, () => {
    generation++
    ran.value = null
    error.value = null
    running.value = false
  })
  const result = computed(() => toValue(options.backtest) ?? ran.value)
  const summary = computed(() => (result.value ? backtestSummary(result.value, definition.value) : null))
  const canRun = computed(() => toValue(options.canRun) ?? options.run != null)

  /** Tests the rule over the last `days` days. */
  async function start(): Promise<void> {
    const run = options.run
    if (!run || !canRun.value || running.value) return
    const asked = generation
    running.value = true
    error.value = null
    try {
      const result = await run(toValue(options.days) ?? 30)
      if (asked === generation) ran.value = result
    } catch (e) {
      if (asked === generation) error.value = e instanceof Error ? e.message : String(e)
    } finally {
      if (asked === generation) running.value = false
    }
  }

  return { result, summary, running, error, canRun, start, t, locale }
}

export type BacktestPanelState = ReturnType<typeof useBacktest>
