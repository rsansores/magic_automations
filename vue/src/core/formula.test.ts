import { describe, expect, it } from 'vitest'
import aggregations from './contract/fixtures/aggregations.js'
import listing from './contract/fixtures/listing.js'
import ownedAggregations from './contract/fixtures/owned_aggregations.js'
import ownedListing from './contract/fixtures/owned_listing.js'
import type { Definition, Formula } from './contract/types.js'
import { factAt } from './catalogue.js'
import {
  FUNCTIONS,
  arithmetic,
  columnsOf,
  factParts,
  fieldsFor,
  freeName,
  listsOf,
  newAggregation,
  newField,
  parseWindow,
  renameFact,
  replaceTerm,
  termAt,
  termPart,
  termsOf,
  timesOf,
  valueTypeOf,
  windowOf,
  withFunction,
  withList,
  withRuleFacts,
  withWindow,
} from './formula.js'

const sorted = (list: string[]) => [...list].sort()

describe.each([
  ['the catalogue', listing, aggregations],
  ["an owner's facts", ownedListing, ownedAggregations],
])('what a calculated fact aggregates, of %s', (_, listing, aggregations) => {
  const subjects = [...new Set(aggregations.map((a) => a.subject))]

  it('is offered as the crate takes it: every list whose last relation leads to many rows', () => {
    for (const subject of subjects)
      expect([subject, sorted(listsOf(listing, subject).map((l) => l.path))]).toEqual([
        subject,
        sorted(aggregations.filter((a) => a.subject === subject && a.offered).map((a) => a.list)),
      ])
  })

  it('offers by function the fields the crate takes, and the times a window goes by', () => {
    for (const a of aggregations) {
      for (const fn of FUNCTIONS)
        expect([a.list, fn, sorted(fieldsFor(listing, a.subject, a.list, fn).map((f) => f.path))]).toEqual([
          a.list,
          fn,
          sorted(a.fields[fn]),
        ])
      expect(sorted(timesOf(listing, a.subject, a.list).map((f) => f.path))).toEqual(sorted(a.times))
    }
  })
})

describe('a window', () => {
  it('reads and writes hours, days and the same weekday of weeks, as the crate bounds them', () => {
    expect(parseWindow('24h')).toEqual({ n: 24, unit: 'h' })
    expect(parseWindow('0d')).toEqual({ n: 0, unit: 'd' })
    expect(parseWindow('4sw')).toEqual({ n: 4, unit: 'sw' })
    expect(windowOf({ n: 30, unit: 'd' })).toBe('30d')
    for (const no of ['', '0h', '0sw', '024h', '1w', '36501d', '876001h', '5201sw', null])
      expect(parseWindow(no)).toBeNull()
  })
})

