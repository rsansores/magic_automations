import { describe, expect, it } from 'vitest'
import listing from './contract/fixtures/listing.js'
import ownedListing from './contract/fixtures/owned_listing.js'
import conditions from './contract/fixtures/conditions.js'
import rules from './contract/fixtures/rules.js'
import { factAt } from './catalogue.js'
import {
  operatorsOf,
  readCondition,
  readConditionGroup,
  writeCondition,
  writeClause,
  type Clause,
} from './condition.js'

const typeOf = (path: string) => factAt(listing, 'customers', path)?.valueType

describe('a condition', () => {
  it('reads as the clauses it joins with &&, and writes back as it was', () => {
    for (const rule of rules) {
      const condition = rule.definition.condition
      if (condition == null) continue
      const clauses = readCondition(condition)
      expect(clauses, condition).not.toBeNull()
      expect(writeCondition(clauses!, (p) => factAt(listing, rule.definition.subject, p)?.valueType)).toBe(
        condition,
      )
    }
  })

  it('reads every form the crate checks and takes, and writes it back as it was', () => {
    for (const { subject, condition } of conditions) {
      const clauses = readCondition(condition)
      expect(clauses, condition).not.toBeNull()
      expect(writeCondition(clauses!, (p) => factAt(listing, subject, p)?.valueType)).toBe(condition)
    }
  })

  it('reads the clauses an editor builds', () => {
    expect(
      readCondition(
        'vip == true && district.name in ["North", "Centre"] && orders_30d > 0 && !(name in ["x"]) && ' +
          'birthday < now - duration("72h") && birthday >= now - duration("90m") && ' +
          "name.startsWith(\"A\") && name.contains('b\\'c') && name != null && initials == null && !vip && vip",
      ),
    ).toEqual([
      { fact: 'vip', op: 'is_true' },
      { fact: 'district.name', op: 'in', values: ['North', 'Centre'] },
      { fact: 'orders_30d', op: 'gt', value: 0 },
      { fact: 'name', op: 'not_in', values: ['x'] },
      { fact: 'birthday', op: 'older_than', value: '3d' },
      { fact: 'birthday', op: 'within_last', value: '90m' },
      { fact: 'name', op: 'starts_with', value: 'A' },
      { fact: 'name', op: 'contains', value: "b'c" },
      { fact: 'name', op: 'is_not_null' },
      { fact: 'initials', op: 'is_null' },
      { fact: 'vip', op: 'is_false' },
      { fact: 'vip', op: 'is_true' },
    ])
    expect(readCondition('(total >= -12.5)')).toEqual([{ fact: 'total', op: 'ge', value: -12.5 }])
    expect(readCondition('placed_at > timestamp("2026-12-01T00:00:00Z")')).toEqual([
      { fact: 'placed_at', op: 'after', value: '2026-12-01T00:00:00Z' },
    ])
    expect(readCondition('')).toEqual([])
    expect(readCondition(null)).toEqual([])
  })

  it('reads and writes OR condition groups and keeps mixed && / || as raw text', () => {
    const group = readConditionGroup('vip == true || orders_30d > 2')
    expect(group).toEqual({
      match: 'any',
      clauses: [
        { fact: 'vip', op: 'is_true' },
        { fact: 'orders_30d', op: 'gt', value: 2 },
      ],
    })
    expect(writeCondition(group!.clauses, typeOf, group!.match)).toBe('vip == true || orders_30d > 2')
    expect(readConditionGroup('vip == true && orders_30d > 2')).toEqual({
      match: 'all',
      clauses: [
        { fact: 'vip', op: 'is_true' },
        { fact: 'orders_30d', op: 'gt', value: 2 },
      ],
    })
    expect(readConditionGroup('')).toEqual({ match: 'all', clauses: [] })
    expect(readConditionGroup(null)).toEqual({ match: 'all', clauses: [] })
    // Mixed && and || stays raw so precedence is never altered.
    expect(readConditionGroup('vip == true && orders_30d > 2 || name == "Ann"')).toBeNull()
    expect(readConditionGroup('(vip == true || name == "Ann") && orders_30d > 2')).toBeNull()
  })

  it('keeps as text what is more than clauses joined by &&', () => {
    for (const cel of [
      'vip || orders_30d > 0',
      'size(name) > 3',
      'orders_30d + 1 > 3',
      'orders_30d > district_id',
      'name == "a" &&',
      'birthday < now - duration("1h30m")',
      'name.matches("a")',
      // Clauses that writing would leave out: no value in the list, a number
      // no double holds.
      'orders_30d in []',
      'vip == true && !(orders_30d in [])',
      'orders_30d < 1e400',
      '"a" == name',
      'name == "unterminated',
    ])
      expect(readCondition(cel), cel).toBeNull()
  })

  it('writes each literal for the fact’s type: a double with its point', () => {
    const clauses: Clause[] = [
      { fact: 'orders_30d', op: 'ge', value: 2 },
      { fact: 'district.name', op: 'eq', value: 'O"Neil' },
      { fact: 'birthday', op: 'older_than', value: '2d' },
      { fact: 'vip', op: 'is_false' },
    ]
    expect(writeCondition(clauses, typeOf)).toBe(
      'orders_30d >= 2 && district.name == "O\\"Neil" && birthday < now - duration("48h") && vip == false',
    )
    expect(writeClause({ fact: 'total', op: 'gt', value: 1000 }, () => 'double')).toBe('total > 1000.0')
    expect(writeClause({ fact: 'total', op: 'gt', value: 0.5 }, () => 'double')).toBe('total > 0.5')
  })

  it('keeps an integer too large for a number as it is', () => {
    const clauses = readCondition('id == 9007199254740993 && id != -9007199254740995')!
    expect(clauses).toEqual([
      { fact: 'id', op: 'eq', value: 9007199254740993n },
      { fact: 'id', op: 'ne', value: -9007199254740995n },
    ])
    expect(writeCondition(clauses, () => 'int')).toBe('id == 9007199254740993 && id != -9007199254740995')
  })

  it('leaves out a clause whose value is not of its fact’s type', () => {
    expect(writeCondition([{ fact: 'orders_30d', op: 'in', values: [Number.NaN, 2] }], typeOf)).toBeNull()
    expect(writeCondition([{ fact: 'orders_30d', op: 'gt', value: 'x' }], typeOf)).toBeNull()
    expect(writeCondition([{ fact: 'name', op: 'eq', value: 2 }], typeOf)).toBeNull()
    expect(writeCondition([{ fact: 'orders_30d', op: 'gt', value: 1.5 }], typeOf)).toBe('orders_30d > 1.5')
  })

  it('leaves out a clause that lacks its value, and is none with no clause', () => {
    expect(
      writeCondition([
        { fact: 'name', op: 'eq' },
        { fact: 'name', op: 'in', values: [] },
        { fact: 'birthday', op: 'older_than', value: '3x' },
        { fact: 'vip', op: 'is_true' },
      ]),
    ).toBe('vip == true')
    expect(writeCondition([])).toBeNull()
  })

  it('offers the operators a fact’s type takes', () => {
    const of = (path: string, subject = 'customers') => operatorsOf(factAt(listing, subject, path)!)
    expect(of('vip')).toEqual(['is_true', 'is_false'])
    expect(of('orders_30d')).toEqual(['eq', 'ne', 'gt', 'ge', 'lt', 'le', 'is_null', 'is_not_null'])
    expect(of('status', 'orders')).toEqual(['eq', 'ne', 'in', 'not_in'])
    expect(of('name')).toContain('starts_with')
    expect(of('birthday')).toEqual(['older_than', 'within_last', 'before', 'after'])
    expect(operatorsOf({ valueType: null, values: [], nullable: false })).toEqual([])
  })

  it('offers an owner’s fact as a field of its type, a list’s options its values', () => {
    const at = (path: string, subject = 'customers') => factAt(ownedListing, subject, path)!
    expect(at('tier')).toMatchObject({ kind: 'keyed', fieldType: 'enum', values: ['gold', 'silver'] })
    expect(operatorsOf(at('tier'))).toEqual(['eq', 'ne', 'in', 'not_in', 'is_null', 'is_not_null'])
    expect(operatorsOf(at('visits'))).toEqual(['eq', 'ne', 'gt', 'ge', 'lt', 'le', 'is_null', 'is_not_null'])
    expect(operatorsOf(at('joined'))).toEqual([
      'older_than',
      'within_last',
      'before',
      'after',
      'is_null',
      'is_not_null',
    ])
    expect(operatorsOf(at('trusted'))).toEqual(['is_true', 'is_false', 'is_null', 'is_not_null'])
    expect(operatorsOf(at('customer.code', 'orders'))).toContain('starts_with')
    expect(at('express', 'orders')).toMatchObject({ kind: 'keyed', valueType: 'bool' })
  })
})
