// The rules of an owner, as a list shows them, searched by name and
// subject. The host reads them (`Engine::rules`) through its own handler
// and hands them in.

import { computed, toValue, type MaybeRefOrGetter } from 'vue'
import type { Catalogue } from '../core/catalogue.js'
import type { Rule } from '../core/contract/types.js'
import { ruleRow, searchRules, statusOf, type RuleStatus } from '../core/rules.js'
import { sentenceOf } from '../core/sentence.js'
import { useSpeech, type Speech } from './i18n.js'

export interface RuleListOptions extends Speech {
  /** What the list is searched for. */
  query?: MaybeRefOrGetter<string | undefined>
  /** What the rules' names come from: the host's labels for events,
   * operations, audiences… */
  catalogue?: MaybeRefOrGetter<Catalogue | undefined>
  /** Which rules it keeps, live or archived; every rule it is handed when
   * none. */
  status?: MaybeRefOrGetter<RuleStatus | undefined>
}

export function useRuleList(
  rules: MaybeRefOrGetter<Rule[] | null | undefined>,
  options: RuleListOptions = {},
) {
  const { t, locale, names, say } = useSpeech(options, options.catalogue)
  const all = computed(() => {
    const status = toValue(options.status)
    return (toValue(rules) ?? []).filter((r) => status == null || statusOf(r) === status).map(ruleRow)
  })
  /** The rows the search keeps, each with what it says when it runs. */
  const rows = computed(() =>
    searchRules(all.value, toValue(options.query) ?? '', names.value.subject).map((row) => ({
      ...row,
      when: sentenceOf(row.rule.definition, say.value).when,
    })),
  )
  return { rows, t, locale, names }
}

export type RuleList = ReturnType<typeof useRuleList>
