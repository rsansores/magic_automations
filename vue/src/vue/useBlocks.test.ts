import { effectScope, ref } from 'vue'
import { describe, expect, it } from 'vitest'
import listing from '../core/contract/fixtures/listing.js'
import type { Definition } from '../core/contract/types.js'
import { emptyDefinition } from '../core/rule.js'
import { useBlocks } from './useBlocks.js'
import { useRuleEditor } from './useRuleEditor.js'

function blocks(definition: Definition) {
  const scope = effectScope()
  const made = scope.run(() => {
    const e = useRuleEditor({
      definition: ref(definition),
      catalogue: { facts: listing },
      invalid: ref(null),
      locale: 'en',
    })
    return { e, b: useBlocks(e, [0]) }
  })!
  return { ...made, scope }
}

const message: Definition = {
  ...emptyDefinition('customers'),
  actions: [
    {
      do: 'send',
      channel: 'email',
      to: 'a@b.c',
      content: { text: { subject: 'Hi', text: 'One\n\nTwo {{name}}' } },
    },
  ],
}

describe('useBlocks', () => {
  it('writes a text as its paragraphs, and keeps its subject', () => {
    const { e, b, scope } = blocks(message)
    expect(b.active.value).toBe(false)
    b.start()
    expect(b.active.value).toBe(true)
    expect(b.subject.value).toBe('Hi')
    expect(b.body.value).toEqual([
      { block: 'paragraph', text: 'One' },
      { block: 'paragraph', text: 'Two {{name}}' },
    ])
    expect(e.draft.value.actions[0]).toMatchObject({ content: { blocks: { subject: 'Hi' } } })
    scope.stop()
  })

  it('adds, removes, moves and changes blocks and rows, each in the draft', () => {
    const { e, b, scope } = blocks(message)
    b.start()
    b.add('heading', 0)
    b.setText({ block: 0, field: 'text' }, 'Order')
    b.add('table')
    b.updateRow(3, 0, { label: 'Name', value: '{{name}}' })
    b.addRow(3)
    b.setText({ block: 3, row: 1, field: 'label' }, 'Code')
    b.add('button')
    b.setText({ block: 4, field: 'url' }, 'https://example.com')
    b.setText({ block: 4, field: 'label' }, 'Open')
    b.move(4, -4)
    b.remove(2)
    b.removeRow(3, 1)
    expect(b.body.value.map((x) => x.block)).toEqual(['button', 'heading', 'paragraph', 'table'])
    expect(b.textAt({ block: 0, field: 'label' })).toBe('Open')
    expect(b.textAt({ block: 3, row: 0, field: 'value' })).toBe('{{name}}')
    expect(b.text.value).toBe('Open: https://example.com\n\nOrder\n\nTwo {{name}}\n\nName: {{name}}')
    const action = e.draft.value.actions[0]!
    expect(action.do === 'send' && 'blocks' in action.content && action.content.blocks.body).toEqual(
      b.body.value,
    )
    b.setSubject('  ')
    expect(b.subject.value).toBe('')
    expect(action.do === 'send' && 'blocks' in action.content).toBe(true)
    scope.stop()
  })

  it('puts a fact’s value in a text, and says what is wrong where it is', () => {
    const { b, scope } = blocks(message)
    b.start()
    const caret = b.insert({ block: 0, field: 'text' }, 'name', { caret: 3 })
    expect(b.textAt({ block: 0, field: 'text' })).toBe('One{{name}}')
    expect(caret).toBe(11)
    b.insert({ block: 1, field: 'text' }, 'nope', { format: 'money' })
    expect(b.textAt({ block: 1, field: 'text' })).toBe('Two {{name}}{{nope | money}}')
    expect(b.problemAt({ block: 1, field: 'text' })).toMatch(/nope/)
    expect(b.problemAt({ block: 0, field: 'text' })).toBeNull()
    b.add('table')
    b.removeRow(2, 0)
    expect(b.rowsProblem(2)).not.toBeNull()
    b.add('button')
    b.setText({ block: 3, field: 'url' }, 'javascript:x')
    expect(b.problemAt({ block: 3, field: 'url' })).not.toBeNull()
    expect(b.partAt({ block: 3, field: 'url' })).toBe('actions[0].content.body[3].url')
    scope.stop()
  })

  it('a notice is written as blocks as a message is', () => {
    const { e, b, scope } = blocks({
      ...emptyDefinition('customers'),
      actions: [{ do: 'notify', audience: 'sales', content: { text: { subject: 'T', text: 'b' } } }],
    })
    b.start()
    b.add('table')
    expect(e.draft.value.actions[0]).toMatchObject({ do: 'notify', content: { blocks: { subject: 'T' } } })
    b.setSubject('')
    expect(e.draft.value.actions[0]).toMatchObject({ content: { blocks: { subject: '' } } })
    expect(b.problemAt('subject')).not.toBeNull()
    scope.stop()
  })

  it('leaves a text with HTML as it is until told to drop the HTML', () => {
    const { e, b, scope } = blocks({
      ...message,
      actions: [
        {
          ...message.actions[0]!,
          content: { text: { text: 'a', html: '<p>a</p>' } },
        } as Definition['actions'][number],
      ],
    })
    expect(b.hasHtml.value).toBe(true)
    expect(b.start()).toBe(false)
    expect(b.active.value).toBe(false)
    expect(e.draft.value.actions[0]).toMatchObject({ content: { text: { html: '<p>a</p>' } } })
    expect(b.start({ dropHtml: true })).toBe(true)
    expect(b.body.value).toEqual([{ block: 'paragraph', text: 'a' }])
    scope.stop()
  })
})
