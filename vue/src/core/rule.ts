// A rule's definition as an editor changes it: its five steps — when, only
// if, ask the AI, do this, limits — and the tree of its actions, where what
// runs after an action (a follow-up's, an approval's, a document's, an
// answer's) is nested inside it. There is no other branching: a follow-up
// runs what it holds when its condition still holds, and nothing else
// decides.
//
// Every function returns a new definition and leaves the one it was given
// as it was, so an editor keeps the saved version beside the draft.

import type { Action, Definition, Format, Trigger, ValueType } from './contract/types.js'

/** The steps of a rule, in the order an editor shows them. */
export const STEPS = ['when', 'only_if', 'ask', 'do', 'limits'] as const
export type Step = (typeof STEPS)[number]

/** An action's kind: what its `do` says. */
export type ActionKind = Action['do']

export const ACTION_KINDS: readonly ActionKind[] = [
  'notify',
  'send',
  'execute',
  'document',
  'ask',
  'follow_up',
  'approval',
]

/** Where an action is in the tree: its index among the rule's actions, then
 * among what runs after each action on the way. */
export type ActionPath = readonly number[]

/** A trigger's kind: what its `on` says. */
export type TriggerKind = Trigger['on']

/** A rule of nothing yet: about `subject`, run only when asked, doing
 * nothing. */
export function emptyDefinition(subject: string, timeZone = 'UTC'): Definition {
  return { subject, trigger: { on: 'manual' }, guards: {}, actions: [], time_zone: timeZone }
}

/** A trigger of `kind`, with what it needs filled as an editor starts it. */
export function newTrigger(kind: TriggerKind): Trigger {
  switch (kind) {
    case 'event':
      return { on: 'event', types: [], key: 'subject' }
    case 'sweep':
      return { on: 'sweep', schedule: 'daily 09:00' }
    case 'manual':
      return { on: 'manual' }
  }
}

/** An action of `kind`, empty: what an editor adds and the person fills. */
export function newAction(kind: ActionKind): Action {
  switch (kind) {
    case 'notify':
      return { do: 'notify', audience: '', content: { text: { subject: '', text: '' } } }
    case 'send':
      return { do: 'send', channel: 'email', to: '', content: { text: { text: '' } } }
    case 'execute':
      return { do: 'execute', operation: '', input: {} }
    case 'document':
      return { do: 'document', kind: '', then: [] }
    case 'ask':
      return { do: 'ask', question: '', facts: [], then: [] }
    case 'follow_up':
      return { do: 'follow_up', after: '3d', then: [] }
    case 'approval':
      return { do: 'approval', audience: '', title: '', message: '', expires: '1d', then: [] }
  }
}

/** Whether actions run after it: a document, an answer, a follow-up and an
 * approval hold what runs after them. */
export function holdsThen(action: Action): action is Extract<Action, { then: Action[] }> {
  return 'then' in action
}

/** What runs after it: none for an action that holds nothing. */
export function thenOf(action: Action): Action[] {
  return holdsThen(action) ? action.then : []
}

/** The action at `path`, if there is one. */
export function actionAt(definition: Definition, path: ActionPath): Action | undefined {
  let list = definition.actions
  let action: Action | undefined
  for (const index of path) {
    action = list[index]
    if (!action) return undefined
    list = thenOf(action)
  }
  return action
}

/** Where an action is, as the crate names a part of the rule: `actions[0]`,
 * `actions[0].then[1]`. */
export function partOf(path: ActionPath): string {
  return path.map((index, depth) => `${depth === 0 ? 'actions' : 'then'}[${index}]`).join('.')
}

/** The path of the action a part of the rule is in — `actions[0].then[1].to`
 * is in the action at `[0, 1]` — or null for a part in no action. */
export function pathOf(part: string): number[] | null {
  const match = /^actions((?:\[\d+\](?:\.then)?)+)/.exec(part)
  if (!match) return null
  return [...match[1]!.matchAll(/\[(\d+)\]/g)].map((m) => Number(m[1]))
}

/** The step a part of the rule is in — `condition` and its own calculated
 * facts are in `only_if`, `guards.cooldown` in `limits` — as the crate
 * names the part it refuses. */
