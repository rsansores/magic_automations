// The calculated facts an owner shares among its rules, as an editor works
// with them: the facts a rule's pickers offer — the record's own, the
// owner's shared facts and the rule's own facts, its own taking the place
// of a shared one of its name — which shared facts a rule names, and a
// fact renamed wherever a rule names it. The host keeps the shared facts
// and lists them in the catalogue (`Catalogue.shared`); the crate finds and
// renames them as this does (`Definition::shared_uses`,
// `Definition::rename_shared`).

import { subjectOf } from './catalogue.js'
import type { Definition, ListedFact, Listing, SharedFact } from './contract/types.js'
import { RESERVED, valueTypeOf } from './formula.js'

/** Whether `name` of `subject` is a fact of the rule's own. */
function owns(definition: Definition, subject: string, name: string): boolean {
  return subject === definition.subject && (definition.facts ?? []).some((f) => f.name === name)
}

/** The shared facts a rule sees: each but those a fact of its own takes
 * the place of. */
function sharedSeen(definition: Definition, shared: readonly SharedFact[]): SharedFact[] {
  return shared.filter((s) => !owns(definition, s.subject, s.name))
}

/** The listing with the owner's shared facts on their subjects, each as
 * the crate lists a calculated fact, but those a fact of `definition`'s own
 * takes the place of: what a rule can name besides its own facts. */
export function withSharedFacts(
  listing: Listing,
  definition: Definition,
  shared: readonly SharedFact[],
): Listing {
  const seen = sharedSeen(definition, shared).filter((s) => {
    const subject = subjectOf(listing, s.subject)
    return subject && !subject.facts.some((f) => f.name === s.name)
  })
  if (seen.length === 0) return listing
  return {
    ...listing,
    subjects: listing.subjects.map((subject) => {
      const here = seen.filter((s) => s.subject === subject.name)
      if (here.length === 0) return subject
      return {
        ...subject,
        facts: [
          ...subject.facts,
          ...here.map((s): ListedFact => ({
            name: s.name,
            kind: 'calculated',
            value_type: valueTypeOf(listing, s.subject, s.formula),
            field_type: null,
            values: [],
            nullable: true,
            description: s.description ?? null,
          })),
        ],
      }
    }),
  }
}

/** A path written in a condition: its segments, each with the character it
 * starts at. */
interface Written {
  segments: { name: string; start: number }[]
}

const IDENT_START = /[A-Za-z_]/
const IDENT = /[A-Za-z0-9_]/

/** The fact paths `cel` writes — names joined by dots, outside strings,
 * neither a function nor a method called — each where it is. */
function pathsIn(cel: string): Written[] {
  const found: Written[] = []
  const chars = [...cel]
  let i = 0
  const ident = (from: number) => {
    let end = from
    while (end < chars.length && IDENT.test(chars[end]!)) end++
    return end
  }
  while (i < chars.length) {
    const c = chars[i]!
    if (c === '"' || c === "'") {
      const triple = chars[i + 1] === c && chars[i + 2] === c
      const quote = triple ? c.repeat(3) : c
      const raw = i > 0 && (chars[i - 1] === 'r' || chars[i - 1] === 'R')
      i += quote.length
      while (i < chars.length && chars.slice(i, i + quote.length).join('') !== quote) {
        if (chars[i] === '\\' && !raw) i++
        i++
      }
      i += quote.length
      continue
    }
    if (/[0-9]/.test(c)) {
      while (i < chars.length && /[0-9A-Za-z_.]/.test(chars[i]!)) i++
      continue
    }
    if (!IDENT_START.test(c)) {
      i++
      continue
    }
    const before = chars.slice(0, i).join('').trimEnd()
    const end = ident(i)
    const word = chars.slice(i, end).join('')
    // A raw string's prefix, or a field of what is no path.
    if ((word === 'r' || word === 'R') && (chars[end] === '"' || chars[end] === "'")) {
      i = end
      continue
    }
    if (before.endsWith('.')) {
      i = end
      continue
    }
    const segments = [{ name: word, start: i }]
    let at = end
    while (chars[at] === '.' && at + 1 < chars.length && IDENT_START.test(chars[at + 1]!)) {
      const next = ident(at + 1)
      segments.push({ name: chars.slice(at + 1, next).join(''), start: at + 1 })
      at = next
    }
    i = at
    const after = chars.slice(at).join('').trimStart()
    if (after.startsWith('(')) segments.pop()
    const first = segments[0]?.name
    if (first && first !== 'now' && !RESERVED.includes(first)) found.push({ segments })
  }
  return found
}

/** `path` with its last segment `name`. */
function withLast(path: string, name: string): string {
  const dot = path.lastIndexOf('.')
  return dot === -1 ? name : `${path.slice(0, dot + 1)}${name}`
}

/** What renames a path: its last segment's new name, or none. */
type Rename = (path: string) => string | null

