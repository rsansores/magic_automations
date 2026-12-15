import { describe, expect, it } from 'vitest'
import {
  parseInterval,
  parseSchedule,
  parseTimeOfDay,
  scheduleOf,
  timeOfDayOf,
  intervalOf,
  WEEKDAYS,
} from './durations.js'

describe('lengths of time and schedules', () => {
  it('read an interval as the crate does: 1 second to 10 years', () => {
    expect(parseInterval('7d')).toEqual({ n: 7, unit: 'd' })
    expect(parseInterval('90s')).toEqual({ n: 90, unit: 's' })
    for (const refused of ['', '0s', '7', 'd', '1.5h', '7 d', '3651d', '-1d'])
      expect(parseInterval(refused), refused).toBeNull()
    expect(intervalOf({ n: 3, unit: 'h' })).toBe('3h')
  })

  it('read a time of day to the minute', () => {
    expect(parseTimeOfDay('09:30')).toBe(570)
    for (const refused of ['9:30', '24:00', '12:60', '0930']) expect(parseTimeOfDay(refused)).toBeNull()
    expect(timeOfDayOf(570)).toBe('09:30')
  })

  it('read a schedule as the crate does, and write it with its times in order', () => {
    expect(parseSchedule('every 15m')).toEqual({ kind: 'every', every: { n: 15, unit: 'm' } })
    expect(parseSchedule('daily 18:30 09:00')).toEqual({
      kind: 'daily',
      days: ['mon', 'tue', 'wed', 'thu', 'fri', 'sat', 'sun'],
      times: ['18:30', '09:00'],
    })
    for (const refused of [
      '',
      'every',
      'every 30s',
      'every 1h 2h',
      'daily',
      'daily 9:00',
      'daily 09:00 09:00',
      'hourly',
      'daily mon',
      'daily mon mon 09:00',
      'daily 09:00 mon',
      'daily monday 09:00',
    ])
      expect(parseSchedule(refused), refused).toBeNull()
    expect(scheduleOf({ kind: 'daily', days: [...WEEKDAYS], times: ['18:30', '09:00'] })).toBe(
      'daily 09:00 18:30',
    )
    expect(scheduleOf({ kind: 'every', every: { n: 1, unit: 'h' } })).toBe('every 1h')
  })

  it('read the days of the week a daily schedule names, and write them Monday first', () => {
    expect(parseSchedule('daily fri mon 09:00')).toEqual({
      kind: 'daily',
      days: ['mon', 'fri'],
      times: ['09:00'],
    })
    expect(scheduleOf(parseSchedule('daily fri mon 09:00')!)).toBe('daily mon fri 09:00')
    expect(scheduleOf(parseSchedule('daily mon tue wed thu fri sat sun 09:00')!)).toBe('daily 09:00')
  })
})
