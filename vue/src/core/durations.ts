// A rule's lengths of time and schedules, as the crate writes them: an
// interval is a whole number and a unit (`90s`, `15m`, `24h`, `7d`), a
// schedule `every <interval>` or `daily`, its days of the week when not all
// of them, and times of day (`daily 09:00 18:30`, `daily mon wed fri
// 09:00`), a time of day `HH:MM`. Each is checked here as the crate checks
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

/** A day of the week, as a schedule writes it. */
export type Weekday = 'mon' | 'tue' | 'wed' | 'thu' | 'fri' | 'sat' | 'sun'

/** Monday to Sunday. */
export const WEEKDAYS: readonly Weekday[] = ['mon', 'tue', 'wed', 'thu', 'fri', 'sat', 'sun']

const isWeekday = (word: string): word is Weekday => (WEEKDAYS as readonly string[]).includes(word)

/** The words of a daily schedule after `daily`, split as the crate reads
 * them: the days of the week they start with, and the rest. */
export function splitDays(words: string[]): { named: Weekday[]; rest: string[] } {
  const first = words.findIndex((w) => !isWeekday(w))
  const named = (first === -1 ? words : words.slice(0, first)) as Weekday[]
  return { named, rest: words.slice(named.length) }
}

/** A schedule, read: a daily one's days Monday first, every one of them
 * when it names none. */
export type When = { kind: 'every'; every: Length } | { kind: 'daily'; days: Weekday[]; times: TimeOfDay[] }

/** The most times of day a daily schedule has. */
export const MOST_TIMES = 48

/** `daily mon fri 09:00 18:30` read; null for what is no schedule: `every`
 * an interval of one minute at least, or `daily`, distinct days of the week
 * if not all, and 1 to 48 distinct times. */
export function parseSchedule(text: string): When | null {
  const [word, ...rest] = text.trim().split(/\s+/)
  if (word === 'every' && rest.length === 1) {
    const every = parseInterval(rest[0]!)
    return every && secondsOf(every) >= 60 ? { kind: 'every', every } : null
  }
  if (word === 'daily') {
    const { named, rest: times } = splitDays(rest)
    if (new Set(named).size !== named.length) return null
    if (times.length === 0 || times.length > MOST_TIMES) return null
    if (times.some((t) => parseTimeOfDay(t) == null)) return null
    if (new Set(times).size !== times.length) return null
    const days = named.length === 0 ? [...WEEKDAYS] : WEEKDAYS.filter((d) => named.includes(d))
    return { kind: 'daily', days, times }
  }
  return null
}

/** The schedule as the crate stores it; a daily one's days Monday first,
 * none when it runs on all, and its times in order. */
export function scheduleOf(when: When): Schedule {
  if (when.kind === 'every') return `every ${intervalOf(when.every)}`
  const times = [...when.times].sort((a, b) => (parseTimeOfDay(a) ?? 0) - (parseTimeOfDay(b) ?? 0))
  const days = WEEKDAYS.filter((d) => when.days.includes(d))
  return ['daily', ...(days.length === WEEKDAYS.length ? [] : days), ...times].join(' ')
}
