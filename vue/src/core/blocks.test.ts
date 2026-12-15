import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import {
  addBlock,
  addRow,
  asBlocks,
  blocksHtml,
  blocksOf,
  blocksText,
  insertValue,
  moveBlock,
  moveRow,
  newBlock,
  removeBlock,
  removeRow,
  updateBlock,
  updateRow,
} from './blocks.js'
import { isLink, problemsOf } from './check.js'
import type { Catalogue } from './catalogue.js'
import listing from './contract/fixtures/listing.js'
import rules from './contract/fixtures/rules.js'
import type { Block, Definition } from './contract/types.js'
import { emptyDefinition } from './rule.js'

const catalogue: Catalogue = { facts: listing }
const heading: Block = { block: 'heading', text: 'Hi {{name}}' }
const table: Block = { block: 'table', rows: [{ label: 'Name', value: '{{name}}' }] }
const button: Block = { block: 'button', label: 'Open', url: 'https://example.com/{{id}}' }

describe('blocks', () => {
  it('are added, removed and moved, each change a new list', () => {
    const body = [heading, table]
    const added = addBlock(body, 'button', 1)
    expect(added.map((b) => b.block)).toEqual(['heading', 'button', 'table'])
    expect(body).toEqual([heading, table])
    expect(addBlock(body, 'paragraph').at(-1)).toEqual({ block: 'paragraph', text: '' })
    expect(removeBlock(added, 1)).toEqual(body)
    expect(moveBlock(body, 0, 1)).toEqual([table, heading])
    expect(moveBlock(body, 0, -1)).toEqual(body)
    expect(moveBlock(body, 1, 5)).toEqual(body)
    expect(newBlock('table')).toEqual({ block: 'table', rows: [{ label: '', value: '' }] })
  })

  it('change only the fields their kind has', () => {
    expect(updateBlock([heading], 0, { text: 'Bye' })).toEqual([{ block: 'heading', text: 'Bye' }])
    expect(updateBlock([button], 0, { url: 'mailto:a@b.c' })).toEqual([
      { block: 'button', label: 'Open', url: 'mailto:a@b.c' },
    ])
    expect(updateBlock([heading], 0, { label: 'x' })).toEqual([heading])
  })

  it('a table’s rows are added, changed, moved and removed', () => {
    let body = addRow([table], 0)
    expect(body[0]).toEqual({
      block: 'table',
      rows: [
        { label: 'Name', value: '{{name}}' },
        { label: '', value: '' },
      ],
    })
    body = updateRow(body, 0, 1, { label: 'Total', value: '{{total | money}}' })
    body = moveRow(body, 0, 1, -1)
    expect(body[0]).toMatchObject({ rows: [{ label: 'Total' }, { label: 'Name' }] })
    expect(removeRow(body, 0, 0)).toEqual([table])
    expect(addRow([heading], 0)).toEqual([heading])
  })

  it('a fact’s value is put where the caret is, written as its format', () => {
    expect(insertValue('Hello !', 'name', { caret: 6 })).toEqual({ text: 'Hello {{name}}!', caret: 14 })
    expect(insertValue('Total ', 'total', { format: 'money' })).toEqual({
      text: 'Total {{total | money}}',
      caret: 23,
    })
    expect(insertValue('x', 'id', { caret: 99 }).text).toBe('x{{id}}')
  })

  it('a text becomes paragraphs, and blocks the crate’s text', () => {
    expect(blocksOf('One\nline\n\n  Two  \n\n')).toEqual([
      { block: 'paragraph', text: 'One\nline' },
      { block: 'paragraph', text: 'Two' },
    ])
    expect(blocksOf('  ')).toEqual([{ block: 'paragraph', text: '' }])
    expect(asBlocks({ text: { subject: 'S', text: 'a\n\nb' } })).toEqual({
      blocks: { subject: 'S', body: blocksOf('a\n\nb') },
    })
    expect(asBlocks({ text: { subject: 'S', text: 'a', html: '<p>a</p>' } })).toEqual({
      blocks: { subject: 'S', body: blocksOf('a') },
    })
    expect(asBlocks({ template: { name: 't', variables: [] } })).toEqual({
      blocks: { body: [{ block: 'paragraph', text: '' }] },
    })
    expect(blocksText([heading, table, button])).toBe(
      'Hi {{name}}\n\nName: {{name}}\n\nOpen: https://example.com/{{id}}',
    )
  })

  it('a button goes to a web page or an address', () => {
    for (const fine of ['https://a.b', 'HTTP://a.b', 'mailto:a@b.c']) expect(isLink(fine)).toBe(true)
    for (const not of ['https://', 'ftp://a.b', 'javascript:x', '//a.b', '']) expect(isLink(not)).toBe(false)
  })

  it('are checked as the crate checks them', () => {
    const send = (body: Block[]): Definition => ({
      ...emptyDefinition('customers'),
      actions: [{ do: 'send', channel: 'email', to: 'a@b.c', content: { blocks: { subject: 'S', body } } }],
    })
    const parts = (definition: Definition) => problemsOf(definition, catalogue).map((p) => [p.part, p.code])
    expect(parts(send([heading, table, button]))).toEqual([])
    expect(parts(send([]))).toEqual([['actions[0].content.body', 'no_blocks']])
    expect(parts(send([{ block: 'table', rows: [] }]))).toEqual([
      ['actions[0].content.body[0].rows', 'no_blocks'],
    ])
    expect(parts(send([{ block: 'button', label: 'Go', url: 'javascript:alert(1)' }]))).toEqual([
      ['actions[0].content.body[0].url', 'link'],
    ])
    expect(parts(send([{ block: 'paragraph', text: '{{nope}}' }]))).toEqual([
      ['actions[0].content.body[0].text', 'placeholder'],
    ])
    const notice = (
      content: Extract<Definition['actions'][number], { do: 'notify' }>['content'],
    ): Definition => ({
      ...emptyDefinition('customers'),
      actions: [{ do: 'notify', audience: 'sales', content }],
    })
    expect(parts(notice({ blocks: { subject: 'S', body: [heading] } }))).toEqual([])
    expect(parts(notice({ blocks: { subject: ' ', body: [heading] } }))).toEqual([
      ['actions[0].content.subject', 'empty'],
    ])
    expect(parts(send(Array.from({ length: 65 }, () => heading)))).toEqual([
      ['actions[0].content.body', 'too_many'],
    ])
    expect(
      parts(send([{ block: 'table', rows: Array.from({ length: 65 }, () => ({ label: 'l', value: 'v' })) }])),
    ).toEqual([['actions[0].content.body[0].rows', 'too_many']])
  })

  it('the crate’s fixture written as blocks checks', () => {
    const welcome = rules.find((r) => r.name === 'Welcome')!.definition as Definition
    expect(welcome.actions.some((a) => a.do === 'send' && 'blocks' in a.content)).toBe(true)
    expect(problemsOf(welcome, catalogue)).toEqual([])
  })
})

