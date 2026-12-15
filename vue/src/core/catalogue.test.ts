import { describe, expect, it } from 'vitest'
import listing from './contract/fixtures/listing.js'
import vocabulary from './contract/fixtures/vocabulary.js'
import type { Listing } from './contract/types.js'
import {
  channelsOf,
  eventsName,
  eventsOf,
  factAt,
  factsOf,
  factsToTell,
  inputFields,
  namesARow,
  searchFacts,
  subjectOf,
  thresholdsOf,
  withinThresholds,
  operationsOf,
  ruleSubjects,
  templatesOf,
  type Catalogue,
} from './catalogue.js'

const catalogue: Catalogue = {
  facts: listing,
  events: [{ type: 'order.placed.v1', subject: 'orders' }, { type: 'anything.v1' }],
  operations: [
    {
      name: 'hold_order',
      subject: 'orders',
      input: {
        type: 'object',
        required: ['order'],
        properties: {
          order: { type: 'string', title: 'Order' },
          days: { type: ['integer', 'null'] },
          reason: { enum: ['fraud', 'stock'] },
          urgent: { type: 'boolean', default: false },
          lines: { type: 'array' },
        },
      },
    },
    { name: 'tag', description: 'Tag any row' },
  ],
  templates: [
    { name: 'hello', channel: 'whatsapp', variables: ['1'] },
    { name: 'any', variables: [] },
  ],
  channels: ['email'],
}

