// The facts a rule can use, as a catalogue page lists them: each subject,
// its facts and its relations, searched by name and description.

import { computed, toValue, type MaybeRefOrGetter } from 'vue'
import type { Listing } from '../core/contract/types.js'
import { fold } from '../core/rules.js'
import { useSpeech, type Speech } from './i18n.js'

export interface FactCatalogueOptions extends Speech {
  /** What it is searched for: a subject or a fact by name or description. */
  query?: MaybeRefOrGetter<string | undefined>
}

export function useFactCatalogue(
  listing: MaybeRefOrGetter<Listing | null | undefined>,
  options: FactCatalogueOptions = {},
) {
  const { t, locale, names } = useSpeech(options)
  /** The subjects, each with the facts the search keeps: all of a subject
   * whose own name it finds. */
  const subjects = computed(() => {
    const words = fold(toValue(options.query) ?? '')
      .split(/\s+/)
      .filter(Boolean)
    const finds = (...texts: (string | null | undefined)[]) => {
      const text = fold(texts.filter(Boolean).join(' '))
      return words.every((w) => text.includes(w))
    }
    return (toValue(listing)?.subjects ?? []).flatMap((subject) => {
      if (words.length === 0 || finds(subject.name, subject.description, names.value.subject(subject.name)))
        return [subject]
      const facts = subject.facts.filter((f) =>
        finds(f.name, f.description, names.value.fact(subject.name, f.name)),
      )
      const relations = subject.relations.filter((r) => finds(r.name, r.description, r.target))
      return facts.length + relations.length > 0 ? [{ ...subject, facts, relations }] : []
    })
  })
  return { subjects, t, locale, names }
}

export type FactCatalogue = ReturnType<typeof useFactCatalogue>
