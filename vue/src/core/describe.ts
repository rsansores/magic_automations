// A rule drafted from a description (`Engine::describe`), as an editor
// keeps it: the gaps it left are marked until the person fills them.

import type { Definition, DraftDefinition, Missing } from './contract/types.js'
import { refusalMessage } from './check.js'
import type { Translate } from './i18n.js'
import { sameDefinition } from './rule.js'

/** The longest description the crate drafts from, in characters. */
export const LONGEST_DESCRIPTION = 4000

/** The rule a draft is, its limits and time zone `kept`'s — the rule it
 * replaces — where the description states none. */
export function draftedRule(
  draft: DraftDefinition,
  kept: Pick<Definition, 'guards' | 'time_zone'>,
): Definition {
  const { guards, time_zone, ...rest } = draft
  return { ...rest, guards: guards ?? kept.guards, time_zone: time_zone ?? kept.time_zone }
}

/** What a draft lacks, said: what the AI named that the application does
 * not have by its kind and name; else why, by its code as the host words a
 * refusal (`refusal.<code>`), else the crate's reason or the AI's question. */
export function gapMessage(t: Translate, gap: Missing): string {
  if (gap.kind === 'refused' && gap.unlisted != null) {
    return t(`describe.unlisted.${gap.unlisted.kind}`, { name: gap.unlisted.name })
  }
  const { code, detail: reason, part, unlisted } = gap
  const detail = code != null ? refusalMessage(t, { code, reason, part, unlisted }) : reason
  return t(`describe.${gap.kind}`, { detail })
}

/** The value at `part` of a rule — `actions[1].audience`, `content.name`
 * through the content's `template` or `text`, which a part does not name —
 * or undefined where there is none. */
export function valueAt(definition: Definition | DraftDefinition, part: string): unknown {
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
