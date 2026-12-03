<script setup lang="ts">
// Step 5, limits: how often the rule may act — a cooldown per row, a most
// per hour and per run, the quiet hours of its messages. Whom it runs as is
// the host's to say, in the `runs-as` slot.
import { computed } from 'vue'
import IntervalInput from './IntervalInput.vue'
import type { RuleEditor } from './useRuleEditor.js'

const props = defineProps<{ editor: RuleEditor }>()
const e = props.editor
const guards = computed(() => e.draft.value.guards)
const most = (text: string) => (text.trim() === '' ? null : Number(text))
</script>

<template>
  <section class="ma-step" data-step="limits">
    <h3 class="ma-step-title">{{ e.t('step.limits') }}</h3>
    <div class="ma-field">
      <label>
        <input
          type="checkbox"
          :checked="guards.cooldown != null"
          @change="e.setGuards({ cooldown: ($event.target as HTMLInputElement).checked ? '7d' : null })"
        />
        <span class="ma-label">{{ e.t('guards.cooldown') }}</span>
      </label>
      <IntervalInput
        v-if="guards.cooldown != null"
        :model-value="guards.cooldown"
        :label="e.t('guards.cooldown')"
        :t="e.t"
        @update:model-value="e.setGuards({ cooldown: $event })"
      />
      <span v-if="e.problemAt('guards.cooldown')" class="ma-problem" role="alert">{{
        e.problemAt('guards.cooldown')
      }}</span>
    </div>
    <label class="ma-field">
      <span class="ma-label">{{ e.t('guards.max_per_hour') }}</span>
      <input
        type="number"
        min="1"
        :value="guards.max_per_hour ?? ''"
        @input="e.setGuards({ max_per_hour: most(($event.target as HTMLInputElement).value) })"
      />
      <span v-if="e.problemAt('guards.max_per_hour')" class="ma-problem" role="alert">{{
        e.problemAt('guards.max_per_hour')
      }}</span>
    </label>
    <label class="ma-field">
      <span class="ma-label">{{ e.t('guards.max_per_run') }}</span>
      <input
        type="number"
        min="1"
        :value="guards.max_per_run ?? ''"
        @input="e.setGuards({ max_per_run: most(($event.target as HTMLInputElement).value) })"
      />
      <span v-if="e.problemAt('guards.max_per_run')" class="ma-problem" role="alert">{{
        e.problemAt('guards.max_per_run')
      }}</span>
    </label>
    <div class="ma-field">
      <label>
        <input
          type="checkbox"
          :checked="guards.quiet_hours != null"
          @change="
            e.setGuards({
              quiet_hours: ($event.target as HTMLInputElement).checked
                ? { from: '21:00', to: '08:00' }
                : null,
            })
          "
        />
        <span class="ma-label">{{ e.t('guards.quiet_hours') }}</span>
      </label>
      <template v-if="guards.quiet_hours">
        <input
          type="time"
          :value="guards.quiet_hours.from"
          @change="
            e.setGuards({
              quiet_hours: { ...guards.quiet_hours!, from: ($event.target as HTMLInputElement).value },
            })
          "
        />
        <span>{{ e.t('guards.quiet_hours.to') }}</span>
        <input
          type="time"
          :value="guards.quiet_hours.to"
          @change="
            e.setGuards({
              quiet_hours: { ...guards.quiet_hours!, to: ($event.target as HTMLInputElement).value },
            })
          "
        />
      </template>
      <span v-if="e.problemAt('guards.quiet_hours')" class="ma-problem" role="alert">{{
        e.problemAt('guards.quiet_hours')
      }}</span>
    </div>
    <slot name="runs-as" />
  </section>
</template>
