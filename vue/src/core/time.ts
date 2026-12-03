// The crate writes every moment as RFC 3339 in UTC, and the moments a
// `timestamp` cannot hold as `infinity` and `-infinity`.

/** Milliseconds since the epoch of an RFC 3339 moment; ±Infinity for
 * `infinity` and `-infinity`; null for what is no moment. */
export function parseMoment(text: string | null | undefined): number | null {
  if (text == null) return null
  if (text === 'infinity') return Infinity
  if (text === '-infinity') return -Infinity
  if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2}(\.\d+)?)?(Z|[+-]\d{2}:\d{2})$/.test(text)) return null
  const ms = Date.parse(text)
  return Number.isNaN(ms) ? null : ms
}