export function stepOf(part: string): Step {
  const head = part.split(/[.[]/)[0]
  switch (head) {
    case 'facts':
    case 'condition':
      return 'only_if'
    case 'ask':
      return 'ask'
    case 'actions':
      return 'do'
    case 'guards':
      return 'limits'
    default:
      return 'when'
  }
}

/** Whether a part of the rule is the action at `path` itself or a part of
 * it — `actions[0].then[1].to` is in `[0, 1]` — not one nested inside it. */
export function partIn(part: string, path: ActionPath): boolean {
  const at = pathOf(part)
  return at != null && at.length === path.length && at.every((index, i) => index === path[i])
}

/** `list` with the actions under `path` (the rule's actions for `[]`)
 * changed by `change`. */
function changeList(actions: Action[], path: ActionPath, change: (list: Action[]) => Action[]): Action[] {
  if (path.length === 0) return change(actions)
  const [index, ...rest] = path
  return actions.map((action, i) =>
    i === index && holdsThen(action) ? { ...action, then: changeList(action.then, rest, change) } : action,
  )
}

function changeActions(
  definition: Definition,
  parent: ActionPath,
  change: (list: Action[]) => Action[],
): Definition {
  return { ...definition, actions: changeList(definition.actions, parent, change) }
}

/** The rule with `action` added under the action at `parent` (among the
 * rule's own for `[]`), at `index` or last. */
export function addAction(
  definition: Definition,
  parent: ActionPath,
  action: Action,
  index?: number,
): Definition {
  return changeActions(definition, parent, (list) => {
    const at = index ?? list.length
    return [...list.slice(0, at), action, ...list.slice(at)]
  })
}

/** The rule with the action at `path` replaced by `action`. */
export function replaceAction(definition: Definition, path: ActionPath, action: Action): Definition {
  const index = path[path.length - 1]
  if (index === undefined) return definition
  return changeActions(definition, path.slice(0, -1), (list) =>
    list.map((a, i) => (i === index ? action : a)),
  )
}

/** The rule without the action at `path`, and what runs after it. */
export function removeAction(definition: Definition, path: ActionPath): Definition {
  const index = path[path.length - 1]
  if (index === undefined) return definition
  return changeActions(definition, path.slice(0, -1), (list) => list.filter((_, i) => i !== index))
}

/** The rule with the action at `path` moved `by` places among its
 * siblings, as far as they go. */
export function moveAction(definition: Definition, path: ActionPath, by: number): Definition {
  const index = path[path.length - 1]
  if (index === undefined) return definition
  return changeActions(definition, path.slice(0, -1), (list) => {
    const to = Math.max(0, Math.min(list.length - 1, index + by))
    const moved = [...list]
    const [action] = moved.splice(index, 1)
    moved.splice(to, 0, action!)
    return moved
  })
}

/** Every action of the rule, depth first, each with its path. */
export function walkActions(definition: Definition): { action: Action; path: number[] }[] {
  const found: { action: Action; path: number[] }[] = []
  const walk = (list: Action[], at: number[]) =>
    list.forEach((action, i) => {
      found.push({ action, path: [...at, i] })
      walk(thenOf(action), [...at, i])
    })
  walk(definition.actions, [])
  return found
}

/** What a text in the action at `path` may use besides the rule's facts,
 * as the crate checks it: what the AI condition extracts everywhere
 * (`ai.<field>`); an answer's words (`ai.answer`) in what runs after an
 * `ask`; a document's name and address (`document.name`, `document.url`)
 * in what runs after a `document`. */
export function placeholdersAt(definition: Definition, path: ActionPath): string[] {
  // `ai.answer` is an answer's words wherever it is: a field of that name
  // gives no other.
  const names = (definition.ask?.fields ?? []).filter((f) => f !== 'answer').map((f) => `ai.${f}`)
  let list = definition.actions
  for (const index of path.slice(0, -1)) {
    const action = list[index]
    if (!action) break
    if (action.do === 'ask' && !names.includes('ai.answer')) names.push('ai.answer')
    if (action.do === 'document' && !names.includes('document.name'))
      names.push('document.name', 'document.url')
    list = thenOf(action)
  }
  return names
}

/** A piece of a text: as written, or a `{{…}}`: the name it fills — a
 * fact's path, or what the AI or an action said — and, for a
 * `{{path | format}}`, the format it is written as. */
export type Piece = { text: string } | { name: string; format?: string }

/** Every format a `{{path | format}}` names, as the crate takes them. */
export const FORMATS = ['number', 'money', 'percent', 'date', 'datetime'] as const satisfies readonly Format[]

/** Whether `format` writes a value of type `valueType`: a number's
 * formats a number, a moment's a timestamp. */
export function formatTakes(format: Format, valueType: ValueType | null | undefined): boolean {
  return format === 'date' || format === 'datetime'
    ? valueType === 'timestamp'
    : valueType === 'int' || valueType === 'double'
}

/** The formats that write a value of type `valueType`. */
export function formatsOf(valueType: ValueType | null | undefined): Format[] {
  return FORMATS.filter((f) => formatTakes(f, valueType))
}

/** A placeholder's inside, trimmed, cut at its first `|` into the name it
 * fills and the format it asks, each trimmed, as the crate cuts it. */
function placeholder(inside: string): { name: string; format?: string } {
  const bar = inside.indexOf('|')
  return bar === -1
    ? { name: inside }
    : { name: inside.slice(0, bar).trim(), format: inside.slice(bar + 1).trim() }
}

/** A text cut into what is written and its `{{…}}`, as magic_channels
 * reads it: a placeholder runs from a `{{` to the first `}}` after it,
 * whatever it holds, trimmed; a `{{` with no `}}` after it is text. */
export function pieces(text: string): Piece[] {
  const found: Piece[] = []
  let rest = text
  for (;;) {
    const start = rest.indexOf('{{')
    const end = start === -1 ? -1 : rest.indexOf('}}', start + 2)
    if (end === -1) {
      if (rest !== '') found.push({ text: rest })
      return found
    }
    if (start > 0) found.push({ text: rest.slice(0, start) })
    found.push(placeholder(rest.slice(start + 2, end).trim()))
    rest = rest.slice(end + 2)
  }
}

/** A piece written back as text: a placeholder as `{{name}}`, or
 * `{{name | format}}`. */
export function pieceText(piece: Piece): string {
  if ('text' in piece) return piece.text
  return piece.format === undefined ? `{{${piece.name}}}` : `{{${piece.name} | ${piece.format}}}`
}

/** The `{{…}}` a text holds, in order, each once — a name, and the format
 * it is written as, if any — as the crate checks them. */
export function formattedIn(text: string): { name: string; format?: string }[] {
  const found: { name: string; format?: string }[] = []
  for (const piece of pieces(text))
    if ('name' in piece && !found.some((f) => f.name === piece.name && f.format === piece.format))
      found.push(
        piece.format === undefined ? { name: piece.name } : { name: piece.name, format: piece.format },
      )
  return found
}

/** The names the `{{…}}` of a text fill, in order, each once: `balance`
 * of `{{balance | money}}`. */
export function placeholdersIn(text: string): string[] {
  const found: string[] = []
  for (const piece of pieces(text)) if ('name' in piece && !found.includes(piece.name)) found.push(piece.name)
  return found
}

/** A definition as JSON with what is absent and what is null alike, and
 * every object's keys in order: two that say the same thing are equal. */
function normal(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(normal)
  if (value && typeof value === 'object')
    return Object.fromEntries(
      Object.entries(value)
        .filter(([, v]) => v != null)
        .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
        .map(([k, v]) => [k, normal(v)]),
    )
  return value ?? null
}

/** Whether two values of the crate's JSON say the same thing: a key absent
 * in one and null in the other, or in another order, is no difference. */
export const same = (a: unknown, b: unknown) => JSON.stringify(normal(a)) === JSON.stringify(normal(b))

/** Whether two definitions say the same thing: a key absent in one and null
 * in the other, or in another order, is no difference. */
export function sameDefinition(a: Definition, b: Definition): boolean {
  return same(a, b)
}

/** A row's key, as one text: its values, by commas. */
export function keyText(key: unknown[]): string {
  return key.map((v) => (typeof v === 'string' ? v : JSON.stringify(v))).join(', ')
}

/** Which steps differ between two versions of a rule. */
export function changedSteps(before: Definition, after: Definition): Step[] {
  const changed: Step[] = []
  if (
    !same(before.subject, after.subject) ||
    !same(before.trigger, after.trigger) ||
    !same(before.time_zone, after.time_zone)
  )
    changed.push('when')
  if (!same(before.condition, after.condition) || !same(before.facts ?? [], after.facts ?? []))
    changed.push('only_if')
  if (!same(before.ask, after.ask)) changed.push('ask')
  if (!same(before.actions, after.actions)) changed.push('do')
  if (!same(before.guards, after.guards)) changed.push('limits')
  return changed
}
