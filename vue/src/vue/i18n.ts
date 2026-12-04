// The package's words in Vue. When the host app uses vue-i18n, they follow
// its locale with no wiring: the global `$i18n.locale` is read, so vue-i18n
// is not a dependency. A host can pin a `locale`, reword any message
// through `messages`, and call its things by its own names through `names`.

import { computed, getCurrentInstance, toValue, type MaybeRefOrGetter } from 'vue'
import type { Catalogue } from '../core/catalogue.js'
import { normalizeLocale } from '../core/format.js'
import { translator, type Messages, type Translate } from '../core/i18n.js'
import { namesOf, type Names } from '../core/names.js'
import type { Say } from '../core/sentence.js'

/** How a host says things: its locale, its words, its names. */
export interface Speech {
  locale?: MaybeRefOrGetter<string | undefined>
  messages?: MaybeRefOrGetter<Messages | undefined>
  names?: MaybeRefOrGetter<Partial<Names> | undefined>
}

export function useSpeech(speech: Speech, catalogue?: MaybeRefOrGetter<Catalogue | undefined>) {
  const instance = getCurrentInstance()
  // vue-i18n (any mode) exposes the global composer as `$i18n`, with a
  // `locale` that is a ref or a string.
  const hostI18n = instance?.appContext.config.globalProperties.$i18n as { locale?: unknown } | undefined
  const hostLocale = () => {
    const l = hostI18n?.locale as { value?: unknown } | string | undefined
    return typeof l === 'string' ? l : typeof l?.value === 'string' ? l.value : undefined
  }
  const locale = computed(() => normalizeLocale(toValue(speech.locale) ?? hostLocale()))
  const translate = computed(() => translator(locale.value, toValue(speech.messages)))
  const t: Translate = (key, params) => translate.value(key, params)
  const names = computed(() => namesOf(toValue(catalogue), toValue(speech.names) ?? {}))
  /** What the sentence functions of the core take. */
  const say = computed<Say>(() => ({
    t,
    locale: locale.value,
    names: names.value,
    listing: toValue(catalogue)?.facts,
  }))
  return { t, locale, names, say }
}
