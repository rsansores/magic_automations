import { effectScope, nextTick, ref } from 'vue'
import { describe, expect, it } from 'vitest'
import listing from '../core/contract/fixtures/listing.js'
import rules from '../core/contract/fixtures/rules.js'
import type { Definition, Invalid } from '../core/contract/types.js'
import type { Catalogue } from '../core/catalogue.js'
import { useRuleEditor } from './useRuleEditor.js'

const catalogue: Catalogue = {
  facts: listing,
  events: [
    { type: 'order.placed.v1', subject: 'orders' },
    { type: 'customer.created.v1', subject: 'customers' },
  ],
  operations: [
    {
      name: 'tag_customer',
      subject: 'customers',
      input: { type: 'object', properties: { tag: { type: 'string' } } },
    },
  ],
  templates: [{ name: 'reminder', channel: 'whatsapp', language: 'es_MX', variables: ['1', '2'] }],
  documents: [{ name: 'statement', label: 'Statement' }],
  audiences: [{ name: 'sales' }],
}

function editor(definition = ref(rules[0]!.definition as Definition), invalid = ref<Invalid | null>(null)) {
  const scope = effectScope()
  const e = scope.run(() => useRuleEditor({ definition, catalogue, invalid, locale: 'en' }))!
  return { e, scope, definition, invalid }
}

describe('useRuleEditor', () => {
  it('starts from the saved rule, and is dirty once changed', () => {
    const { e, scope } = editor()
    expect(e.draft.value).toEqual(rules[0]!.definition)
    expect(e.dirty.value).toBe(false)
    expect(e.problems.value).toEqual([])
    e.setGuards({ max_per_run: 10 })
    expect(e.dirty.value).toBe(true)
    e.reset()
    expect(e.dirty.value).toBe(false)
    scope.stop()
  })

  it('fills each step’s pickers from the catalogue, by the rule’s subject', () => {
    const { e, scope } = editor()
    expect(e.subjects.value.map((s) => s.name)).toContain('orders')
    expect(e.facts.value.map((f) => f.path)).toEqual(
      expect.arrayContaining(['name', 'vip', 'orders_30d', 'district.name']),
    )
    expect(e.events.value.map((x) => x.type)).toEqual(['customer.created.v1'])
    expect(e.operations.value.map((o) => o.name)).toEqual(['tag_customer'])
    expect(e.inputOf('tag_customer').map((f) => f.name)).toEqual(['tag'])
    expect(e.templates('whatsapp').map((x) => x.name)).toEqual(['reminder'])
    e.setSubject('orders')
    expect(e.events.value.map((x) => x.type)).toEqual(['order.placed.v1'])
    expect(e.facts.value.map((f) => f.path)).toContain('customer.district.name')
    scope.stop()
  })

  it('edits the condition as clauses, keeping one that lacks its value out of the rule', () => {
    const { e, scope } = editor()
    expect(e.condition.clauses.value).toHaveLength(3)
    e.condition.add('name')
    expect(e.condition.clauses.value).toHaveLength(4)
    expect(e.draft.value.condition).toBe(rules[0]!.definition.condition)
    expect(e.problems.value).toEqual([{ part: 'condition', code: 'clause_value', params: { fact: 'name' } }])
    expect(e.problemAt('condition')).toBe('Give name a value.')
    e.condition.update(3, { op: 'starts_with', value: 'A' })
    expect(e.draft.value.condition).toBe(`${rules[0]!.definition.condition} && name.startsWith("A")`)
    e.condition.update(2, { fact: 'birthday' })
    expect(e.condition.clauses.value![2]).toEqual({ fact: 'birthday', op: 'older_than' })
    e.condition.remove(0)
    e.condition.remove(0)
    e.condition.remove(0)
    expect(e.draft.value.condition).toBe('name.startsWith("A")')
    e.condition.setText('vip || orders_30d > 2')
    expect(e.condition.asClauses.value).toBe(false)
    expect(e.draft.value.condition).toBe('vip || orders_30d > 2')
    e.condition.setText('')
    expect(e.draft.value.condition).toBeNull()
    expect(e.condition.clauses.value).toEqual([])
    scope.stop()
  })

  it('changes the trigger, the schedule and what the AI is asked', () => {
    const { e, scope } = editor()
    e.setSchedule({ kind: 'every', every: { n: 1, unit: 'h' } })
    expect(e.draft.value.trigger).toEqual({ on: 'sweep', schedule: 'every 1h' })
    expect(e.schedule.value).toEqual({ kind: 'every', every: { n: 1, unit: 'h' } })
    e.setTrigger('event')
    e.setEvents(['customer.created.v1'])
    e.setEventKey({ body: '/customer_id' })
    expect(e.draft.value.trigger).toEqual({
      on: 'event',
      types: ['customer.created.v1'],
      key: { body: '/customer_id' },
    })
    e.startAsk()
    expect(e.problemsByStep.value.ask).toBe(1)
    e.updateAsk({ question: 'Is {{name}} upset?', fields: ['why'] })
    expect(e.problemsByStep.value.ask).toBe(0)
    expect(e.placeholders([0]).context).toEqual(['ai.why'])
    e.setAsk(null)
    expect(e.draft.value.ask).toBeNull()
    scope.stop()
  })

  it('adds, moves and removes actions anywhere in the tree', () => {
    const { e, scope } = editor()
    e.add([1], 'execute')
    expect(e.action([1, 1])?.do).toBe('execute')
    expect(e.problemsIn([1, 1]).map((p) => p.part)).toEqual(['actions[1].then[1].operation'])
    e.patch([1, 1], { operation: 'tag_customer', input: { tag: '{{name}}' } })
    expect(e.problemsIn([1, 1])).toEqual([])
    e.move([1, 1], -1)
    expect(e.action([1, 0])?.do).toBe('execute')
    e.remove([1, 0])
    e.remove([0])
    expect(e.draft.value.actions.map((a) => a.do)).toEqual(['follow_up'])
    scope.stop()
  })

  it('shows the server’s refusal beside the part it names', async () => {
    const { e, scope, invalid } = editor()
    invalid.value = { part: 'actions[1].then[0].body', reason: 'no' }
    await nextTick()
    expect(e.problemAt('actions[1].then[0].body')).toBe('no')
    expect(e.problemsIn([1, 0])).toEqual([{ part: 'actions[1].then[0].body', message: 'no' }])
    expect(e.problemsByStep.value.do).toBe(1)
    scope.stop()
  })

  it('starts over when the saved rule changes, and says the sentence it reads as', async () => {
    const { e, scope, definition } = editor()
    expect(e.sentence.value.when).toBe('Every day at 09:00')
    definition.value = rules[2]!.definition as Definition
    await nextTick()
    expect(e.draft.value).toEqual(rules[2]!.definition)
    expect(e.condition.clauses.value).toEqual([])
    expect(e.sentence.value.text).toBe('When asked, for each row of customers: post in sales.')
    scope.stop()
  })
})