describe('a formula', () => {
  const count: Formula = { aggregate: { function: 'count', list: 'orders_by_customer' } }
  const sum: Formula = { aggregate: { function: 'sum', list: 'orders_by_customer', field: 'total' } }
  const ratio = arithmetic('divide', sum, arithmetic('add', count, { number: 1 }))

  it('is a tree of terms, each named as the crate names its part', () => {
    expect(termsOf(ratio).map((t) => t.path)).toEqual([[0], [1, 0], [1, 1]])
    expect(termAt(ratio, [1, 1])).toEqual({ number: 1 })
    expect(termPart(ratio, [1, 0])).toBe('.formula.divide[1].add[0].aggregate')
    expect(termPart(ratio, [1, 1])).toBe('.formula.divide[1].add[1].number')
    expect(termPart(count, [])).toBe('.formula.aggregate')
    expect(replaceTerm(ratio, [1], count)).toEqual(arithmetic('divide', sum, count))
    expect(replaceTerm(ratio, [], count)).toEqual(count)
    expect(ratio).toEqual(arithmetic('divide', sum, arithmetic('add', count, { number: 1 })))
    expect(factParts({ name: 'x', formula: arithmetic('add', count, { number: 1 }) })).toEqual([
      '.name',
      '.formula',
      '.formula.add[0].aggregate',
      '.formula.add[0].aggregate.list',
      '.formula.add[0].aggregate.field',
      '.formula.add[0].aggregate.filter',
      '.formula.add[0].aggregate.window',
      '.formula.add[0].aggregate.time',
      '.formula.add[1].number',
    ])
  })

  it('is typed as the crate types it', () => {
    expect(valueTypeOf(listing, 'customers', count)).toBe('int')
    expect(valueTypeOf(listing, 'customers', sum)).toBe('double')
    expect(valueTypeOf(listing, 'customers', ratio)).toBe('double')
    const last: Formula = {
      aggregate: { function: 'last', list: 'orders_by_customer', field: 'status', time: 'placed_at' },
    }
    expect(valueTypeOf(listing, 'customers', last)).toBe('string')
    const ids: Formula = { aggregate: { function: 'sum', list: 'orders_by_customer', field: 'customer_id' } }
    expect(valueTypeOf(listing, 'customers', ids)).toBe('int')
  })

  it('names the fields of the subject’s own row, typed as their columns', () => {
    // Its columns that have a value: no relation, no fact defined, no JSON.
    expect(columnsOf(listing, 'customers').map((f) => f.path)).toEqual([
      'id',
      'district_id',
      'name',
      'birthday',
      'vip',
    ])
    expect(columnsOf(listing, 'customers', true).map((f) => f.path)).toEqual(['id', 'district_id'])
    expect(newField(listing, 'orders')).toEqual({ field: 'customer_id' })
    expect(newField(listing, 'districts', true)).toEqual({ field: 'id' })
    const gap = arithmetic('subtract', { field: 'total' }, { field: 'customer_id' })
    expect(valueTypeOf(listing, 'orders', gap)).toBe('double')
    expect(valueTypeOf(listing, 'orders', { field: 'status' })).toBe('string')
    expect(valueTypeOf(listing, 'orders', { field: 'customer.name' })).toBeNull()
    expect(termPart(gap, [1])).toBe('.formula.subtract[1].field')
    expect(factParts({ name: 'gap', formula: gap })).toEqual([
      '.name',
      '.formula',
      '.formula.subtract[0].field',
      '.formula.subtract[1].field',
    ])
  })

  it('starts as a count, and keeps what a new function, list or window still takes', () => {
    const start = newAggregation(listing, 'customers')
    expect(start).toEqual({ aggregate: { function: 'count', list: 'orders_by_customer' } })
    const a = { function: 'count' as const, list: 'orders_by_customer' }
    expect(withFunction(listing, 'customers', a, 'sum')).toEqual({
      ...a,
      function: 'sum',
      field: 'total',
    })
    expect(withFunction(listing, 'customers', { ...a, field: 'total' }, 'avg').field).toBe('total')
    expect(withFunction(listing, 'customers', { ...a, field: 'status' }, 'sum').field).toBe('total')
    expect(withFunction(listing, 'customers', a, 'max').field).toBe('total')
    expect(withFunction(listing, 'customers', { ...a, field: 'total' }, 'last')).toMatchObject({
      field: 'total',
      time: 'placed_at',
    })
    expect(withFunction(listing, 'customers', { ...a, function: 'sum', field: 'total' }, 'count')).toEqual(a)
    const windowed = withWindow(listing, 'customers', a, '30d')
    expect(windowed).toEqual({ ...a, window: '30d', time: 'placed_at' })
    expect(withWindow(listing, 'customers', windowed, null)).toEqual(a)
    expect(
      withList(
        listing,
        'customers',
        { ...windowed, filter: 'total > 1.0' },
        'district.customers_by_district',
      ),
    ).toEqual({
      function: 'count',
      list: 'district.customers_by_district',
      window: '30d',
      time: 'birthday',
    })
  })
})

