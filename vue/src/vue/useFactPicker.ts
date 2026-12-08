// A search that adds a fact to those chosen: what it offers — those not
// chosen yet that match what is typed — which of them the keys have
// reached, and adding it. `FactPicker` only binds it.

import { computed, ref, toValue, type MaybeRefOrGetter } from 'vue'
import { searchFacts, type FactOption } from '../core/catalogue.js'

export interface FactPickerOptions {
  /** The facts chosen, by path. */
  chosen: MaybeRefOrGetter<string[]>
  /** What can be added. */
  offered: MaybeRefOrGetter<FactOption[]>
  /** What the host calls the fact at a path: what is typed matches it. */
  name: (path: string) => string
  /** Adds the fact at `path`. */
  add: (path: string) => void
}

export function useFactPicker(options: FactPickerOptions) {
  const query = ref('')
  const open = ref(false)
  /** The match the keys have reached, by its place. */
  const active = ref(0)
  /** What is offered that is not chosen and matches what is typed. */
  const matches = computed(() =>
    searchFacts(
      toValue(options.offered).filter((f) => !toValue(options.chosen).includes(f.path)),
      query.value,
      options.name,
    ),
  )
  const show = () => {
    open.value = true
    active.value = 0
  }
  /** Types `text`: the matches shown, the first reached. */
  const search = (text: string) => {
    query.value = text
    show()
  }
  /** Adds `path`, and starts the search over. */
  const pick = (path: string) => {
    options.add(path)
    query.value = ''
    active.value = 0
  }
  /** The next match (`1`) or the one before (`-1`), around the ends; the
   * matches shown, when they were not. */
  const move = (by: number) => {
    if (!open.value) return show()
    const n = matches.value.length
    if (n > 0) active.value = (active.value + by + n) % n
  }
  /** Adds the match reached, if the matches are shown. */
  const enter = () => {
    const fact = open.value ? matches.value[active.value] : undefined
    if (fact) pick(fact.path)
  }
  const close = () => (open.value = false)
  return { query, open, active, matches, show, search, pick, move, enter, close }
}
