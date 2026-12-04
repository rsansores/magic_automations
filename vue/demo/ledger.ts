// A made-up ledger — customers, their invoices and when each was paid — and
// a backtest over it that runs in the browser: what the crate's
// `Engine::backtest` does on the server, reading the past of the
// application's tables. The condition is read with the package's own
// `readCondition`, so the demo tests exactly what the editor wrote.
import {
  parseInterval,
  parseSchedule,
  readCondition,
  secondsOf,
  type Backtest,
  type Clause,
  type Definition,
  type Firing,
  type Literal,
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

const { invoices } = ledger()

const day = (ms: number) => new Date(ms).toISOString().slice(0, 10)

/** An invoice's facts as they were at `at`, and its customer's, by path. */
function factsAt(invoice: Invoice, at: number): Record<string, Literal | null> {
  const open = (inv: Invoice) => inv.issued <= at && (inv.paid == null || inv.paid > at)
  const unpaid = open(invoice)
  const owed = invoices.filter((inv) => inv.customer === invoice.customer && open(inv))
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

// The facts a firing shows.
const SHOWN = ['number', 'customer.name', 'days_overdue', 'balance', 'customer.balance']

// How far `zone` is from UTC at `at`, in ms: `-05:00` is -5 hours.
function offsetOf(zone: string, at: number): number {
  const name = new Intl.DateTimeFormat('en-US', { timeZone: zone, timeZoneName: 'longOffset' })
    .formatToParts(at)
    .find((part) => part.type === 'timeZoneName')?.value
  const [, sign, h, m] = /GMT([+-])(\d\d):(\d\d)/.exec(name ?? '') ?? []
  return sign ? (sign === '-' ? -1 : 1) * (Number(h) * 60 + Number(m)) * 60_000 : 0
}

/** The sweeps of a schedule over `days` days up to NOW, in the rule's time
 * zone — the demo sweeps once a day, at a daily schedule's first time. */
function ticks(definition: Definition, days: number): number[] {
  const out: number[] = []
  const schedule = definition.trigger.on === 'sweep' ? parseSchedule(definition.trigger.schedule) : null
  const [hh = 9, mm = 0] = schedule?.kind === 'daily' ? schedule.times[0]!.split(':').map(Number) : []
  const today = Math.floor(NOW / DAY) * DAY
  for (let d = days - 1; d >= 0; d--) {
    const local = today - d * DAY + (hh * 60 + mm) * 60_000
    const at = local - offsetOf(definition.time_zone, local)
    if (at <= NOW) out.push(at)
  }
  return out
}

/** What the rule would have done over the last `days` days, had it been
 * active: as the crate's `Backtest` serializes it. */
export function backtest(definition: Definition, days: number, rule = 0, version = 1): Backtest {
  if (definition.subject !== 'invoices') throw new Error('This demo has a past only for invoices.')
  const clauses = readCondition(definition.condition)
  if (clauses == null) throw new Error('This demo tests only conditions the editor draws as clauses.')
  const cooldown = definition.guards.cooldown ? parseInterval(definition.guards.cooldown) : null
  const wait = cooldown ? secondsOf(cooldown) * 1000 : 0
  const check = (inv: Invoice, at: number) => {
    const facts = factsAt(inv, at)
    return { facts, holds: inv.issued <= at && clauses.every((c) => holds(c, facts, at)) }
  }
  const firings: Firing[] = []
  const last = new Map<number, number>()
  const fire = (inv: Invoice, at: number, facts: Record<string, Literal | null>) => {
    const before = last.get(inv.id)
    if (before != null && at - before < wait) return
    last.set(inv.id, at)
    firings.push({
      at: new Date(at).toISOString(),
      key: [inv.id],
      facts: Object.fromEntries(SHOWN.map((path) => [path, facts[path]])),
    })
  }
  let moments: number
  if (definition.trigger.on === 'event') {
    // Each event of its types in the period, about the invoice it names.
    const types = definition.trigger.types
    const from = NOW - days * DAY
    const events = invoices
      .flatMap((inv) => [
        ...(types.includes('invoice.sent.v1') ? [{ inv, at: inv.issued }] : []),
        ...(types.includes('invoice.paid.v1') && inv.paid != null ? [{ inv, at: inv.paid }] : []),
      ])
      .filter((e) => e.at > from && e.at <= NOW)
      .sort((a, b) => a.at - b.at)
    for (const { inv, at } of events) {
      const { facts, holds: yes } = check(inv, at)
      if (yes) fire(inv, at, facts)
    }
    moments = events.length
  } else {
    // A sweep fires for a row when the condition becomes true of it.
    const times = ticks(definition, days)
    const was = new Map<number, boolean>()
    for (const inv of invoices) was.set(inv.id, check(inv, (times[0] ?? NOW) - DAY).holds)
    for (const at of times)
      for (const inv of invoices) {
        const { facts, holds: yes } = check(inv, at)
        if (yes && !was.get(inv.id)) fire(inv, at, facts)
        was.set(inv.id, yes)
      }
    moments = times.length
  }
  return { rule, version, moments, firings, asks_ai: definition.ask != null, as_of: true }
}
