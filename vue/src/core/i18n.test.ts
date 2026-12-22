import { describe, expect, it } from 'vitest'
import { builtinMessages, mergeMessages, translator, type Message } from './i18n.js'

describe('translator', () => {
  it('picks a plural’s form by the locale’s rules', () => {
    const en = translator('en')
    expect(en('backtest.firings', { n: 1 })).toBe('fired 1 time')
    expect(en('backtest.firings', { n: 2000 })).toBe('fired 2,000 times')
  })

  it('takes a regional locale’s language, and English for what it lacks', () => {
    const messages = mergeMessages({ pt: { 'step.when': 'Quando' } })
    expect(translator('pt_BR', messages)('step.when')).toBe('Quando')
    expect(translator('pt_BR', messages)('step.do')).toBe('Do this')
  })

  it('speaks Spanish of its own, which a host rewords key by key', () => {
    expect(translator('es-MX')('step.do')).toBe('Haz esto')
    const messages = mergeMessages({ es: { 'step.when': 'Al ocurrir' } })
    expect(translator('es-MX', messages)('step.when')).toBe('Al ocurrir')
    expect(translator('es-MX', messages)('step.do')).toBe('Haz esto')
  })

  it('says in Spanish every message it says in English, of no placeholder it is not given', () => {
    const en = builtinMessages.en!
    const es = builtinMessages.es!
    expect(Object.keys(es).sort()).toEqual(Object.keys(en).sort())
    const shape = (m: Message) => (typeof m === 'string' ? 'text' : 'plural')
    const placeholders = (m: Message) =>
      (typeof m === 'string' ? [m] : Object.values(m)).join(' ').match(/\{\{?[\w.]+\}?\}/g) ?? []
    // The warnings before a shared fact changes are given both counts, the
    // other rules' (`{n}`) and all of them (`{count}`): English says one.
    const given: Record<string, string[]> = {
      'calculated.shared_warning': ['{count}'],
      'calculated.shared_warning_all': ['{count}'],
    }
    for (const key of Object.keys(en)) {
      expect([key, shape(es[key]!)]).toEqual([key, shape(en[key]!)])
      const known = new Set([...placeholders(en[key]!), ...(given[key] ?? [])])
      expect([key, placeholders(es[key]!).filter((p) => !known.has(p))]).toEqual([key, []])
    }
  })

  it('names nothing of a product: every message is generic', () => {
    const words = [...Object.values(builtinMessages.en!), ...Object.values(builtinMessages.es!)]
      .flatMap((m) => (typeof m === 'string' ? [m] : Object.values(m)))
      .join(' ')
      .toLowerCase()
    for (const word of ['gas', 'customer', 'tank', 'gaspar', 'quickedge', 'sicom'])
      expect(words).not.toContain(word)
  })
})
