import { describe, expect, it } from 'vitest'
import listing from './contract/fixtures/listing.js'
import ownedListing from './contract/fixtures/owned_listing.js'
import { namesOf } from './names.js'

describe('the names of a catalogue', () => {
  it('names one record by the subject name the host gives, unless it names records too', () => {
    const subject = (name: string) => ({ orders: 'Pedidos' })[name] ?? name
    expect(namesOf({ facts: listing }, { subject }).record('orders')).toBe('Pedidos')
    const record = (name: string) => name.replace(/s$/, '')
    expect(namesOf({ facts: listing }, { subject, record }).record('orders')).toBe('order')
    expect(namesOf({ facts: listing }).record('orders')).toBe('orders')
  })

  it("calls a keyed choice's value by its option's label, and any other by itself", () => {
    const names = namesOf({ facts: ownedListing })
    const retail = '00000000-0000-4000-8000-000000000011'
    expect(names.value('customers', 'segment', retail)).toBe('Retail')
    expect(names.value('orders', 'customer.segment', retail)).toBe('Retail')
    expect(names.value('customers', 'segment', 'other')).toBe('other')
    expect(names.value('customers', 'tier', 'gold')).toBe('gold')
    const over = namesOf({ facts: ownedListing }, { value: () => 'Minorista' })
    expect(over.value('customers', 'segment', retail)).toBe('Minorista')
  })
})
