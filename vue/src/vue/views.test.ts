import { createSSRApp, effectScope, h, type Component } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { describe, expect, it } from 'vitest'
import aiLog from '../core/contract/fixtures/ai_log.js'
import backtest from '../core/contract/fixtures/backtest.js'
import baselineLog from '../core/contract/fixtures/baseline_log.js'
import listing from '../core/contract/fixtures/listing.js'
import ownedListing from '../core/contract/fixtures/owned_listing.js'
import log from '../core/contract/fixtures/log.js'
import rules from '../core/contract/fixtures/rules.js'
import drafted from '../core/contract/fixtures/drafted.js'
import sharedFacts from '../core/contract/fixtures/shared.js'
import type { Definition, Drafted, LogEntry } from '../core/contract/types.js'
import CalculatedFacts from './CalculatedFacts.vue'
import { useDescribe } from './useDescribe.js'
import { useRuleEditor } from './useRuleEditor.js'
import type { RuleEditor as Editor } from './useRuleEditor.js'
import versions from '../core/contract/fixtures/versions.js'
import type { Catalogue } from '../core/catalogue.js'
import BacktestPanel from './BacktestPanel.vue'
import DescribeBox from './DescribeBox.vue'
import DoStep from './DoStep.vue'
import FactCatalogue from './FactCatalogue.vue'
import RuleEditor from './RuleEditor.vue'
import RuleList from './RuleList.vue'
import RuleSentence from './RuleSentence.vue'
import RuleVersions from './RuleVersions.vue'
import RunLog from './RunLog.vue'
import WhenStep from './WhenStep.vue'

// Each view rendered as a server renders it: the markup it draws, with no
// browser.
const render = (view: Component, props: Record<string, unknown>, slots?: Record<string, () => unknown>) =>
  renderToString(createSSRApp({ render: () => h(view, props, slots) }))
const text = (html: string) =>
  html
    .replace(/<!--.*?-->/g, '')
    .replace(/<[^>]+>/g, ' ')
    .replace(/\s+/g, ' ')

const catalogue: Catalogue = {
  facts: listing,
  events: [{ type: 'order.placed.v1', subject: 'orders', label: 'An order placed' }],
  operations: [
    {
      name: 'hold_order',
      subject: 'orders',
      label: 'Hold the order',
      input: { type: 'object', properties: { order: { type: 'string' }, note: { type: 'string' } } },
    },
  ],
  templates: [{ name: 'order_note', channel: 'whatsapp', variables: ['1'] }],
  audiences: [{ name: 'managers', label: 'Managers' }],
}

