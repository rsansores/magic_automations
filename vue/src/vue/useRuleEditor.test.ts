import { effectScope, nextTick, ref } from 'vue'
import { describe, expect, it } from 'vitest'
import listing from '../core/contract/fixtures/listing.js'
import rules from '../core/contract/fixtures/rules.js'
import saving from '../core/contract/fixtures/saving.js'
import savingInvalid from '../core/contract/fixtures/saving_invalid.js'
import sharedFacts from '../core/contract/fixtures/shared.js'
import unknownKey from '../core/contract/fixtures/unknown_key.js'
import type { Definition, Invalid } from '../core/contract/types.js'
import { emptyDefinition } from '../core/rule.js'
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
    expect(e.condition.asClauses.value).toBe(true)
    expect(e.condition.combinator.value).toBe('any')
    expect(e.draft.value.condition).toBe('vip || orders_30d > 2')
    e.condition.setCombinator('all')
    expect(e.draft.value.condition).toBe('vip == true && orders_30d > 2')
    e.condition.setCombinator('any')
    expect(e.draft.value.condition).toBe('vip == true || orders_30d > 2')
    e.condition.setText('vip && orders_30d > 2 || name == "A"')
    expect(e.condition.asClauses.value).toBe(false)
    expect(e.draft.value.condition).toBe('vip && orders_30d > 2 || name == "A"')
    e.condition.setText('')
    expect(e.draft.value.condition).toBeNull()
    expect(e.condition.clauses.value).toEqual([])
    expect(e.condition.combinator.value).toBe('all')
    scope.stop()
  })

  it('names the days of a daily sweep and which rows it fires for, each kept as the other changes', () => {
    const { e, scope } = editor()
    e.setDailyTimes('09:00')
    e.setFires('every_run')
    expect(e.fires.value).toBe('every_run')
    for (const day of ['sat', 'sun'] as const) e.toggleWeekday(day, false)
    expect(e.draft.value.trigger).toEqual({
      on: 'sweep',
      schedule: 'daily mon tue wed thu fri 09:00',
      fires: 'every_run',
    })
    e.setDailyTimes('18:00 08:00')
    expect(e.draft.value.trigger).toEqual({
      on: 'sweep',
      schedule: 'daily mon tue wed thu fri 08:00 18:00',
      fires: 'every_run',
    })
    for (const day of ['tue', 'wed', 'thu', 'fri'] as const) e.toggleWeekday(day, false)
    e.toggleWeekday('mon', false)
    // One day at least: the last is never taken away.
    expect(e.schedule.value).toMatchObject({ days: ['mon'] })
    e.toggleWeekday('sun', true)
    expect(e.draft.value.trigger).toMatchObject({ schedule: 'daily mon sun 08:00 18:00' })
    e.setFires('entering')
    expect(e.draft.value.trigger).toEqual({ on: 'sweep', schedule: 'daily mon sun 08:00 18:00' })
    expect(e.fires.value).toBe('entering')
    e.setEvery(1, 'h')
    expect(e.draft.value.trigger).toEqual({ on: 'sweep', schedule: 'every 1h' })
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
    expect(e.schedule.value).toEqual({
      kind: 'daily',
      days: ['mon', 'tue', 'wed', 'thu', 'fri', 'sat', 'sun'],
      times: ['9:00'],
    })
    e.setTrigger('event')
    e.setEvents(['customer.created.v1'])
    expect(e.draft.value.trigger).toEqual({ on: 'event', types: ['customer.created.v1'], key: 'subject' })
    e.startAsk()
    expect(e.problemsByStep.value.ask).toBe(1)
    e.updateAsk({ question: 'Is {{name}} upset?' })
    expect(e.problemAt('ask.question')).toBe(
      '{{name}} is not among the facts the AI is told: add it, or take it out.',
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

  it('asks the AI within the application’s thresholds, telling it no id', () => {
    const narrowed = (least: number, most: number) => {
      const scope = effectScope()
      const e = scope.run(() =>
        useRuleEditor({
          definition: ref(emptyDefinition('orders')),
          catalogue: { ...catalogue, facts: { ...listing, thresholds: { least, most } } },
          locale: 'en',
        }),
      )!
      return { e, scope }
    }
    const { e, scope } = narrowed(0.5, 0.99)
    expect(e.thresholds.value).toEqual({ least: 0.5, most: 0.99 })
    e.startAsk()
    expect(e.draft.value.ask?.threshold).toBe(0.8)
    e.setThreshold('0.3')
    expect(e.problemAt('ask.threshold')).toBe('A confidence is from 0.5 to 0.99.')
    e.setThreshold('0.99')
    expect(e.problemAt('ask.threshold')).toBeNull()
    const told = e.tellable.value.map((f) => f.path)
    expect(told).toContain('customer.name')
    expect(told).not.toContain('id')
    expect(told).not.toContain('customer_id')
    expect(e.facts.value.map((f) => f.path)).toContain('customer_id')
    // The slider spans the thresholds, and a slide is the nearest of them.
    expect(e.thresholdScale.value).toEqual({ min: 0.5, max: 0.99 })
    e.slideThreshold('0.2')
    expect(e.draft.value.ask?.threshold).toBe(0.5)
    // What a yes extracts: one field at a time, taken out by its place.
    e.addAskField('date')
    e.addAskField('amount, why')
    expect(e.draft.value.ask?.fields).toEqual(['date', 'amount', 'why'])
    e.removeAskField(1)
    expect(e.draft.value.ask?.fields).toEqual(['date', 'why'])
    scope.stop()
    // 80 % is not allowed: the nearest is.
    const above = narrowed(0.85, 0.99)
    above.e.startAsk()
    expect(above.e.draft.value.ask?.threshold).toBe(0.85)
    above.scope.stop()
  })

  it('keeps a threshold the rule was saved with before the thresholds narrowed, and shows it', () => {
    const saved: Definition = {
      ...emptyDefinition('orders'),
      ask: { question: 'Late?', facts: [], fields: [], threshold: 0.3 },
      actions: [{ do: 'notify', audience: 'sales', content: { text: { subject: 't', text: 'b' } } }],
    }
    const scope = effectScope()
    const e = scope.run(() =>
      useRuleEditor({
        definition: ref(saved),
        catalogue: { ...catalogue, facts: { ...listing, thresholds: { least: 0.333, most: 0.99 } } },
        locale: 'en',
      }),
    )!
    expect(e.problemAt('ask.threshold')).toBeNull()
    expect(e.thresholdScale.value).toEqual({ min: 0.3, max: 0.99 })
    e.slideThreshold('0.31')
    expect(e.draft.value.ask?.threshold).toBe(0.333)
    e.setThreshold('0.32')
    expect(e.problemAt('ask.threshold')).toBe('A confidence is from 0.333 to 0.99.')
    scope.stop()
    // A kept threshold not in hundredths widens the slider in hundredths,
    // both ends reachable.
    for (const [threshold, scale] of [
      [0.305, { min: 0.3, max: 0.99 }],
      [0.995, { min: 0.33, max: 1 }],
    ] as const) {
      const kept = effectScope()
      const k = kept.run(() =>
        useRuleEditor({
          definition: ref({ ...saved, ask: { ...saved.ask!, threshold } }),
          catalogue: { ...catalogue, facts: { ...listing, thresholds: { least: 0.333, most: 0.99 } } },
          locale: 'en',
        }),
      )!
      expect(k.thresholdScale.value).toEqual(scale)
      kept.stop()
    }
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

  it('switches a message to blocks keeping what it says, and a notice keeps its shape', () => {
    const { e, scope } = editor()
    e.add([], 'send')
    e.setContent([2], { text: { subject: 'S', text: 'Hello {{name}}\n\nBye' } })
    e.setContentKind([2], 'blocks')
    expect(e.action([2])).toMatchObject({
      content: {
        blocks: {
          subject: 'S',
          body: [
            { block: 'paragraph', text: 'Hello {{name}}' },
            { block: 'paragraph', text: 'Bye' },
          ],
        },
      },
    })
    e.setContent([2], { text: { subject: 'S', text: 'Hi', html: '<p>Hi</p>' } })
    e.setContentKind([2], 'blocks')
    expect(e.action([2])).toMatchObject({ content: { text: { html: '<p>Hi</p>' } } })
    e.add([], 'notify')
    e.setContent([3], { template: { name: 'reminder', variables: [] } })
    expect(e.action([3])).not.toMatchObject({ content: { template: {} } })
    e.setContent([3], { blocks: { body: [] } })
    expect(e.action([3])).toMatchObject({ content: { blocks: { subject: '', body: [] } } })
    scope.stop()
  })

  it('starts each optional part as a field turns it on', () => {
    const { e, scope } = editor()
    e.setDailyTimes('25:00')
    expect(e.draft.value.trigger).toEqual({ on: 'sweep', schedule: 'daily 25:00' })
    e.setScheduleKind('every')
    expect(e.draft.value.trigger).toEqual({ on: 'sweep', schedule: 'every 15m' })
    e.setTrigger('event')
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

  it('words the server’s refusal by its code in the host’s language, its reason otherwise', async () => {
    const invalid = ref<Invalid | null>({ part: 'condition', code: 'time_zone', reason: 'no zone `Mars`' })
    const scope = effectScope()
    const e = scope.run(() =>
      useRuleEditor({
        definition: ref(rules[0]!.definition as Definition),
        catalogue,
        invalid,
        locale: 'es',
        messages: {
          es: {
            'refusal.time_zone': 'Zona horaria desconocida: {reason}',
            'refusal.unknown_fact': 'No existe el dato {name}.',
          },
        },
      }),
    )!
    expect(e.problemAt('condition')).toBe('Zona horaria desconocida: no zone `Mars`')
    invalid.value = { part: 'condition', code: 'condition', reason: '1:1: no' }
    await nextTick()
    expect(e.problemAt('condition')).toBe('1:1: no')
    // What it names that is not there, by its name.
    invalid.value = {
      part: 'condition',
      code: 'unknown_fact',
      reason: '`colour`: `orders` has no field or relation `colour`',
      unlisted: { kind: 'fact', name: 'colour' },
    }
    await nextTick()
    expect(e.problemAt('condition')).toBe('No existe el dato colour.')
    scope.stop()
  })

  it('shows the server’s refusal beside the part it names', async () => {
    const { e, scope, invalid } = editor()
    invalid.value = { part: 'actions[1].then[0].body', code: 'condition', reason: 'no' }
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
    expect(e.sentence.value.text).toBe(
      'When asked, for each row of customers: post in sales; email welcome@example.com; notify sales.',
    )
    scope.stop()
  })

  it('builds a calculated fact of the rule’s own, which its conditions name like any other', async () => {
    const welcome = ref(rules[2]!.definition as Definition)
    const { e, scope } = editor(welcome)
    e.addFact()
    expect(e.draft.value.facts).toEqual([
      { name: 'fact_1', formula: { aggregate: { function: 'count', list: 'orders_by_customer' } } },
    ])
    expect(e.problems.value).toEqual([])
    e.setWindow(0, [], '30d')
    expect(e.term(0, [])).toEqual({
      aggregate: { function: 'count', list: 'orders_by_customer', window: '30d', time: 'placed_at' },
    })
    // The filter is clauses about the rows' fields; one without its value
    // stays out of the rule and is named.
    const filter = e.filter(0, [])
    expect(e.filterFacts(0, []).map((f) => f.path)).toContain('status')
    filter.add('status')
    expect(e.problemAt('facts[0].formula.aggregate.filter')).toBe('Give status a value of its type.')
    filter.update(0, { op: 'eq', value: 'open' })
    expect(e.term(0, [])).toMatchObject({ aggregate: { filter: 'status == "open"' } })
    e.renameFact(0, 'open_30d')
    // Used in the condition as any fact, typed by its formula.
    expect(e.factOf('open_30d')).toMatchObject({ kind: 'calculated', valueType: 'int' })
    e.condition.add('open_30d')
    e.condition.update(0, { op: 'ge', value: 2 })
    expect(e.draft.value.condition).toBe('open_30d >= 2')
    e.renameFact(0, 'open_orders')
    expect(e.draft.value.condition).toBe('open_orders >= 2')
    await nextTick()
    expect(e.sentence.value.conditions[0]).toBe(
      'open_orders (the number of orders_by_customer where status is open whose placed_at is today or in the 30 days before) is at least 2',
    )
    expect(e.problems.value).toEqual([])

    // Arithmetic between it and another; each side kept or dropped.
    e.combine(0, [], 'divide')
    e.setFunction(0, [1], 'avg')
    expect(e.term(0, [1])).toEqual({
      aggregate: { function: 'avg', list: 'orders_by_customer', field: 'total' },
    })
    e.setTermKind(0, [1], 'number')
    e.setNumber(0, [1], '4')
    expect(e.draft.value.facts![0]!.formula).toMatchObject({
      divide: [{ aggregate: { function: 'count' } }, { number: 4 }],
    })
    e.setArithmetic(0, [], 'multiply')
    expect('multiply' in e.draft.value.facts![0]!.formula).toBe(true)
    e.setNumber(0, [1], '')
    expect(e.problemAt('facts[0].formula.multiply[1].number')).toBe('It is no number.')
    e.keepSide(0, [0])
    expect(e.draft.value.facts![0]!.formula).toMatchObject({ aggregate: { function: 'count' } })

    // What the crate would refuse is named where it is.
    e.setFunction(0, [], 'last')
    expect(e.term(0, [])).toMatchObject({
      aggregate: { function: 'last', field: 'total', time: 'placed_at' },
    })
    e.setWindow(0, [], 'xd')
    expect(e.problemAt('facts[0].formula.aggregate.window')).toBe('“xd” is no window of time.')
    expect(e.problemsInFact(0)).toEqual([])
    expect(e.problemAt('condition')).toBe('There is no fact open_orders.')
    e.setWindow(0, [], null)
    e.setFunction(0, [], 'count')
    e.addFact()
    e.renameFact(1, 'name')
    expect(e.problemAt('facts[1].name')).toBe('Another fact is named name already.')
    e.removeFact(1)
    expect(e.problems.value).toEqual([])
    expect(e.problemsByStep.value.only_if).toBe(0)
    e.removeFact(0)
    expect(e.draft.value.facts).toBeUndefined()
    expect(e.problemAt('condition')).toBe('There is no fact open_orders.')
    scope.stop()
  })

  it('offers the subject’s own fields as terms of a formula, numbers where arithmetic takes them', async () => {
    const definition = ref<Definition>({
      subject: 'orders',
      trigger: { on: 'manual' },
      guards: {},
      actions: [{ do: 'notify', audience: 'managers', content: { text: { subject: 'x', text: '-' } } }],
      time_zone: 'UTC',
    })
    const { e, scope } = editor(definition)
    e.addFact()
    e.setTermKind(0, [], 'field')
    expect(e.term(0, [])).toEqual({ field: 'customer_id' })
    expect(e.columnsAt(0, []).map((f) => f.path)).toEqual([
      'id',
      'customer_id',
      'total',
      'status',
      'placed_at',
    ])
    e.setColumn(0, [], 'total')
    e.combine(0, [], 'subtract')
    expect(e.columnsAt(0, [1]).map((f) => f.path)).toEqual(['customer_id', 'total'])
    e.setTermKind(0, [1], 'field')
    e.setColumn(0, [1], 'customer_id')
    e.renameFact(0, 'gap')
    expect(e.draft.value.facts).toEqual([
      { name: 'gap', formula: { subtract: [{ field: 'total' }, { field: 'customer_id' }] } },
    ])
    expect(e.factOf('gap')).toMatchObject({ kind: 'calculated', valueType: 'double' })
    e.condition.add('gap')
    e.condition.update(0, { op: 'gt', value: 500 })
    expect(e.draft.value.condition).toBe('gap > 500.0')
    expect(e.problems.value).toEqual([])
    await nextTick()
    expect(e.sentence.value.facts).toEqual(['gap is total minus customer_id'])
    // A text, where arithmetic takes a number, is named where it is.
    e.setColumn(0, [1], 'status')
    expect(e.problemAt('facts[0].formula.subtract[1].field')).toBe(
      'Arithmetic takes numbers, and this is not one.',
    )
    scope.stop()
  })

  it('shows the server’s refusal of a calculated fact beside the part it names', () => {
    const rule: Definition = {
      ...(rules[2]!.definition as Definition),
      facts: [{ name: 'n', formula: { aggregate: { function: 'count', list: 'orders_by_customer' } } }],
    }
    const invalid = ref<Invalid | null>({
      part: 'facts[0].formula.aggregate.list',
      code: 'condition',
      reason: 'refused',
    })
    const { e, scope } = editor(ref(rule), invalid)
    expect(e.problemAt('facts[0].formula.aggregate.list')).toBe('refused')
    expect(e.problemsInFact(0)).toEqual([])
    invalid.value = { part: 'facts[0].formula.divide[0]', code: 'condition', reason: 'elsewhere' }
    expect(e.problemsInFact(0)).toEqual([{ part: 'facts[0].formula.divide[0]', message: 'elsewhere' }])
    expect(e.problemsByStep.value.only_if).toBe(1)
    scope.stop()
  })

  it('shows the crate’s refusal of a key no rule has beside the calculated fact', () => {
    // `widow` for `window`: the crate refuses the key, at its path.
    expect(unknownKey.invalid.part).toBe('facts[0].formula.aggregate.widow')
    const { e, scope } = editor(ref(unknownKey.rule as Definition), ref<Invalid | null>(unknownKey.invalid))
    expect(e.problemsInFact(0)).toEqual([
      { part: 'facts[0].formula.aggregate.widow', message: unknownKey.invalid.reason },
    ])
    expect(e.problemsByStep.value.only_if).toBe(1)
    scope.stop()
  })

  it('names a fact as typed, and renames what names it once the name is done', () => {
    const rule: Definition = {
      ...(rules[2]!.definition as Definition),
      facts: [{ name: 'n', formula: { aggregate: { function: 'count', list: 'orders_by_customer' } } }],
      condition: 'n >= 2',
    }
    const { e, scope } = editor(ref(rule))
    for (const typed of ['na', 'nam', 'name', '', 'late']) e.setFactName(0, typed)
    expect(e.draft.value.facts![0]!.name).toBe('late')
    expect(e.draft.value.condition).toBe('n >= 2')
    e.renameFact(0, 'late', 'n')
    expect(e.draft.value.condition).toBe('late >= 2')
    expect(e.problems.value).toEqual([])
    scope.stop()
  })

  it('drops email-only subject and html when switching a text send action away from email', () => {
    const rule: Definition = {
      ...(rules[2]!.definition as Definition),
      actions: [
        {
          do: 'send',
          channel: 'email',
          to: '{{name}}',
          content: {
            text: {
              subject: 'Hello {{name}}',
              text: 'Plain body',
              html: '<p>{{missing_fact}}</p>',
            },
          },
        },
      ],
    }
    const { e, scope } = editor(ref(rule))
    expect(e.problemAt('actions[0].content.html')).not.toBeNull()
    // Staying on email keeps both subject and html.
    e.setChannel([0], 'email')
    expect(e.draft.value.actions[0]).toMatchObject({
      channel: 'email',
      content: { text: { subject: 'Hello {{name}}', text: 'Plain body', html: '<p>{{missing_fact}}</p>' } },
    })
    // Switching to WhatsApp drops email-only fields and clears the stale html problem.
    e.setChannel([0], 'whatsapp')
    expect(e.draft.value.actions[0]).toEqual({
      do: 'send',
      channel: 'whatsapp',
      to: '{{name}}',
      content: { text: { text: 'Plain body' } },
    })
    expect(e.problemAt('actions[0].content.html')).toBeNull()
    expect(e.problems.value).toEqual([])
    scope.stop()
  })

  it('resets the condition combinator back to all when every clause is removed', () => {
    const rule: Definition = {
      ...(rules[2]!.definition as Definition),
      condition: 'vip == true || orders_30d > 2',
    }
    const { e, scope } = editor(ref(rule))
    expect(e.condition.combinator.value).toBe('any')
    e.condition.remove(1)
    e.condition.remove(0)
    expect(e.draft.value.condition).toBeNull()
    expect(e.condition.combinator.value).toBe('all')
    e.condition.add('vip')
    e.condition.update(0, { op: 'is_true' })
    e.condition.add('orders_30d')
    e.condition.update(1, { op: 'gt', value: 2 })
    expect(e.draft.value.condition).toBe('vip == true && orders_30d > 2')
    scope.stop()
  })
})

describe('useRuleEditor, with the owner’s shared facts', () => {
  const sharedCatalogue: Catalogue = { ...catalogue, shared: sharedFacts.shared }
  const rule = (patch: Partial<Definition> = {}): Definition => ({
    subject: 'customers',
    trigger: { on: 'manual' },
    condition: 'spent_30d > 100.0',
    guards: {},
    actions: [
      { do: 'notify', audience: 'sales', content: { text: { subject: '{{spent_30d}}', text: '-' } } },
    ],
    time_zone: 'UTC',
    ...patch,
  })
  function shared(
    definition = ref(rule()),
    invalid = ref<Invalid | null>(null),
    shared = ref(sharedCatalogue),
  ) {
    const scope = effectScope()
    const e = scope.run(() => useRuleEditor({ definition, catalogue: shared, invalid, locale: 'en' }))!
    return { e, scope, definition, invalid, shared }
  }

  it('offers the shared facts beside the fields, and names those the rule uses', () => {
    const { e, scope } = shared()
    expect(e.factOf('spent_30d')).toMatchObject({ kind: 'calculated', valueType: 'double' })
    expect(e.factOf('district.customers_count')?.valueType).toBe('int')
    expect(e.problems.value).toEqual([])
    expect(e.sharedNamed.value.map((s) => s.name)).toEqual(['spent_30d'])
    // Two rules use it, this one among them.
    expect(e.others('spent_30d')).toBe(1)
    expect(e.canCopy('spent_30d')).toBe(true)
    expect(e.canCopy('customers_count')).toBe(false)
    scope.stop()
  })

  it('makes a fact for this rule alone, or for every rule, and says what to save', () => {
    const { e, scope } = shared(ref(rule({ condition: null, actions: [] })))
    e.addFact()
    e.renameFact(0, 'orders_ever')
    e.condition.setText('orders_ever > 1')
    expect(e.saving.value.create).toBeUndefined()
    expect(e.draft.value.facts?.map((f) => f.name)).toEqual(['orders_ever'])
    e.setShared(0, true)
    expect(e.draft.value.facts).toBeUndefined()
    expect(e.draft.value.condition).toBe('orders_ever > 1')
    expect(e.saving.value.create).toEqual([
      { subject: 'customers', name: 'orders_ever', formula: e.ownFacts.value[0]!.formula },
    ])
    expect(e.dirty.value).toBe(true)
    // A shared fact's name is the owner's alone; a fact of its own may not
    // take a shared one's.
    e.renameFact(0, 'spent_30d')
    expect(e.problemAt('facts[0].name')).toBe('A shared fact is named spent_30d already.')
    e.setShared(0, false)
    expect(e.problemAt('facts[0].name')).toBe('A shared fact is named spent_30d already.')
    e.renameFact(0, 'name')
    expect(e.problemAt('facts[0].name')).toBe('Another fact is named name already.')
    scope.stop()
  })

  it('changes a shared fact for every rule, its name kept, or copies it for this rule alone', () => {
    const { e, scope } = shared()
    e.changeShared('spent_30d')
    expect(e.factScope(0)).toEqual({ shared: true, changes: 'spent_30d' })
    e.setWindow(0, [], '60d')
    e.setFactName(0, 'other')
    e.setShared(0, false)
    expect(e.ownFacts.value[0]!.name).toBe('spent_30d')
    expect(e.saving.value.update).toEqual([
      {
        subject: 'customers',
        name: 'spent_30d',
        formula: { aggregate: { ...sharedFacts.shared[0]!.formula.aggregate, window: '60d' } },
        description: 'What the customer spent in the last 30 days.',
      },
    ])
    expect(e.draft.value).toEqual(rule())
    e.removeFact(0)
    expect(e.saving.value.update).toBeUndefined()

    e.copyShared('spent_30d')
    expect(e.draft.value.facts).toEqual([{ name: 'spent_30d_1', formula: sharedFacts.shared[0]!.formula }])
    expect(e.draft.value.condition).toBe('spent_30d_1 > 100.0')
    expect(e.draft.value.actions[0]).toMatchObject({ content: { text: { subject: '{{spent_30d_1}}' } } })
    expect(e.saving.value.update).toBeUndefined()
    expect(e.sharedNamed.value).toEqual([])
    scope.stop()
  })

  it('says what to save as the crate reads it, and shows its refusal at the fact', () => {
    const { definition: rule, create } = saving
    const editing = {
      ...rule,
      facts: [...rule.facts, { name: create[0]!.name, formula: create[0]!.formula }],
    }
    const { e, scope, invalid } = shared(ref(editing as Definition))
    e.setShared(1, true)
    expect(e.saving.value).toEqual({ definition: rule, create })
    invalid.value = savingInvalid
    expect(e.problemAt('facts[1].name')).toBe(savingInvalid.reason)
    scope.stop()
  })

  it('changes a shared fact of another subject the rule reaches, about that subject', () => {
    const { e, scope } = shared(ref(rule({ condition: 'district.customers_count > 1' })))
    expect(e.sharedNamed.value.map((s) => s.name)).toEqual(['spent_30d', 'customers_count'])
    expect(e.others('customers_count')).toBe(0)
    e.editShared('customers_count')
    expect(e.factScope(0)).toEqual({ shared: true, changes: 'customers_count', subject: 'districts' })
    expect(e.sharedNamed.value.map((s) => s.name)).toEqual(['spent_30d'])
    expect(e.listsAt(0).map((l) => l.path)).toContain('customers_by_district')
    expect(e.saving.value.update).toBeUndefined()
    // Its rows are the district's customers, dated by a field of theirs.
    e.setWindow(0, [], '30d')
    expect(e.ownFacts.value[0]!.formula).toMatchObject({ aggregate: { window: '30d', time: 'birthday' } })
    expect(e.problems.value).toEqual([])
    e.setWindow(0, [], null)
    e.filter(0, []).setText('vip == true')
    expect(e.problems.value).toEqual([])
    expect(e.saving.value.update).toEqual([
      {
        subject: 'districts',
        name: 'customers_count',
        formula: { aggregate: { function: 'count', list: 'customers_by_district', filter: 'vip == true' } },
      },
    ])
    expect(e.draft.value.facts).toBeUndefined()
    expect(e.factOf('district.customers_count')?.valueType).toBe('int')
    e.copyShared('customers_count')
    expect(e.ownFacts.value).toHaveLength(1)
    scope.stop()
  })

  it('lets go of a shared fact made here once the catalogue holds it, whatever the order of its keys', async () => {
    const { e, scope, shared: catalogueRef } = shared(ref(rule({ condition: null, actions: [] })))
    e.addFact()
    e.renameFact(0, 'paid_30d')
    e.setWindow(0, [], '30d')
    e.setFunction(0, [], 'sum')
    e.setShared(0, true)
    const made = e.saving.value.create![0]!
    expect(Object.keys((made.formula as { aggregate: object }).aggregate)).toEqual([
      'function',
      'list',
      'window',
      'time',
      'field',
    ])
    // The crate answers it in its own order.
    const {
      function: fn,
      list,
      field,
      window,
      time,
    } = (made.formula as { aggregate: Record<string, string> }).aggregate
    catalogueRef.value = {
      ...sharedCatalogue,
      shared: [
        ...sharedFacts.shared,
        { ...made, formula: { aggregate: { function: fn, list, field, window, time } } as never, rules: 0 },
      ],
    }
    await nextTick()
    expect(e.ownFacts.value).toEqual([])
    expect(e.dirty.value).toBe(false)
    scope.stop()
  })

  it('shows a refusal of a change beside the fact it changes, and keeps one opened open', async () => {
    const {
      e,
      scope,
      invalid,
      shared: catalogueRef,
    } = shared(ref(rule({ condition: 'spent_30d > 1.0 && district.customers_count > 1' })))
    // Opened and left as it was: not sent, and still open when the
    // catalogue is read again.
    e.changeShared('spent_30d')
    e.changeShared('customers_count')
    e.setWindow(1, [], null)
    e.filter(1, []).setText('vip == true')
    expect(e.saving.value.update?.map((f) => f.name)).toEqual(['customers_count'])
    invalid.value = { part: 'update[0].formula.aggregate.filter', code: 'condition', reason: 'no' }
    expect(e.problemAt('facts[1].formula.aggregate.filter')).toBe('no')
    catalogueRef.value = { ...sharedCatalogue, shared: [...sharedFacts.shared] }
    await nextTick()
    expect(e.ownFacts.value.map((f) => f.name)).toEqual(['spent_30d', 'customers_count'])
    scope.stop()
  })

  it('keeps a fact of its own a shared fact took the name of since it was saved', () => {
    const own = rule({
      facts: [
        { name: 'spent_30d', formula: { aggregate: { function: 'count', list: 'orders_by_customer' } } },
      ],
    })
    const { e, scope } = shared(ref(own))
    expect(e.problems.value).toEqual([])
    expect(e.factOf('spent_30d')?.valueType).toBe('int')
    expect(e.sharedNamed.value).toEqual([])
    scope.stop()
  })

  it('shows the server’s refusal of what it saves beside the fact, and lets go of what was saved', async () => {
    const { e, scope, invalid, shared: catalogueRef } = shared(ref(rule({ condition: 'orders_ever > 1' })))
    e.addFact()
    e.renameFact(0, 'orders_ever')
    e.setShared(0, true)
    invalid.value = { part: 'create[0].formula.aggregate.list', code: 'condition', reason: 'no list' }
    expect(e.problemAt('facts[0].formula.aggregate.list')).toBe('no list')
    invalid.value = { part: 'definition.condition', code: 'condition', reason: 'no fact' }
    expect(e.problemAt('condition')).toBe('no fact')
    // Saved, the catalogue has it: it is the owner's, and leaves the rule.
    catalogueRef.value = {
      ...sharedCatalogue,
      shared: [...sharedFacts.shared, { ...e.saving.value.create![0]!, rules: 1 }],
    }
    await nextTick()
    expect(e.ownFacts.value).toEqual([])
    expect(e.saving.value).toEqual({ definition: e.draft.value })
    expect(e.sharedNamed.value.map((s) => s.name)).toEqual(['spent_30d', 'orders_ever'])
    scope.stop()
  })
})

describe('useRuleEditor, as logic its host draws', () => {
  it('gives every event rule the application’s key, never a person’s', async () => {
    const eventKey = ref<{ body: string } | undefined>({ body: '/ids' })
    const definition = ref<Definition>({
      ...(rules[0]!.definition as Definition),
      trigger: { on: 'event', types: ['customer.created.v1'], key: { body: '/id' } },
    })
    const scope = effectScope()
    const e = scope.run(() => useRuleEditor({ definition, catalogue, eventKey, locale: 'en' }))!
    // One stored with another key is rewritten, and so needs saving.
    expect(e.draft.value.trigger).toMatchObject({ key: { body: '/ids' } })
    expect(e.dirty.value).toBe(true)
    e.setTrigger('sweep')
    e.setTrigger('event')
    expect(e.draft.value.trigger).toEqual({ on: 'event', types: [], key: { body: '/ids' } })
    eventKey.value = undefined
    await nextTick()
    expect(e.draft.value.trigger).toMatchObject({ key: 'subject' })
    expect('setEventKey' in e || 'setKeyKind' in e).toBe(false)
    scope.stop()
  })

  it("keeps the application's key for a rule listening to a registered business event", async () => {
    const registered = {
      ...catalogue,
      events: [
        ...(catalogue.events ?? []),
        {
          type: 'customer.promoted.v1',
          subject: 'customers',
          label: 'Promoted',
          key: { body: '/ids' },
          owner: { body: '/tenant' },
        },
      ],
    }
    const definition = ref<Definition>({
      ...(rules[0]!.definition as Definition),
      trigger: { on: 'event', types: ['customer.created.v1'], key: 'subject' },
    })
    const scope = effectScope()
    const e = scope.run(() => useRuleEditor({ definition, catalogue: registered, locale: 'en' }))!
    expect(e.events.value.map((x) => x.type)).toContain('customer.promoted.v1')
    // The engine reads the registered type at its own key; the rule's key
    // stays the application's, which its other types are read at.
    e.toggleEvent('customer.promoted.v1', true)
    expect(e.draft.value.trigger).toEqual({
      on: 'event',
      types: ['customer.created.v1', 'customer.promoted.v1'],
      key: 'subject',
    })
    e.setEvents(['customer.promoted.v1'])
    expect(e.draft.value.trigger).toMatchObject({ key: 'subject' })
    definition.value = {
      ...definition.value,
      trigger: { on: 'event', types: ['customer.promoted.v1'], key: { body: '/ids' } },
    }
    await nextTick()
    expect(e.draft.value.trigger).toMatchObject({ key: 'subject' })
    scope.stop()
  })

  it('says each step, and each action, on its own', () => {
    const said = (definition: Definition, messages?: Record<string, string>) => {
      const scope = effectScope()
      const e = scope.run(() =>
        useRuleEditor({
          definition: ref(definition),
          catalogue: { facts: listing },
          messages: messages && { en: messages },
          locale: 'en',
        }),
      )!
      const steps = { ...e.stepSentence.value }
      const actions = definition.actions.map((_, i) => e.actionSentence([i]))
      scope.stop()
      return { steps, actions }
    }
    const [sweep, event, manual] = rules.map((r) => r.definition as Definition)

    // A sweep: when, about what, and that it fires as the condition becomes
    // true; its conditions, actions with what runs after them, its limits.
    expect(said(sweep!)).toEqual({
      steps: {
        when: 'Every day at 09:00, for each row of customers, once each time that becomes true.',
        only_if: 'Where vip, district.name is North or South, and orders_30d is 0.',
        ask: 'The AI is not asked.',
        do: 'Generate statement, and email accounts@example.com; after 3 days, if orders_30d is 0, notify sales.',
        limits:
          'Never more than once in 7 days for one row, at most 500 rows a run, and no messages from 21:00 to 08:00.',
      },
      actions: [
        'Generate statement, and email accounts@example.com.',
        'After 3 days, if orders_30d is 0, notify sales.',
      ],
    })
    // An event, an ask, an approval and what runs once approved.
    expect(said(event!)).toEqual({
      steps: {
        when: 'When order.placed.v1 comes, for each row of orders.',
        only_if: 'Where total is more than 1,000 and status is open.',
        ask: 'If the AI answers yes, at least 80% sure, to “Does an order of total look like a mistake?”.',
        do: 'Ask managers for approval, and once approved run hold_order; ask the AI, and send +5215512345678 a WhatsApp message with the template order_note.',
        limits: 'At most 20 times an hour.',
      },
      actions: [
        'Ask managers for approval, and once approved run hold_order.',
        'Ask the AI, and send +5215512345678 a WhatsApp message with the template order_note.',
      ],
    })
    // Nothing to say: every row, no AI, no limits.
    expect(said(manual!).steps).toMatchObject({
      only_if: 'For every row.',
      ask: 'The AI is not asked.',
      limits: 'No limits.',
    })
    // A host words each step apart from the whole sentence.
    expect(
      said(event!, {
        'sentence.step.when': '{when}',
        'sentence.step.only_if': 'Only if {conditions}.',
        'sentence.step.limits': 'Limited: {limits}.',
      }).steps,
    ).toMatchObject({
      when: 'When order.placed.v1 comes',
      only_if: 'Only if total is more than 1,000 and status is open.',
      limits: 'Limited: at most 20 times an hour.',
    })
    expect(said(sweep!, { 'sentence.step.when.enters': '{when} ({enters})' }).steps.when).toBe(
      'Every day at 09:00 (once each time that becomes true)',
    )
  })

  it('refuses an application event key that is no JSON pointer', () => {
    const scope = effectScope()
    expect(() =>
      scope.run(() =>
        useRuleEditor({
          definition: ref(rules[1]!.definition as Definition),
          catalogue,
          eventKey: { body: 'ids' },
        }),
      ),
    ).toThrow(/eventKey\.body "ids" is no JSON pointer/)
    scope.stop()
  })

  it('lists the problems of a step, its actions’ among them', () => {
    const { e, scope } = editor()
    e.add([], 'notify')
    const all = e.problemsInStep('do')
    expect(all.length).toBeGreaterThan(0)
    expect(all.every((p) => p.part.startsWith('actions['))).toBe(true)
    expect(e.problemsLeft('do')).toEqual([])
    expect(e.problemsInStep('when')).toEqual([])
    scope.stop()
  })

  it('offers the subjects in the host’s groups, and one tree of facts from a subject', () => {
    const groups = ref<Catalogue>({
      ...catalogue,
      groups: [{ name: 'sales', label: 'Sales', subjects: ['orders', 'nowhere'] }],
    })
    const scope = effectScope()
    const e = scope.run(() =>
      useRuleEditor({ definition: ref(rules[0]!.definition as Definition), catalogue: groups, locale: 'en' }),
    )!
    const [first, rest] = e.subjectChoices.value
    expect(first).toEqual({ name: 'sales', label: 'Sales', description: null, subjects: ['orders'] })
    expect(rest!.name).toBeNull()
    expect(rest!.subjects).toContain('customers')
    expect(rest!.subjects).not.toContain('orders')
    const tree = e.factChoices()
    expect(tree.subject).toBe('customers')
    expect(tree.fields.map((f) => f.path)).toEqual(expect.arrayContaining(['name', 'vip']))
    expect(tree.fields.every((f) => f.via.length === 0)).toBe(true)
    // The application's calculated fact is one of its facts, made by no one.
    expect(tree.fields.map((f) => f.path)).toContain('orders_30d')
    expect(tree.calculated).toEqual([])
    const district = tree.related.find((b) => b.path === 'district')!
    expect(district.facts.map((f) => f.path)).toContain('district.name')
    expect(e.factChoices('orders').related.map((b) => b.path)).toContain('customer.district')
    e.addFact()
    const own = e.ownFacts.value.at(-1)!.name
    expect(e.factChoices().calculated).toContainEqual(
      expect.objectContaining({ fact: expect.objectContaining({ path: own }), shared: false }),
    )
    scope.stop()
  })

  it('marks the shared calculated facts apart from the rule’s own', () => {
    const scope = effectScope()
    const e = scope.run(() =>
      useRuleEditor({
        definition: ref(rules[0]!.definition as Definition),
        catalogue: { ...catalogue, shared: sharedFacts.shared },
        locale: 'en',
      }),
    )!
    const shared = e.factChoices().calculated.filter((c) => c.shared)
    expect(shared.length).toBeGreaterThan(0)
    for (const c of shared) expect(sharedFacts.shared.map((f) => f.name)).toContain(c.fact.name)
    scope.stop()
  })

  it('offers the actions by intent, the operations as what they do to a record', () => {
    const scope = effectScope()
    const e = scope.run(() =>
      useRuleEditor({
        definition: ref(rules[0]!.definition as Definition),
        catalogue: {
          ...catalogue,
          operations: [
            ...catalogue.operations!,
            { name: 'open_ticket', subject: 'tickets', method: 'create', label: 'Open a ticket' },
            { name: 'flag_customer', subject: 'customers', method: 'update' },
            { name: 'add_note', method: 'create', label: 'Add a note' },
            { name: 'hold_order', subject: 'orders', method: 'update' },
          ],
        },
        names: { record: (subject: string) => subject.replace(/s$/, '') },
        locale: 'en',
      }),
    )!
    const groups = e.actionChoices.value
    expect(groups.map((g) => g.intent)).toEqual(['communicate', 'change', 'decide'])
    expect(groups.map((g) => g.label)).toEqual(['Tell someone', 'Change data', 'Wait and decide'])
    expect(groups[0]!.choices.map((c) => c.kind)).toEqual(['notify', 'send', 'document'])
    expect(groups[0]!.choices[0]!.description).toBe('Send an in-app notice to a team or person.')
    const change = groups[1]!.choices
    // A create of another subject is offered on a customer rule, labelled with
    // what it makes; an update of another subject is not.
    expect(change.map((c) => [c.operation, c.label, c.subject ?? null])).toEqual([
      ['tag_customer', 'tag_customer', 'customers'],
      ['open_ticket', 'Create a ticket', 'tickets'],
      ['flag_customer', 'Change this customer', 'customers'],
      ['add_note', 'Add a note', null],
    ])
    expect(change[1]!.description).toBe('Open a ticket')
    expect(change[2]).toMatchObject({ kind: 'execute', method: 'update' })
    expect(groups[2]!.choices.map((c) => c.kind)).toEqual(['ask', 'follow_up', 'approval'])
    const before = e.draft.value.actions.length
    e.addChoice([], change[2]!)
    expect(e.draft.value.actions[before]).toEqual({ do: 'execute', operation: 'flag_customer', input: {} })
    e.addChoice([], change[1]!)
    expect(e.draft.value.actions[before + 1]).toMatchObject({ do: 'execute', operation: 'open_ticket' })
    scope.stop()
  })

  it('offers no document when the host lists none, and any operation when it lists none', () => {
    const scope = effectScope()
    const e = scope.run(() =>
      useRuleEditor({
        definition: ref(rules[0]!.definition as Definition),
        catalogue: { facts: listing, documents: [] },
        locale: 'en',
      }),
    )!
    const kinds = e.actionChoices.value.flatMap((g) => g.choices.map((c) => c.kind))
    expect(kinds).not.toContain('document')
    expect(kinds).toContain('execute')
    scope.stop()
  })
})
