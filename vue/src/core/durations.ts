// A rule's lengths of time and schedules, as the crate writes them: an
// interval is a whole number and a unit (`90s`, `15m`, `24h`, `7d`), a
// schedule `every <interval>` or `daily` and times of day (`daily 09:00
// 18:30`), a time of day `HH:MM`. Each is checked here as the crate checks
// it, so an editor refuses what the server would.

import type { Interval, Schedule, TimeOfDay } from './contract/types.js'

export type Unit = 's' | 'm' | 'h' | 'd'

export const UNITS: readonly Unit[] = ['s', 'm', 'h', 'd']

/** An interval, read. */
export interface Length {
  n: number
  unit: Unit
}

const SECONDS: Record<Unit, number> = { s: 1, m: 60, h: 3_600, d: 86_400 }
const LONGEST = 10 * 365 * 86_400

/** Its length in seconds. */
export function secondsOf(length: Length): number {
  return length.n * SECONDS[length.unit]
}

/** `7d` read; null for what is no interval: a whole number and a unit, from
 * 1 second to 10 years. */
export function parseInterval(text: string): Length | null {
  const match = /^(\d+)([smhd])$/.exec(text)
  if (!match) return null
  const length = { n: Number(match[1]), unit: match[2] as Unit }
  const seconds = secondsOf(length)
  return seconds >= 1 && seconds <= LONGEST ? length : null
}

/** `7d`. */
export function intervalOf(length: Length): Interval {
  return `${length.n}${length.unit}`
}

/** `09:00` read as minutes since midnight; null for what is no time of
 * day. */
export function parseTimeOfDay(text: string): number | null {
  const match = /^(\d{2}):(\d{2})$/.exec(text)
  if (!match) return null
  const [hour, minute] = [Number(match[1]), Number(match[2])]
  return hour < 24 && minute < 60 ? hour * 60 + minute : null
}

/** Minutes since midnight as `09:00`. */
export function timeOfDayOf(minutes: number): TimeOfDay {
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${pad(Math.floor(minutes / 60))}:${pad(minutes % 60)}`
}

/** A schedule, read. */
export type When = { kind: 'every'; every: Length } | { kind: 'daily'; times: TimeOfDay[] }

/** The most times of day a daily schedule has. */
export const MOST_TIMES = 48

/** `daily 09:00 18:30` read; null for what is no schedule: `every` an
 * interval of one minute at least, or `daily` and 1 to 48 distinct times. */
export function parseSchedule(text: string): When | null {
  const [word, ...rest] = text.trim().split(/\s+/)
  if (word === 'every' && rest.length === 1) {
    const every = parseInterval(rest[0]!)
    return every && secondsOf(every) >= 60 ? { kind: 'every', every } : null
  }
  if (word === 'daily') {
    if (rest.length === 0 || rest.length > MOST_TIMES) return null
    if (rest.some((t) => parseTimeOfDay(t) == null)) return null
    if (new Set(rest).size !== rest.length) return null
    return { kind: 'daily', times: rest }
  }
  return null
}

/** The schedule as the crate stores it; a daily one's times in order. */
export function scheduleOf(when: When): Schedule {
  if (when.kind === 'every') return `every ${intervalOf(when.every)}`
  const times = [...when.times].sort((a, b) => (parseTimeOfDay(a) ?? 0) - (parseTimeOfDay(b) ?? 0))
  return ['daily', ...times].join(' ')
}
