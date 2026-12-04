# magic_automations_vue

The editor of [magic_automations](https://github.com/rsansores/magic_automations)
rules, for Vue 3: the list of an owner's rules, a rule edited step by step
— **when** → **only if** → **ask the AI** → **do this** → **limits**, what
runs after an action nested inside it — the sentence the rule reads as, its
backtest, one run's log, and the facts a rule can use.

**▶ [Try it live](https://rsansores.github.io/magic_automations/)** — the
views over a made-up invoicing app, styled by the demo's own stylesheet,
running entirely in your browser.

![The rule editor: the five steps on the left; beside them, the sentence the rule reads as and how often it would have fired over the last 30 days](https://raw.githubusercontent.com/rsansores/magic_automations/main/docs/editor.png)

There is no flow diagram. A rule branches only where the crate lets it: a
follow-up runs what it holds after a while, if its condition still holds;
an approval runs what it holds once approved.

The views have no look of their own: semantic markup, `ma-*` classes, a
`data-*` attribute wherever a state shows (`data-step`, `data-action`,
`data-state`, `data-invalid`), and a slot wherever a host draws its own. An
app wraps them with its design system, or draws everything itself over the
composables and the core under them.

```sh
pnpm add magic_automations_vue
```

It needs Vue 3.5 or later, and is ESM only. Its version is the crate's: a
release of one is a release of both, and the package reads what that
version of the crate serializes.

## What the host serves

The package knows no URL. Your server calls the engine from its own
handlers, behind its own authorization, and answers with what the crate
serializes; you hand the views the answers, or the functions that fetch
them.

| The view needs                 | The crate answers                                                                                                    |
| ------------------------------ | -------------------------------------------------------------------------------------------------------------------- |
| the rules                      | `Engine::rules` → `Rule[]`                                                                                           |
| a rule's versions              | `Engine::versions` → `Version[]`                                                                                     |
| the facts                      | `Facts::listing` → `Listing`                                                                                         |
| a save refused                 | `Engine::create` / `Engine::edit` → `Error::Invalid(Invalid)`: `{ "part", "reason" }`                                |
| a backtest                     | `Engine::backtest` → `Backtest`                                                                                      |
| a run's log, a rule's log page | `Engine::log`, `Engine::rule_log` → `LogEntry[]`                                                                     |
| what an editor picks from      | the host's own: event types, operations and their input's JSON Schema, documents, audiences, templates (`Catalogue`) |

A rule is saved as the `Definition` the editor holds, which the crate
deserializes as it is.

The editor's pickers are filled from a `Catalogue`: the crate's facts, and
what only the application knows.

```ts
import type { Catalogue } from 'magic_automations_vue'

const catalogue: Catalogue = {
  facts: listing, // Facts::listing
  events: [{ type: 'order.placed.v1', subject: 'orders', label: 'An order is placed' }],
  operations: [
    {
      name: 'hold_order',
      subject: 'orders',
      label: 'Hold the order',
      input: { type: 'object', required: ['order'], properties: { order: { type: 'string' } } },
    },
  ],
  documents: [{ name: 'statement' }],
  audiences: [{ name: 'sales' }],
  templates: [{ name: 'reminder', channel: 'whatsapp', variables: ['1', '2'] }],
  channels: ['email', 'whatsapp'],
}
```

## The views

```vue
<script setup lang="ts">
import { RuleEditor, RuleSentence, BacktestPanel } from 'magic_automations_vue'
</script>

<template>
  <RuleEditor
    :definition="rule.definition"
    :catalogue="catalogue"
    :invalid="refusal"
    @change="draft = $event"
  >
    <template #describe>…a box that asks the AI to write the steps…</template>
    <template #runs-as>Runs as {{ agent }}, and does only what it may.</template>
    <template #aside="{ editor }">
      <RuleSentence :sentence="editor.sentence.value" :title="editor.t('sentence.title')" />
      <BacktestPanel :definition="rule.definition" :run="(days) => api.backtest(rule.id, days)" />
    </template>
  </RuleEditor>
</template>
```

| View                                                                                                       | What it draws                                                                                                                                                             |
| ---------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `RuleList`                                                                                                 | a row per rule: name, subject, whether it asks the AI, when it runs, its state; slots `name`, `activity` (what it did lately, the host's), `state`, `empty`; emits `open` |
| `RuleEditor`                                                                                               | the five steps; slots `describe`, `when`, `only-if`, `ask`, `do`, `limits`, `runs-as`, `aside`, each given the `editor`; emits `change` with the draft                    |
| `WhenStep`, `OnlyIfStep`, `AskStep`, `DoStep`, `LimitsStep`                                                | one step each, over a `useRuleEditor` state, for a host that lays the steps out itself                                                                                    |
| `ActionList`, `ActionItem`, `ConditionClauses`, `TextField`, `IntervalInput`, `NumberInput`, `ProblemList` | the pieces the steps are made of                                                                                                                                          |
| `RuleSentence`                                                                                             | the sentence a rule reads as, its when set apart                                                                                                                          |
| `RuleVersions`                                                                                             | a rule's versions, the latest first, each with the steps it changed; emits `select`                                                                                       |
| `BacktestPanel`                                                                                            | how often the rule would have fired, for which rows, and what each action would have done; runs it through `run`, or shows `backtest`                                     |
| `RunLog`                                                                                                   | one run: what set it off, each row's facts, condition, AI answer and cost, guard, firing and jobs, and how it ended                                                       |
| `FactCatalogue`                                                                                            | each subject's facts, their kinds and types, and its relations; searched by `query`                                                                                       |

The editor saves nothing. It says the draft on every change; the host
sends it, and hands the refusal back as `invalid`, which the editor shows
beside the part it names (`actions[0].then[1].to`). A `definition` that
says what the draft says starts nothing over, so a host may hand the draft
back (a v-model); one that says something else — another version, the AI's
proposal — does.

A backtest tests the rule as it is saved: `BacktestPanel` takes the tested
version's `definition`, and `run` takes the number of days back, the end of
the period being the server's now. What it can find with
the catalogue alone — an empty text, a fact that is not there, a `{{…}}`
with no value where it is, a follow-up that does nothing — it finds as it
is made (`editor.problems`).

## Your own components

Every view is a composable underneath, which a host calls in a component of
its own and draws with its own pieces:

| Composable                                          | What it gives                                                                                                                                                                                                                                                                                                                                                                                   |
| --------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `useRuleEditor({ definition, catalogue, invalid })` | the draft; each step's pickers (`subjects`, `facts`, `events`, `operations`, `inputOf`, `templates`…); every change a field asks for, made from what was typed (`setTrigger`, `setDailyTimes`, `setEvery`, `condition.setValue`, `setAskFields`, `setTemplate`, `setInputField`, `recheck(path)`, `setMost`, `add`, `move`…); `problems`, `problemAt`, `problemsIn`, `problemsLeft`; `sentence` |
| `useCondition`                                      | a condition as clauses — fact, operator, value — and the CEL written from them                                                                                                                                                                                                                                                                                                                  |
| `useRuleList(rules, { query })`                     | the rows, searched                                                                                                                                                                                                                                                                                                                                                                              |
| `useBacktest({ run, backtest, definition })`        | the result, its summary, `start`: `run(days)` through the host                                                                                                                                                                                                                                                                                                                                  |
| `useRunLog(entries)`                                | the run, and a sentence for each thing in it                                                                                                                                                                                                                                                                                                                                                    |
| `useFactCatalogue(listing, { query })`              | the subjects, searched                                                                                                                                                                                                                                                                                                                                                                          |

Under them, `magic_automations_vue/core` is framework-free: the crate's
types, generated from its own (`Rule`, `Definition`, `Action`, `LogEntry`,
`Backtest`, `Listing`…); a condition read into clauses and written back
(`readCondition`, `writeCondition`, `operatorsOf`); the facts a path
reaches (`factsOf`, `factAt`); the action tree (`addAction`, `moveAction`,
`placeholdersAt`, `partOf`, `stepOf`); the checks (`problemsOf`); the
sentence (`sentenceOf`); and the summaries (`backtestSummary`, `runsOf`,
`versionRows`).

A condition the editor draws is clauses joined by `&&` — `vip == true`,
`district.name in ["North", "South"]`, `orders_30d > 0`,
`placed_at < now - duration("72h")`. One that is more (an `||`, an
arithmetic) is kept as the CEL it is and edited as text: no condition is
rewritten into another.

## Words and names

Every word is a message with a key, in English by default; none names a
product or an industry. A host rewords any of them, or says them in its
language, through `messages`, and calls its subjects, facts, values,
events, operations, documents, audiences and templates its own way through
`names`:

```vue
<RuleEditor
  :definition="definition"
  :catalogue="catalogue"
  locale="es-MX"
  :messages="{ es: { 'step.when': 'Cuándo', 'step.only_if': 'Solo si', 'op.in': 'es uno de' } }"
  :names="{ subject: (name) => labels[name], fact: (subject, path) => labels[`${subject}.${path}`] ?? path }"
/>
```

When the app uses vue-i18n, the views follow its locale with no wiring. A
sentence that names a thing is a whole message (`sentence.action.notify`:
`notify {audience}`), so a language that agrees its words with a noun says
it its own way. The keys are in `src/core/i18n.ts`.

## Developing

```sh
pnpm install
pnpm dev           # the demo: every view, over a made-up invoicing app
pnpm build:demo    # the demo as static files, for GitHub Pages (dist-demo/)
pnpm test
pnpm type-check
pnpm lint
```

`src/core/contract/` is written by the crate's tests
(`src/engine/contract_tests.rs`): the types from the crate's own, and the
fixtures from known values serialized as the engine serializes them. The
type-check holds each fixture to its type, and the tests read them; a
change on the crate's side is written anew with `UPDATE_CONTRACT=1 cargo
test --lib contract`, and shows here.
