// What a person types, as a rule holds it, and back: a value of a fact's
// type, a list of them, a moment in the rule's time zone, a length of time
// or a schedule half typed. What does not read is kept as typed, so the
// field shows it and the checks name it; nothing is dropped or rounded.

import type { Literal } from './condition.js'
import type { Schedule } from './contract/types.js'
import { WEEKDAYS, type Unit, type Weekday } from './durations.js'
import { parseMoment } from './time.js'

/** What a person typed for a fact of `type` (`int`, `double`, `string`…):
 * a number for a number that reads — an integer too large for one a
 * bigint — and the text as typed otherwise, which a check refuses for a
 * number. */
export function parseLiteral(raw: string, type: string | null | undefined): Literal {
  if (type !== 'int' && type !== 'double') return raw
  const text = raw.trim()
  if (/^-?\d+$/.test(text)) {
    const n = Number(text)
    return Number.isSafeInteger(n) ? n : BigInt(text)
  }
  return text !== '' && Number.isFinite(Number(text)) ? Number(text) : text
}

/** A list typed with commas, each value read as `parseLiteral` reads it;
 * empty pieces left out. */
export function parseList(raw: string, type: string | null | undefined): Literal[] {
  return raw
    .split(',')
    .filter((piece) => piece.trim() !== '')
    .map((piece) => parseLiteral(piece.trim(), type))
}

/** How a value is written in a field: its text. */
export function literalText(value: Literal | undefined): string {
  return value === undefined ? '' : String(value)
}

/** Minutes ahead of UTC of `zone` at the moment `ms`: a zone name, an ISO
 * 8601 offset (`-06:00`), or UTC; UTC for one that does not read, which
 * the server refuses. */
export function offsetOf(ms: number, zone: string): number {
  const fixed = /^([+-])(\d{2}):?(\d{2})$/.exec(zone)
  if (fixed) return (fixed[1] === '-' ? -1 : 1) * (Number(fixed[2]) * 60 + Number(fixed[3]))
  if (zone === 'Z' || zone === 'UTC') return 0
  try {
    const parts = new Intl.DateTimeFormat('en-US', {
      timeZone: zone,
      hourCycle: 'h23',
      year: 'numeric',
      month: 'numeric',
      day: 'numeric',
      hour: 'numeric',
      minute: 'numeric',
      second: 'numeric',
    }).formatToParts(ms)
    const part = (type: string) => Number(parts.find((p) => p.type === type)?.value)
    const wall = Date.UTC(
      part('year'),
      part('month') - 1,
      part('day'),
      part('hour'),
      part('minute'),
      part('second'),
    )
    return Math.round((wall - (ms - (ms % 1000))) / 60_000)
  } catch {
    return 0
  }
}

const pad = (n: number, width = 2) => String(Math.abs(n)).padStart(width, '0')

/** A wall time a date-time field gives (`2026-12-01T09:00`), in `zone`, as
 * an RFC 3339 moment with that zone's offset then; null for no wall time. */
export function momentFromInput(local: string, zone: string): string | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})/.exec(local)
  if (!match) return null
  const [year, month, day, hour, minute] = match.slice(1).map(Number) as [
    number,
    number,
    number,
    number,
    number,
  ]
  const wall = Date.UTC(year, month - 1, day, hour, minute)
  // The offset at the moment the wall time is, found from a first guess.
  const offset = offsetOf(wall - offsetOf(wall, zone) * 60_000, zone)
  const sign = offset < 0 ? '-' : '+'
  return `${match[0]}:00${sign}${pad(Math.trunc(offset / 60))}:${pad(offset % 60)}`
}

/** An RFC 3339 moment as the wall time of `zone` a date-time field shows;
 * empty for no moment. */
export function momentToInput(moment: string | undefined, zone: string): string {
  const ms = moment === undefined ? null : parseMoment(moment)
  if (ms == null || !Number.isFinite(ms)) return ''
  return new Date(ms + offsetOf(ms, zone) * 60_000).toISOString().slice(0, 16)
}

/** A length of time as typed, read for its field: its number (NaN when
 * there is none) and its unit, whether or not it is one the crate takes. */
export function readLength(text: string | null | undefined): { n: number; unit: Unit } {
  const match = /^(-?[0-9.]*)([smhd])$/.exec(text ?? '')
  return match
    ? { n: match[1] === '' ? Number.NaN : Number(match[1]), unit: match[2] as Unit }
    : { n: Number.NaN, unit: 'd' }
}

/** A length of time from its field: as typed, the number left out when
 * there is none, so the unit stays. */
export function lengthText(n: number, unit: Unit): string {
  return Number.isFinite(n) ? `${n}${unit}` : unit
}

/** A schedule as typed, read for its fields: which kind it is, and what it
 * holds, whether or not it is one the crate takes. */
export function readWhen(
  schedule: Schedule,
): { kind: 'every'; n: number; unit: Unit } | { kind: 'daily'; days: Weekday[]; times: string[] } {
  const [word, ...rest] = schedule.trim().split(/\s+/)
  if (word === 'every') return { kind: 'every', ...readLength(rest.join('')) }
  const named = rest.filter((w): w is Weekday => (WEEKDAYS as readonly string[]).includes(w))
  return {
    kind: 'daily',
    days: named.length === 0 ? [...WEEKDAYS] : WEEKDAYS.filter((d) => named.includes(d)),
    times: rest.filter((w) => !named.includes(w as Weekday)),
  }
}

/** Whether a number field showing `text` already shows `value`, so it is
 * left as typed: `1.0` while typing `1.05` shows 1, and `''` or `-` show
 * no number. */
export function showsNumber(text: string, value: unknown): boolean {
  if (value === undefined || value === null || (typeof value === 'number' && Number.isNaN(value)))
    return text.trim() === '' || !Number.isFinite(Number(text))
  if (typeof value === 'bigint') return text.trim() === String(value)
  return text.trim() !== '' && Number(text) === value
}

/** The number a field's text says; NaN for none. */
export function numberOf(text: string): number {
  return text.trim() === '' ? Number.NaN : Number(text)
}
