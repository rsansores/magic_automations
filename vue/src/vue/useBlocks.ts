// A message's or a notice's content written as blocks, as an editor draws
// it: its subject and its blocks, adding, removing, moving and changing
// them and their rows, a fact's value put in a text, what is wrong with
// each, and the text any channel but email gets. Each change goes to the
// rule editor's draft; this holds nothing of its own.

import { computed, toValue, type MaybeRefOrGetter } from 'vue'
import {
  addBlock,
  addRow,
  asBlocks,
  blocksText,
  insertValue,
  moveBlock,
  moveRow,
  removeBlock,
  removeRow,
  updateBlock,
  updateRow,
  type BlockKind,
} from '../core/blocks.js'
import type { Block, Content, NoticeContent, Row } from '../core/contract/types.js'
import { partOf, type ActionPath } from '../core/rule.js'
import type { RuleEditor } from './useRuleEditor.js'

/** What of the rule editor the blocks are written through. */
export type BlocksEditor = Pick<RuleEditor, 'action' | 'setContent' | 'problemAt'>

/** A text of a block: its `text`, a button's `label` or `url`, or a row's
 * `label` or `value`. */
export type BlockText =
  | { block: number; field: 'text' | 'label' | 'url' }
  | { block: number; row: number; field: 'label' | 'value' }

export function useBlocks(editor: BlocksEditor, path: MaybeRefOrGetter<ActionPath>) {
  const content = computed<Content | NoticeContent | null>(() => {
    const action = editor.action(toValue(path))
    return action?.do === 'send' || action?.do === 'notify' ? action.content : null
  })
  /** Whether it is a notice's, whose subject, its title, it always has. */
  const notice = computed(() => editor.action(toValue(path))?.do === 'notify')
  /** Whether it is text with an HTML version, which blocks do not keep. */
  const hasHtml = computed(
    () => content.value != null && 'text' in content.value && content.value.text.html != null,
  )
  /** Whether the content is written as blocks. */
  const active = computed(() => content.value != null && 'blocks' in content.value)
  const blocks = computed(() =>
    content.value && 'blocks' in content.value ? content.value.blocks : { body: [] as Block[] },
  )
  const body = computed(() => blocks.value.body)
  const subject = computed(() => blocks.value.subject ?? '')

  const write = (next: Block[]) =>
    editor.setContent(toValue(path), { blocks: { ...blocks.value, body: next } })

  /** Writes the content as blocks: its text as its paragraphs. A text
   * with an HTML version is left as it is, unless `dropHtml` says the
   * person agreed to lose it (`hasHtml`); says whether it was written. */
  const start = ({ dropHtml = false }: { dropHtml?: boolean } = {}) => {
    if (!content.value || active.value || (hasHtml.value && !dropHtml)) return false
    editor.setContent(toValue(path), asBlocks(content.value))
    return true
  }
  /** The subject; a message's is none when blank, a notice's is kept,
   * blank or not, and said missing. */
  const setSubject = (value: string) => {
    const next = { ...blocks.value }
    if (value.trim() === '' && !notice.value) delete next.subject
    else next.subject = value
    editor.setContent(toValue(path), { blocks: next })
  }

  /** The text `at` is. */
  const textAt = (at: BlockText): string => {
    const block = body.value[at.block]
    if (!block) return ''
    if ('row' in at) return block.block === 'table' ? (block.rows[at.row]?.[at.field] ?? '') : ''
    if (block.block === 'table') return ''
    if (at.field === 'text') return 'text' in block ? block.text : ''
    return block.block === 'button' ? block[at.field] : ''
  }
  /** Changes the text `at` is to `value`. */
  const setText = (at: BlockText, value: string) =>
    write(
      'row' in at
        ? updateRow(body.value, at.block, at.row, { [at.field]: value })
        : updateBlock(body.value, at.block, { [at.field]: value }),
    )
  /** Puts the value of the fact at `fact` in the text `at` is, at `caret`
   * or at its end, written as `format` if one is given; says where the
   * caret goes. */
  const insert = (at: BlockText, fact: string, options: { format?: string; caret?: number } = {}) => {
    const { text, caret } = insertValue(textAt(at), fact, options)
    setText(at, text)
    return caret
  }

  /** The part the crate names `at` by, or a block by its place. */
  const partAt = (at: BlockText | number) => {
    const here = `${partOf(toValue(path))}.content.body`
    if (typeof at === 'number') return `${here}[${at}]`
    return 'row' in at
      ? `${here}[${at.block}].rows[${at.row}].${at.field}`
      : `${here}[${at.block}].${at.field}`
  }

  return {
    active,
    hasHtml,
    body,
    subject,
    /** The text any channel but email gets, its values as written. */
    text: computed(() => blocksText(body.value)),
    start,
    setSubject,
    add: (kind: BlockKind, at?: number) => write(addBlock(body.value, kind, at)),
    remove: (index: number) => write(removeBlock(body.value, index)),
    move: (index: number, by: number) => write(moveBlock(body.value, index, by)),
    addRow: (index: number, at?: number) => write(addRow(body.value, index, at)),
    removeRow: (index: number, row: number) => write(removeRow(body.value, index, row)),
    moveRow: (index: number, row: number, by: number) => write(moveRow(body.value, index, row, by)),
    updateRow: (index: number, row: number, change: Partial<Row>) =>
      write(updateRow(body.value, index, row, change)),
    textAt,
    setText,
    insert,
    partAt,
    /** What is wrong with the text `at` is, or with the block, or with
     * the list of blocks (`'body'`). */
    problemAt: (at: BlockText | number | 'body' | 'subject') =>
      at === 'body' || at === 'subject'
        ? editor.problemAt(`${partOf(toValue(path))}.content.${at}`)
        : editor.problemAt(partAt(at)),
    /** What is wrong with a table's rows, or a block's list of them. */
    rowsProblem: (index: number) => editor.problemAt(`${partAt(index)}.rows`),
  }
}

export type Blocks = ReturnType<typeof useBlocks>
