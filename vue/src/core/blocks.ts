// A message written as blocks — a heading, a paragraph, a table of rows,
// a button — as an editor changes it: each change a new list, the one it
// was left as it was. What the crate writes of them as text is here too,
// for a host's preview of what any channel but email gets.

import type { Block, Content, NoticeContent, Row } from './contract/types.js'
import { pieceText } from './rule.js'

/** The kinds of block, in the order an editor offers them. */
export const BLOCK_KINDS = [
  'heading',
  'paragraph',
  'table',
  'button',
] as const satisfies readonly Block['block'][]

export type BlockKind = (typeof BLOCK_KINDS)[number]

/** A block of `kind`, empty: what an editor adds and the person fills. */
export function newBlock(kind: BlockKind): Block {
  switch (kind) {
    case 'heading':
      return { block: 'heading', text: '' }
    case 'paragraph':
      return { block: 'paragraph', text: '' }
    case 'table':
      return { block: 'table', rows: [{ label: '', value: '' }] }
    case 'button':
      return { block: 'button', label: '', url: '' }
  }
}

/** `body` with a block of `kind` at `at`, or last. */
export function addBlock(body: readonly Block[], kind: BlockKind, at = body.length): Block[] {
  const next = [...body]
  next.splice(Math.max(0, Math.min(at, body.length)), 0, newBlock(kind))
  return next
}

/** `body` without its `index`th block. */
export function removeBlock(body: readonly Block[], index: number): Block[] {
  return body.filter((_, i) => i !== index)
}

/** `body` with its `index`th block moved `by` places, kept within it. */
export function moveBlock(body: readonly Block[], index: number, by: number): Block[] {
  const to = index + by
  if (index < 0 || index >= body.length || to < 0 || to >= body.length || by === 0) return [...body]
  const next = [...body]
  const [moved] = next.splice(index, 1)
  next.splice(to, 0, moved!)
  return next
}

/** The fields a block of a kind has, but its kind. */
type Fields<B extends Block> = Partial<Omit<B, 'block'>>

/** `body` with the `index`th block's fields changed: only those its kind
 * has. */
export function updateBlock(
  body: readonly Block[],
  index: number,
  change: Fields<Extract<Block, { block: 'heading' }>> &
    Fields<Extract<Block, { block: 'table' }>> &
    Fields<Extract<Block, { block: 'button' }>>,
): Block[] {
  return body.map((block, i): Block => {
    if (i !== index) return block
    switch (block.block) {
      case 'heading':
      case 'paragraph':
        return change.text === undefined ? block : { ...block, text: change.text }
      case 'table':
        return change.rows === undefined ? block : { ...block, rows: change.rows }
      case 'button':
        return {
          ...block,
          ...(change.label === undefined ? {} : { label: change.label }),
          ...(change.url === undefined ? {} : { url: change.url }),
        }
    }
  })
}

/** The rows of `body`'s `index`th block, when it is a table. */
function rowsOf(body: readonly Block[], index: number): Row[] | null {
  const block = body[index]
  return block?.block === 'table' ? block.rows : null
}

/** `body` with an empty row added to its `index`th block, a table, at
 * `at` or last. */
export function addRow(body: readonly Block[], index: number, at?: number): Block[] {
  const rows = rowsOf(body, index)
  if (!rows) return [...body]
  const next = [...rows]
  next.splice(Math.max(0, Math.min(at ?? rows.length, rows.length)), 0, { label: '', value: '' })
  return updateBlock(body, index, { rows: next })
}

/** `body` without the `row`th row of its `index`th block. */
export function removeRow(body: readonly Block[], index: number, row: number): Block[] {
  const rows = rowsOf(body, index)
  if (!rows) return [...body]
  return updateBlock(body, index, { rows: rows.filter((_, j) => j !== row) })
}

/** `body` with the `row`th row of its `index`th block changed. */
export function updateRow(body: readonly Block[], index: number, row: number, change: Partial<Row>): Block[] {
  const rows = rowsOf(body, index)
  if (!rows) return [...body]
  return updateBlock(body, index, { rows: rows.map((r, j) => (j === row ? { ...r, ...change } : r)) })
}

/** `body` with the `row`th row of its `index`th block moved `by` places. */
export function moveRow(body: readonly Block[], index: number, row: number, by: number): Block[] {
  const rows = rowsOf(body, index)
  const to = row + by
  if (!rows || row < 0 || row >= rows.length || to < 0 || to >= rows.length || by === 0) return [...body]
  const next = [...rows]
  const [moved] = next.splice(row, 1)
  next.splice(to, 0, moved!)
  return updateBlock(body, index, { rows: next })
}

/** `text` with the value of the fact at `path` put at `caret` (or at its
 * end) as `{{path}}`, or `{{path | format}}`; and where the caret goes,
 * after it. */
export function insertValue(
  text: string,
  path: string,
  options: { format?: string; caret?: number } = {},
): { text: string; caret: number } {
  const at = Math.max(0, Math.min(options.caret ?? text.length, text.length))
  const written = pieceText(
    options.format === undefined ? { name: path } : { name: path, format: options.format },
  )
  return { text: text.slice(0, at) + written + text.slice(at), caret: at + written.length }
}

/** A message's text as blocks: a paragraph of each part a blank line
 * parts, or one empty paragraph. */
export function blocksOf(text: string): Block[] {
  const parts = text
    .split(/\n\s*\n/)
    .map((p) => p.trim())
    .filter((p) => p !== '')
  return parts.length === 0
    ? [newBlock('paragraph')]
    : parts.map((p): Block => ({ block: 'paragraph', text: p }))
}

/** `content` written as blocks: text as its paragraphs and its subject
 * (its HTML version, if any, is not kept), a template as one empty
 * paragraph; blocks as they are. */
export function asBlocks<C extends Content | NoticeContent>(content: C): C
export function asBlocks(content: Content | NoticeContent): Content | NoticeContent {
  if ('blocks' in content) return content
  if ('template' in content) return { blocks: { body: [newBlock('paragraph')] } }
  const { subject, text } = content.text
  return { blocks: { ...(subject != null ? { subject } : {}), body: blocksOf(text) } }
}

/** `body` as the text any channel but email gets — the crate's: a blank
 * line between blocks, a row as `label: value`, a button as `label: url`.
 * Its `{{…}}` as written. */
export function blocksText(body: readonly Block[]): string {
  return body
    .map((block) => {
      switch (block.block) {
        case 'heading':
        case 'paragraph':
          return block.text
        case 'table':
          return block.rows.map((r) => `${r.label}: ${r.value}`).join('\n')
        case 'button':
          return `${block.label}: ${block.url}`
      }
    })
    .join('\n\n')
}
