// The rules the demo's made-up business has written, the versions of the
// first, and the log of one of its runs — shaped as the crate serializes
// them (`Rule`, `Version`, `LogEntry`).
import type { Definition, LogEntry, Rule, Version } from '../src/index.js'

const reminder: Definition = {
  subject: 'invoices',
  trigger: { on: 'sweep', schedule: 'daily 09:00' },
  condition: 'status == "sent" && days_overdue >= 3 && customer.balance > 500.0',
  ask: {
    question: 'Is {{customer.name}} still silent about when they will pay?',
    facts: ['customer.name', 'customer.last_message'],
    fields: [],
    threshold: 0.8,
  },
  guards: { cooldown: '7d', max_per_run: 200, quiet_hours: { from: '20:00', to: '08:00' } },
  actions: [
    {
      do: 'send',
      channel: 'whatsapp',
      to: '{{customer.phone}}',
      content: {
        template: {
          name: 'payment_reminder',
          language: 'en',
          variables: [
            { name: '1', value: '{{customer.name}}' },
            { name: '2', value: '{{number}}' },
            { name: '3', value: '{{balance}}' },
          ],
        },
      },
    },
    {
      do: 'follow_up',
      after: '2d',
      recheck: 'status == "sent"',
      then: [
        {
          do: 'notify',
          audience: 'account_managers',
          title: '{{customer.name}} still hasn’t paid {{number}}',
          body: 'Reminded on WhatsApp two days ago; {{balance}} is still due.',
        },
      ],
    },
  ],
  time_zone: 'America/New_York',
}

export const rules: Rule[] = [
  {
    id: 1,
    owner: 'demo',
    name: 'Remind customers of overdue invoices',
    version: 3,
    definition: reminder,
    active: true,
    halted: false,
    created_at: '2026-09-14T15:02:00Z',
  },
  {
    id: 2,
    owner: 'demo',
    name: 'Thank customers who pay',
    version: 1,
    definition: {
      subject: 'invoices',
      trigger: { on: 'event', types: ['invoice.paid.v1'], key: 'subject' },
      condition: 'total >= 500.0',
      guards: { quiet_hours: { from: '20:00', to: '08:00' } },
      actions: [
        {
          do: 'send',
          channel: 'email',
          to: '{{customer.email}}',
          content: {
            text: {
              subject: 'Thank you for paying {{number}}',
              text: 'Hi {{customer.name}}, we received your payment of {{total}}. Thank you!',
            },
          },
        },
      ],
      time_zone: 'America/New_York',
    },
    active: true,
    halted: false,
    created_at: '2026-10-02T13:40:00Z',
  },
  {
    id: 3,
    owner: 'demo',
    name: 'Hold unusual invoices for approval',
    version: 2,
    definition: {
      subject: 'invoices',
      trigger: { on: 'event', types: ['invoice.sent.v1'], key: 'subject' },
      condition: 'total > 800.0',
      ask: {
        question: 'Does {{number}}, for {{total}}, look unusual for {{customer.name}}?',
        facts: ['number', 'total', 'customer.name', 'customer.balance'],
        fields: ['reason'],
        threshold: 0.85,
      },
      guards: { max_per_hour: 10 },
      actions: [
        {
          do: 'approval',
          audience: 'finance',
          title: 'Hold {{number}}?',
          message: 'The AI says: {{ai.reason}}',
          expires: '24h',
          then: [
            {
              do: 'execute',
              operation: 'hold_invoice',
              input: { invoice: '{{number}}', reason: '{{ai.reason}}' },
            },
          ],
        },
      ],
      time_zone: 'America/New_York',
    },
    active: true,
    halted: true,
    created_at: '2026-10-20T16:15:00Z',
  },
  {
    id: 4,
    owner: 'demo',
    name: 'Monthly statement on request',
    version: 1,
    definition: {
      subject: 'customers',
      trigger: { on: 'manual' },
      condition: 'balance > 0.0',
      guards: {},
      actions: [
        {
          do: 'document',
          kind: 'statement',
          then: [
            {
              do: 'send',
              channel: 'email',
              to: '{{email}}',
              content: {
                text: { subject: 'Your statement', text: 'Hi {{name}}, your statement: {{document.url}}' },
              },
            },
          ],
        },
      ],
      time_zone: 'America/New_York',
    },
    active: false,
    halted: false,
    created_at: '2026-11-03T10:00:00Z',
  },
]

