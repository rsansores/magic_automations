<script setup lang="ts">
// Had the rule been active: how often it would have fired over a period,
// for which rows, and what each action would have done — what makes
// someone who does not program trust it before they activate it. It runs
// the backtest through `run` (the host's handler of `Engine::backtest`),
// or shows the one handed in; `definition` is the tested version's.
import type { Backtest, Definition } from '../core/contract/types.js'
import type { Messages } from '../core/i18n.js'
import { moment } from '../core/format.js'
import { keyText, partOf } from '../core/rule.js'
import type { BacktestRow } from '../core/backtest.js'
import { useBacktest } from './useBacktest.js'

const props = defineProps<{
  definition?: Definition | null
  backtest?: Backtest | null
  run?: (days: number) => Promise<Backtest>
  days?: number
  locale?: string
  messages?: Messages
}>()
defineSlots<{
  row?: (props: { row: BacktestRow }) => unknown
  start?: (props: { start: () => Promise<void>; running: boolean }) => unknown
}>()

const panel = useBacktest({
  definition: () => props.definition,
  backtest: () => props.backtest,
  run: (days) => props.run!(days),
  canRun: () => props.run != null,
  days: () => props.days,
  locale: () => props.locale,
  messages: () => props.messages,
})
const { summary, running, error, canRun, start, t } = panel
const lang = panel.locale
defineExpose({ panel })
</script>

<template>
  <section class="ma-backtest" :aria-busy="running">
    <h3 class="ma-backtest-title">{{ t('backtest.title') }}</h3>
    <slot v-if="canRun" name="start" :start="() => start()" :running="running">
      <button type="button" :disabled="running" @click="start()">{{ t('backtest.run') }}</button>
    </slot>
    <p v-if="error" class="ma-problem" role="alert">{{ error }}</p>
    <template v-if="summary">
      <dl class="ma-figures">
        <div>
          <dt>{{ t('backtest.firings', { n: summary.firings }) }}</dt>
          <dd>{{ summary.firings }}</dd>
        </div>
        <div>
          <dt>{{ t('backtest.rows', { n: summary.rows.length }) }}</dt>
          <dd>{{ summary.rows.length }}</dd>
        </div>
        <div v-for="count in summary.actions" :key="partOf(count.path)" :data-depth="count.path.length">
          <dt>{{ t(`action.${count.action.do}`) }}</dt>
          <dd>{{ t(count.atMost ? 'backtest.action.at_most' : 'backtest.action', { n: count.times }) }}</dd>
        </div>
      </dl>
      <p class="ma-hint">{{ t('backtest.moments', { n: summary.moments }) }}</p>
      <p v-if="summary.firings === 0" class="ma-empty">{{ t('backtest.none') }}</p>
      <table v-else class="ma-backtest-rows">
        <thead>
          <tr>
            <th scope="col">{{ t('backtest.row') }}</th>
            <th scope="col">{{ t('backtest.times') }}</th>
            <th scope="col">{{ t('backtest.last') }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="row in summary.rows" :key="row.id">
            <td>
              <slot name="row" :row="row">{{ keyText(row.key) }}</slot>
            </td>
            <td>{{ row.times }}</td>
            <td>{{ row.last == null ? '' : moment(row.last, lang) }}</td>
          </tr>
        </tbody>
      </table>
      <p v-if="summary.asksAi" class="ma-hint">{{ t('backtest.asks_ai') }}</p>
      <p v-if="!summary.asOf" class="ma-hint">{{ t('backtest.now') }}</p>
      <p v-if="summary.existing" class="ma-hint">{{ t('backtest.existing') }}</p>
    </template>
  </section>
</template>