describe('the catalogue', () => {
  it('offers as a rule’s subject one with a key', () => {
    expect(ruleSubjects(listing).map((s) => s.name)).toEqual([
      'customers',
      'districts',
      'orders',
      'transfers',
    ])
  })

  it('offers the facts a path reaches: its own, then through many-to-one relations, never a list', () => {
    const paths = factsOf(listing, 'orders').map((f) => f.path)
    expect(paths.slice(0, 5)).toEqual(['id', 'customer_id', 'total', 'status', 'placed_at'])
    expect(paths).toContain('customer.vip')
    expect(paths).toContain('customer.orders_30d')
    expect(paths).toContain('customer.district.name')
    expect(paths).not.toContain('customer.notes')
    expect(paths.some((p) => p.includes('orders_by_customer'))).toBe(false)
    expect(factsOf(listing, 'orders', { depth: 1 }).map((f) => f.path)).not.toContain(
      'customer.district.name',
    )
    expect(factsOf(listing, 'customers', { usable: false }).map((f) => f.path)).toContain('notes')
    expect(factsOf(listing, 'nothing')).toEqual([])
  })

  it('walks a relation back to a subject on the way, as far as its depth', () => {
    const tree: Listing = {
      thresholds: { least: 0, most: 1 },
      subjects: [
        {
          name: 'areas',
          description: null,
          key: ['id'],
          facts: [
            {
              name: 'name',
              kind: 'field',
              value_type: 'string',
              field_type: 'text',
              values: [],
              nullable: false,
              description: null,
            },
          ],
          relations: [
            { name: 'parent', target: 'areas', columns: ['parent_id'], many: false, description: null },
          ],
        },
      ],
    }
    expect(factsOf(tree, 'areas').map((f) => f.path)).toEqual(['name', 'parent.name', 'parent.parent.name'])
    expect(factAt(tree, 'areas', 'parent.parent.parent.name')?.owner).toBe('areas')
    expect(eventsName(tree, 'areas')).toBe(true)
    expect(eventsName({ ...tree, subjects: [{ ...tree.subjects[0]!, key: ['a', 'b'] }] }, 'areas')).toBe(
      false,
    )
  })

  it('offers the AI the facts a condition can name, but the ids', () => {
    const orders = subjectOf(listing, 'orders')!
    expect(namesARow(orders, 'id')).toBe(true)
    expect(namesARow(orders, 'customer_id')).toBe(true)
    expect(namesARow(orders, 'total')).toBe(false)
    const told = factsToTell(listing, 'orders').map((f) => f.path)
    const all = factsOf(listing, 'orders').map((f) => f.path)
    for (const id of ['id', 'customer_id', 'customer.id', 'customer.district_id', 'customer.district.id'])
      expect([all.includes(id), told.includes(id)]).toEqual([true, false])
    expect(told).toContain('total')
    expect(told).toContain('customer.name')
    expect(told).toContain('customer.district.name')
    // A calculated fact is no column, whatever its name.
    expect(told).toContain('customer.orders_30d')
    // A key in words — a status a lookup lists — says something, and is no id.
    const coded = {
      ...orders,
      relations: [
        ...orders.relations,
        { name: 'status_ref', target: 'statuses', columns: ['status'], many: false, description: null },
      ],
    }
    expect(namesARow(coded, 'status')).toBe(false)
    expect(namesARow(coded, 'customer_id')).toBe(true)
  })

  it('searches the facts by their names and paths, case and accents aside', () => {
    const facts = factsToTell(listing, 'orders')
    const name = (path: string) => (path === 'customer.name' ? 'Nombre del cliente' : path)
    expect(searchFacts(facts, 'NOMBRE', name).map((f) => f.path)).toEqual(['customer.name'])
    expect(searchFacts(facts, 'district name', name).map((f) => f.path)).toEqual(['customer.district.name'])
    expect(searchFacts(facts, '  ')).toEqual(facts)
    expect(searchFacts(facts, 'nothing like it')).toEqual([])
    const accented = (path: string) => (path === 'total' ? 'Total del pedído' : path)
    expect(searchFacts(facts, 'pedido', accented).map((f) => f.path)).toEqual(['total'])
  })

  it('bounds a threshold by the listing’s, from 0 to 1 when it says none', () => {
    expect(thresholdsOf(listing)).toEqual({ least: 0, most: 1 })
    expect(thresholdsOf({ subjects: [] } as unknown as Listing)).toEqual({ least: 0, most: 1 })
    const narrowed = { least: 0.85, most: 0.99 }
    expect(thresholdsOf({ ...listing, thresholds: narrowed })).toEqual(narrowed)
    expect([0.8, 0.9, 1].map((t) => withinThresholds(t, narrowed))).toEqual([0.85, 0.9, 0.99])
  })

  it('resolves a path to its fact, or to none', () => {
    const fact = factAt(listing, 'orders', 'customer.district.name')!
    expect(fact).toMatchObject({
      name: 'name',
      owner: 'districts',
      via: ['customer', 'district'],
      valueType: 'string',
    })
    expect(factAt(listing, 'orders', 'status')?.values).toEqual(['open', 'paid', 'shipped'])
    expect(factAt(listing, 'customers', 'orders_30d')?.kind).toBe('calculated')
    expect(factAt(listing, 'customers', 'orders_by_customer.total')).toBeUndefined()
    expect(factAt(listing, 'customers', 'nope')).toBeUndefined()
  })

  it('offers the events, operations and templates of a subject, and the channels set', () => {
    expect(eventsOf(catalogue, 'orders').map((e) => e.type)).toEqual(['order.placed.v1', 'anything.v1'])
    expect(eventsOf(catalogue, 'customers').map((e) => e.type)).toEqual(['anything.v1'])
    const registered: Catalogue = {
      ...catalogue,
      events: [
        ...(catalogue.events ?? []),
        { type: 'order.delivered.v1', subject: 'orders', key: { body: '/ids' }, owner: { body: '/tenant' } },
      ],
    }
    expect(eventsOf(registered, 'orders').map((e) => e.type)).toEqual([
      'order.placed.v1',
      'anything.v1',
      'order.delivered.v1',
    ])
    expect(eventsOf(registered, 'customers').map((e) => e.type)).toEqual(['anything.v1'])
    expect(operationsOf(catalogue, 'customers').map((o) => o.name)).toEqual(['tag'])
    expect(templatesOf(catalogue, 'email').map((t) => t.name)).toEqual(['any'])
    expect(templatesOf(catalogue, 'whatsapp').map((t) => t.name)).toEqual(['hello', 'any'])
    expect(channelsOf(catalogue)).toEqual(['email'])
    expect(channelsOf({ facts: listing })).toEqual(['email', 'whatsapp', 'chat'])
  })

  it('draws an operation’s input form from its schema', () => {
    expect(inputFields(catalogue.operations![0]!.input)).toEqual([
      {
        name: 'order',
        type: 'string',
        required: true,
        values: [],
        title: 'Order',
        description: null,
        default: undefined,
      },
      {
        name: 'days',
        type: 'integer',
        required: false,
        values: [],
        title: null,
        description: null,
        default: undefined,
      },
      {
        name: 'reason',
        type: 'string',
        required: false,
        values: ['fraud', 'stock'],
        title: null,
        description: null,
        default: undefined,
      },
      {
        name: 'urgent',
        type: 'boolean',
        required: false,
        values: [],
        title: null,
        description: null,
        default: false,
      },
      {
        name: 'lines',
        type: 'json',
        required: false,
        values: [],
        title: null,
        description: null,
        default: undefined,
      },
    ])
    // An input with nothing to draw is the whole input, as JSON.
    expect(inputFields(undefined).map((f) => [f.name, f.type])).toEqual([['', 'json']])
    expect(inputFields({ type: 'array', title: 'Lines' }).map((f) => [f.name, f.title])).toEqual([
      ['', 'Lines'],
    ])
  })

  it('read a host’s vocabulary as the crate serializes it', () => {
    const catalogue = { facts: listing as Listing, ...vocabulary }
    expect(eventsOf(catalogue, 'orders').map((e) => e.type)).toEqual([
      'order.placed.v1',
      'order.delivered.v1',
      'order.paid.v1',
    ])
    expect(eventsOf(catalogue, 'orders')[1]).toMatchObject({
      key: { body: '/ids' },
      owner: { body: '/tenant' },
    })
    expect(operationsOf(catalogue, 'orders').map((o) => o.name)).toEqual(['hold_order', 'add_note'])
    // A create makes a record of its subject from a rule about any other.
    expect(operationsOf(catalogue, 'customers').map((o) => o.name)).toEqual(['add_note'])
    expect(channelsOf(catalogue)).toEqual(['email', 'whatsapp'])
  })
})
