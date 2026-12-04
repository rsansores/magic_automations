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
    expect(e.problemAt('condition')).toBe('Give name a value of its type.')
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
    e.setEvery(1, 'h')
    expect(e.draft.value.trigger).toEqual({ on: 'sweep', schedule: 'every 1h' })
    expect(e.schedule.value).toEqual({ kind: 'every', n: 1, unit: 'h' })
    // Cleared, the number is gone and the unit and the kind stay.
    e.setEvery(Number.NaN, 'h')
    expect(e.schedule.value).toEqual({ kind: 'every', n: Number.NaN, unit: 'h' })
    expect(e.problemAt('trigger.schedule')).toBe('“every h” is no schedule.')
    e.setDailyTimes('18:30, 09:00')
    expect(e.draft.value.trigger).toEqual({ on: 'sweep', schedule: 'daily 09:00 18:30' })
    e.setDailyTimes('9:00')
    expect(e.schedule.value).toEqual({ kind: 'daily', times: ['9:00'] })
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
    e.updateAsk({ question: 'Is {{name}} upset?' })
    expect(e.problemAt('ask.question')).toBe(
      '{{name}} is not among the facts the AI is told: tick it, or take it out.',
    )
    e.toggleAskFact('name', true)
    e.setAskFields('why, answer 2x')
    expect(e.problemsLeft('ask').map((p) => p.part)).toEqual(['ask.fields[2]'])
    e.setAskFields('why answer')
    expect(e.problemsByStep.value.ask).toBe(0)
    expect(e.placeholders([0]).context).toEqual(['ai.why'])
    e.setThreshold('')
    expect(e.problemAt('ask.threshold')).toBe('A confidence is from 0 to 1.')
    e.setThreshold('0.9')
    expect(e.draft.value.ask?.threshold).toBe(0.9)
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

  it('makes every change a field asks for: a template, an input, a most', () => {
    const { e, scope } = editor()
    e.add([], 'send')
    e.patch([2], { channel: 'whatsapp' })
    e.setContentKind([2], 'template')
    e.setContent([2], { template: { name: '', variables: [{ name: '2', value: '{{name}}' }] } })
    e.setTemplate([2], 'reminder')
    expect(e.action([2])).toMatchObject({
      content: {
        template: {
          name: 'reminder',
          language: 'es_MX',
          variables: [
            { name: '1', value: '' },
            { name: '2', value: '{{name}}' },
          ],
        },
      },
    })
    e.add([], 'execute')
    e.setOperation([3], 'tag_customer')
    e.setInputField([3], 'tag', '{{name}}')
    expect(e.action([3])).toMatchObject({ input: { tag: '{{name}}' } })
    e.setInputField([3], 'tag', '')
    expect(e.action([3])).toMatchObject({ input: {} })
    e.setInputJson([3], '', '{"a": 1}')
    expect(e.action([3])).toMatchObject({ input: { a: 1 } })
    e.setInputJson([3], 'x', '{not json')
    expect(e.action([3])).toMatchObject({ input: { a: 1, x: '{not json' } })
    e.setMost('max_per_run', '')
    expect(e.draft.value.guards.max_per_run).toBeUndefined()
    e.setMost('max_per_hour', '1.5')
    expect(e.problemAt('guards.max_per_hour')).toBe('A most is 1 or more.')
    scope.stop()
  })

  it('starts each optional part as a field turns it on', () => {
    const { e, scope } = editor()
    e.setDailyTimes('25:00')
    expect(e.draft.value.trigger).toEqual({ on: 'sweep', schedule: 'daily 25:00' })
    e.setScheduleKind('every')
    expect(e.draft.value.trigger).toEqual({ on: 'sweep', schedule: 'every 15m' })
    e.setTrigger('event')
    e.setKeyKind('body')
    expect(e.draft.value.trigger).toMatchObject({ key: { body: '/id' } })
    e.setKeyKind('subject')
    expect(e.draft.value.trigger).toMatchObject({ key: 'subject' })
    e.setTrigger('manual')
    e.setDailyTimes('10:00')
    expect(e.draft.value.trigger).toEqual({ on: 'manual' })
    e.setCooldown(false)
    e.setQuietHours(false)
    expect(e.draft.value.guards).toEqual({ max_per_run: 500 })
    e.setQuietTime('to', '07:00')
    e.setCooldown(true)
    e.setQuietHours(true)
    e.setQuietTime('to', '07:00')
    expect(e.draft.value.guards).toEqual({
      max_per_run: 500,
      cooldown: '7d',
      quiet_hours: { from: '21:00', to: '07:00' },
    })
    e.add([], 'send')
    e.patch([2], { channel: 'whatsapp' })
    e.setContentKind([2], 'template')
    e.setTemplate([2], 'reminder')
    e.setVariable([2], 1, '{{name}}')
    expect(e.action([2])).toMatchObject({
      content: {
        template: {
          variables: [
            { name: '1', value: '' },
            { name: '2', value: '{{name}}' },
          ],
        },
      },
    })
    e.add([], 'execute')
    e.setInputNumber([3], 'days', '0.05')
    expect(e.action([3])).toMatchObject({ input: { days: 0.05 } })
    e.setInputNumber([3], 'days', '')
    expect(e.action([3])).toMatchObject({ input: {} })
    scope.stop()
  })

  it('keeps a follow-up’s own condition with its action as actions are added, moved and removed', () => {
    const { e, scope } = editor(ref({ ...(rules[0]!.definition as Definition), condition: null }))
    e.add([], 'follow_up', 0)
    const recheck = e.recheck([0])
    recheck.setOwn(true)
    expect(recheck.editor.clauses.value).toHaveLength(1)
    // Its own "then", an action before it, a move: the clause stays with it.
    e.add([0], 'notify')
    e.add([], 'notify', 0)
    expect(e.recheck([1]).own()).toBe(true)
    expect(e.recheck([1]).editor.clauses.value).toHaveLength(1)
    e.move([1], 5)
    expect(e.action([3])?.do).toBe('follow_up')
    expect(e.recheck([3]).own()).toBe(true)
    expect(e.recheck([2]).own()).toBe(true) // the fixture's own follow-up, with its recheck
    e.remove([0])
    expect(e.recheck([2]).own()).toBe(true)
    expect(e.problemAt('actions[2].recheck')).toMatch(/a value of its type/)
    e.remove([2])
    expect(e.problems.value.some((p) => p.part.endsWith('.recheck'))).toBe(false)
    scope.stop()
  })

  it('gives a follow-up a condition of its own, from one empty clause, kept with its action', () => {
    const { e, scope } = editor(ref({ ...(rules[0]!.definition as Definition), condition: null }))
    const recheck = e.recheck([1])
    expect(recheck.own()).toBe(true)
    recheck.setOwn(false)
    expect(e.action([1])).toMatchObject({ recheck: null })
    expect(recheck.own()).toBe(false)
    recheck.setOwn(true)
    expect(recheck.own()).toBe(true)
    expect(recheck.editor.clauses.value).toHaveLength(1)
    expect(e.problemAt('actions[1].recheck')).toMatch(/^Give .* a value of its type\.$/)
    recheck.editor.update(0, { fact: 'vip' })
    expect(e.action([1])).toMatchObject({ recheck: 'vip == true' })
    // Moved, the action keeps its condition, and nothing stays at its old place.
    e.move([1], -1)
    expect(e.action([0])).toMatchObject({ do: 'follow_up', recheck: 'vip == true' })
    expect(e.recheck([1]).own()).toBe(false)
    scope.stop()
  })

  it('is dirty only when it says something else, and takes a v-model back without starting over', async () => {
    const definition = ref(rules[0]!.definition as Definition)
    const { e, scope } = editor(definition)
    e.condition.add('name')
    e.condition.remove(3)
    e.setGuards({ cooldown: null })
    e.setGuards({ cooldown: '7d' })
    expect(e.dirty.value).toBe(false)
    e.condition.add('name')
    definition.value = JSON.parse(JSON.stringify(e.draft.value)) as Definition
    await nextTick()
    expect(e.condition.clauses.value).toHaveLength(4)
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
