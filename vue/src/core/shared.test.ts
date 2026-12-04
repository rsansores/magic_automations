import { describe, expect, it } from 'vitest'
import listing from './contract/fixtures/listing.js'
import shared from './contract/fixtures/shared.js'
import type { Definition } from './contract/types.js'
import { factAt } from './catalogue.js'
import { renameShared, renameUses, sharedUses, withSharedFacts } from './shared.js'

/** `cel` with every path that is `x` alone named `y`. */
const renamed = (cel: string) =>
  renameUses(
    { subject: 's', trigger: { on: 'manual' }, condition: cel, guards: {}, actions: [], time_zone: 'UTC' },
    'x',
    'y',
  ).condition

describe('shared facts', () => {
  it('finds and renames them as the crate does', () => {
    for (const { definition, uses, renamed } of shared.cases) {
      expect(sharedUses(listing, definition as Definition, shared.shared)).toEqual(uses)
      expect(
        renameShared(listing, definition as Definition, shared.shared, 'spent_30d', 'spent_month'),
      ).toEqual(renamed)
    }
  })

  it('reads the paths of a condition, not its strings, functions or methods', () => {
    expect(renamed(`x > 1 && a.x in ["x", 'x.x'] && size(x) > 0 && x.startsWith("x") && x(1)`)).toBe(
      `y > 1 && a.x in ["x", 'x.x'] && size(y) > 0 && y.startsWith("x") && x(1)`,
    )
    expect(renamed(`x == r"x" && x == '''x ' x''' && 1.5e3 > x && (x)`)).toBe(
      `y == r"x" && y == '''x ' x''' && 1.5e3 > y && (y)`,
    )
  })

  it('renames a fact of the subject alone', () => {
    const rule = shared.cases[0]!.definition as Definition
    const renamed = renameUses(rule, 'spent_30d', 'spent')
    expect(renamed.condition).toBe('spent > 100.0 && (vip == true || spent < 1.0)')
    expect(renamed.ask?.facts).toEqual(['spent', 'name'])
  })

  it('offers each shared fact on its subject, but one a fact of the rule takes the place of', () => {
    const rule = shared.cases[0]!.definition as Definition
    const offered = withSharedFacts(listing, rule, shared.shared)
    expect(factAt(offered, 'customers', 'spent_30d')).toMatchObject({
      kind: 'calculated',
      valueType: 'double',
      description: 'What the customer spent in the last 30 days.',
    })
    expect(factAt(offered, 'orders', 'customer.district.customers_count')?.valueType).toBe('int')
    const own = shared.cases[2]!.definition as Definition
    expect(factAt(withSharedFacts(listing, own, shared.shared), 'customers', 'spent_30d')).toBeUndefined()
  })
})
