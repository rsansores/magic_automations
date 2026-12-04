// A rule drafted from a description (`Engine::describe`), as an editor
// keeps it: the gaps it left are marked until the person fills them.

import type { Definition, Missing } from './contract/types.js'
import { sameDefinition } from './rule.js'

/** The longest description the crate drafts from, in characters. */
export const LONGEST_DESCRIPTION = 4000

/** The value at `part` of a rule — `actions[1].audience`, `content.name`
 * through the content's `template` or `text`, which a part does not name —
 * or undefined where there is none. */
export function valueAt(definition: Definition, part: string): unknown {
  let at: unknown = definition
  for (const [, name, index] of part.matchAll(/([a-z_]+)|\[(\d+)\]/g)) {
    if (at == null || typeof at !== 'object') return undefined
    if (index !== undefined) {
      at = Array.isArray(at) ? at[Number(index)] : undefined
      continue
    }
    const object = at as Record<string, unknown>
    const keys = Object.keys(object)
    const held =
      !(name! in object) && keys.length === 1 ? (object[keys[0]!] as Record<string, unknown>) : object
    at = held != null && typeof held === 'object' ? held[name!] : undefined
  }
  return at
}

/** The gaps of a draft that `now` still has: each until what is at its part
 * is no longer what the draft had there. */
export function gapsLeft(missing: readonly Missing[], drafted: Definition, now: Definition): Missing[] {
  return missing.filter((m) => {
    const [before, after] = [valueAt(drafted, m.part), valueAt(now, m.part)]
    return sameDefinition(before as Definition, after as Definition)
  })
}
