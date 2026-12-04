import { describe, expect, it } from 'vitest'
import listing from './contract/fixtures/listing.js'
import verdicts from './contract/fixtures/verdicts.js'
import { crateCode, problemsOf } from './check.js'

describe('the package’s checks', () => {
  for (const { case: name, definition, refused, code } of verdicts)
    it(`refuse what the crate refuses, where it does, as it does: ${name}`, () => {
      const found = problemsOf(definition, { facts: listing }).map((p) => [p.part, crateCode(p.code)])
      expect(found).toEqual(refused ? [[refused, code]] : [])
    })
})
