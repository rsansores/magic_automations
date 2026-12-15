<script setup lang="ts">
// One run, as its log tells it: what set it off, then each row — the facts
// read, whether the condition held, what the AI answered and what it cost,
// the guard that held it back, what fired and what became of each job and
// of the message it sent — and how the run ended.
import type { LogEntry } from '../core/contract/types.js'
import type { Messages } from '../core/i18n.js'
import { jobStateOf, type RowView } from '../core/log.js'
import { keyText } from '../core/rule.js'
import { useRunLog } from './useRunLog.js'

const props = defineProps<{ entries: LogEntry[] | null | undefined; locale?: string; messages?: Messages }>()
defineSlots<{
  row?: (props: { row: RowView }) => unknown
  facts?: (props: { row: RowView }) => unknown
}>()
const log = useRunLog(() => props.entries, { locale: () => props.locale, messages: () => props.messages })
const { run, cost, t } = log
defineExpose({ log })
</script>

<template>
  <article
    v-if="run"
    class="ma-run"
    :data-outcome="run.partial ? 'partial' : (run.outcome?.outcome ?? 'running')"
  >
    <header>
      <h3>{{ t('log.title', { run: run.run }) }}</h3>
      <p v-if="run.cause">{{ log.sayCause(run.cause) }}</p>
      <p>
        <span v-if="run.evaluated != null">{{ t('log.evaluated', { n: run.evaluated }) }}</span>
        <span v-if="run.notReadable">{{ t('log.not_readable.count', { n: run.notReadable }) }}</span>
        <span v-if="run.fired != null">{{ t('log.fired', { n: run.fired }) }}</span>
        <span v-if="cost">{{ cost }}</span>
      </p>
    </header>
    <ol class="ma-run-rows">
      <li v-for="row in run.rows" :key="row.id" :data-fired="row.fired ? '' : undefined">
        <h4>
          <slot name="row" :row="row">{{ t('log.row', { key: keyText(row.key) }) }}</slot>
        </h4>
        <slot name="facts" :row="row">
          <dl v-if="Object.keys(row.facts).length > 0" class="ma-facts">
            <div v-for="(value, path) in row.facts" :key="path">
              <dt>{{ path }}</dt>
              <dd>{{ typeof value === 'string' ? value : JSON.stringify(value) }}</dd>
            </div>
          </dl>
        </slot>
        <ul class="ma-run-steps">
          <li v-if="row.notReadable">{{ t('log.not_readable') }}</li>
          <li v-if="row.error">{{ t('log.error', { error: row.error }) }}</li>
          <li v-else-if="row.holds !== null">{{ t(row.holds ? 'log.holds' : 'log.does_not_hold') }}</li>
          <li v-if="row.ai">{{ log.sayAi(row.ai) }}</li>
          <li v-if="row.askedBefore !== null">{{ t('log.asked_before') }}</li>
          <li v-if="row.askFailed">{{ t('log.ask_failed', { reason: row.askFailed }) }}</li>
          <li v-if="row.held">{{ log.sayGuard(row.held) }}</li>
          <li v-if="row.entered">{{ t('log.entered') }}</li>
          <li v-if="row.repeated">{{ t('log.repeated') }}</li>
          <li v-if="row.fired">{{ t('log.fired.row') }}</li>
        </ul>
        <ol v-if="row.jobs.length > 0" class="ma-jobs">
          <li v-for="job in row.jobs" :key="job.job" :data-state="jobStateOf(job)">
            <span class="ma-job-action">{{ job.action ? t(`action.${job.action}`) : job.job }}</span>
            <span v-if="job.quietUntil">{{ t('log.quiet', { until: log.when(job.quietUntil) }) }}</span>
            <span v-for="(outcome, i) in job.outcomes" :key="i">{{ log.sayOutcome(outcome) }}</span>
            <span v-if="job.delivery" class="ma-job-delivery" :data-delivery="job.delivery.status">{{
              log.sayDelivery(job.delivery)
            }}</span>
          </li>
        </ol>
      </li>
    </ol>
    <ul v-if="run.other.length > 0" class="ma-run-other">
      <li v-for="entry in run.other" :key="entry.id">{{ log.sayEntry(entry.entry) }}</li>
    </ul>
    <footer>{{ run.partial ? t('log.partial') : log.sayFinished(run.outcome) }}</footer>
  </article>
  <p v-else class="ma-empty">{{ t('log.none') }}</p>
</template>
