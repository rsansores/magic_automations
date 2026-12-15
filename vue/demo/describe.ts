// The demo's stand-in for the AI that drafts a rule from a description: no
// model and no network, only what an app's handler of `Engine::describe`
// would answer for the example below, read from the words typed. An app
// sends the text to its server, which asks its own AI.
import type { Action, Definition, Drafted } from '../src/index.js'

export const example =
  'Remind customers 3 days after an invoice is overdue if they owe more than $500, then tell the account manager'

const number = (text: string, pattern: RegExp) => {
  const found = pattern.exec(text)?.[1]
  return found === undefined ? null : Number(found.replaceAll(',', ''))
}

/** What the stand-in drafts from `text`. */
export function draft(text: string): Drafted {
  const words = text.toLowerCase()
  const cost = { input_tokens: 3120, output_tokens: 410, amount: 0.0153 }
  if (!/invoice|overdue|owe|pay/.test(words))
    return {
      definition: {
        subject: 'invoices',
        trigger: { on: 'manual' },
        guards: {},
        actions: [],
        time_zone: 'UTC',
      },
      missing: [
        {
          part: 'actions',
          kind: 'unresolved',
          detail:
            'This demo’s stand-in for the AI drafts only reminders of overdue invoices: try the example.',
        },
      ],
      cost,
    }
  const days = number(words, /(\d+)\s*days?/) ?? 3
  const owed = number(words, /\$\s?([\d,]+(?:\.\d+)?)/)
  const clauses = ['status == "sent"', `days_overdue >= ${days}`]
  if (owed != null) clauses.push(`customer.balance > ${owed.toFixed(1)}`)
  const remind: Action = words.includes('email')
    ? {
        do: 'send',
        channel: 'email',
        to: '{{customer.email}}',
        content: {
          text: {
            subject: '{{number}} is overdue',
            text: 'Hi {{customer.name}}, {{number}} is {{days_overdue}} days overdue: {{balance}} is still due.',
          },
        },
      }
    : {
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
      }
  const definition: Definition = {
    subject: 'invoices',
    trigger: { on: 'sweep', schedule: 'daily 09:00' },
    condition: clauses.join(' && '),
    guards: { cooldown: '7d' },
    actions: [remind],
    time_zone: 'UTC',
  }
  const missing: Drafted['missing'] = []
  if (/account manager|tell|notify/.test(words)) {
    definition.actions.push({
      do: 'notify',
      audience: '',
      content: {
        text: {
          subject: '{{customer.name}} was reminded of {{number}}',
          text: '{{balance}} is due, {{days_overdue}} days late.',
        },
      },
    })
    missing.push({
      part: 'actions[1].audience',
      kind: 'unresolved',
      detail:
        'Who should be told: the account managers as a team, or only this customer’s own account manager?',
    })
  }
  return { definition, missing, cost }
}
