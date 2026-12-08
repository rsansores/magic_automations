<script setup lang="ts">
// The facts the AI is told: the chosen ones, each a chip a person takes out,
// and a search that adds another — those offered that are not chosen yet,
// matched by what the host calls them or by their path. A combobox, read
// with its keys: the arrows move, Enter adds, Escape closes.
import { computed, useId } from 'vue'
import type { FactOption } from '../core/catalogue.js'
import type { Translate } from '../core/i18n.js'
import { useFactPicker } from './useFactPicker.js'

const props = defineProps<{
  /** The facts chosen, by path, in their order. */
  chosen: string[]
  /** What can be added. */
  offered: FactOption[]
  label: string
  t: Translate
  /** What the host calls the fact at a path. */
  factName: (path: string) => string
  /** What is wrong with it, said. */
  problem?: string | null
}>()
const emit = defineEmits<{ add: [path: string]; remove: [path: string] }>()

const id = useId()
const picker = useFactPicker({
  chosen: () => props.chosen,
  offered: () => props.offered,
  name: (path) => props.factName(path),
  add: (path) => emit('add', path),
})
const { query, open, active, matches } = picker
const reached = computed(() =>
  open.value && matches.value[active.value] ? `${id}-${active.value}` : undefined,
)
</script>

<template>
  <fieldset class="ma-field ma-fact-picker" :data-invalid="problem ? '' : undefined">
    <legend class="ma-label">{{ label }}</legend>
    <ul v-if="chosen.length > 0" class="ma-chips">
      <li v-for="path in chosen" :key="path" class="ma-chip">
        <span class="ma-chip-label">{{ factName(path) }}</span>
        <button
          type="button"
          class="ma-chip-remove"
          :aria-label="t('tell.remove', { name: factName(path) })"
          @click="emit('remove', path)"
        >
          {{ t('tell.remove.mark') }}
        </button>
      </li>
    </ul>
    <p v-else class="ma-empty">{{ t('tell.none') }}</p>
    <div class="ma-fact-search" :data-open="open ? '' : undefined">
      <input
        :value="query"
        type="search"
        role="combobox"
        autocomplete="off"
        aria-autocomplete="list"
        :aria-label="t('tell.add')"
        :aria-expanded="open"
        :aria-controls="`${id}-list`"
        :aria-activedescendant="reached"
        :placeholder="t('tell.add')"
        @focus="picker.show()"
        @input="picker.search(($event.target as HTMLInputElement).value)"
        @blur="picker.close()"
        @keydown.down.prevent="picker.move(1)"
        @keydown.up.prevent="picker.move(-1)"
        @keydown.enter.prevent="picker.enter()"
        @keydown.esc="picker.close()"
      />
      <ul v-show="open" :id="`${id}-list`" role="listbox" class="ma-fact-options" :aria-label="label">
        <li
          v-for="(fact, index) in matches"
          :id="`${id}-${index}`"
          :key="fact.path"
          role="option"
          class="ma-fact-option"
          :aria-selected="index === active"
          :title="fact.description ?? undefined"
          @mousedown.prevent="picker.pick(fact.path)"
        >
          {{ factName(fact.path) }}
        </li>
        <li v-if="matches.length === 0" class="ma-empty" role="presentation">{{ t('tell.no_match') }}</li>
      </ul>
    </div>
    <span v-if="problem" class="ma-problem" role="alert">{{ problem }}</span>
  </fieldset>
</template>
