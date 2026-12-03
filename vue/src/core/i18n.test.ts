import { describe, expect, it } from 'vitest'
import { builtinMessages, mergeMessages, translator } from './i18n.js'

describe('translator', () => {
  it('picks a plural’s form by the locale’s rules', () => {
    const en = translator('en')
    expect(en('backtest.firings', { n: 1 })).toBe('fired 1 time')
    expect(en('backtest.firings', { n: 2000 })).toBe('fired 2,000 times')
  })

  it('takes a regional locale’s language, and English for what it lacks', () => {
    const messages = mergeMessages({ es: { 'step.when': 'Cuándo' } })
    expect(translator('es_MX', messages)('step.when')).toBe('Cuándo')
    expect(translator('es_MX', messages)('step.do')).toBe('Do this')
  })

  it('lets a host reword a built-in message and keeps the rest', () => {
    const messages = mergeMessages({ en: { 'step.when': 'Trigger' } })
    expect(translator('en', messages)('step.when')).toBe('Trigger')
    expect(translator('en', messages)('step.limits')).toBe(builtinMessages.en!['step.limits'])
  })

  it('says a placeholder’s braces as they are', () => {
    expect(translator('en')('problem.placeholder', { name: 'ai.reason' })).toBe(
      '{{ai.reason}} has no value here.',
    )
  })

  it('names nothing of a product: every message is generic', () => {
    const words = Object.values(builtinMessages.en!)
      .flatMap((m) => (typeof m === 'string' ? [m] : Object.values(m)))
      .join(' ')
      .toLowerCase()
    for (const word of ['gas', 'customer', 'tank', 'gaspar', 'quickedge', 'sicom'])
      expect(words).not.toContain(word)
  })
})
