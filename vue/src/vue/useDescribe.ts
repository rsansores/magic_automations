// A rule described in words, and drafted by the AI through the host: the
// host's handler calls `Engine::describe` with its own vocabulary and
// answers the `Drafted` the crate serializes; the package makes no request
// of its own. A draft is handed to `fill` — an editor's — and saved by
// nobody: the person completes it, and the host saves it as any other.

import { computed, getCurrentScope, onScopeDispose, ref, shallowRef, type Ref } from 'vue'
import type { Drafted, Missing } from '../core/contract/types.js'
import { LONGEST_DESCRIPTION, gapMessage } from '../core/describe.js'
import type { Translate } from '../core/i18n.js'
import { pathOf, stepOf, type Step } from '../core/rule.js'

/** Context handed to a host's `describe` handler alongside the prompt text. */
export interface DescribeContext {
  /** Aborted when the person cancels an in-flight draft or the scope ends. */
  signal: AbortSignal
}

export interface DescribeOptions {
  /** Asks the host for a draft of `text`. Receives a `DescribeContext`
   * carrying an `AbortSignal` so the host can cancel an in-flight request. */
  describe: (text: string, context: DescribeContext) => Promise<Drafted>
  /** What is done with a draft: an editor's `fill`. */
  fill?: (drafted: Drafted) => void
  /** What a draft would replace — an editor's `draft`: one that changed
   * while the AI drafted is not replaced unasked. */
  current?: () => unknown
  /** The text, when the host holds it. */
  text?: Ref<string>
  /** What the draft filled still lacks — an editor's `gaps` — once filled:
   * without it, all the last draft left missing. */
  gaps?: () => readonly Missing[]
  /** Whether what was filled still holds the draft — an editor's
   * `holdsDraft`: once it drops it (a reset, another rule opened), the
   * drafting is over and its phase is `idle`. */
  holds?: () => boolean
  /** How a gap is said — an editor's `t` — for `missing[].message`. */
  t?: Translate
}

/** Where a drafting stands: nothing asked yet, the AI drafting, the draft
 * filled whole, filled with something still to say (or waiting to be
 * filled over a change), or the AI failed. */
export type DescribePhase = 'idle' | 'drafting' | 'done' | 'needs_input' | 'failed'

/** Something a draft left for the person, and where it is: the step, and
 * the action's path for a part of an action. */
export interface MissingItem extends Missing {
  step: Step
  path: number[] | null
  /** What it is, said; null without `t`. */
  message: string | null
}

export function useDescribe(options: DescribeOptions) {
  const text = options.text ?? ref('')
  const busy = ref(false)
  /** Why the last draft failed. */
  const error = ref<string | null>(null)
  /** The last draft. */
  const drafted = shallowRef<Drafted | null>(null)
  /** Whether the last draft came after what it would replace changed, and
   * waits for `fillAnyway`. */
  const stale = ref(false)
  const tooLong = computed(() => [...text.value.trim()].length > LONGEST_DESCRIPTION)
  const canDescribe = computed(() => text.value.trim() !== '' && !tooLong.value && !busy.value)
  const snapshot = () => JSON.stringify(options.current?.() ?? null)
  let controller: AbortController | null = null
  let run = 0

  /** Cancels an in-flight draft request, leaving the editor as it is. */
  function cancel(): void {
    if (!busy.value) return
    run++
    controller?.abort()
    controller = null
    busy.value = false
  }

  if (getCurrentScope()) onScopeDispose(cancel)

  /** Asks for a draft of what `text` says, and fills it. */
  async function submit(): Promise<void> {
    if (!canDescribe.value) return
    const currentRun = ++run
    const abort = new AbortController()
    controller = abort
    busy.value = true
    error.value = null
    stale.value = false
    const before = snapshot()
    try {
      const draft = await options.describe(text.value.trim(), { signal: abort.signal })
      if (currentRun !== run || abort.signal.aborted) return
      drafted.value = draft
      if (snapshot() === before) options.fill?.(draft)
      else stale.value = true
    } catch (e) {
      if (currentRun !== run || abort.signal.aborted) return
      error.value = e instanceof Error ? e.message : String(e)
    } finally {
      if (currentRun === run) {
        busy.value = false
        controller = null
      }
    }
  }

  /** Fills the last draft though what it replaces changed meanwhile. */
  function fillAnyway(): void {
    if (!drafted.value || !stale.value) return
    stale.value = false
    options.fill?.(drafted.value)
  }

  /** The last draft, while what it filled still holds it. */
  const held = computed(() =>
    drafted.value && (stale.value || options.holds == null || options.holds()) ? drafted.value : null,
  )

  /** What the last draft left that is still missing, each with its step. */
  const missing = computed<MissingItem[]>(() => {
    if (!held.value) return []
    const gaps = !stale.value && options.gaps ? options.gaps() : held.value.missing
    return gaps.map((m) => ({
      ...m,
      step: stepOf(m.part),
      path: pathOf(m.part),
      message: options.t ? gapMessage(options.t, m) : null,
    }))
  })
  const phase = computed<DescribePhase>(() => {
    if (busy.value) return 'drafting'
    if (error.value !== null) return 'failed'
    if (!held.value) return 'idle'
    return stale.value || missing.value.length > 0 ? 'needs_input' : 'done'
  })

  return {
    text,
    busy,
    error,
    drafted,
    stale,
    tooLong,
    canDescribe,
    phase,
    missing,
    submit,
    cancel,
    fillAnyway,
  }
}

export type Describe = ReturnType<typeof useDescribe>
