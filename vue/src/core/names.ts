// What a person calls the things a rule names. The crate and the catalogue
// name them as the database and the application do — `customers`,
// `district.name`, `order.placed.v1`, `hold_order` — and a host that has
// words for them in its own language says so here; whatever it does not
// say is called by the catalogue's label, else its name — a keyed
// choice's value by its option's label.

import { factAt, valueLabel, type Catalogue } from './catalogue.js'
import type { Literal } from './condition.js'

export interface Names {
  /** A subject: `customers`. */
  subject(name: string): string
  /** One record of a subject, as "Change this …" says it: `customer`. By
   * default, the subject's name. */
  record(subject: string): string
  /** A fact of a rule's subject, by its path: `district.name`. */
  fact(subject: string, path: string): string
  /** A list of rows a calculated fact aggregates, by its path from the
   * rule's subject: `orders_by_customer`. */
  list(subject: string, path: string): string
  /** A value of a fact: an enum's value, a boolean. */
  value(subject: string, path: string, value: Literal): string
  event(type: string): string
  operation(name: string): string
  document(name: string): string
  audience(name: string): string
  template(name: string): string
}

/** The names of `catalogue`'s things, with `over`'s laid over them. */
export function namesOf(catalogue: Catalogue | undefined, over: Partial<Names> = {}): Names {
  const label = (list: { name: string; label?: string }[] | undefined, name: string) =>
    list?.find((x) => x.name === name)?.label ?? name
  const subject = over.subject ?? ((name: string) => name)
  return {
    subject,
    record: subject,
    fact: (_, path) => path,
    list: (_, path) => path,
    value: (subject, path, value) => {
      const fact = catalogue && typeof value === 'string' ? factAt(catalogue.facts, subject, path) : undefined
      return (fact && valueLabel(fact, value as string)) ?? String(value)
    },
    event: (type) => catalogue?.events?.find((e) => e.type === type)?.label ?? type,
    operation: (name) => label(catalogue?.operations, name),
    document: (name) => label(catalogue?.documents, name),
    audience: (name) => label(catalogue?.audiences, name),
    template: (name) => label(catalogue?.templates, name),
    ...over,
  }
}
