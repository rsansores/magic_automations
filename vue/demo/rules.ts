// The rules the demo's made-up business has written, the versions of the
// first, and the log of one of its runs — shaped as the crate serializes
// them (`Rule`, `Version`, `LogEntry`).
import type { Definition, LogEntry, Rule, Version } from '../src/index.js'
import { invoiceFacts } from './ledger.js'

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
          content: {
            text: {
              subject: '{{customer.name}} still hasn’t paid {{number}}',
              text: 'Reminded on WhatsApp two days ago; {{balance}} is still due.',
            },
          },
        },
      ],
    },
  ],
  time_zone: 'UTC',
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
    archived_at: null,
    archived_by: null,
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
      time_zone: 'UTC',
    },
    active: true,
    halted: false,
    created_at: '2026-10-02T13:40:00Z',
    archived_at: null,
    archived_by: null,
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
      time_zone: 'UTC',
    },
    active: true,
    halted: true,
    created_at: '2026-10-20T16:15:00Z',
    archived_at: null,
    archived_by: null,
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
      time_zone: 'UTC',
    },
    active: false,
    halted: false,
    created_at: '2026-11-03T10:00:00Z',
    archived_at: '2026-11-30T09:00:00Z',
    archived_by: 'James',
  },
  {
    id: 5,
    owner: 'demo',
    name: 'Escalate customers with several late invoices',
    version: 1,
    definition: {
      subject: 'customers',
      trigger: { on: 'sweep', schedule: 'daily 09:00' },
      facts: [
        {
          name: 'late_invoices',
          formula: {
            aggregate: {
              function: 'count',
              list: 'invoices_by_customer',
              filter: 'status == "sent" && due_on < now - duration("360h")',
            },
          },
        },
      ],
      condition: 'late_invoices >= 2 && paid_90d < 5000.0',
      guards: { cooldown: '30d' },
      actions: [
        {
          do: 'notify',
          audience: 'account_managers',
          content: {
            text: {
              subject: '{{name}} has {{late_invoices}} invoices unpaid 15 days past due',
              text: '{{balance}} is due in all. Call them before sending anything else.',
            },
          },
        },
      ],
      time_zone: 'UTC',
    },
    active: true,
    halted: false,
    created_at: '2026-11-28T11:20:00Z',
    archived_at: null,
    archived_by: null,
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
    renamed: [],
  },
  {
    rule: 1,
    version: 2,
    definition: { ...reminder, ask: null, actions: [send!, followUp!] },
    created_by: 'Maria',
    created_at: '2026-10-01T17:30:00Z',
    renamed: [],
  },
  {
    rule: 1,
    version: 3,
    definition: reminder,
    created_by: 'James',
    created_at: '2026-11-12T14:05:00Z',
    renamed: [],
  },
]

// One sweep of the first rule, read off the ledger: the four invoices whose
// condition became true on Nov 24. The AI held one back; the other three
// were reminded, one after WhatsApp failed once; and two days later the
// second look at each found it still unpaid, so their account managers were
// told.
const tick = '2026-11-24T09:00:00Z'
const later = '2026-11-26T09:00:00Z'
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
const job = (at: string, key: number, id: number, step: string, action: string, outcome: Outcome) =>
  entry(at, key, { kind: 'action', job: id, step, action, outcome })
const read = (id: number) =>
  entry(tick, id, { kind: 'evaluated', holds: true, facts: invoiceFacts(id, Date.parse(tick)) })
// An invoice reminded: the AI's yes, the firing and its message.
const reminded = (id: number, confidence: number, jobs: number, send: Outcome[]) => [
  read(id),
  entry(tick, id, asked(true, confidence)),
  entry(tick, id, { kind: 'fired', window: tick, jobs: [jobs, jobs + 1] }),
  ...send.map((outcome) => job(tick, id, jobs, 'actions[0]', 'send', outcome)),
]
// Two days later, the second look: still unpaid, so the account manager is told.
const lookedAgain = (id: number, jobs: number) => [
  job(later, id, jobs + 1, 'actions[1]', 'follow_up', { outcome: 'still_holds' }),
  job(later, id, jobs + 2, 'actions[1].then[0]', 'notify', { outcome: 'done' }),
]

export const log: LogEntry[] = [
  entry(tick, null, { kind: 'triggered', by: { trigger: 'sweep', tick } }),
  ...reminded(1004, 0.93, 5101, [{ outcome: 'done' }]),
  read(1038),
  entry(tick, 1038, asked(false, 0.91)),
  ...reminded(1097, 0.88, 5104, [
    { outcome: 'retrying', attempt: 1, at: '2026-11-24T09:03:00Z', reason: 'WhatsApp answered 503' },
  ]),
  ...reminded(1124, 0.9, 5107, [{ outcome: 'done' }]),
  entry(tick, null, {
    kind: 'finished',
    evaluated: 4,
    not_readable: 0,
    fired: 3,
    outcome: { outcome: 'completed' },
  }),
  job('2026-11-24T09:03:00Z', 1097, 5104, 'actions[0]', 'send', { outcome: 'done' }),
  ...lookedAgain(1004, 5101),
  ...lookedAgain(1097, 5104),
  ...lookedAgain(1124, 5107),
]