// The first rule's history: a reminder, then a second look, then the AI.
const [send, followUp] = reminder.actions
export const versions: Version[] = [
  {
    rule: 1,
    version: 1,
    definition: { ...reminder, ask: null, actions: [send!], guards: { cooldown: '7d' } },
    created_by: 'Maria',
    created_at: '2026-09-14T15:02:00Z',
  },
  {
    rule: 1,
    version: 2,
    definition: { ...reminder, ask: null, actions: [send!, followUp!] },
    created_by: 'Maria',
    created_at: '2026-10-01T17:30:00Z',
  },
  { rule: 1, version: 3, definition: reminder, created_by: 'James', created_at: '2026-11-12T14:05:00Z' },
]

// One sweep of the first rule, two days ago: four invoices read, one the
// AI held back, one in its cooldown, two reminded — and two days later, the
// second look at each: one still unpaid, one paid meanwhile.
const tick = '2026-11-28T14:00:00Z'
const later = '2026-11-30T14:00:00Z'
let next = 0
const entry = (at: string, key: number | null, e: LogEntry['entry']): LogEntry => ({
  id: ++next,
  at,
  run: 812,
  rule: 1,
  version: 3,
  key: key == null ? null : [key],
  entry: e,
})
const facts = (number: string, customer: string, days: number, balance: number, owed: number) => ({
  number,
  'customer.name': customer,
  status: 'sent',
  days_overdue: days,
  balance,
  'customer.balance': owed,
})
const asked = (answer: boolean, confidence: number): LogEntry['entry'] => ({
  kind: 'asked',
  holds: answer,
  answer,
  confidence,
  threshold: 0.8,
  fields: {},
  cost: { input_tokens: 214, output_tokens: 9, amount: 0.0004 },
})
type Outcome = Extract<LogEntry['entry'], { kind: 'action' }>['outcome']
const done = (at: string, key: number, job: number, step: string, action: string, outcome: Outcome) =>
  entry(at, key, { kind: 'action', job, step, action, outcome })

export const log: LogEntry[] = [
  entry(tick, null, { kind: 'triggered', by: { trigger: 'sweep', tick } }),
  entry(tick, 1042, {
    kind: 'evaluated',
    holds: true,
    facts: facts('INV-1042', 'Northwind Traders', 3, 1840.5, 2310.75),
  }),
  entry(tick, 1042, asked(true, 0.93)),
  entry(tick, 1042, { kind: 'fired', window: tick, jobs: [5101, 5102] }),
  entry(tick, 1057, {
    kind: 'evaluated',
    holds: true,
    facts: facts('INV-1057', 'Summit Dental', 4, 720, 720),
  }),
  entry(tick, 1057, asked(false, 0.91)),
  entry(tick, 1063, {
    kind: 'evaluated',
    holds: true,
    facts: facts('INV-1063', 'Harborview Hotel', 5, 960, 1415.2),
  }),
  entry(tick, 1063, { kind: 'held', guard: { name: 'cooldown', until: '2026-11-30T14:00:00Z' } }),
  entry(tick, 1071, {
    kind: 'evaluated',
    holds: true,
    facts: facts('INV-1071', 'Granite Builders', 3, 655.4, 1204.9),
  }),
  entry(tick, 1071, asked(true, 0.88)),
  entry(tick, 1071, { kind: 'fired', window: tick, jobs: [5103, 5104] }),
  entry(tick, null, { kind: 'finished', evaluated: 4, fired: 2, outcome: { outcome: 'completed' } }),
  done(tick, 1042, 5101, 'actions[0]', 'send', { outcome: 'done' }),
  done(tick, 1071, 5103, 'actions[0]', 'send', {
    outcome: 'retrying',
    attempt: 1,
    at: '2026-11-28T14:03:00Z',
    reason: 'WhatsApp answered 503',
  }),
  done('2026-11-28T14:03:00Z', 1071, 5103, 'actions[0]', 'send', { outcome: 'done' }),
  done(later, 1042, 5102, 'actions[1]', 'follow_up', { outcome: 'still_holds' }),
  done(later, 1042, 5105, 'actions[1].then[0]', 'notify', { outcome: 'done' }),
  done(later, 1071, 5104, 'actions[1]', 'follow_up', { outcome: 'no_longer_holds' }),
]
