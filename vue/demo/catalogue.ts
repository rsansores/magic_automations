// What the demo's made-up application lets its users automate over: the
// facts a `Facts::listing` of its schema would serialize, and what only the
// application knows — its events, operations, documents, audiences and
// templates.
import type { Catalogue, ListedFact, Listing, Names, SharedFact } from '../src/index.js'

const field = (
  name: string,
  field_type: NonNullable<ListedFact['field_type']>,
  description: string,
  extra: Partial<ListedFact> = {},
): ListedFact => ({
  name,
  kind: 'field',
  value_type:
    field_type === 'integer'
      ? 'int'
      : field_type === 'decimal'
        ? 'double'
        : field_type === 'boolean'
          ? 'bool'
          : field_type === 'date' || field_type === 'timestamp'
            ? 'timestamp'
            : field_type === 'json' || field_type === 'other'
              ? null
              : 'string',
  field_type,
  values: [],
  nullable: false,
  description,
  ...extra,
})

export const listing: Listing = {
  // The app lets a rule fire on an AI's yes of 50 % to 99 % sure:
  // `Engine::builder(..).thresholds(0.5..=0.99)`.
  thresholds: { least: 0.5, most: 0.99 },
  subjects: [
    {
      name: 'invoices',
      description: 'The invoices sent to customers.',
      key: ['id'],
      facts: [
        field('id', 'integer', 'The invoice’s id.'),
        field('number', 'text', 'The invoice number, as printed.'),
        field('status', 'enum', 'Where the invoice is: drafted, sent, paid or voided.', {
          values: ['draft', 'sent', 'paid', 'void'],
        }),
        field('total', 'decimal', 'The invoice’s total, taxes included.'),
        field('balance', 'decimal', 'What is still due on the invoice.'),
        field('issued_on', 'date', 'The day the invoice was sent.'),
        field('due_on', 'date', 'The day payment is due.'),
        field('customer_id', 'integer', 'The customer billed.'),
        {
          name: 'days_overdue',
          kind: 'registered',
          value_type: 'int',
          field_type: null,
          values: [],
          nullable: true,
          description: 'Whole days since the due date; 0 when not yet due.',
        },
      ],
      relations: [
        {
          name: 'customer',
          target: 'customers',
          columns: ['customer_id'],
          many: false,
          description: 'The customer billed.',
        },
        { name: 'payments_by_invoice', target: 'payments', columns: ['id'], many: true, description: null },
      ],
    },
    {
      name: 'customers',
      description: 'The customers the business bills.',
      key: ['id'],
      facts: [
        field('id', 'integer', 'The customer’s id.'),
        field('name', 'text', 'The customer’s name.'),
        field('email', 'text', 'Where invoices are emailed.'),
        field('phone', 'text', 'A mobile number, in E.164.'),
        field('account_manager', 'text', 'Who looks after the account.'),
        field('last_message', 'text', 'The last thing the customer wrote to us.', { nullable: true }),
        // A field this owner added to its customers, kept as a row of values:
        // `Engine::listing` lists it for this owner alone.
        field('segment', 'enum', 'The segment the owner puts the customer in.', {
          kind: 'keyed',
          values: ['retail', 'wholesale', 'public sector'],
          nullable: true,
        }),
        {
          name: 'balance',
          kind: 'calculated',
          value_type: 'double',
          field_type: null,
          values: [],
          nullable: true,
          description: 'What the customer owes, over every invoice not yet paid.',
        },
      ],
      relations: [
        { name: 'invoices_by_customer', target: 'invoices', columns: ['id'], many: true, description: null },
      ],
    },
    {
      name: 'payments',
      description: 'The payments received.',
      key: ['id'],
      facts: [
        field('id', 'integer', 'The payment’s id.'),
        field('amount', 'decimal', 'How much was received.'),
        field('received_at', 'timestamp', 'When it was received.'),
        field('invoice_id', 'integer', 'The invoice it pays.'),
      ],
      relations: [
        {
          name: 'invoice',
          target: 'invoices',
          columns: ['invoice_id'],
          many: false,
          description: 'The invoice it pays.',
        },
      ],
    },
  ],
}

// What the owner shares among its rules: kept by the app, and offered in
// every rule beside the fields.
export const shared: SharedFact[] = [
  {
    subject: 'customers',
    name: 'paid_90d',
    formula: {
      aggregate: {
        function: 'sum',
        list: 'invoices_by_customer',
        field: 'total',
        filter: 'status == "paid"',
        window: '90d',
        time: 'issued_on',
      },
    },
    description: 'What the customer paid on the invoices issued in the last 90 days.',
    rules: 3,
  },
]

export const catalogue: Catalogue = {
  facts: listing,
  shared,
  events: [
    { type: 'invoice.sent.v1', subject: 'invoices', label: 'an invoice is sent' },
    { type: 'invoice.paid.v1', subject: 'invoices', label: 'an invoice is paid' },
    { type: 'payment.received.v1', subject: 'payments', label: 'a payment arrives' },
  ],
  operations: [
    {
      name: 'hold_invoice',
      subject: 'invoices',
      label: 'Put the invoice on hold',
      input: {
        type: 'object',
        required: ['invoice'],
        properties: { invoice: { type: 'string' }, reason: { type: 'string' } },
      },
    },
  ],
  documents: [{ name: 'statement', label: 'account statement' }],
  audiences: [
    { name: 'account_managers', label: 'the account managers' },
    { name: 'finance', label: 'the finance team' },
  ],
  templates: [
    { name: 'payment_reminder', label: 'Payment reminder', channel: 'whatsapp', variables: ['1', '2', '3'] },
  ],
}

// What a person calls the facts: the host's words, laid over the columns'.
const labels: Record<string, string> = {
  balance: 'amount due',
  due_on: 'due date',
  issued_on: 'issue date',
  'customer.balance': 'customer’s balance',
}

// And the lists a calculated fact aggregates.
const lists: Record<string, string> = {
  invoices_by_customer: 'their invoices',
  'customer.invoices_by_customer': 'the customer’s invoices',
  payments_by_invoice: 'its payments',
  'invoices_by_customer.payments_by_invoice': 'their payments',
}

export const names: Partial<Names> = {
  list: (_, path) => lists[path] ?? path.replaceAll('_', ' '),
  fact: (_, path) =>
    labels[path] ??
    path
      .split('.')
      .map((part, i, all) => (i < all.length - 1 ? `${part}’s` : part))
      .join(' ')
      .replaceAll('_', ' '),
}