/** `cel` with each path `rename` renames named anew where it is written. */
function renameIn(cel: string, rename: Rename): string {
  const chars = [...cel]
  const edits: { start: number; length: number; name: string }[] = []
  for (const { segments } of pathsIn(cel)) {
    const path = segments.map((s) => s.name).join('.')
    const name = rename(path)
    const last = segments[segments.length - 1]
    if (name != null && last) edits.push({ start: last.start, length: [...last.name].length, name })
  }
  for (const edit of edits.sort((a, b) => b.start - a.start))
    chars.splice(edit.start, edit.length, ...edit.name)
  return chars.join('')
}

/** `text` with each `{{path}}` `rename` renames named anew, the spaces
 * around it and the format it asks, `{{path | money}}`, kept. */
function renameText(text: string, rename: Rename): string {
  let out = ''
  let rest = text
  for (;;) {
    const open = rest.indexOf('{{')
    const close = open === -1 ? -1 : rest.indexOf('}}', open + 2)
    if (close === -1) return out + rest
    const inner = rest.slice(open + 2, close)
    const bar = inner.indexOf('|')
    const path = (bar === -1 ? inner : inner.slice(0, bar)).trim()
    const context = path.startsWith('ai.') || path.startsWith('document.')
    const name = context ? null : rename(path)
    out += rest.slice(0, open + 2) + (name != null ? inner.replace(path, withLast(path, name)) : inner) + '}}'
    rest = rest.slice(close + 2)
  }
}

/** `definition` with every path `rename` renames named anew: in its
 * condition and its follow-ups' rechecks, the facts told the AI, and every
 * `{{…}}` of its question and its actions — of an operation's input, its
 * texts alone, whatever their keys. A calculated fact's formula reads
 * fields, never facts, and is left as it is. */
function rewrite(definition: Definition, rename: Rename): Definition {
  const texts = (value: unknown): unknown =>
    typeof value === 'string'
      ? renameText(value, rename)
      : Array.isArray(value)
        ? value.map(texts)
        : value && typeof value === 'object'
          ? Object.fromEntries(Object.entries(value).map(([k, v]) => [k, texts(v)]))
          : value
  const walk = (value: unknown, key?: string): unknown => {
    if (key === 'input') return texts(value)
    if (typeof value === 'string')
      return key === 'recheck' ? renameIn(value, rename) : renameText(value, rename)
    if (Array.isArray(value))
      return key === 'facts'
        ? value.map((p) => (typeof p === 'string' ? withLast(p, rename(p) ?? p.split('.').pop()!) : p))
        : value.map((v) => walk(v))
    if (value && typeof value === 'object')
      return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, walk(v, k)]))
    return value
  }
  const kept = new Set(['facts', 'subject', 'trigger', 'guards', 'time_zone'])
  return Object.fromEntries(
    Object.entries(definition).map(([k, v]) => [
      k,
      kept.has(k) ? v : k === 'condition' && typeof v === 'string' ? renameIn(v, rename) : walk(v, k),
    ]),
  ) as Definition
}

/** The subject the many-to-one relations of `path` but its last segment
 * lead to from `subject`, and that segment; none when they lead nowhere. */
function reach(listing: Listing, subject: string, path: string): { subject: string; name: string } | null {
  const names = path.split('.')
  let at = subject
  for (const name of names.slice(0, -1)) {
    const relation = subjectOf(listing, at)?.relations.find((r) => r.name === name)
    if (!relation || relation.many) return null
    at = relation.target
  }
  return { subject: at, name: names[names.length - 1]! }
}

/** The shared fact `path` names from the rule's subject, if one: not a
 * fact of the rule's own. */
function sharedAt(
  listing: Listing,
  definition: Definition,
  shared: readonly SharedFact[],
  path: string,
): SharedFact | undefined {
  const reached = reach(listing, definition.subject, path)
  if (!reached || owns(definition, reached.subject, reached.name)) return undefined
  return shared.find((s) => s.subject === reached.subject && s.name === reached.name)
}

/** The names of the facts of `shared` the rule names, in the order of
 * `shared`: in its condition, its question to the AI and the facts it is
 * told, the `{{…}}` of its actions and its follow-ups' rechecks — a path
 * from its subject or through its relations. A fact of its own names
 * nothing shared. */
export function sharedUses(
  listing: Listing,
  definition: Definition,
  shared: readonly SharedFact[],
): string[] {
  const named = new Set<SharedFact>()
  rewrite(definition, (path) => {
    const found = sharedAt(listing, definition, shared, path)
    if (found) named.add(found)
    return null
  })
  return shared.filter((s) => named.has(s)).map((s) => s.name)
}

/** The rule with every path that names the shared fact `from` naming it
 * `to`, wherever `sharedUses` finds it. */
export function renameShared(
  listing: Listing,
  definition: Definition,
  shared: readonly SharedFact[],
  from: string,
  to: string,
): Definition {
  return rewrite(definition, (path) =>
    sharedAt(listing, definition, shared, path)?.name === from ? to : null,
  )
}

/** The rule with every path that is `from` alone — a fact of its subject —
 * named `to`. */
export function renameUses(definition: Definition, from: string, to: string): Definition {
  return rewrite(definition, (path) => (path === from ? to : null))
}
