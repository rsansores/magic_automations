import { describe, expect, it } from 'vitest'
import formats from './contract/fixtures/formats.js'
import rules from './contract/fixtures/rules.js'
import type { Definition } from './contract/types.js'
import {
  actionAt,
  addAction,
  changedSteps,
  keyText,
  sameDefinition,
  emptyDefinition,
  moveAction,
  newAction,
  partOf,
  pathOf,
  placeholdersAt,
  placeholdersIn,
  formattedIn,
  formatsOf,
  FORMATS,
  partIn,
  removeAction,
  replaceAction,
  stepOf,
  walkActions,
  ACTION_KINDS,
} from './rule.js'

const lapsed = rules[0]!.definition as Definition
const doubtful = rules[1]!.definition as Definition

describe('a rule’s actions', () => {
  it('are a tree: what runs after an action is inside it', () => {
    expect(walkActions(lapsed).map(({ action, path }) => [action.do, partOf(path)])).toEqual([
      ['document', 'actions[0]'],
      ['send', 'actions[0].then[0]'],
      ['follow_up', 'actions[1]'],
      ['notify', 'actions[1].then[0]'],
    ])
    expect(actionAt(lapsed, [1, 0])?.do).toBe('notify')
    expect(actionAt(lapsed, [2])).toBeUndefined()
    expect(actionAt(lapsed, [0, 0, 0])).toBeUndefined()
  })

  it('are added, replaced, moved and removed anywhere, the rule given left as it was', () => {
    const before = JSON.stringify(lapsed)
    let rule = addAction(lapsed, [1], newAction('notify'))
    expect(actionAt(rule, [1, 1])?.do).toBe('notify')
    rule = addAction(rule, [], newAction('execute'), 0)
    expect(rule.actions.map((a) => a.do)).toEqual(['execute', 'document', 'follow_up'])
    rule = moveAction(rule, [0], 5)
    expect(rule.actions.map((a) => a.do)).toEqual(['document', 'follow_up', 'execute'])
    rule = moveAction(rule, [1, 1], -1)
    expect(actionAt(rule, [1, 0])).toEqual(newAction('notify'))
    rule = replaceAction(rule, [1, 0], newAction('approval'))
    expect(actionAt(rule, [1, 0])?.do).toBe('approval')
    rule = removeAction(rule, [1])
    expect(rule.actions.map((a) => a.do)).toEqual(['document', 'execute'])
    expect(JSON.stringify(lapsed)).toBe(before)
  })

  it('each start empty, of every kind', () => {
    for (const kind of ACTION_KINDS) expect(newAction(kind).do).toBe(kind)
    expect(emptyDefinition('orders')).toEqual({
      subject: 'orders',
      trigger: { on: 'manual' },
      guards: {},
      actions: [],
      time_zone: 'UTC',
    })
  })
})

describe('a part of a rule', () => {
  it('is in the step and the action the crate names it by', () => {
    expect(pathOf('actions[0].then[12].content.variables[1]')).toEqual([0, 12])
    expect(pathOf('actions[3]')).toEqual([3])
    expect(pathOf('actions')).toBeNull()
    expect(pathOf('condition')).toBeNull()
    expect(
      [
        'subject',
        'trigger.types[0]',
        'time_zone',
        'condition',
        'ask.facts[1]',
        'actions[0].to',
        'guards.cooldown',
      ].map(stepOf),
    ).toEqual(['when', 'when', 'when', 'only_if', 'ask', 'do', 'limits'])
    expect(partIn('actions[0].then[1].to', [0, 1])).toBe(true)
    expect(partIn('actions[0].then[1]', [0, 1])).toBe(true)
    expect(partIn('actions[0].then[1].to', [0])).toBe(false)
    expect(partIn('condition', [0])).toBe(false)
  })
})

describe('what a text may use', () => {
  it('is what the AI extracted, and in what runs after them an answer’s words and a document', () => {
    expect(placeholdersAt(doubtful, [0])).toEqual(['ai.reason'])
    expect(placeholdersAt(doubtful, [1, 0])).toEqual(['ai.reason', 'ai.answer'])
    expect(placeholdersAt(lapsed, [0, 0])).toEqual(['document.name', 'document.url'])
    expect(placeholdersAt(lapsed, [1, 0])).toEqual([])
    expect(placeholdersIn('{{name}} owes {{ balance }}, {{name}}')).toEqual(['name', 'balance'])
    // As magic_channels reads them: from a `{{` to the first `}}`.
    expect(placeholdersIn('{{{name}}}')).toEqual(['{name'])
    expect(placeholdersIn('{{a}b}} {{open')).toEqual(['a}b'])
    // A format is the placeholder's, not its name's.
    expect(placeholdersIn('{{ balance | money }} {{balance}} {{balance|percent}}')).toEqual(['balance'])
    expect(formattedIn('{{ balance | money }} {{balance}} {{balance|money}} {{a |}} {{b|c|d}}')).toEqual([
      { name: 'balance', format: 'money' },
      { name: 'balance' },
      { name: 'a', format: '' },
      { name: 'b', format: 'c|d' },
    ])
    // A field named `answer` gives no `ai.answer`: that is an answer's words.
    const answer = { ...doubtful, ask: { ...doubtful.ask!, fields: ['answer', 'why'] } }
    expect(placeholdersAt(answer, [0])).toEqual(['ai.why'])
  })
})

describe('two definitions', () => {
  it('are the same when they say the same thing', () => {
    expect(sameDefinition({ ...lapsed, ask: null }, lapsed)).toBe(true)
    expect(
      sameDefinition(
        { ...lapsed, guards: { max_per_run: 500, cooldown: '7d', quiet_hours: lapsed.guards.quiet_hours } },
        lapsed,
      ),
    ).toBe(true)
    expect(sameDefinition({ ...lapsed, condition: 'vip' }, lapsed)).toBe(false)
    expect(keyText(['a', 1, null])).toBe('a, 1, null')
  })
})

describe('two versions', () => {
  it('differ by the steps they changed', () => {
    expect(changedSteps(lapsed, lapsed)).toEqual([])
    expect(changedSteps(lapsed, { ...lapsed, condition: null, guards: {} })).toEqual(['only_if', 'limits'])
    expect(changedSteps(lapsed, doubtful)).toEqual(['when', 'only_if', 'ask', 'do', 'limits'])
  })
})

describe('the formats', () => {
  it('are the crate’s, each of the types it writes', () => {
    expect([...FORMATS]).toEqual(formats)
    expect(formatsOf('double')).toEqual(['number', 'money', 'percent'])
    expect(formatsOf('int')).toEqual(['number', 'money', 'percent'])
    expect(formatsOf('timestamp')).toEqual(['date', 'datetime'])
    expect(formatsOf('string')).toEqual([])
    expect(formatsOf(null)).toEqual([])
  })
})
