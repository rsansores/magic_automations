<script setup lang="ts">
// Step 1, when: what the rule is about, and what sets it off — an event of
// the catalogue's, a schedule that fires when the condition becomes true of
// a row, or only when asked.
import { computed, useId } from 'vue'
import type { ListedSubject } from '../core/contract/types.js'
import { UNITS, type Unit } from '../core/durations.js'
import type { Names } from '../core/names.js'
import type { TriggerKind } from '../core/rule.js'
import { numberOf } from '../core/values.js'
import ProblemList from './ProblemList.vue'
import type { RuleEditor } from './useRuleEditor.js'
import NumberInput from './NumberInput.vue'

const props = defineProps<{ editor: RuleEditor }>()
defineSlots<{
  subject?: (props: {
    value: string
    subjects: ListedSubject[]
    names: Names
    update: (subject: string) => void
    problem: string | null
    editor: RuleEditor
  }) => unknown
  'time-zone'?: (props: {
    value: string
    update: (timeZone: string) => void
    problem: string | null
    editor: RuleEditor
  }) => unknown
  after?: () => unknown
}>()
const e = props.editor
const t = e.t
const kinds: TriggerKind[] = ['event', 'sweep', 'manual']
const group = useId()
/** The parts drawn beside their field; the rest of the step's are listed. */
const SHOWN = ['subject', 'trigger.types', 'trigger.key', 'trigger.key.body', 'trigger.schedule', 'time_zone']

const trigger = computed(() => e.trigger.value)
const types = computed(() => (trigger.value.on === 'event' ? trigger.value.types : []))
const keyBody = computed(() =>
  trigger.value.on === 'event' && typeof trigger.value.key === 'object' ? trigger.value.key.body : null,
)
const when = computed(() => e.schedule.value ?? { kind: 'daily' as const, times: [] })
</script>

