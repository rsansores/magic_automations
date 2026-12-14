import { effectScope, ref } from 'vue'
import { describe, expect, it } from 'vitest'
import drafted from '../core/contract/fixtures/drafted.js'
import listing from '../core/contract/fixtures/listing.js'
import type { Definition, Drafted } from '../core/contract/types.js'
import { LONGEST_DESCRIPTION } from '../core/describe.js'
import { emptyDefinition } from '../core/rule.js'
import { useDescribe } from './useDescribe.js'
import { useRuleEditor } from './useRuleEditor.js'

const catalogue = { facts: listing, audiences: [{ name: 'sales' }, { name: 'managers' }] }

function setup(describe: (text: string) => Promise<Drafted>) {
  const scope = effectScope()
  const saved = ref<Definition>(emptyDefinition('orders'))
  const { editor, box } = scope.run(() => {
    const editor = useRuleEditor({ definition: saved, catalogue, locale: 'en' })
    return { editor, box: useDescribe({ describe, fill: editor.fill, current: () => editor.draft.value }) }
  })!
  return { editor, box, saved, scope }
}

describe('useDescribe', () => {
  it('sends the text through the host and fills the editor, marking what is missing', async () => {
    const asked: string[] = []
    const { editor, box, saved, scope } = setup(async (text) => {
      asked.push(text)
      return drafted as Drafted
    })
    expect(box.canDescribe.value).toBe(false)
    await box.submit()
    expect(asked).toEqual([])

    box.text.value = '  tell sales about odd orders  '
    await box.submit()
    expect(asked).toEqual(['tell sales about odd orders'])
    expect(editor.draft.value.condition).toBe('total > 1000.0')
    expect(editor.dirty.value).toBe(true)
    expect(editor.gaps.value.map((g) => g.part)).toEqual(['actions[0].audience', 'actions[0].body'])
    expect(editor.problemAt('actions[0].audience')).toBe('To say: Who should be told?')
    expect(editor.problemsIn([0]).map((p) => p.message)).toContain(
      'Taken out: there is no fact total_margin.',
    )
    // The time zone the description states; the limits it does not, the
    // rule's own.
    expect(editor.draft.value.time_zone).toBe('America/Mexico_City')
    expect(editor.draft.value.guards).toEqual(saved.value.guards)
    expect(editor.problemsByStep.value.do).toBeGreaterThan(0)

    editor.patch([0], { audience: 'managers' })
    expect(editor.gaps.value.map((g) => g.part)).toEqual(['actions[0].body'])
    expect(editor.problemAt('actions[0].audience')).toBeNull()

    editor.reset()
    expect(editor.gaps.value).toEqual([])
    scope.stop()
  })

  it('says why a draft failed, and keeps the editor as it was', async () => {
    const { editor, box, scope } = setup(async () => {
      throw new Error('the AI is busy')
    })
    box.text.value = 'anything'
    const before = JSON.stringify(editor.draft.value)
    await box.submit()
    expect(box.error.value).toBe('the AI is busy')
    expect(box.busy.value).toBe(false)
    expect(JSON.stringify(editor.draft.value)).toBe(before)
    scope.stop()
  })

  it('asks once at a time', async () => {
    let answer!: (d: Drafted) => void
    let calls = 0
    const { box, scope } = setup(
      () =>
        new Promise<Drafted>((resolve) => {
          calls++
          answer = resolve
        }),
    )
    box.text.value = 'anything'
    const first = box.submit()
    expect(box.busy.value).toBe(true)
    await box.submit()
    expect(calls).toBe(1)
    answer(drafted as Drafted)
    await first
    expect(box.drafted.value).toEqual(drafted)
    scope.stop()
  })

  it('fills no draft that comes after the editor changed, until asked', async () => {
    let answer!: (d: Drafted) => void
    const { editor, box, scope } = setup(() => new Promise<Drafted>((resolve) => (answer = resolve)))
    box.text.value = 'anything'
    const asked = box.submit()
    editor.setTimeZone('America/Mexico_City')
    answer(drafted as Drafted)
    await asked
    expect(box.stale.value).toBe(true)
    expect(editor.draft.value.time_zone).toBe('America/Mexico_City')
    box.fillAnyway()
    expect(box.stale.value).toBe(false)
    expect(editor.draft.value.condition).toBe('total > 1000.0')
    scope.stop()
  })

  it('sends no description longer than the crate drafts from', async () => {
    let calls = 0
    const { box, scope } = setup(async () => {
      calls++
      return drafted as Drafted
    })
    box.text.value = 'x'.repeat(LONGEST_DESCRIPTION + 1)
    expect(box.tooLong.value).toBe(true)
    await box.submit()
    expect(calls).toBe(0)
    scope.stop()
  })

  it('cancels an in-flight draft via AbortSignal and ignores its late resolution', async () => {
    let answer!: (d: Drafted) => void
    let receivedSignal: AbortSignal | undefined
    const scope = effectScope()
    const saved = ref<Definition>(emptyDefinition('orders'))
    const { editor, box } = scope.run(() => {
      const editor = useRuleEditor({ definition: saved, catalogue, locale: 'en' })
      return {
        editor,
        box: useDescribe({
          describe: (_text, { signal }) => {
            receivedSignal = signal
            return new Promise<Drafted>((resolve) => {
              answer = resolve
            })
          },
          fill: editor.fill,
          current: () => editor.draft.value,
        }),
      }
    })!
    box.text.value = 'notify sales'
    const pending = box.submit()
    expect(box.busy.value).toBe(true)
    expect(receivedSignal?.aborted).toBe(false)

    box.cancel()
    expect(box.busy.value).toBe(false)
    expect(receivedSignal?.aborted).toBe(true)

    answer(drafted as Drafted)
    await pending
    expect(box.drafted.value).toBeNull()
    expect(box.error.value).toBeNull()
    expect(editor.draft.value.condition).toBeUndefined()
    scope.stop()
  })

  it('says where it stands, and what is left with the step and action it is in', async () => {
    const scope = effectScope()
    const saved = ref<Definition>(emptyDefinition('orders'))
    let answer: (d: Drafted) => void = () => {}
    let fail: (e: Error) => void = () => {}
    const { editor, box } = scope.run(() => {
      const editor = useRuleEditor({ definition: saved, catalogue, locale: 'en' })
      const box = useDescribe({
        describe: () =>
          new Promise<Drafted>((resolve, reject) => {
            answer = resolve
            fail = reject
          }),
        fill: editor.fill,
        current: () => editor.draft.value,
        gaps: () => editor.gaps.value,
        holds: () => editor.holdsDraft.value,
        t: editor.t,
      })
      return { editor, box }
    })!
    expect(box.phase.value).toBe('idle')
    box.text.value = 'tell sales about odd orders'
    const failing = box.submit()
    expect(box.phase.value).toBe('drafting')
    fail(new Error('down'))
    await failing
    expect(box.phase.value).toBe('failed')

    const asking = box.submit()
    answer(drafted as Drafted)
    await asking
    expect(box.phase.value).toBe('needs_input')
    expect(box.missing.value.map((m) => [m.part, m.step, m.path])).toEqual([
      ['actions[0].audience', 'do', [0]],
      ['actions[0].body', 'do', [0]],
    ])
    expect(box.missing.value[0]!.message).toBe('To say: Who should be told?')
    editor.patch([0], { audience: 'managers', body: 'Look at {{total}}' })
    expect(box.missing.value).toEqual([])
    expect(box.phase.value).toBe('done')

    // A draft the editor drops is no longer the drafting's: not done, idle.
    box.text.value = 'tell sales about odd orders, again'
    const again = box.submit()
    answer(drafted as Drafted)
    await again
    expect(box.phase.value).toBe('needs_input')
    editor.reset()
    expect(box.missing.value).toEqual([])
    expect(box.phase.value).toBe('idle')
    scope.stop()
  })
})
