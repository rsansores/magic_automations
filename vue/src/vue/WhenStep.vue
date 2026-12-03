<script setup lang="ts">
// Step 1, when: what the rule is about, and what sets it off — an event of
// the catalogue's, a schedule that fires when the condition becomes true of
// a row, or only when asked.
import { computed, useId } from 'vue'
import { MOST_TIMES, UNITS, parseInterval, parseTimeOfDay, type Unit, type When } from '../core/durations.js'
import type { TriggerKind } from '../core/rule.js'
import type { RuleEditor } from './useRuleEditor.js'

const props = defineProps<{ editor: RuleEditor }>()
const e = props.editor
const t = e.t
const kinds: TriggerKind[] = ['event', 'sweep', 'manual']
const group = useId()

const trigger = computed(() => e.trigger.value)
const types = computed(() => (trigger.value.on === 'event' ? trigger.value.types : []))
const keyBody = computed(() =>
  trigger.value.on === 'event' && typeof trigger.value.key === 'object' ? trigger.value.key.body : null,
)
const when = computed<When>(() => e.schedule.value ?? { kind: 'daily', times: ['09:00'] })

function toggleType(type: string, on: boolean) {
  const rest = types.value.filter((x) => x !== type)
  e.setEvents(on ? [...rest, type] : rest)
}
function setTimes(text: string) {
  const times = text.split(/[\s,]+/).filter(Boolean)
  e.setSchedule(
    times.every((x) => parseTimeOfDay(x) != null) && times.length > 0 && times.length <= MOST_TIMES
      ? { kind: 'daily', times }
      : `daily ${times.join(' ')}`,
  )
}
function setEvery(n: number, unit: Unit) {
  e.setSchedule(
    Number.isInteger(n) && n > 0 && parseInterval(`${n}${unit}`)
      ? { kind: 'every', every: { n, unit } }
      : `every ${n}${unit}`,
  )
}
</script>

<template>
  <section class="ma-step" data-step="when">
    <h3 class="ma-step-title">{{ t('step.when') }}</h3>
    <label class="ma-field">
      <span class="ma-label">{{ t('trigger.subject') }}</span>
      <select
        :value="e.draft.value.subject"
        @change="e.setSubject(($event.target as HTMLSelectElement).value)"
      >
        <option v-if="!e.subject.value" :value="e.draft.value.subject">{{ e.draft.value.subject }}</option>
        <option v-for="s in e.subjects.value" :key="s.name" :value="s.name">
          {{ e.names.value.subject(s.name) }}
        </option>
      </select>
      <span v-if="e.problemAt('subject')" class="ma-problem" role="alert">{{ e.problemAt('subject') }}</span>
    </label>
    <fieldset class="ma-choices">
      <label v-for="kind in kinds" :key="kind">
        <input
          type="radio"
          :name="`${group}-trigger`"
          :checked="trigger.on === kind"
          @change="e.setTrigger(kind)"
        />
        {{ t(`trigger.${kind}`) }}
      </label>
    </fieldset>

    <template v-if="trigger.on === 'event'">
      <fieldset class="ma-field">
        <legend class="ma-label">{{ t('trigger.events') }}</legend>
        <label v-for="event in e.events.value" :key="event.type">
          <input
            type="checkbox"
            :checked="types.includes(event.type)"
            @change="toggleType(event.type, ($event.target as HTMLInputElement).checked)"
          />
          {{ e.names.value.event(event.type) }}
        </label>
        <label v-for="type in types.filter((x) => !e.events.value.some((ev) => ev.type === x))" :key="type">
          <input type="checkbox" checked @change="toggleType(type, false)" />
          {{ type }}
        </label>
        <span v-if="e.problemAt('trigger.types')" class="ma-problem" role="alert">{{
          e.problemAt('trigger.types')
        }}</span>
      </fieldset>
      <fieldset class="ma-field">
        <legend class="ma-label">{{ t('trigger.key') }}</legend>
        <label
          ><input
            type="radio"
            :name="`${group}-key`"
            :checked="keyBody === null"
            @change="e.setEventKey('subject')"
          />
          {{ t('trigger.key.subject') }}</label
        >
        <label
          ><input
            type="radio"
            :name="`${group}-key`"
            :checked="keyBody !== null"
            @change="e.setEventKey({ body: '/id' })"
          />
          {{ t('trigger.key.body') }}</label
        >
        <input
          v-if="keyBody !== null"
          type="text"
          :value="keyBody"
          @input="e.setEventKey({ body: ($event.target as HTMLInputElement).value })"
        />
      </fieldset>
    </template>

    <template v-else-if="trigger.on === 'sweep'">
      <fieldset class="ma-choices">
        <label
          ><input
            type="radio"
            :name="`${group}-schedule`"
            :checked="when.kind === 'daily'"
            @change="e.setSchedule({ kind: 'daily', times: ['09:00'] })"
          />
          {{ t('trigger.schedule.daily') }}</label
        >
        <label
          ><input
            type="radio"
            :name="`${group}-schedule`"
            :checked="when.kind === 'every'"
            @change="e.setSchedule({ kind: 'every', every: { n: 15, unit: 'm' } })"
          />
          {{ t('trigger.schedule.every') }}</label
        >
      </fieldset>
      <input
        v-if="when.kind === 'daily'"
        type="text"
        :aria-label="t('trigger.schedule.daily')"
        :value="when.times.join(' ')"
        @change="setTimes(($event.target as HTMLInputElement).value)"
      />
      <span v-else class="ma-interval">
        <input
          type="number"
          min="1"
          :aria-label="t('trigger.schedule.every')"
          :value="when.every.n"
          @input="setEvery(Number(($event.target as HTMLInputElement).value), when.every.unit)"
        />
        <select
          :value="when.every.unit"
          @change="setEvery(when.every.n, ($event.target as HTMLSelectElement).value as Unit)"
        >
          <option v-for="unit in UNITS.filter((u) => u !== 's')" :key="unit" :value="unit">
            {{ t(`unit.${unit}`) }}
          </option>
        </select>
      </span>
      <span v-if="e.problemAt('trigger.schedule')" class="ma-problem" role="alert">{{
        e.problemAt('trigger.schedule')
      }}</span>
      <p class="ma-hint">{{ t('trigger.sweep.detail') }}</p>
    </template>

    <label class="ma-field">
      <span class="ma-label">{{ t('trigger.time_zone') }}</span>
      <input
        type="text"
        :value="e.draft.value.time_zone"
        @change="e.setTimeZone(($event.target as HTMLInputElement).value)"
      />
      <span v-if="e.problemAt('time_zone')" class="ma-problem" role="alert">{{
        e.problemAt('time_zone')
      }}</span>
    </label>
    <slot name="after" />
  </section>
</template>
