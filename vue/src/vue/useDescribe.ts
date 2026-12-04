// A rule described in words, and drafted by the AI through the host: the
// host's handler calls `Engine::describe` with its own vocabulary and
// answers the `Drafted` the crate serializes; the package makes no request
// of its own. A draft is handed to `fill` — an editor's — and saved by
// nobody: the person completes it, and the host saves it as any other.

import { computed, ref, shallowRef, type Ref } from 'vue'
import type { Drafted } from '../core/contract/types.js'

export interface DescribeOptions {
  /** Asks the host for a draft of `text`. */
  describe: (text: string) => Promise<Drafted>
  /** What is done with a draft: an editor's `fill`. */
  fill?: (drafted: Drafted) => void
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
  const canDescribe = computed(() => text.value.trim() !== '' && !busy.value)

  /** Asks for a draft of what `text` says, and fills it. */
  async function submit(): Promise<void> {
    if (!canDescribe.value) return
    busy.value = true
    error.value = null
    try {
      const draft = await options.describe(text.value.trim())
      drafted.value = draft
      options.fill?.(draft)
    } catch (e) {
      error.value = e instanceof Error ? e.message : String(e)
    } finally {
      busy.value = false
    }
  }

  return { text, busy, error, drafted, canDescribe, submit }
}

export type Describe = ReturnType<typeof useDescribe>
