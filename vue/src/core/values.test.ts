import { describe, expect, it } from 'vitest'
import {
  lengthText,
  literalText,
  momentFromInput,
  momentToInput,
  offsetOf,
  parseList,
  parseLiteral,
  readLength,
  numberOf,
  readWhen,
  showsNumber,
} from './values.js'
import { WEEKDAYS } from './durations.js'

describe('what a person types', () => {
  it('reads as a value of the fact’s type, and is kept as typed when it does not', () => {
    expect(parseLiteral('12', 'int')).toBe(12)
    expect(parseLiteral(' -3 ', 'int')).toBe(-3)
    expect(parseLiteral('9007199254740993', 'int')).toBe(9007199254740993n)
    expect(parseLiteral('1.5', 'int')).toBe(1.5)
    expect(parseLiteral('1.5', 'double')).toBe(1.5)
    expect(parseLiteral('a', 'double')).toBe('a')
    expect(parseLiteral('', 'int')).toBe('')
    expect(parseLiteral(' North ', 'string')).toBe(' North ')
    expect(parseList('1, x, ,3', 'int')).toEqual([1, 'x', 3])
    expect(literalText(9007199254740993n)).toBe('9007199254740993')
    expect(literalText(undefined)).toBe('')
  })

  it('leaves a number field as typed while it shows the value', () => {
    expect(showsNumber('1.0', 1)).toBe(true)
    expect(showsNumber('1.05', 1.05)).toBe(true)
    expect(showsNumber('0.0', 0)).toBe(true)
    expect(showsNumber('', Number.NaN)).toBe(true)
    expect(showsNumber('-', undefined)).toBe(true)
    expect(showsNumber('9007199254740993', 9007199254740993n)).toBe(true)
    expect(showsNumber('1', 2)).toBe(false)
    expect(showsNumber('', 3)).toBe(false)
    expect(showsNumber('4', undefined)).toBe(false)
    expect(numberOf(' ')).toBeNaN()
    expect(numberOf('0.05')).toBe(0.05)
  })

  it('reads a wall time in the rule’s time zone, and shows a moment in it', () => {
    expect(momentFromInput('2026-12-01T09:00', 'America/Mexico_City')).toBe('2026-12-01T09:00:00-06:00')
    expect(momentFromInput('2026-12-01T09:00', 'UTC')).toBe('2026-12-01T09:00:00+00:00')
    expect(momentFromInput('2026-07-01T09:00', 'Europe/Madrid')).toBe('2026-07-01T09:00:00+02:00')
    expect(momentFromInput('2026-12-01T09:00', '+05:30')).toBe('2026-12-01T09:00:00+05:30')
    expect(momentFromInput('', 'UTC')).toBeNull()
    expect(momentToInput('2026-12-01T00:00:00+06:00', 'UTC')).toBe('2026-11-30T18:00')
    expect(momentToInput('2026-12-01T15:00:00Z', 'America/Mexico_City')).toBe('2026-12-01T09:00')
    expect(momentToInput('nope', 'UTC')).toBe('')
    expect(offsetOf(Date.UTC(2026, 11, 1), 'Nowhere/Else')).toBe(0)
  })

  it('reads a length of time and a schedule as typed, its unit kept', () => {
    expect(readLength('15m')).toEqual({ n: 15, unit: 'm' })
    expect(readLength('m')).toEqual({ n: Number.NaN, unit: 'm' })
    expect(readLength('0h')).toEqual({ n: 0, unit: 'h' })
    expect(readLength('x')).toEqual({ n: Number.NaN, unit: 'd' })
    // A number the crate refuses keeps its unit and its text: the check names it.
    expect(readLength('-5h')).toEqual({ n: -5, unit: 'h' })
    expect(readLength('-h')).toEqual({ n: Number.NaN, unit: 'h' })
    expect(readWhen('every -5h')).toEqual({ kind: 'every', n: -5, unit: 'h' })
    expect(lengthText(Number.NaN, 'm')).toBe('m')
    expect(lengthText(3, 'd')).toBe('3d')
    expect(readWhen('every 0m')).toEqual({ kind: 'every', n: 0, unit: 'm' })
    expect(readWhen('daily 9:00 18:30')).toEqual({
      kind: 'daily',
      days: ['mon', 'tue', 'wed', 'thu', 'fri', 'sat', 'sun'],
      times: ['9:00', '18:30'],
    })
    expect(readWhen('daily fri mon 9:00')).toEqual({ kind: 'daily', days: ['mon', 'fri'], times: ['9:00'] })
    expect(readWhen('daily 09:00 mon')).toEqual({
      kind: 'daily',
      days: [...WEEKDAYS],
      times: ['09:00', 'mon'],
    })
  })
})
