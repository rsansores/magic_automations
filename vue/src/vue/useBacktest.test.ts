import { effectScope, nextTick, ref } from 'vue'
import { describe, expect, it } from 'vitest'
import backtest from '../core/contract/fixtures/backtest.js'
import rules from '../core/contract/fixtures/rules.js'
import type { Backtest, Definition } from '../core/contract/types.js'
import { useBacktest } from './useBacktest.js'

describe('useBacktest', () => {
  it('runs over the last days through the host, and drops the result when the version changes', async () => {
    const asked: number[] = []
    const definition = ref<Definition>(rules[0]!.definition as Definition)
    const scope = effectScope()
    const panel = scope.run(() =>
      useBacktest({
        definition,
        days: 7,
        run: async (days) => {
          asked.push(days)
          return backtest as Backtest
        },
      }),
    )!
    expect(panel.canRun.value).toBe(true)
    await panel.start()
    expect(asked).toEqual([7])
    expect(panel.summary.value?.firings).toBe(3)
    expect(panel.summary.value?.actions.map((a) => a.action.do)).toEqual([
      'document',
      'send',
      'follow_up',
      'notify',
    ])
    definition.value = rules[2]!.definition as Definition
    await nextTick()
    expect(panel.result.value).toBeNull()
    scope.stop()
  })

  it('drops a run that answers after the version changed', async () => {
    const definition = ref<Definition>(rules[0]!.definition as Definition)
    let answer!: (b: Backtest) => void
    const scope = effectScope()
    const panel = scope.run(() =>
      useBacktest({ definition, run: () => new Promise<Backtest>((resolve) => (answer = resolve)) }),
    )!
    const started = panel.start()
    expect(panel.running.value).toBe(true)
    definition.value = rules[2]!.definition as Definition
    await nextTick()
    answer(backtest as Backtest)
    await started
    expect(panel.result.value).toBeNull()
    expect(panel.running.value).toBe(false)
    scope.stop()
  })

  it('says why a run failed', async () => {
    const scope = effectScope()
    const panel = scope.run(() =>
      useBacktest({
        run: async () => {
          throw new Error('a backtest tests the past')
        },
      }),
    )!
    await panel.start()
    expect(panel.error.value).toBe('a backtest tests the past')
    expect(panel.running.value).toBe(false)
    scope.stop()
  })
})
