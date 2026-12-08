// Counts and moments as a person reads them, in their locale. Every Intl
// object is made once per locale and kept.

/** A locale as Intl takes it: `es_MX` and `es-mx` read as `es-MX`; one that
 * does not read at all is English. */
export function normalizeLocale(locale: string | undefined): string {
  try {
    return Intl.getCanonicalLocales(locale?.replaceAll('_', '-') || 'en')[0] ?? 'en'
  } catch {
    return 'en'
  }
}

function cached<T>(make: (locale: string) => T): (locale: string) => T {
  const made = new Map<string, T>()
  return (locale) => {
    let it = made.get(locale)
    if (it === undefined) {
      it = make(locale)
      made.set(locale, it)
    }
    return it
  }
}

const numberFormat = cached((locale) => new Intl.NumberFormat(locale, { maximumFractionDigits: 4 }))
const dateTimeFormat = cached(
  (locale) => new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short', timeZone: 'UTC' }),
)
const confidenceFormat = cached(
  (locale) => new Intl.NumberFormat(locale, { minimumFractionDigits: 2, maximumFractionDigits: 2 }),
)
const amountFormat = cached((locale) => new Intl.NumberFormat(locale, { maximumSignificantDigits: 3 }))
export const pluralRules = cached((locale) => new Intl.PluralRules(locale))

/** 12,345 */
export function count(n: number, locale: string): string {
  return numberFormat(locale).format(n)
}

/** A moment, in UTC: what a log or a backtest says happened when. A host
 * that writes moments in the rule's time zone, or its own way, formats them
 * itself from the answer's RFC 3339. */
export function moment(at: number, locale: string): string {
  return dateTimeFormat(locale).format(at)
}

/** What the AI cost, to three significant digits, in no currency: the host
 * bills in its own. */
export function amount(n: number, locale: string): string {
  return amountFormat(locale).format(n)
}

/** A confidence, from 0 to 1, to two decimals: 0.85. */
export function confidence(n: number, locale: string): string {
  return confidenceFormat(locale).format(n)
}