describe('a rule’s own facts', () => {
  const rule: Definition = {
    subject: 'customers',
    trigger: { on: 'manual' },
    facts: [{ name: 'open', formula: { aggregate: { function: 'count', list: 'orders_by_customer' } } }],
    condition: 'open >= 2 && vip == true',
    ask: { question: 'Is {{open}} many?', facts: ['open'], fields: [], threshold: 0.5 },
    guards: {},
    actions: [
      {
        do: 'follow_up',
        after: '1d',
        recheck: 'open > 3',
        then: [
          {
            do: 'notify',
            audience: 'sales',
            content: { text: { subject: '{{ open }} open of {{name}}', text: '-' } },
          },
        ],
      },
    ],
    time_zone: 'UTC',
  }

  it('are facts of the subject, typed by their formulas', () => {
    expect(factAt(withRuleFacts(listing, rule), 'customers', 'open')).toMatchObject({
      kind: 'calculated',
      valueType: 'int',
    })
    expect(
      factAt(
        withRuleFacts(listing, rule, () => false),
        'customers',
        'open',
      ),
    ).toBeUndefined()
    expect(factAt(withRuleFacts(listing, rule), 'orders', 'customer.open')).toBeDefined()
  })

  it('are named apart from every other fact of the subject', () => {
    expect(freeName(listing, rule)).toBe('fact_1')
    expect(freeName(listing, { ...rule, facts: [{ ...rule.facts![0]!, name: 'fact_1' }] })).toBe('fact_2')
  })

  it('take what names them with them when renamed', () => {
    const renamed = renameFact(listing, rule, 0, 'open_orders')
    expect(renamed.facts![0]!.name).toBe('open_orders')
    expect(renamed.condition).toBe('open_orders >= 2 && vip == true')
    expect(renamed.ask).toMatchObject({ question: 'Is {{open_orders}} many?', facts: ['open_orders'] })
    const followUp = renamed.actions[0]!
    expect(followUp).toMatchObject({ recheck: 'open_orders > 3' })
    expect(followUp.do === 'follow_up' && followUp.then[0]).toMatchObject({
      content: { text: { subject: '{{open_orders}} open of {{name}}' } },
    })
    // A format is kept, the renamed fact's and every other's.
    const formatted: Definition = {
      ...rule,
      actions: [
        {
          do: 'notify',
          audience: 'sales',
          content: { text: { subject: '{{open | money}} of {{ name }}, {{orders_30d|percent}}', text: '-' } },
        },
      ],
    }
    expect(renameFact(listing, formatted, 0, 'open_orders').actions[0]).toMatchObject({
      content: { text: { subject: '{{open_orders | money}} of {{name}}, {{orders_30d | percent}}' } },
    })
    // Typed a keystroke at a time, through a field's name and no name, the
    // uses follow once the name is done, from the one it started from.
    let typed = rule
    for (const name of ['n', 'na', 'nam', 'name', 'names', '', 'x', 'late'])
      typed = renameFact(listing, typed, 0, name, name)
    expect(typed.condition).toBe(rule.condition)
    typed = renameFact(listing, typed, 0, 'late', 'open')
    expect(typed.condition).toBe('late >= 2 && vip == true')
    expect(typed.ask?.facts).toEqual(['late'])
    // A name another fact has, or a reserved word, is no rename of its uses.
    expect(renameFact(listing, rule, 0, 'null').condition).toBe(rule.condition)
    const clash = renameFact(listing, rule, 0, 'vip')
    expect(clash.facts![0]!.name).toBe('vip')
    expect(clash.condition).toBe(rule.condition)
    // A clause that would not be written back as it reads keeps the
    // condition as written: the rename leaves it alone.
    for (const condition of ['open >= 2 && orders_30d in []', 'open >= 2 && orders_30d < 1e400'])
      expect(renameFact(listing, { ...rule, condition }, 0, 'open_orders').condition).toBe(condition)
    expect(renameFact(listing, clash, 0, 'x').condition).toBe(rule.condition)
  })
})
