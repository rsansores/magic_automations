import { describe, expect, it } from 'vitest'
import rules from './contract/fixtures/rules.js'
import versions from './contract/fixtures/versions.js'
import { ruleRow, searchRules, stateOf, statusOf, versionRows } from './rules.js'

describe('the list of rules', () => {
  it('shows each rule’s subject, trigger, actions, AI and state', () => {
    expect(
      rules.map(ruleRow).map((r) => [r.name, r.subject, r.trigger.on, r.actions, r.asksAi, r.state]),
    ).toEqual([
      [
        'Lapsed VIP customers',
        'customers',
        'sweep',
        ['document', 'send', 'follow_up', 'notify'],
        false,
        'active',
      ],
      ['Big orders the AI doubts', 'orders', 'event', ['approval', 'execute', 'ask', 'send'], true, 'halted'],
      ['Welcome', 'customers', 'manual', ['send', 'notify'], false, 'archived'],
    ])
    expect(stateOf({ active: false, halted: true })).toBe('halted')
    expect(stateOf({ active: false, halted: false, archived_at: null })).toBe('inactive')
    expect(stateOf({ active: false, halted: true, archived_at: '2026-12-01T10:30:00Z' })).toBe('archived')
    expect(rules.map(statusOf)).toEqual(['live', 'live', 'archived'])
  })

  it('is searched by name and subject, case and accents aside', () => {
    const rows = rules.map(ruleRow)
    expect(searchRules(rows, 'ORDERS ái').map((r) => r.id)).toEqual([2])
    expect(searchRules(rows, 'customers').map((r) => r.id)).toEqual([1, 3])
    expect(searchRules(rows, '  ')).toHaveLength(3)
    expect(searchRules(rows, 'clientes')).toEqual([])
    expect(
      searchRules(rows, 'clientes', (s) => (s === 'customers' ? 'Clientes' : s)).map((r) => r.id),
    ).toEqual([1, 3])
  })
})

describe('a rule’s versions', () => {
  it('are the latest first, each with the steps it changed', () => {
    expect(versionRows(versions).map((v) => [v.version, v.by, v.changed, v.current])).toEqual([
      [3, 'bob', ['limits'], true],
      [2, 'ann', ['limits'], false],
      [1, null, null, false],
    ])
    expect(versionRows(versions, 2).find((v) => v.current)?.version).toBe(2)
    expect(versionRows(versions).map((v) => v.renamed.map((r) => [r.from, r.to]))).toEqual([
      [['spent_7d', 'spent_week']],
      [],
      [],
    ])
  })
})