describe('the rule editor', () => {
  it('draws its four contiguous steps in order, with the AI gate folded into “Only if” and follow-ups inside “Do this”', async () => {
    const html = await render(RuleEditor, { definition: rules[0]!.definition, catalogue })
    const steps = [...html.matchAll(/data-step="(\w+)"/g)].map((m) => m[1])
    expect(steps).toEqual(['when', 'only_if', 'do', 'limits'])
    const words = text(html)
    for (const label of ['When', 'Only if', 'Ask the AI', 'Do this', 'Limits']) expect(words).toContain(label)
    const onlyIf = html.slice(html.indexOf('data-step="only_if"'), html.indexOf('data-step="do"'))
    expect(onlyIf).toContain('data-part="ask"')
    // The follow-up holds the notice, inside the step's list.
    expect(html).toMatch(/data-action="follow_up".*class="ma-then".*data-action="notify"/s)
    expect(html).not.toMatch(/svg|flow|diagram/i)
  })

  it('has a box that asks the AI to write its steps, with no nested <form>', async () => {
    const html = await render(
      RuleEditor,
      { definition: rules[0]!.definition, catalogue },
      {
        describe: ((props: { editor: Editor }) =>
          h(DescribeBox, {
            editor: props.editor,
            describe: async () => drafted as Drafted,
          })) as unknown as () => unknown,
      },
    )
    expect(html.indexOf('ma-describe')).toBeLessThan(html.indexOf('data-step="when"'))
    expect(html).not.toMatch(/<form[\s>]/i)
    const words = text(html)
    expect(words).toContain('Describe it')
    expect(words).toContain('What should it do?')
    expect(words).toContain('Draft the steps')
    expect(html).toMatch(/<textarea[^>]*>/)
  })

  it('disables the DescribeBox textarea while drafting and renders the #busy slot with cancel', async () => {
    const scope = effectScope()
    const { editor, state } = scope.run(() => {
      const editor = useRuleEditor({ definition: rules[0]!.definition, catalogue })
      const state = useDescribe({
        describe: () => new Promise<Drafted>(() => {}),
        fill: editor.fill,
        current: () => editor.draft.value,
      })
      return { editor, state }
    })!
    state.text.value = 'Draft an email rule'
    void state.submit()
    expect(state.busy.value).toBe(true)

    const html = await render(
      DescribeBox,
      { editor, state },
      {
        busy: ((slotProps: { busy: boolean; cancel: () => void }) =>
          h(
            'div',
            { class: 'custom-thinking' },
            `thinking:${String(slotProps.busy)}:${typeof slotProps.cancel}`,
          )) as unknown as () => unknown,
      },
    )
    expect(html).not.toMatch(/<form[\s>]/i)
    expect(html).toContain('aria-busy="true"')
    expect(html).toMatch(/<textarea[^>]*disabled/)
    expect(html).toContain('class="custom-thinking">thinking:true:function')
    state.cancel()
    scope.stop()
  })

  it('exposes #subject and #time-zone slots on WhenStep and #email-preview on DoStep', async () => {
    const scope = effectScope()
    const editor = scope.run(() => useRuleEditor({ definition: rules[0]!.definition, catalogue }))!
    const whenHtml = await render(
      WhenStep,
      { editor },
      {
        subject: ((slotProps: { value: string; subjects: unknown[] }) =>
          h(
            'div',
            { class: 'custom-subject' },
            `${slotProps.value}:${slotProps.subjects.length}`,
          )) as unknown as () => unknown,
        'time-zone': ((slotProps: { value: string }) =>
          h('div', { class: 'custom-tz' }, slotProps.value)) as unknown as () => unknown,
      },
    )
    expect(whenHtml).toContain('class="custom-subject">customers:')
    expect(whenHtml).toContain('class="custom-tz">America/Mexico_City')

    let capturedPath: number[] | undefined
    let capturedUpdate:
      ((change: { subject?: string | null; text?: string; html?: string | null }) => void) | undefined
    const doHtml = await render(
      DoStep,
      { editor },
      {
        'email-preview': ((slotProps: {
          subject: string
          text: string
          html: string | null
          path: number[]
          update: (change: { subject?: string | null; text?: string; html?: string | null }) => void
        }) => {
          capturedPath = slotProps.path
          capturedUpdate = slotProps.update
          return h('div', { class: 'custom-preview' }, `${slotProps.subject}|${slotProps.html}`)
        }) as unknown as () => unknown,
      },
    )
    expect(doHtml).toContain('This rule has 2 steps.')
    expect(doHtml).toContain('data-step-index="1" data-step-count="2"')
    expect(doHtml).toContain('Step 1 of 2')
    expect(doHtml).toContain('class="ma-action-subtitle"')
    expect(doHtml).toContain('class="custom-preview"')
    expect(doHtml).toContain('{{name}}&#39;s statement|&lt;p&gt;')
    // Clearing optional subject or html via #email-preview update omits the field instead of leaving "".
    capturedUpdate!({ subject: '   ', html: '' })
    const sendAction = editor.action(capturedPath!)!
    expect(sendAction.do).toBe('send')
    if (sendAction.do === 'send' && 'text' in sendAction.content) {
      expect('subject' in sendAction.content.text).toBe(false)
      expect('html' in sendAction.content.text).toBe(false)
    } else {
      throw new Error('expected send text action')
    }
    expect(editor.problemsIn(capturedPath!)).toEqual([])
    scope.stop()
  })

  it('hides the document action option when vocabulary.documents is an empty list', async () => {
    const scope = effectScope()
    const emptyDocs = scope.run(() =>
      useRuleEditor({ definition: rules[2]!.definition, catalogue: { ...catalogue, documents: [] } }),
    )!
    const withDocs = scope.run(() =>
      useRuleEditor({
        definition: rules[2]!.definition,
        catalogue: { ...catalogue, documents: [{ name: 'invoice' }] },
      }),
    )!
    const unsaidDocs = scope.run(() =>
      useRuleEditor({ definition: rules[2]!.definition, catalogue: { ...catalogue, documents: undefined } }),
    )!
    expect(await render(DoStep, { editor: emptyDocs })).not.toContain('>Generate a document<')
    expect(await render(DoStep, { editor: withDocs })).toContain('>Generate a document<')
    expect(await render(DoStep, { editor: unsaidDocs })).toContain('>Generate a document<')
    scope.stop()
  })

  it('renders an AND / OR combinator toggle when a condition has multiple clauses', async () => {
    const orDef: Definition = {
      ...rules[2]!.definition,
      condition: 'vip == true || orders_30d > 2',
    }
    const html = await render(RuleEditor, { definition: orDef, catalogue })
    expect(html).toContain('class="ma-combinator"')
    expect(html).toContain('data-combinator="any" aria-pressed="true"')
    expect(html).toContain('class="ma-or"')
    expect(text(html)).toContain('Any (OR)')
  })

  it('picks a template from those listed, none when the list is empty, and types one when none is listed', async () => {
    const field = (html: string) => {
      const at = html.indexOf('>Template<')
      return html.slice(at, html.indexOf('</label>', at))
    }
    const listed = field(await render(RuleEditor, { definition: rules[1]!.definition, catalogue }))
    expect(listed).toContain('<select')
    expect(listed).toContain('>order_note<')
    const none = field(
      await render(RuleEditor, {
        definition: rules[1]!.definition,
        catalogue: { ...catalogue, templates: [] },
      }),
    )
    expect(none).toContain('<select')
    expect(none).not.toContain('>order_note<')
    expect(none).not.toContain('type="text"')
    const unsaid = field(
      await render(RuleEditor, {
        definition: rules[1]!.definition,
        catalogue: { ...catalogue, templates: undefined },
      }),
    )
    expect(unsaid).not.toContain('<select')
    expect(unsaid).toContain('type="text"')
  })

  it('fills its pickers from the catalogue', async () => {
    const html = await render(RuleEditor, { definition: rules[1]!.definition, catalogue })
    expect(text(html)).toContain(' An order placed ')
    expect(html).toContain('>Hold the order<')
    expect(html).toContain('>Managers<')
    expect(html).toContain('>customer.district.name<')
    // The operation's input is a form of its schema.
    expect(text(html)).toContain('note')
    // The template's variables.
    expect(html).toContain('>order_note<')
    // A number is offered as it reads, and as each of its formats.
    expect(html).toContain('<optgroup label="total">')
    expect(html).toContain('value="total | money"')
    expect(html).toContain('>as money<')
    expect(html).not.toContain('value="status | money"')
  })

  it('draws the facts the AI is told and what a yes extracts as chips, and the threshold as a slider', async () => {
    const asking: Definition = {
      ...rules[0]!.definition,
      subject: 'orders',
      ask: {
        question: 'Late {{total}}?',
        facts: ['total', 'customer.name'],
        fields: ['date'],
        threshold: 0.85,
      },
    }
    const html = await render(RuleEditor, {
      definition: asking,
      catalogue: { ...catalogue, facts: { ...listing, thresholds: { least: 0.5, most: 0.99 } } },
      names: { fact: (_: string, path: string) => (path === 'customer.name' ? 'Customer' : path) },
    })
    const step = html.slice(html.indexOf('data-part="ask"'), html.indexOf('data-step="do"'))
    const chips = [...step.matchAll(/class="ma-chip-label">([^<]*)</g)].map((m) => m[1])
    // The facts told, then what a yes extracts.
    expect(chips).toEqual(['total', 'Customer', 'date'])
    expect(step).toContain('aria-label="Take out Customer"')
    expect(step).toContain('role="combobox"')
    expect(step).not.toContain('type="checkbox"')
    const options = [...step.matchAll(/role="option"[^>]*>\s*([^<]*?)\s*</g)].map((m) => m[1])
    expect(options).not.toContain('total')
    expect(options).not.toContain('Customer')
    expect(options).not.toContain('id')
    expect(options).not.toContain('customer_id')
    expect(options).toContain('customer.district.name')
    expect(step).toMatch(/type="range" min="0.5" max="0.99" step="0.01"/)
    expect(text(step)).toContain('0.85')
  })

  it('offers an owner’s facts as fields, a list’s options as the values to pick', async () => {
    const definition: Definition = {
      subject: 'orders',
      trigger: { on: 'manual' },
      condition: "customer.tier == 'gold' && express == true",
      guards: {},
      actions: [
        {
          do: 'notify',
          audience: 'managers',
          content: { text: { subject: '{{customer.code}}', text: '-' } },
        },
      ],
      time_zone: 'UTC',
    }
    const html = await render(RuleEditor, { definition, catalogue: { ...catalogue, facts: ownedListing } })
    expect(html).toContain('>customer.tier<')
    expect(html).toContain('>customer.visits<')
    expect(html).toContain('>silver<')
    expect(html).toContain('>express<')
  })

  it('draws conditions above a collapsible calculated-facts section inside “Only if”', async () => {
    const definition = {
      ...rules[2]!.definition,
      facts: [
        {
          name: 'open_30d',
          formula: {
            divide: [
              {
                aggregate: {
                  function: 'count',
                  list: 'orders_by_customer',
                  filter: 'status == "open"',
                  window: '30d',
                  time: 'placed_at',
                },
              },
              { number: 4 },
            ],
          },
        },
      ],
      condition: 'open_30d > 1.0',
    }
    const html = await render(RuleEditor, {
      definition,
      catalogue,
      names: { list: (_: string, path: string) => (path === 'orders_by_customer' ? 'Their orders' : path) },
    })
    const step = html.slice(html.indexOf('data-step="only_if"'), html.indexOf('data-part="ask"'))
    const words = text(step)
    expect(words).toContain('Calculated facts')
    expect(words.match(/Calculated facts/g)).toHaveLength(1)
    expect(step).toContain('<details class="ma-calculated-section" open')
    expect(step).toMatch(/value="open_30d"/)
    expect(step).toContain('>Their orders<')
    expect(step).toContain('<select value="count"><!--[--><option value="count">How many</option>')
    expect(step).toContain('<select aria-label="Within" value="d">')
    expect(step).toMatch(/<select class="ma-operator"[^>]*value="divide">/)
    expect(step).toContain('>placed_at<')
    expect(words).toContain('Only the rows where')
    // Conditions come BEFORE the collapsible calculated-facts section.
    expect(step.indexOf('class="ma-condition"')).toBeLessThan(step.indexOf('ma-calculated-section'))
    expect(step).not.toContain('role="alert"')
  })

  it('draws a term that is a field of the subject’s own row as a pick of its columns', async () => {
    const definition = {
      ...rules[2]!.definition,
      facts: [
        {
          name: 'gap',
          formula: { subtract: [{ field: 'id' }, { field: 'district_id' }] },
        },
      ],
      condition: 'gap > 500.0',
    }
    const html = await render(RuleEditor, { definition, catalogue })
    const step = html.slice(html.indexOf('ma-calculated-section'), html.indexOf('data-part="ask"'))
    expect(step).toContain('<option value="field">A field of its own</option>')
    expect(step).toMatch(/<select[^>]*value="field">/)
    // Each side offers the numbers of the row: its own, not its relations'.
    expect(step).toContain('<select value="district_id">')
    expect(step).toContain('<option value="district_id">district_id</option>')
    expect(step).not.toContain('<option value="name">name</option>')
    expect(step).not.toContain('role="alert"')
  })

  it('draws the shared facts a rule uses, and asks how to change one other rules use', async () => {
    const definition = {
      ...rules[2]!.definition,
      condition: 'spent_30d > 100.0',
      facts: [
        { name: 'open_ever', formula: { aggregate: { function: 'count', list: 'orders_by_customer' } } },
      ],
    } as Definition
    const withShared = { ...catalogue, shared: sharedFacts.shared }
    const html = await render(RuleEditor, { definition, catalogue: withShared })
    const words = text(html)
    expect(words).toContain('Use it in other rules')
    expect(words).toContain('Shared facts this rule uses')
    expect(words).toContain('What the customer spent in the last 30 days.')
    expect(html).toContain('data-fact="spent_30d"')
    expect(html).toMatch(/class="ma-edit"/)
    expect(words).not.toContain('Save a copy for this rule only')

    const scope = effectScope()
    const editor = scope.run(() =>
      useRuleEditor({ definition: { ...definition, subject: 'customers' }, catalogue: withShared }),
    )!
    editor.editShared('spent_30d')
    const asked = text(await render(CalculatedFacts, { editor }))
    // The host says how many of the rules that use it the change switches off.
    expect(asked).toContain(
      'This fact is used by this rule and 1 other, and the change applies to both; 1 of the 2 will be switched off until tested. Continue, or save it as a copy for this rule only?',
    )
    // Unsaid, the warning reads as it does without it.
    const unsaid = {
      ...withShared,
      shared: withShared.shared!.map((s) => ({ ...s, switched_off: undefined })),
    }
    const plain = scope.run(() =>
      useRuleEditor({ definition: { ...definition, subject: 'customers' }, catalogue: unsaid }),
    )!
    plain.editShared('spent_30d')
    expect(text(await render(CalculatedFacts, { editor: plain }))).toContain(
      'This fact is used by 1 other rule, and the change applies to it too. Continue, or save it as a copy for this rule only?',
    )
    // A host's own words, whole, against the rules that use it.
    const said = scope.run(() =>
      useRuleEditor({
        definition: { ...definition, subject: 'customers' },
        catalogue: withShared,
        locale: 'es',
        messages: {
          es: {
            'calculated.shared_warning_off': {
              other:
                'Lo usan {count} reglas y el cambio aplica a todas; {off} se desactivan hasta probarlas.',
            },
          },
        },
      }),
    )!
    said.editShared('spent_30d')
    expect(said.warning('spent_30d')).toBe(
      'Lo usan 2 reglas y el cambio aplica a todas; 1 se desactivan hasta probarlas.',
    )
    expect(asked).toContain('Change it everywhere')
    expect(asked).toContain('Save a copy for this rule only')
    editor.answerChange('all')
    const changing = await render(CalculatedFacts, { editor })
    expect(text(changing)).toContain('A change to it changes the other rule that uses it.')
    expect(changing).toMatch(/<input type="text" value="spent_30d" readonly/)
    scope.stop()
  })

  it('takes the host’s words and names, and its slots', async () => {
    const html = await render(
      RuleEditor,
      {
        definition: rules[0]!.definition,
        catalogue,
        locale: 'es',
        messages: { es: { 'step.when': 'Cuándo', 'step.only_if': 'Solo si', 'op.in': 'es uno de' } },
        names: { fact: (_: string, path: string) => (path === 'district.name' ? 'Distrito' : path) },
      },
      { 'runs-as': () => 'Runs as Collections', aside: () => h('aside', 'beside') },
    )
    const words = text(html)
    expect(words).toContain('Cuándo')
    expect(words).toContain('Solo si')
    expect(words).toContain('es uno de')
    expect(html).toContain('>Distrito<')
    expect(words).toContain('Runs as Collections')
    expect(html).toContain('<aside>beside</aside>')
  })
})