<template>
  <section class="ma-step" data-step="when">
    <h3 class="ma-step-title">{{ t('step.when') }}</h3>
    <div class="ma-field" :data-invalid="e.problemAt('subject') ? '' : undefined">
      <span class="ma-label">{{ t('trigger.subject') }}</span>
      <slot
        name="subject"
        :value="e.draft.value.subject"
        :subjects="e.subjects.value"
        :names="e.names.value"
        :update="e.setSubject"
        :problem="e.problemAt('subject')"
        :editor="e"
      >
        <select
          :aria-label="t('trigger.subject')"
          :value="e.draft.value.subject"
          @change="e.setSubject(($event.target as HTMLSelectElement).value)"
        >
          <option v-if="!e.subject.value" :value="e.draft.value.subject">{{ e.draft.value.subject }}</option>
          <option v-for="s in e.subjects.value" :key="s.name" :value="s.name">
            {{ e.names.value.subject(s.name) }}
          </option>
        </select>
      </slot>
      <span v-if="e.problemAt('subject')" class="ma-problem" role="alert">{{ e.problemAt('subject') }}</span>
    </div>
    <fieldset class="ma-choices">
      <label v-for="kind in kinds" :key="kind">
        <input
          type="radio"
          :name="`${group}-trigger`"
          :checked="trigger.on === kind"
          :disabled="kind === 'event' && !e.canListen.value && trigger.on !== 'event'"
          @change="e.setTrigger(kind)"
        />
        {{ t(`trigger.${kind}`) }}
      </label>
    </fieldset>

    <template v-if="trigger.on === 'event'">
      <fieldset class="ma-field" :data-invalid="e.problemAt('trigger.types') ? '' : undefined">
        <legend class="ma-label">{{ t('trigger.events') }}</legend>
        <label v-for="event in e.events.value" :key="event.type">
          <input
            type="checkbox"
            :checked="types.includes(event.type)"
            @change="e.toggleEvent(event.type, ($event.target as HTMLInputElement).checked)"
          />
          {{ e.names.value.event(event.type) }}
        </label>
        <label v-for="type in types.filter((x) => !e.events.value.some((ev) => ev.type === x))" :key="type">
          <input type="checkbox" checked @change="e.toggleEvent(type, false)" />
          {{ type }}
        </label>
        <span v-if="e.problemAt('trigger.types')" class="ma-problem" role="alert">
          {{ e.problemAt('trigger.types') }}
        </span>
      </fieldset>
      <fieldset class="ma-field" :data-invalid="e.problemAt('trigger.key') ? '' : undefined">
        <legend class="ma-label">{{ t('trigger.key') }}</legend>
        <label>
          <input
            type="radio"
            :name="`${group}-key`"
            :checked="keyBody === null"
            @change="e.setKeyKind('subject')"
          />
          {{ t('trigger.key.subject') }}
        </label>
        <label>
          <input
            type="radio"
            :name="`${group}-key`"
            :checked="keyBody !== null"
            @change="e.setKeyKind('body')"
          />
          {{ t('trigger.key.body') }}
        </label>
        <input
          v-if="keyBody !== null"
          type="text"
          :aria-label="t('trigger.key.body')"
          :data-invalid="e.problemAt('trigger.key.body') ? '' : undefined"
          :value="keyBody"
          @input="e.setEventKey({ body: ($event.target as HTMLInputElement).value })"
        />
        <span v-if="e.problemAt('trigger.key.body')" class="ma-problem" role="alert">
          {{ e.problemAt('trigger.key.body') }}
        </span>
        <span v-if="e.problemAt('trigger.key')" class="ma-problem" role="alert">{{
          e.problemAt('trigger.key')
        }}</span>
      </fieldset>
    </template>

    <template v-else-if="trigger.on === 'sweep'">
      <fieldset class="ma-choices">
        <label>
          <input
            type="radio"
            :name="`${group}-schedule`"
            :checked="when.kind === 'daily'"
            @change="e.setScheduleKind('daily')"
          />
          {{ t('trigger.schedule.daily') }}
        </label>
        <label>
          <input
            type="radio"
            :name="`${group}-schedule`"
            :checked="when.kind === 'every'"
            @change="e.setScheduleKind('every')"
          />
          {{ t('trigger.schedule.every') }}
        </label>
      </fieldset>
      <input
        v-if="when.kind === 'daily'"
        type="text"
        :aria-label="t('trigger.schedule.daily')"
        :value="when.times.join(' ')"
        @change="e.setDailyTimes(($event.target as HTMLInputElement).value)"
      />
      <span v-else class="ma-interval">
        <NumberInput
          min="1"
          :aria-label="t('trigger.schedule.every')"
          :model-value="when.n"
          @update:model-value="e.setEvery(numberOf($event), when.unit)"
        />
        <select
          :value="when.unit"
          @change="e.setEvery(when.n, ($event.target as HTMLSelectElement).value as Unit)"
        >
          <option v-for="unit in UNITS.filter((u) => u !== 's')" :key="unit" :value="unit">
            {{ t(`unit.${unit}`) }}
          </option>
        </select>
      </span>
      <span v-if="e.problemAt('trigger.schedule')" class="ma-problem" role="alert">
        {{ e.problemAt('trigger.schedule') }}
      </span>
      <p class="ma-hint">{{ t('trigger.sweep.detail') }}</p>
    </template>

    <div class="ma-field" :data-invalid="e.problemAt('time_zone') ? '' : undefined">
      <span class="ma-label">{{ t('trigger.time_zone') }}</span>
      <slot
        name="time-zone"
        :value="e.draft.value.time_zone"
        :update="e.setTimeZone"
        :problem="e.problemAt('time_zone')"
        :editor="e"
      >
        <input
          type="text"
          :aria-label="t('trigger.time_zone')"
          :value="e.draft.value.time_zone"
          @change="e.setTimeZone(($event.target as HTMLInputElement).value)"
        />
      </slot>
      <span v-if="e.problemAt('time_zone')" class="ma-problem" role="alert">{{
        e.problemAt('time_zone')
      }}</span>
    </div>
    <ProblemList :problems="e.problemsLeft('when', SHOWN)" />
    <slot name="after" />
  </section>
</template>
