// A rule described in words, and drafted by the AI through the host: the
// host's handler calls `Engine::describe` with its own vocabulary and
// answers the `Drafted` the crate serializes; the package makes no request
// of its own. A draft is handed to `fill` — an editor's — and saved by
// nobody: the person completes it, and the host saves it as any other.

import { computed, getCurrentScope, onScopeDispose, ref, shallowRef, type Ref } from 'vue'
import type { Drafted } from '../core/contract/types.js'
import { LONGEST_DESCRIPTION } from '../core/describe.js'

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

  return { text, busy, error, drafted, stale, tooLong, canDescribe, submit, cancel, fillAnyway }
}

export type Describe = ReturnType<typeof useDescribe>