describe('blocksHtml', () => {
  // The crate's own test message and values (`engine/template.rs`), and
  // the HTML it holds them to: the package writes the same bytes.
  const order: Block[] = [
    { block: 'heading', text: 'Order {{id}}' },
    { block: 'paragraph', text: 'Hello {{customer.name}},\nyour order is on its way.' },
    {
      block: 'table',
      rows: [
        { label: 'Total', value: '{{total}}' },
        { label: 'Address', value: '{{address}}' },
      ],
    },
    { block: 'button', label: 'Track it', url: 'https://example.com/orders/{{id}}' },
  ]
  const values = {
    id: '42',
    'customer.name': 'Ann <b>&</b> Bo',
    total: '$1,250.00',
    address: '"Main" St. 1',
  }

  it('is the HTML the crate sends', () => {
    const snapshot = readFileSync(
      new URL('../../../src/engine/snapshots/blocks.html', import.meta.url),
      'utf8',
    )
    expect(blocksHtml(order, values)).toBe(snapshot)
  })

  it('leaves a name it is not given as written, escaped', () => {
    const html = blocksHtml([{ block: 'paragraph', text: '{{total | money}} <now>' }])
    expect(html).toContain('>{{total | money}} &lt;now&gt;</p>')
    expect(blocksHtml([])).toBe('')
  })

  it('fills a link as the crate does: a leading name as the link, any other value encoded', () => {
    const link = (url: string, vals: Record<string, string>) =>
      /href="([^"]*)"/.exec(blocksHtml([{ block: 'button', label: 'Go', url }], vals))?.[1]
    expect(link('{{doc}}', { doc: 'https://example.com/a?b=1&c=2' })).toBe(
      'https://example.com/a?b=1&amp;c=2',
    )
    expect(link(' https://example.com/?q={{name}} ', { name: 'Ann & Bo/ñ' })).toBe(
      'https://example.com/?q=Ann%20%26%20Bo%2F%C3%B1',
    )
    expect(link('https://example.com/{{id}}', {})).toBe('https://example.com/{{id}}')
  })
})
