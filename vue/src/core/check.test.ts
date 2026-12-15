import { describe, expect, it } from 'vitest'
import listing from './contract/fixtures/listing.js'
import rules from './contract/fixtures/rules.js'
import type { Definition } from './contract/types.js'
import { problemsOf } from './check.js'
import { emptyDefinition, newAction } from './rule.js'

const catalogue = { facts: listing }

describe('a draft', () => {
  it('that the engine saves has no problem', () => {
    for (const rule of rules) expect(problemsOf(rule.definition, catalogue), rule.name).toEqual([])
  })

  it('names each part wrong as the crate does', () => {
    const draft: Definition = {
      subject: 'customers',
      trigger: { on: 'event', types: ['has space'], key: { body: 'id' } },
      condition: 'nope > 1 && vip == true',
      ask: { question: '{{ai.x}}?', facts: ['name', 'gone'], fields: ['ok', 'ok', '1x'], threshold: 2 },
      guards: { cooldown: '0d', max_per_hour: 0, quiet_hours: { from: '21:00', to: '21:00' } },
      actions: [
        {
          do: 'notify',
          audience: 'sales',
          content: { text: { subject: ' ', text: '{{document.url}} {{nope}}' } },
        },
        {
          do: 'follow_up',
          after: '3x',
          recheck: 'gone == 1',
          then: [
            {
              do: 'send',
              channel: 'whatsapp',
              to: '{{name}}',
              content: {
                template: {
                  name: '',
                  variables: [
                    { name: 'a', value: 'x' },
                    { name: 'a', value: 'y' },
                  ],
                },
              },
            },
          ],
        },
        { do: 'approval', audience: 'a', title: 't', message: 'm', expires: '1d', then: [] },
      ],
      time_zone: 'UTC',
    }
    expect(problemsOf(draft, catalogue).map((p) => [p.part, p.code])).toEqual([
      ['trigger.types[0]', 'event_type'],
      ['trigger.key.body', 'pointer'],
      ['condition', 'unknown_fact'],
      ['ask.threshold', 'threshold'],
      ['ask.facts[1]', 'unknown_fact'],
      ['ask.fields[1]', 'field_name'],
      ['ask.fields[2]', 'field_name'],
      ['ask.question', 'placeholder'],
      ['actions[0].content.subject', 'empty'],
      ['actions[0].content.text', 'placeholder'],
      ['actions[1].after', 'interval'],
      ['actions[1].recheck', 'unknown_fact'],
      ['actions[1].then[0].content.name', 'empty'],
      ['actions[1].then[0].content.variables[1]', 'variable_name'],
      ['actions[2].then', 'no_approved_action'],
      ['guards.cooldown', 'interval'],
      ['guards.max_per_hour', 'most'],
      ['guards.quiet_hours', 'quiet_hours'],
    ])
  })

  it('says the formats there are, and which a fact is not written as', () => {
    const notify = (title: string): Definition => ({
      ...emptyDefinition('customers'),
      actions: [{ do: 'notify', audience: 'sales', content: { text: { subject: title, text: '-' } } }],
    })
    expect(problemsOf(notify('{{orders_30d | euros}}'), catalogue)).toEqual([
      {
        part: 'actions[0].content.subject',
        code: 'unknown_format',
        params: { name: 'orders_30d', format: 'euros', formats: 'number, money, percent, date, datetime' },
      },
    ])
    expect(problemsOf(notify('{{name | money}}'), catalogue)).toEqual([
      { part: 'actions[0].content.subject', code: 'format_type', params: { name: 'name', format: 'money' } },
    ])
    expect(problemsOf(notify('{{orders_30d | money}} {{ orders_30d|percent }}'), catalogue)).toEqual([])
  })

  it('needs a subject with a key, a trigger it can run on and an action', () => {
    expect(problemsOf(emptyDefinition('nothing'), catalogue).map((p) => p.part)).toEqual([
      'subject',
      'actions',
    ])
    const sweep: Definition = {
      ...emptyDefinition('customers'),
      trigger: { on: 'sweep', schedule: 'hourly' },
    }
    expect(problemsOf(sweep, catalogue).map((p) => p.code)).toEqual(['schedule', 'no_action'])
    const event: Definition = {
      ...emptyDefinition('customers'),
      trigger: { on: 'event', types: [], key: 'subject' },
    }
    expect(problemsOf(event, catalogue).map((p) => p.code)).toEqual(['no_event', 'no_action'])
  })

  it('refuses a threshold outside the application’s', () => {
    const asking = (threshold: number): Definition => ({
      ...emptyDefinition('orders'),
      ask: { question: 'Late?', facts: [], fields: [], threshold },
      actions: [{ do: 'notify', audience: 'a', content: { text: { subject: 't', text: 'b' } } }],
    })
    const narrowed = { facts: { ...listing, thresholds: { least: 0.5, most: 0.99 } } }
    const at = (threshold: number) =>
      problemsOf(asking(threshold), narrowed).filter((p) => p.part === 'ask.threshold')
    expect(at(0.49)).toEqual([
      { part: 'ask.threshold', code: 'threshold', params: { least: 0.5, most: 0.99 } },
    ])
    expect(at(1)).toHaveLength(1)
    expect(at(0.5)).toEqual([])
    expect(at(0.99)).toEqual([])
    expect(problemsOf(asking(0.3), { facts: listing }).filter((p) => p.part === 'ask.threshold')).toEqual([])
    // Kept from the version saved before the thresholds narrowed, it is taken.
    const kept = (threshold: number) =>
      problemsOf(asking(threshold), narrowed, { previous: asking(0.3) }).filter(
        (p) => p.part === 'ask.threshold',
      )
    expect(kept(0.3)).toEqual([])
    expect(kept(0.4)).toHaveLength(1)
  })

  it('refuses an event rule about rows a key of several columns names', () => {
    const lines = {
      ...listing,
      subjects: [{ ...listing.subjects[0]!, name: 'lines', key: ['order_id', 'product_id'] }],
    }
    const event: Definition = {
      ...emptyDefinition('lines'),
      trigger: { on: 'event', types: ['line.added.v1'], key: 'subject' },
      actions: [{ do: 'notify', audience: 'a', content: { text: { subject: 't', text: 'b' } } }],
    }
    expect(problemsOf(event, { facts: lines }).map((p) => [p.part, p.code])).toEqual([
      ['trigger.key', 'composite_key'],
    ])
  })

  it('nests four actions deep at most', () => {
    const nest = (depth: number): ReturnType<typeof newAction> =>
      depth === 0
        ? { do: 'notify', audience: 'a', content: { text: { subject: 't', text: 'b' } } }
        : { do: 'follow_up', after: '1d', then: [nest(depth - 1)] }
    const draft = { ...emptyDefinition('customers'), actions: [nest(4)] }
    expect(problemsOf(draft, catalogue).map((p) => [p.part, p.code])).toEqual([
      ['actions[0].then[0].then[0].then[0].then', 'too_deep'],
    ])
    expect(problemsOf({ ...draft, actions: [nest(3)] }, catalogue)).toEqual([])
  })

  it('checks Content::Text.html placeholders and bounds and OR conditions', () => {
    const draft: Definition = {
      ...emptyDefinition('customers'),
      condition: 'vip == true || nonexistent > 1',
      actions: [
        {
          do: 'send',
          channel: 'email',
          to: 'a@example.com',
          content: {
            text: {
              subject: 'Hi {{name}}',
              text: 'Hello {{name}}',
              html: '<p>{{missing_fact}}</p>',
            },
          },
        },
      ],
    }
    expect(problemsOf(draft, catalogue).map((p) => [p.part, p.code])).toEqual([
      ['condition', 'unknown_fact'],
      ['actions[0].content.html', 'placeholder'],
    ])
  })
})
