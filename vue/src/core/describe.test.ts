import { describe, expect, it } from 'vitest'
import drafted from './contract/fixtures/drafted.js'
import rules from './contract/fixtures/rules.js'
import type { Definition, Missing } from './contract/types.js'
import { gapsLeft, valueAt } from './describe.js'

const definition = drafted.definition as Definition

describe('a draft’s gaps', () => {
  it('are read at the part they name, a message’s content through its kind', () => {
    expect(valueAt(definition, 'actions[0].audience')).toBe('')
    expect(valueAt(definition, 'ask.facts')).toEqual(['total'])
    expect(valueAt(definition, 'trigger.types[0]')).toBe('order.placed.v1')
    expect(valueAt(definition, 'guards.cooldown')).toBeUndefined()
    expect(valueAt(definition, 'actions[3].title')).toBeUndefined()
    const doubtful = rules[1]!.definition as Definition
    expect(valueAt(doubtful, 'actions[1].then[0].content.name')).toBe('order_note')
    expect(valueAt(doubtful, 'actions[1].then[0].content.variables[0].value')).toBe('{{ai.answer}}')
  })

  it('stay until what is at their part changes', () => {
    const missing = drafted.missing as Missing[]
    expect(gapsLeft(missing, definition, definition)).toEqual(missing)
    const told: Definition = {
      ...definition,
      actions: [{ ...definition.actions[0]!, audience: 'sales' } as Definition['actions'][number]],
    }
    expect(gapsLeft(missing, definition, told).map((m) => m.part)).toEqual(['actions[0].body'])
  })
})