describe('the views', () => {
  it('list the rules, their AI, when they run and whether they run', async () => {
    const html = await render(RuleList, { rules, catalogue }, { activity: () => '37 fired' })
    const words = text(html)
    expect(words).toContain('Lapsed VIP customers')
    expect(words).toContain('Every day at 09:00')
    expect(words).toContain('When An order placed comes')
    expect(words).toContain('37 fired')
    expect([...html.matchAll(/class="ma-state" data-state="(\w+)"/g)].map((m) => m[1])).toEqual([
      'active',
      'halted',
      'archived',
    ])
    expect(html.match(/class="ma-ai"/g)).toHaveLength(1)
    expect(html).not.toContain('ma-restore')
    expect(text(await render(RuleList, { rules: [] }))).toContain('No rules yet.')
  })

  it('list the live rules or the archived apart, an archived one restorable', async () => {
    const live = text(await render(RuleList, { rules, status: 'live' }))
    expect(live).toContain('Lapsed VIP customers')
    expect(live).not.toContain('Welcome')
    const html = await render(RuleList, { rules, status: 'archived', restorable: true })
    const words = text(html)
    expect(words).not.toContain('Lapsed VIP customers')
    expect(words).toContain('Welcome')
    expect(words).toContain('Archived')
    expect(html.match(/class="ma-restore"/g)).toHaveLength(1)
    expect(words).toContain('Restore')
    // The host's own state badge leaves the restore action in place.
    const own = await render(
      RuleList,
      { rules, status: 'archived', restorable: true },
      { state: () => 'Gone' },
    )
    expect(own).toContain('Gone')
    expect(own.match(/class="ma-restore"/g)).toHaveLength(1)
  })

  it('say the sentence a rule reads as, its when set apart', async () => {
    const html = await render(RuleSentence, {
      title: 'It reads',
      sentence: { when: 'Every day at 09:00', text: 'Every day at 09:00, for each row: do it.' },
    })
    expect(html).toContain('<strong>Every day at 09:00</strong>, for each row: do it.')
  })

  it('show a backtest: its firings, its rows, what each action would have done', async () => {
    const words = text(await render(BacktestPanel, { backtest, definition: rules[0]!.definition }))
    expect(words).toContain('fired 3 times')
    expect(words).toContain('for 2 rows')
    expect(words).toContain('up to 3 times')
    expect(words).toContain('30 moments evaluated')
    expect(words).not.toContain('Rows were read as they are now')
    const now = { backtest: { ...backtest, as_of: false }, definition: rules[0]!.definition }
    const hints = text(await render(BacktestPanel, now))
    expect(hints).toContain('Rows were read as they are now, not as they were then.')
    expect(hints).toContain('Those the condition already held of when the period began are counted too.')
  })

  it('tell the run that recorded a baseline: what asked for it, how many rows', async () => {
    const words = text(await render(RunLog, { entries: baselineLog }))
    expect(words).toContain('Baseline')
    expect(words).toContain('It recorded 3 rows the condition already held of, and fired nothing.')
    const [asked, ended] = baselineLog
    const edited: LogEntry[] = [
      { ...asked!, entry: { kind: 'triggered', by: { trigger: 'baseline', since: 2 } } },
      {
        ...ended!,
        entry: {
          kind: 'finished',
          evaluated: 9,
          not_readable: 0,
          fired: 0,
          outcome: { outcome: 'recorded', rows: 1, unread: 'no such column' },
        },
      },
    ]
    const es = text(await render(RunLog, { entries: edited, locale: 'es' }))
    expect(es).toContain('Registro inicial de la condición editada desde la versión 2')
    expect(es).toContain('9 registros evaluados')
    expect(es).toContain('Anotó 1 registro que ya cumplía la condición, sin disparar.')
    expect(es).toContain('No se pudo leer la condición anterior')
    expect(es).toContain('no such column')
  })

  it('tell a run: what set it off, each row, each job, how it ended', async () => {
    const words = text(await render(RunLog, { entries: log }))
    expect(words).toContain('Run 41')
    expect(words).toContain('Sweep of')
    expect(words).toContain('Held back: it fired for this row lately')
    expect(words).toContain('Failed, attempt 1: 503.')
    expect(words).toContain('It still holds.')
    expect(words).toContain('Read.')
    expect(words).toContain('Not delivered: 131026: the number is not on WhatsApp')
    expect(words).not.toContain('Delivered.')
    expect(words).toContain('Finished.')
    const ai = text(await render(RunLog, { entries: aiLog }))
    expect(ai).toContain('The AI answered yes, 93% sure (at least 80%).')
    expect(ai).toContain('AI: 0.0003')
    expect(ai).toContain('It failed: the database went away')
    expect(ai).toContain('Cancelled: the rule was deactivated.')
    expect(ai).toContain('Cancelled: a new version of the rule was saved.')
    expect(ai).toContain('Cancelled: the rule was archived. It had failed: 503')
    expect(ai).toContain('1 row could not be read')
    expect(ai).toContain('It could not be read: the rule may not see it, or it is gone.')
    expect(ai).toContain('It could no longer be read: nothing more runs.')
    const es = text(
      await render(RunLog, {
        entries: aiLog,
        locale: 'es',
        messages: {
          es: {
            'log.outcome.cancelled.archived': 'Cancelado: regla archivada',
            'log.outcome.cancelled.detail': '{cause} ({detail})',
          },
        },
      }),
    )
    expect(es).toContain('Cancelado: regla archivada (503)')
    const delivered = text(
      await render(RunLog, {
        entries: log.filter((e) => !(e.entry.kind === 'delivery' && e.entry.status === 'read')),
        locale: 'es',
        messages: { es: { 'log.delivery.delivered': 'Entregado', 'log.delivery.read': 'Leído' } },
      }),
    )
    expect(delivered).toContain('Entregado')
    expect(delivered).not.toContain('Leído')
    expect(text(await render(RunLog, { entries: [] }))).toContain('Nothing logged.')
    const [set] = baselineLog
    const slow: LogEntry[] = [
      set!,
      {
        ...set!,
        id: set!.id + 1,
        key: null,
        entry: { kind: 'evaluated', holds: false, facts: {}, error: 'it took over 5 seconds' },
      },
      { ...set!, id: set!.id + 2, key: null, entry: { kind: 'evaluated', holds: false, facts: {} } },
    ]
    const unnamed = text(await render(RunLog, { entries: slow }))
    expect(unnamed).toContain('The condition could not be evaluated: it took over 5 seconds')
    expect(unnamed).toContain('1 row evaluated')
    expect(unnamed).not.toContain('{n}')
    const late = text(await render(RunLog, { entries: log.filter((e) => e.entry.kind === 'delivery') }))
    expect(late).toContain('Read.')
    expect(late).toContain('the run is further back')
    expect(late).not.toContain('Still running.')
  })

  it('list the facts, their kinds and types, and the relations', async () => {
    const words = text(await render(FactCatalogue, { listing }))
    expect(words).toContain('orders_30d Calculated whole number')
    expect(words).toContain('initials Computed text')
    expect(words).toContain('notes Field cannot be compared')
    expect(words).toContain('orders_by_customer → orders (a list)')
    const owned = text(await render(FactCatalogue, { listing: ownedListing }))
    expect(owned).toContain('tier Custom text gold, silver The customer')
    expect(owned).toContain('segment Custom text Retail, Wholesale The customer')
    expect(owned).toContain('noted Custom yes or no')
    const found = text(await render(FactCatalogue, { listing, query: 'placed' }))
    expect(found).toContain('placed_at')
    expect(found).not.toContain('district_id')
  })

  it('list a rule’s versions and what each changed', async () => {
    const words = text(await render(RuleVersions, { versions }))
    expect(words).toContain('Version 3 by bob')
    expect(words).toContain('Changed: Limits')
    expect(words).toContain('The first version.')
    expect(words).toContain('Since renamed: spent_7d is spent_week.')
    const named = text(
      await render(RuleVersions, {
        versions,
        names: { fact: (subject: string, path: string) => `${subject}: ${path.replace('_', ' ')}` },
      }),
    )
    expect(named).toContain('Since renamed: customers: spent 7d is customers: spent week.')
  })
})
