import { describe, expect, it } from 'vitest'
import drafted from './contract/fixtures/drafted.js'
import rules from './contract/fixtures/rules.js'
import type { Definition, DraftDefinition, Missing } from './contract/types.js'
import { draftedRule, gapMessage, gapsLeft, valueAt } from './describe.js'
import { translator } from './i18n.js'

const definition = draftedRule(drafted.definition as DraftDefinition, { guards: {}, time_zone: 'UTC' })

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

describe('a draft', () => {
  it('keeps the limits and the time zone of the rule it replaces where the description states none', () => {
    const draft = drafted.definition as DraftDefinition
    expect(draft.guards).toBeUndefined()
    const kept = { guards: { max_per_run: 5 }, time_zone: 'Europe/Madrid' }
    const rule = draftedRule(draft, kept)
    expect(rule.guards).toEqual({ max_per_run: 5 })
    expect(rule.time_zone).toBe('America/Mexico_City')
    expect(draftedRule({ ...draft, guards: {}, time_zone: 'UTC' }, kept)).toMatchObject({
      guards: {},
      time_zone: 'UTC',
    })
    expect(draftedRule({ ...draft, time_zone: null }, kept).time_zone).toBe('Europe/Madrid')
  })

  it('says what the AI named that is not there by its kind and name', () => {
    const t = translator('en')
    const [asked, refused] = drafted.missing as Missing[]
    expect(gapMessage(t, asked!)).toBe('To say: Who should be told?')
    expect(gapMessage(t, refused!)).toBe('Taken out: there is no fact total_margin.')
    expect(gapMessage(t, { ...refused!, unlisted: null })).toBe(`Taken out: ${refused!.detail}`)
    const spanish = translator('es', {
      es: { 'describe.unlisted.template': 'No existe la plantilla {name}.' },
    })
    const template = { ...refused!, unlisted: { kind: 'template', name: 'promo' } } as Missing
    expect(gapMessage(spanish, template)).toBe('No existe la plantilla promo.')
    // Else by its code, as the host words a refusal, else the crate's reason.
    const zone = {
      part: 'time_zone',
      kind: 'refused',
      detail: '`+99:00` is no time zone',
      code: 'time_zone',
    } as Missing
    expect(gapMessage(t, zone)).toBe('Taken out: `+99:00` is no time zone')
    const worded = translator('es', { es: { 'refusal.time_zone': 'Zona horaria desconocida: {reason}' } })
    expect(gapMessage(worded, zone)).toBe('Taken out: Zona horaria desconocida: `+99:00` is no time zone')
    expect(gapMessage(worded, asked!)).toBe('To say: Who should be told?')
  })
})
