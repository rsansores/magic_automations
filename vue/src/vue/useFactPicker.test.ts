import { effectScope, ref } from 'vue'
import { describe, expect, it } from 'vitest'
import { factsToTell } from '../core/catalogue.js'
import listing from '../core/contract/fixtures/listing.js'
import { useFactPicker } from './useFactPicker.js'

describe('useFactPicker', () => {
  const offered = factsToTell(listing, 'orders')
  const picking = () => {
    const chosen = ref<string[]>(['total'])
    const scope = effectScope()
    const picker = scope.run(() =>
      useFactPicker({
        chosen,
        offered,
        name: (path) => (path === 'customer.name' ? 'Customer' : path),
        add: (path) => chosen.value.push(path),
      }),
    )!
    return { picker, chosen, scope }
  }

  it('offers what is not chosen, by what is typed', () => {
    const { picker, scope } = picking()
    expect(picker.matches.value.map((f) => f.path)).not.toContain('total')
    expect(picker.matches.value).toHaveLength(offered.length - 1)
    picker.search('custom')
    expect(picker.open.value).toBe(true)
    expect(picker.matches.value.map((f) => f.path)).toContain('customer.name')
    picker.search('zzz')
    expect(picker.matches.value).toEqual([])
    scope.stop()
  })

  it('adds the match the keys reach, and starts over', () => {
    const { picker, chosen, scope } = picking()
    picker.enter()
    expect(chosen.value).toEqual(['total'])
    picker.move(1)
    expect(picker.open.value).toBe(true)
    picker.search('customer')
    const [first, second] = picker.matches.value.map((f) => f.path)
    expect(second).toBeDefined()
    picker.move(1)
    picker.enter()
    expect(chosen.value).toEqual(['total', second])
    expect(picker.query.value).toBe('')
    picker.move(-1)
    expect(picker.active.value).toBe(picker.matches.value.length - 1)
    picker.close()
    picker.enter()
    expect(chosen.value).toEqual(['total', second])
    expect(chosen.value).not.toContain(first)
    scope.stop()
  })
})
