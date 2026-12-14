import { describe, expect, it } from 'vitest'
import listing from './contract/fixtures/listing.js'
import { namesOf } from './names.js'

describe('the names of a catalogue', () => {
  it('names one record by the subject name the host gives, unless it names records too', () => {
    const subject = (name: string) => ({ orders: 'Pedidos' })[name] ?? name
    expect(namesOf({ facts: listing }, { subject }).record('orders')).toBe('Pedidos')
    const record = (name: string) => name.replace(/s$/, '')
    expect(namesOf({ facts: listing }, { subject, record }).record('orders')).toBe('order')
    expect(namesOf({ facts: listing }).record('orders')).toBe('orders')
  })
})
