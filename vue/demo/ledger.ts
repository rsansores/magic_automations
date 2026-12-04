// A made-up ledger — customers, their invoices and when each was paid — and
// a backtest over it that runs in the browser: what the crate's
// `Engine::backtest` does on the server, reading the past of the
// application's tables. The condition is read with the package's own
// `readCondition`, so the demo tests exactly what the editor wrote.
import {
  arithmeticOf,
  parseInterval,
  parseSchedule,
  parseWindow,
  readCondition,
  secondsOf,
  sidesOf,
  type Aggregation,
  type Backtest,
  type Clause,
  type Definition,
  type Firing,
  type Formula,
  type Literal,
  type SharedFact,
} from '../src/index.js'

const DAY = 86_400_000
/** The demo's "now": the end of every backtest. */
export const NOW = Date.UTC(2026, 10, 30, 18, 0)

interface Customer {
  id: number
  name: string
  email: string
  phone: string
  account_manager: string
  last_message: string | null
}

interface Invoice {
  id: number
  number: string
  customer: Customer
  total: number
  issued: number
  due: number
  /** When it was paid, if it was. */
  paid: number | null
}

// A small deterministic random source, so every visit sees the same ledger.
function random(seed: number) {
  return () => {
    seed = (seed + 0x6d2b79f5) | 0
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

const NAMES = [
  'Northwind Traders',
  'Blue Harbor Café',
  'Greenleaf Studio',
  'Summit Dental',
  'Brightside Bakery',
  'Oakridge Fitness',
  'Pinecrest Books',
  'Riverbend Florist',
  'Copperline Print',
  'Maple & Main Deli',
  'Silverline Taxis',
  'Harborview Hotel',
  'Lumen Architects',
  'Redwood Garage',
  'Starling Yoga',
  'Atlas Movers',
  'Bluebird Daycare',
  'Cedar Legal',
  'Driftwood Surf Co.',
  'Elm Street Pharmacy',
  'Foxglove Salon',
  'Granite Builders',
  'Hilltop Vineyard',
  'Ironclad Security',
]
const MANAGERS = ['Maria', 'James', 'Priya']
const MESSAGES = [
  null,
  'We will pay on Friday, sorry for the delay.',
  'Can you send the invoice again? I can’t find it.',
  'Thanks!',
  null,
  'Our accountant is on holiday until next week.',
]

function ledger(): { customers: Customer[]; invoices: Invoice[] } {
  const rand = random(7)
  const pick = <T>(list: readonly T[]) => list[Math.floor(rand() * list.length)]!
  const customers = NAMES.map((name, i) => ({
    id: i + 1,
    name,
    email: `billing@${name.toLowerCase().replace(/[^a-z]+/g, '')}.example`,
    phone: `+1555010${String(i).padStart(4, '0')}`,
    account_manager: pick(MANAGERS),
    last_message: pick(MESSAGES),
  }))
  const invoices: Invoice[] = []
  for (let i = 0; i < 150; i++) {
    const customer = pick(customers)
    const issued = NOW - Math.floor(rand() * 75 + 1) * DAY
    const due = issued + 30 * DAY
    const total = Math.round((80 + rand() ** 2 * 900) * 100) / 100
    // Most pay around the due date; some late; some not yet.
    const r = rand()
    const paid =
      r < 0.55
        ? due - Math.floor(rand() * 10) * DAY
        : r < 0.8
          ? due + Math.floor(rand() * 20 + 1) * DAY
          : null
    invoices.push({
      id: 1000 + i,
      number: `INV-${1000 + i}`,
      customer,
      total,
      issued,
      due,
      paid: paid != null && paid <= NOW ? paid : null,
    })
  }
  return { customers, invoices }
}

const { customers, invoices } = ledger()
const byCustomer = new Map<Customer, Invoice[]>()
for (const inv of invoices) byCustomer.set(inv.customer, [...(byCustomer.get(inv.customer) ?? []), inv])

const day = (ms: number) => new Date(ms).toISOString().slice(0, 10)

/** An invoice's facts as they were at `at`, and its customer's, by path. */
function factsAt(invoice: Invoice, at: number): Record<string, Literal | null> {
  const open = (inv: Invoice) => inv.issued <= at && (inv.paid == null || inv.paid > at)
  const unpaid = open(invoice)
  const owed = byCustomer.get(invoice.customer)!.filter(open)
  const { customer } = invoice
  return {
    id: invoice.id,
    number: invoice.number,
    status: unpaid ? 'sent' : 'paid',
    total: invoice.total,
    balance: unpaid ? invoice.total : 0,
    issued_on: day(invoice.issued),
    due_on: day(invoice.due),
    customer_id: customer.id,
    days_overdue: unpaid ? Math.max(0, Math.floor((at - invoice.due) / DAY)) : 0,
    'customer.id': customer.id,
    'customer.name': customer.name,
    'customer.email': customer.email,
    'customer.phone': customer.phone,
    'customer.account_manager': customer.account_manager,
    'customer.last_message': customer.last_message,
    'customer.balance': Math.round(owed.reduce((sum, inv) => sum + inv.total, 0) * 100) / 100,
  }
}

// A literal and a fact are the same value: an integer may be a bigint.
const same = (a: Literal | null | undefined, b: Literal | null | undefined) =>
  a != null && String(a) === String(b)

function holds(clause: Clause, facts: Record<string, Literal | null>, at: number): boolean {
  const value = facts[clause.fact] ?? null
  const other = clause.value
  const asTime = (v: Literal | null) => (v == null ? NaN : Date.parse(String(v)))
  switch (clause.op) {
    case 'is_null':
      return value == null
    case 'is_not_null':
      return value != null
    case 'is_true':
      return value === true
    case 'is_false':
      return value === false
  }
  if (value == null) return false
  switch (clause.op) {
    case 'eq':
      return same(value, other)
    case 'ne':
      return !same(value, other)
    case 'gt':
      return other != null && value > other
    case 'ge':
      return other != null && value >= other
    case 'lt':
      return other != null && value < other
    case 'le':
      return other != null && value <= other
    case 'in':
      return (clause.values ?? []).some((v) => same(v, value))
    case 'not_in':
      return !(clause.values ?? []).some((v) => same(v, value))
    case 'contains':
      return String(value).includes(String(other))
    case 'starts_with':
      return String(value).startsWith(String(other))
    case 'ends_with':
      return String(value).endsWith(String(other))
    case 'older_than':
    case 'within_last': {
      const length = parseInterval(String(other))
      if (!length) return false
      const ago = at - asTime(value)
      return clause.op === 'older_than' ? ago > secondsOf(length) * 1000 : ago <= secondsOf(length) * 1000
    }
    case 'before':
      return asTime(value) < asTime(other ?? null)
    case 'after':
      return asTime(value) > asTime(other ?? null)
  }
}

/** A customer's facts as they were at `at`. */
function customerFactsAt(customer: Customer, at: number): Record<string, Literal | null> {
  const owed = (byCustomer.get(customer) ?? []).filter(
    (inv) => inv.issued <= at && (inv.paid == null || inv.paid > at),
  )
  return {
    id: customer.id,
    name: customer.name,
    email: customer.email,
    phone: customer.phone,
    account_manager: customer.account_manager,
    last_message: customer.last_message,
    balance: Math.round(owed.reduce((sum, inv) => sum + inv.total, 0) * 100) / 100,
  }
}

/** A payment's facts: an invoice paid is paid at once, in full. */
function paymentFacts(invoice: Invoice, at: number): Record<string, Literal | null> {
  const facts = factsAt(invoice, at)
  return {
    id: invoice.id,
    amount: invoice.total,
    received_at: new Date(invoice.paid!).toISOString(),
    invoice_id: invoice.id,
    ...Object.fromEntries(Object.entries(facts).map(([path, value]) => [`invoice.${path}`, value])),
  }
}

/** The rows of `list` from a row of `subject`, as they were at `at`, each
 * by its facts: the lists of the demo's catalogue. */
function listRows(subject: string, row: Invoice | Customer, list: string, at: number) {
  const invoice = subject === 'invoices' ? (row as Invoice) : null
  const customer = invoice ? invoice.customer : (row as Customer)
  const theirs = () =>
    (byCustomer.get(customer) ?? []).filter((inv) => inv.issued <= at).map((inv) => factsAt(inv, at))
  if (list === 'invoices_by_customer' && !invoice) return theirs()
  if (list === 'customer.invoices_by_customer' && invoice) return theirs()
  const paid = (inv: Invoice) => (inv.paid != null && inv.paid <= at ? [paymentFacts(inv, at)] : [])
  if (list === 'payments_by_invoice' && invoice) return paid(invoice)
  if (list === 'invoices_by_customer.payments_by_invoice' && !invoice)
    return (byCustomer.get(customer) ?? []).flatMap(paid)
  throw new Error(`This demo has no rows of ${list}.`)
}

const midnight = (ms: number) => Math.floor(ms / DAY) * DAY

/** Whether a row dated `time` is within `window` of `at`, as the crate's
 * windows go, in UTC. */
function within(window: string, time: number, at: number): boolean {
  const length = parseWindow(window)
  if (!length || Number.isNaN(time) || time > at) return false
  const today = midnight(at)
  switch (length.unit) {
    case 'h':
      return time >= at - length.n * 3_600_000
    case 'd':
      return time >= today - length.n * DAY
    case 'sw':
      return (
        time >= today - 7 * length.n * DAY &&
        time < today &&
        new Date(time).getUTCDay() === new Date(at).getUTCDay()
      )
  }
}

/** An aggregation of the rows of its list, from a row of `subject`, at `at`. */
function aggregate(a: Aggregation, subject: string, row: Invoice | Customer, at: number): Literal | null {
  const clauses = a.filter ? readCondition(a.filter) : []
  if (clauses == null) throw new Error('This demo tests only filters the editor draws as clauses.')
  const timeOf = (facts: Record<string, Literal | null>) => (a.time ? Date.parse(String(facts[a.time])) : NaN)
  const rows = listRows(subject, row, a.list, at).filter(
    (facts) =>
      clauses.every((c) => holds(c, facts, at)) && (a.window == null || within(a.window, timeOf(facts), at)),
  )
  const values = rows.map((facts) => (a.field ? facts[a.field] : null)).filter((v): v is Literal => v != null)
  const numbers = values.map(Number)
  switch (a.function) {
    case 'count':
      return rows.length
    case 'sum':
      return numbers.reduce((x, y) => x + y, 0)
    case 'avg':
      return numbers.length > 0 ? numbers.reduce((x, y) => x + y, 0) / numbers.length : null
    case 'min':
      return values.length > 0 ? values.reduce((x, y) => (y < x ? y : x)) : null
    case 'max':
      return values.length > 0 ? values.reduce((x, y) => (y > x ? y : x)) : null
    case 'last': {
      const latest = [...rows].sort((x, y) => timeOf(y) - timeOf(x))[0]
      return latest && a.field ? (latest[a.field] ?? null) : null
    }
  }
}

/** A calculated fact's value, as the crate computes it: null when a term
 * has none, or a division is by zero. */
function evaluate(formula: Formula, subject: string, row: Invoice | Customer, at: number): Literal | null {
  if ('aggregate' in formula) return aggregate(formula.aggregate, subject, row, at)
  if ('number' in formula) return formula.number
  const [l, r] = sidesOf(formula)!.map((side) => evaluate(side, subject, row, at))
  if (l == null || r == null) return null
  const [x, y] = [Number(l), Number(r)]
  switch (arithmeticOf(formula)) {
    case 'add':
      return x + y
    case 'subtract':
      return x - y
    case 'multiply':
      return x * y
    default:
      return y === 0 ? null : x / y
  }
}

/** The shared facts of the rule's subject and its own calculated facts of
 * a row, at `at`: its own in place of a shared one of its name. */
function ownFacts(
  definition: Definition,
  shared: readonly SharedFact[],
  row: Invoice | Customer,
  at: number,
): Record<string, Literal | null> {
  const facts = [...shared.filter((s) => s.subject === definition.subject), ...(definition.facts ?? [])]
  return Object.fromEntries(facts.map((f) => [f.name, evaluate(f.formula, definition.subject, row, at)]))
}

// The facts a firing shows, by subject.
const SHOWN = ['number', 'customer.name', 'days_overdue', 'balance', 'customer.balance']
const SHOWN_CUSTOMER = ['name', 'account_manager', 'balance']

/** The facts of invoice `id` at `at`, as a run's log would show them. */
export function invoiceFacts(id: number, at: number): Record<string, Literal | null> {
  const invoice = invoices.find((inv) => inv.id === id)
  if (!invoice) throw new Error(`no invoice ${id}`)
  const facts = factsAt(invoice, at)
  return Object.fromEntries(['status', ...SHOWN].map((path) => [path, facts[path] ?? null]))
}

// How far `zone` is from UTC at `at`, in ms: `-05:00` is -5 hours.
function offsetOf(zone: string, at: number): number {
  const name = new Intl.DateTimeFormat('en-US', { timeZone: zone, timeZoneName: 'longOffset' })
    .formatToParts(at)
    .find((part) => part.type === 'timeZoneName')?.value
  const [, sign, h, m] = /GMT([+-])(\d\d):(\d\d)/.exec(name ?? '') ?? []
  return sign ? (sign === '-' ? -1 : 1) * (Number(h) * 60 + Number(m)) * 60_000 : 0
}

/** The sweeps of a schedule over the `days` days up to NOW: each of a daily
 * schedule's times in the rule's time zone, or every interval. */
function ticks(schedule: string, zone: string, days: number): number[] {
  const when = parseSchedule(schedule)
  const from = NOW - days * DAY
  if (!when) return []
  if (when.kind === 'every') {
    const step = secondsOf(when.every) * 1000
    const out: number[] = []
    for (let at = Math.ceil(from / step) * step; at <= NOW; at += step) out.push(at)
    return out
  }
  const today = Math.floor(NOW / DAY) * DAY
  const out: number[] = []
  for (let d = days; d >= 0; d--)
    for (const time of when.times) {
      const [hh = 0, mm = 0] = time.split(':').map(Number)
      const local = today - d * DAY + (hh * 60 + mm) * 60_000
      const at = local - offsetOf(zone, local)
      if (at > from && at <= NOW) out.push(at)
    }
  return out.sort((a, b) => a - b)
}

/** What the rule would have done over the last `days` days, had it been
 * active: as the crate's `Backtest` serializes it. Like `Engine::backtest`,
 * a rule run only when asked fires for nothing, and the limits apply: a
 * cooldown per invoice, and the most per hour and per run, the rows they
 * hold back firing at the next sweep. Invoices and customers have a past
 * here, and a rule's own calculated facts are computed over it as the crate
 * computes them, in UTC. */
export function backtest(
  definition: Definition,
  days: number,
  rule = 0,
  version = 1,
  shared: readonly SharedFact[] = [],
): Backtest {
  const done = (moments: number, firings: Firing[]): Backtest => ({
    rule,
    version,
    moments,
    firings,
    asks_ai: definition.ask != null,
    as_of: true,
  })
  const trigger = definition.trigger
  const subject = definition.subject
  if (trigger.on === 'manual' || (subject !== 'invoices' && subject !== 'customers')) return done(0, [])
  const clauses = readCondition(definition.condition)
  if (clauses == null) throw new Error('This demo tests only conditions the editor draws as clauses.')
  const { cooldown, max_per_hour, max_per_run } = definition.guards
  const length = cooldown ? parseInterval(cooldown) : null
  const wait = length ? secondsOf(length) * 1000 : 0
  // The rows of the rule's subject: since when each is there, and its facts
  // then, its own calculated facts among them.
  const rows: { id: number; since: number; row: Invoice | Customer }[] =
    subject === 'invoices'
      ? invoices.map((inv) => ({ id: inv.id, since: inv.issued, row: inv }))
      : customers.map((c) => ({ id: c.id, since: -Infinity, row: c }))
  const shown = [
    ...(subject === 'invoices' ? SHOWN : SHOWN_CUSTOMER),
    ...(definition.facts ?? []).map((f) => f.name),
    ...shared.filter((s) => clauses.some((c) => c.fact === s.name)).map((s) => s.name),
  ]
  const check = (r: (typeof rows)[number], at: number) => {
    const facts = {
      ...(subject === 'invoices' ? factsAt(r.row as Invoice, at) : customerFactsAt(r.row as Customer, at)),
      ...ownFacts(definition, shared, r.row, at),
    }
    return { facts, holds: r.since <= at && clauses.every((c) => holds(c, facts, at)) }
  }
  const firings: Firing[] = []
  const times: number[] = []
  const last = new Map<number, number>()
  const cooling = (r: (typeof rows)[number], at: number) => at - (last.get(r.id) ?? -Infinity) < wait
  const full = (at: number, inRun: number) =>
    (max_per_run != null && inRun >= max_per_run) ||
    (max_per_hour != null && times.filter((t) => t > at - 3_600_000).length >= max_per_hour)
  const fire = (r: (typeof rows)[number], at: number, facts: Record<string, Literal | null>) => {
    last.set(r.id, at)
    times.push(at)
    firings.push({
      at: new Date(at).toISOString(),
      key: [r.id],
      facts: Object.fromEntries(shown.map((path) => [path, facts[path]])),
    })
  }
  if (trigger.on === 'event') {
    // Each event of its types in the period, about the invoice it names.
    if (subject !== 'invoices') return done(0, [])
    const from = NOW - days * DAY
    const events = rows
      .flatMap((r) => {
        const inv = r.row as Invoice
        return [
          ...(trigger.types.includes('invoice.sent.v1') ? [{ r, at: inv.issued }] : []),
          ...(trigger.types.includes('invoice.paid.v1') && inv.paid != null ? [{ r, at: inv.paid }] : []),
        ]
      })
      .filter((e) => e.at > from && e.at <= NOW)
      .sort((a, b) => a.at - b.at)
    for (const { r, at } of events) {
      const { facts, holds: yes } = check(r, at)
      if (yes && !cooling(r, at) && !full(at, 0)) fire(r, at, facts)
    }
    return done(events.length, firings)
  }
  // A sweep fires for a row when the condition becomes true of it.
  const sweeps = ticks(trigger.schedule, definition.time_zone, days)
  const was = new Map<number, boolean>()
  for (const r of rows) was.set(r.id, check(r, (sweeps[0] ?? NOW) - DAY).holds)
  for (const at of sweeps) {
    let inRun = 0
    for (const r of rows) {
      const { facts, holds: yes } = check(r, at)
      if (yes && !was.get(r.id)) {
        // Held back by a limit: it is still to fire, at the next sweep.
        if (full(at, inRun)) continue
        if (!cooling(r, at)) {
          fire(r, at, facts)
          inRun++
        }
      }
      was.set(r.id, yes)
    }
  }
  return done(sweeps.length, firings)
}
