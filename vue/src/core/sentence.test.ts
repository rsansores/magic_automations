import { describe, expect, it } from 'vitest'
import listing from './contract/fixtures/listing.js'
import rules from './contract/fixtures/rules.js'
import type { Definition } from './contract/types.js'
import { translator } from './i18n.js'
import { namesOf } from './names.js'
import { sayFormula, sentenceOf } from './sentence.js'

const [lapsed, doubtful, welcome] = rules.map((r) => r.definition as Definition) as [
  Definition,
  Definition,
  Definition,
]
const english = { t: translator('en'), locale: 'en', names: namesOf({ facts: listing }) }

describe('the sentence a rule reads as', () => {
  it('says every step, in English by default', () => {
    expect(sentenceOf(lapsed, english).text).toBe(
      'Every day at 09:00, for each row of customers where vip, district.name is North or South, and ' +
        'orders_30d is 0, once each time that becomes true: generate statement, and email ' +
        'accounts@example.com; after 3 days, if orders_30d is 0, notify sales. Never more than once in ' +
        '7 days for one row, at most 500 rows a run, and no messages from 21:00 to 08:00.',
    )
    expect(sentenceOf(doubtful, english).text).toBe(
      'When order.placed.v1 comes, for each row of orders where total is more than 1,000 and status is ' +
        'open, if the AI answers yes, at least 80% sure, to “Does an order of total look like a ' +
        'mistake?”: ask managers for approval, and once approved run hold_order; ask the AI, and send ' +
        '+5215512345678 a WhatsApp message with the template order_note. At most 20 times an hour.',
    )
    expect(sentenceOf(welcome, english).text).toBe(
      'When asked, for each row of customers: post in sales; email welcome@example.com; notify sales.',
    )
  })

  it('gives each part apart, for a host that lays them out', () => {
    const sentence = sentenceOf(lapsed, english)
    expect(sentence.when).toBe('Every day at 09:00')
    expect(sentence.conditions).toEqual(['vip', 'district.name is North or South', 'orders_30d is 0'])
    expect(sentence.enters).toBe('once each time that becomes true')
    expect(sentence.ask).toBeNull()
    expect(sentence.limits).toHaveLength(3)
  })

  it('says the days of a daily sweep, and that it fires at every run', () => {
    const swept = (schedule: string, fires?: 'every_run'): Definition => ({
      ...lapsed,
      trigger: { on: 'sweep', schedule, ...(fires ? { fires } : {}) },
    })
    expect(sentenceOf(swept('daily mon wed fri 09:00 18:00'), english).when).toBe(
      'Every Monday, Wednesday, and Friday at 09:00 and 18:00',
    )
    expect(sentenceOf(swept('daily mon tue wed thu fri sat sun 09:00'), english).when).toBe(
      'Every day at 09:00',
    )
    const every = sentenceOf(swept('daily sat 09:00', 'every_run'), english)
    expect(every.when).toBe('Every Saturday at 09:00')
    expect(every.enters).toBe('at every run while that holds')
    expect(every.text).toContain('orders_30d is 0, at every run while that holds:')
    expect(sentenceOf({ ...swept('every 15m', 'every_run'), condition: null }, english).enters).toBeNull()
  })

  it('says any text, whatever its braces hold, each fact by its name', () => {
    const send = (to: string): Definition => ({
      ...welcome,
      actions: [{ do: 'send', channel: 'email', to, content: { text: { text: 'x' } } }],
    })
    expect(sentenceOf(send('{{email)}}'), english).actions).toBe('email email)')
    const dollars = { ...english, names: namesOf({ facts: listing }, { fact: () => '$& $1' }) }
    expect(sentenceOf(send('{{name}} at {{ai.why}} {{x'), dollars).actions).toBe(
      'email $& $1 at {{ai.why}} {{x',
    )
    expect(sentenceOf(send('{{name | money}} {{ ai.why|number }} {{name | euros}}'), english).actions).toBe(
      'email name as money {{ai.why | number}} {{name | euros}}',
    )
    const recheck: Definition = {
      ...welcome,
      actions: [{ do: 'follow_up', after: '1d', recheck: '', then: [] }],
    }
    expect(sentenceOf(recheck, english).actions).toBe('after 1 day, if it still holds')
  })

  it('says OR conditions as a disjunction and complex conditions as one that holds', () => {
    const orSentence = sentenceOf({ ...welcome, condition: 'vip || orders_30d > 2' }, english)
    expect(orSentence.conditions).toEqual(['vip', 'orders_30d is more than 2'])
    expect(orSentence.text).toContain('where vip or orders_30d is more than 2')

    const complex = sentenceOf({ ...welcome, condition: 'vip && orders_30d > 2 || name == "Ann"' }, english)
    expect(complex.conditions).toEqual(['its condition holds'])
  })

  it('is said in the host’s words, of its own names', () => {
    const t = translator('es-MX', {
      es: {
        'sentence.when.daily': 'Cada día a las {times}',
        'sentence.subject': 'para cada {subject}',
        'sentence.where': 'con {conditions}',
        'sentence.enters': 'que entre en ese estado',
        'sentence.clause.is_true': '{fact}',
        'sentence.clause.in': '{fact} {value}',
        'sentence.clause.eq': '{fact} igual a {value}',
        'sentence.action.document': 'genera su {document}',
        'sentence.action.send.email': 'mándalo por correo a {to}',
        'sentence.then.document': '{action} y {then}',
        'sentence.action.follow_up.recheck': 'a los {after}, si sigue con {recheck}',
        'sentence.then.follow_up': '{action}, {then}',
        'sentence.action.notify': 'avisa a {audience}',
        'sentence.limit.cooldown': 'nunca más de una vez cada {interval}',
        'sentence.limit.max_per_run': { one: 'máximo {n} por barrido', other: 'máximo {n} por barrido' },
        'sentence.limit.quiet_hours': 'nunca entre {from} y {to}',
        'interval.d': { one: '{n} día', other: '{n} días' },
      },
    })
    const names = namesOf(
      {
        facts: listing,
        audiences: [{ name: 'sales', label: 'ventas' }],
        documents: [{ name: 'statement', label: 'estado de cuenta' }],
      },
      {
        subject: () => 'cliente',
        fact: (_, path) =>
          ({ vip: 'VIP', 'district.name': 'del distrito', orders_30d: 'pedidos en 30 días' })[path] ?? path,
      },
    )
    expect(sentenceOf(lapsed, { t, locale: 'es-MX', names }).text).toBe(
      'Cada día a las 09:00, para cada cliente con VIP, del distrito North o South y pedidos en 30 días ' +
        'igual a 0, que entre en ese estado: genera su estado de cuenta y mándalo por correo a ' +
        'accounts@example.com; a los 3 días, si sigue con pedidos en 30 días igual a 0, avisa a ventas. ' +
        'Nunca más de una vez cada 7 días, máximo 500 por barrido y nunca entre 21:00 y 08:00.',
    )
  })

  it('says what a calculated fact of the rule’s own is, where a condition names it', () => {
    const rule: Definition = {
      ...welcome,
      facts: [
        {
          name: 'open',
          formula: {
            aggregate: {
              function: 'count',
              list: 'orders_by_customer',
              filter: 'status == "open"',
              window: '30d',
              time: 'placed_at',
            },
          },
        },
        {
          name: 'ratio',
          formula: {
            divide: [
              { aggregate: { function: 'sum', list: 'orders_by_customer', field: 'total' } },
              {
                add: [
                  {
                    aggregate: {
                      function: 'last',
                      list: 'orders_by_customer',
                      field: 'total',
                      time: 'placed_at',
                    },
                  },
                  { number: 1 },
                ],
              },
            ],
          },
        },
      ],
      condition: 'open >= 3 && vip == true',
    }
    const said = sentenceOf(rule, { ...english, listing })
    expect(said.conditions).toEqual([
      'open (the number of orders_by_customer where status is open whose placed_at is today or in the 30 days before) is at least 3',
      'vip',
    ])
    expect(said.facts).toEqual([
      'open is the number of orders_by_customer where status is open whose placed_at is today or in the 30 days before',
      'ratio is the sum of the total of orders_by_customer divided by (the total of the latest of orders_by_customer by placed_at plus 1)',
    ])
    const windows = (window: string) =>
      sayFormula(
        {
          aggregate: {
            function: 'avg',
            list: 'orders_by_customer',
            field: 'total',
            window,
            time: 'placed_at',
          },
        },
        'customers',
        { ...english, listing },
      )
    // With no listing to say whose fields they are, they are said as their paths.
    const named = { ...english, names: namesOf({ facts: listing }, { fact: (s, p) => `${s}:${p}` }) }
    expect(
      sayFormula(
        { aggregate: { function: 'max', list: 'orders_by_customer', field: 'total' } },
        'customers',
        named,
      ),
    ).toBe('the greatest total of orders_by_customer')
    const valued = { ...named, names: { ...named.names, value: () => 'guessed' } }
    expect(
      sayFormula(
        { aggregate: { function: 'count', list: 'orders_by_customer', filter: 'status == "open"' } },
        'customers',
        valued,
      ),
    ).toBe('the number of orders_by_customer where status is open')
    expect(
      sayFormula(
        { aggregate: { function: 'max', list: 'orders_by_customer', field: 'total' } },
        'customers',
        {
          ...named,
          listing,
        },
      ),
    ).toBe('the greatest orders:total of orders_by_customer')
    expect(windows('0d')).toBe('the average total of orders_by_customer whose placed_at is today')
    expect(windows('1h')).toBe(
      'the average total of orders_by_customer whose placed_at is within the last hour',
    )
    expect(windows('4sw')).toBe(
      'the average total of orders_by_customer whose placed_at is on this weekday in each of the last 4 weeks',
    )
  })
})
