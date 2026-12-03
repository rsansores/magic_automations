import { describe, expect, it } from 'vitest'
import listing from './contract/fixtures/listing.js'
import verdicts from './contract/fixtures/verdicts.js'
import { problemsOf } from './check.js'

describe('the package’s checks', () => {
  for (const { case: name, definition, refused } of verdicts)
    it(`refuse what the crate refuses, where it does: ${name}`, () => {
      expect(problemsOf(definition, { facts: listing }).map((p) => p.part)).toEqual(refused ? [refused] : [])
    })
})
