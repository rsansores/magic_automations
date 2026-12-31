# magic_automations_vue

The editor of [magic_automations](https://github.com/rsansores/magic_automations)
rules, for Vue 3: the list of an owner's rules, a rule edited step by step
— **when** → **only if** → **ask the AI** → **do this** → **limits**, what
runs after an action nested inside it — the sentence the rule reads as, its
backtest, one run's log, and the facts a rule can use.

**▶ [Try it live](https://rsansores.github.io/magic_automations/)** — the
views over a made-up invoicing app, styled by the demo's own stylesheet,
running entirely in your browser.

![The rule editor: the steps on the left, "Only if" with a calculated fact of the rule — how many of a customer’s invoices are unpaid 15 days past due — and a condition on it; beside them, the sentence the rule reads as and how often it would have fired over the last 30 days](https://raw.githubusercontent.com/rsansores/magic_automations/main/docs/editor.png)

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
| the rules, live or archived    | `Engine::rules(owner, RuleStatus::Live \| Archived)` → `Rule[]`; a rule restored, `Engine::restore_in` → `Rule`      |
| a rule's versions              | `Engine::versions` → `Version[]`                                                                                     |
| the facts                      | `Engine::listing(owner)` (`Facts::listing` with the owner's facts) → `Listing`                                       |
| a save refused                 | `Engine::check_saving`, `Engine::create` / `Engine::edit` → `Invalid`: `{ "part", "reason" }`                        |
| the owner's shared facts       | the host's own, each with how many rules name it (`Definition::shared_uses`) → `SharedFact[]` (`Catalogue.shared`)   |
| a backtest                     | `Engine::backtest` → `Backtest`                                                                                      |
| a run's log, a rule's log page | `Engine::log`, `Engine::rule_log` → `LogEntry[]`                                                                     |
| a rule drafted from words      | `Engine::describe` → `Drafted`                                                                                       |
| what an editor picks from      | the host's own: event types, operations and their input's JSON Schema, documents, audiences, templates (`Catalogue`) |

A rule is saved as the `Saving` the editor holds — the `Definition`, and
the shared facts it creates or changes — which the crate deserializes as
it is (`Saving::from_json`).

The editor's pickers are filled from a `Catalogue`: the crate's facts, and
what only the application knows.

```ts
import type { Catalogue } from 'magic_automations_vue'

const catalogue: Catalogue = {
  facts: listing, // Engine::listing(owner)
  events: [{ type: 'order.placed.v1', subject: 'orders', label: 'An order is placed' }],
  operations: [
    {
      name: 'hold_order',
      subject: 'orders',
      method: 'update', // offered as "Change this {order}" on an order's rules
      label: 'Hold the order',
      input: { type: 'object', required: ['order'], properties: { order: { type: 'string' } } },
    },
    // A create is offered on every rule, as "Create a {note}".
    { name: 'add_note', subject: 'notes', method: 'create', label: 'Add a note' },
  ],
  documents: [{ name: 'statement' }],
  audiences: [{ name: 'sales' }],
  templates: [{ name: 'reminder', channel: 'whatsapp', variables: ['1', '2'] }],
  channels: ['email', 'whatsapp'],
  // The owner's shared facts, as the host keeps them.
  shared: [{ subject: 'customers', name: 'spent_30d', formula, description: 'Spent in 30 days', rules: 3 }],
  // The subjects a picker of subjects offers under each heading.
  groups: [{ name: 'sales', label: 'Sales', subjects: ['orders', 'customers'] }],
}
```

A host's `names` say what it calls its things, and `names.record` one
record of a subject (`order`, for `orders`) where an operation's choice
names one.

## The views

```vue
<script setup lang="ts">
import { RuleEditor, RuleSentence, BacktestPanel, DescribeBox } from 'magic_automations_vue'
</script>

<template>
  <RuleEditor
    :definition="rule.definition"
    :catalogue="catalogue"
    :invalid="refusal"
    @change="draft = $event"
    @saving="saving = $event"
  >
    <template #describe="{ editor }">
      <DescribeBox :editor="editor" :describe="(text) => api.describe(text)" />
    </template>
    <template #runs-as>Runs as {{ agent }}, and does only what it may.</template>
    <template #aside="{ editor }">
      <RuleSentence :sentence="editor.sentence.value" :title="editor.t('sentence.title')" />
      <BacktestPanel :definition="rule.definition" :run="(days) => api.backtest(rule.id, days)" />
    </template>
  </RuleEditor>
</template>
```

| View                                                                                                       | What it draws                                                                                                                                                                                                                                                                                                                                                             |
| ---------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `RuleList`                                                                                                 | a row per rule: name, subject, whether it asks the AI, when it runs, its state; slots `name`, `activity` (what it did lately, the host's), `state`, `empty`; emits `open`; `status` keeps the live rules or the archived, and an archived one shows a restore button when `restorable` (slot `restore`, given `row` and `restore`), which emits `restore`                 |
| `RuleEditor`                                                                                               | the four contiguous steps (`when`, `only_if` with folded AI gate, `do`, `limits`); slots `describe`, `when`, `subject`, `time-zone`, `only-if`, `facts`, `ask`, `do`, `email-preview`, `limits`, `runs-as`, `aside`; emits `change` with the draft                                                                                                                        |
| `WhenStep`, `OnlyIfStep`, `AskStep`, `DoStep`, `LimitsStep`                                                | one step each, over a `useRuleEditor` state, for a host that lays the steps out itself (`WhenStep` exposes `#subject` and `#time-zone`; `OnlyIfStep` renders conditions with `AND`/`OR` above collapsible calculated facts and the folded `AskStep` gate; `DoStep` renders numbered step cards, hides `document` when `documents` is empty, and exposes `#email-preview`) |
| `ActionList`, `ActionItem`, `ConditionClauses`, `TextField`, `IntervalInput`, `NumberInput`, `ProblemList` | the pieces the steps are made of; `FactPicker`, the facts the AI is told — the chosen as chips, named by `names`, and a search (a combobox) that adds one of the rest, ids left out (`factsToTell`)                                                                                                                                                                       |
| `CalculatedFacts`, `FormulaTerm`                                                                           | the rule's calculated facts, in "Only if" (its slot `facts`): each a name, whether other rules use it, and a formula of related rows — what is made of them, of which list and field, a filter of clauses, a window — the row's own fields (`columnsOf`), numbers and arithmetic; and the shared facts the rule names, each changed for all or copied                     |
| `RuleSentence`                                                                                             | the sentence a rule reads as, its when set apart                                                                                                                                                                                                                                                                                                                          |
| `RuleVersions`                                                                                             | a rule's versions, the latest first, each with the steps it changed and the shared facts renamed in it since (by `names`); emits `select`                                                                                                                                                                                                                                 |
| `BacktestPanel`                                                                                            | how often the rule would have fired, for which rows, and what each action would have done; runs it through `run`, or shows `backtest`                                                                                                                                                                                                                                     |
| `RunLog`                                                                                                   | one run: what set it off, each row's facts, condition, AI answer and cost, guard, firing and jobs, how far each message got, and how it ended                                                                                                                                                                                                                             |
| `FactCatalogue`                                                                                            | each subject's facts, their kinds and types, and its relations; searched by `query`                                                                                                                                                                                                                                                                                       |
| `DescribeBox`                                                                                              | a box (with no nested `<form>`) that asks the AI to write or refine the steps: disables its textarea while drafting, exposes a `#busy` slot (`{ busy, cancel }`), hands what the person wrote to the host's `describe(text, { signal })`, and fills the editor with the draft, what it left missing marked beside each step; `v-model:text`                               |

"Ask the AI" tells the AI the facts a person picks: each a chip, named as
`names` calls it, and a search that adds one of the facts a condition can
name — but the ids, the numbers and uuids of a key's or a foreign key's
columns, which say nothing of a row (`factsToTell`;
`ListedRelation.columns` says a relation's). What a yes extracts is chips
too. Its least confidence is a slider over the thresholds the application
allows, which the listing says (`Listing.thresholds`, from
`Engine::listing`, as `Engine::builder(..).thresholds(0.5..=0.99)` set
them), its value beside it; a threshold outside them is a problem before
it is sent, but the one the rule was saved with before they narrowed,
which the slider reaches as far as.

The editor saves nothing. It says the draft on every change (`change`), and
what to save (`saving`): the host sends that, and hands the refusal back
as `invalid`, which the editor shows beside the part it names
(`actions[0].then[1].to`, `create[0].name` beside the fact it made). A `definition` that
says what the draft says starts nothing over, so a host may hand the draft
back (a v-model); one that says something else — another version, the AI's
proposal — does.

A rule can start from words. `DescribeBox` sends what the person wrote to
the host's `describe`, which calls `Engine::describe` with the host's own
vocabulary and answers the `Drafted`; the package makes no request of its
own. `editor.fill(drafted)` puts the draft in the editor — its limits and
time zone those the editor had where the description states none
(`draftedRule`) — and each part the AI left missing (`editor.gaps`) is
shown beside it — the AI's question, what it named that the application
does not have (`describe.unlisted.<kind>`, with its `name`), or why what it
wrote was taken out (`gapMessage`) — until the person changes that part.
Nothing is saved: the draft is sent as any other. A catalogue that lists
`templates` or `documents` offers those alone, and an empty list none; one
that lists none of a kind lets the person type any name.

A rule's own calculated facts are built in "Only if": a count, a sum, an
average, the least, the greatest or the latest of the rows of a related
list (`listsOf`: every path whose last relation leads to many rows), of a
field the function takes (`fieldsFor`), the rows a filter of clauses keeps
— the clauses of a condition, about the fields of a row of the list —
within a window of their time (`24h`, `30d`, the same weekday of the last
`4sw`), and arithmetic between such terms and numbers. Each is a fact of
the subject at once, offered in the conditions with the type its formula
has; renaming one renames what names it; the sentence says what it is.
Each part the crate would refuse is shown beside it.

### Shared facts

A fact made in "Only if" is the rule's alone until the person ticks «Use it
in other rules»: then it is sent apart, in `saving.create`, for the host to
keep with its owner's shared facts, and the rule names it as it named it.
Every picker offers the host's shared facts (`Catalogue.shared`) beside
the fields of their subject, and the rule's own facts, never another
rule's; one of the rule's own takes the place of a shared one of its name.
The shared facts the rule names are listed under its own, those its
relations reach too. Editing one that other rules use (`SharedFact.rules`,
counted by the host) asks first — the change applies to every one of them,
or, for a fact of the rule's subject, a copy is kept for this rule alone,
which its conditions then name (`calculated.shared_warning`: `{n}` other
rules, `{count}` with this one); editing one no other rule uses asks
nothing. A host that switches rules off when a fact they name changes —
until they are tested again, say — says how many per shared fact
(`SharedFact.switched_off`, of the rules `SharedFact.rules` counts, the
one being edited among them): the warning is then
`calculated.shared_warning_off` (or `calculated.shared_warning_all_off`),
a whole message of its own with `{off}` beside `{n}` and `{count}`. Unsaid,
the warning reads as it did. A host words its own:

```ts
const messages = {
  es: {
    'calculated.shared_warning_off': {
      other:
        'Este hecho lo usan {count} reglas y el cambio aplica a todas; {off} se desactivan hasta probarlas. ¿Deseas continuar, o guardarlo como copia solo para esta regla?',
    },
  },
}
```

A change is sent in `saving.update`, the name kept: a shared fact
is renamed where the host keeps it (`Engine::rename_shared_in` renames it
in each rule's versions, which keep their numbers; `RuleVersions` says
what was renamed in each). The host's API never asks: the screen does.

How the host keeps them:

1. Answer its owner's shared facts in the catalogue, each with how many
   rules name it (`Definition::shared_uses` over the owner's rules), and,
   if a change switches some off, how many (`switched_off`).
2. On save, in one transaction: hold the owner (`Engine::lock_owner`),
   read its shared facts and the facts it declares
   (`Engine::owner_facts`), call `Engine::check_saving`, store
   `saving.create` and `saving.update`, and save the rule with
   `Engine::create_in` or `Engine::edit_in`, given what `check_saving`
   answered; hand a refusal back as `invalid`. Archive or rename a shared
   fact holding the owner too.
3. Give the engine the same facts (`SharedFacts`), which it reads at each
   run. A shared fact the catalogue comes to hold as the editor made it is
   the catalogue's, and leaves the rule's facts.

### An owner's facts

A field an owner adds to its records — declared through the crate's
`OwnerFacts` — is in the listing the host answers for that owner
(`Engine::listing`), of kind `keyed`, typed and described as declared:
every picker offers it as a field of its subject, a list's options are the
values the conditions pick from (`values`, `field_type: 'enum'`), and a
calculated fact aggregates it and filters by it as it does a column — but
never goes by it as a window's time. No other owner's is in the listing,
so the editor never shows one.

A backtest tests the rule as it is saved: `BacktestPanel` takes the tested
version's `definition`, and `run` takes the number of days back, the end of
the period being the server's now. Its rows read as they are now
(`as_of: false`), a sweep that fires on entering counts those its condition
held of before the period too, which activating it would not fire for: the
panel says so (`backtest.existing`, `BacktestSummary.existing`). What it can find with
the catalogue alone — an empty text, a fact that is not there, a `{{…}}`
with no value where it is, a format that is none or that does not write its
fact, a follow-up that does nothing — it finds as it is made
(`editor.problems`).

A text names a fact as it reads, `{{balance}}`, or as the application's
formatter writes it, `{{balance | money}}`: `number`, `money` and `percent`
of a number, `date` and `datetime` of a moment. A text's “Insert…” offers
each such fact as it reads and as each format of its type, the sentence says
it as one (`balance as money`), and what the server writes is the host's
`Formatter`'s, not the package's.

## Your own components

Every view is a composable underneath, which a host calls in a component of
its own and draws with its own pieces:

| Composable                                                    | What it gives                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| ------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `useRuleEditor({ definition, catalogue, invalid, eventKey })` | the draft; each step's pickers (`subjects`, `facts`, `tellable`, `thresholds`, `thresholdScale`, `events`, `operations`, `inputOf`, `templates`…); every change a field asks for, made from what was typed (`setTrigger`, `setDailyTimes`, `setEvery`, `condition.setValue`, `setAskFields`, `addAskField`, `removeAskField`, `slideThreshold`, `setTemplate`, `setInputField`, `recheck(path)`, `setMost`, `add`, `move`…); a rule's calculated facts (`ownFacts`, `lists`, `addFact`, `renameFact`, `setFunction`, `setList`, `setWindow`, `filter(index, path)`, `combine`, `keepSide`…); shared facts (`saving`, `factScope`, `setShared`, `sharedNamed`, `others`, `canCopy`, `editShared`, `changing`, `answerChange`, `changeShared`, `copyShared`, `listsAt`); `problems`, `problemAt`, `problemsIn`, `problemsLeft`; `fill` and `gaps`, an AI's draft and what it left missing; `sentence`, and each step said on its own (`stepSentence`, `actionSentence(path)`), with all its problems (`problemsInStep`); one tree of choices (`subjectChoices`, the subjects in the host's groups; `factChoices(subject?)`, a subject's fields, its related records' and its calculated facts, own and shared marked); the actions by intent (`actionChoices`, `addChoice`). Where events name their rows is `eventKey`, the application's: every event rule carries it, and no field offers it |
| `useCondition`                                                | a condition as clauses — fact, operator, value — and the CEL written from them                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `useFactPicker({ chosen, offered, name, add })`               | the search that adds a fact: `query`, `matches` (those not chosen that match, case and accents aside), the one the keys reached (`active`), `search`, `move`, `enter`, `pick`, `close`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `useRuleList(rules, { query, status })`                       | the rows, searched and kept by status (`statusOf`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `useBacktest({ run, backtest, definition })`                  | the result, its summary, `start`: `run(days)` through the host                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `useRunLog(entries)`                                          | the run, and a sentence for each thing in it                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `useFactCatalogue(listing, { query })`                        | the subjects, searched                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `useDescribe({ describe, fill, current, gaps, holds, t })`    | `text`, `busy`, `error`, the last `drafted`, `submit`: `describe(text)` through the host, the draft handed to `fill` (an editor's) — unless `current` changed meanwhile: then `stale`, and `fillAnyway`; `phase` (`idle`, `drafting`, `done`, `needs_input`, `failed`) and `missing`, what is left, each with its `step`, its action's `path` and, given `t`, its `message`; given `holds` (an editor's `holdsDraft`), `idle` once the editor drops the draft                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |

Under them, `magic_automations_vue/core` is framework-free: the crate's
types, generated from its own (`Rule`, `Definition`, `Action`, `LogEntry`,
`Backtest`, `Listing`…); a condition read into clauses and written back
(`readCondition`, `writeCondition`, `operatorsOf`); the facts a path
reaches (`factsOf`, `factAt`), those the AI can be told and a search of
them (`factsToTell`, `namesARow`, `searchFacts`), and the thresholds
(`thresholdsOf`, `withinThresholds`, `confidence`); the action tree (`addAction`, `moveAction`,
`placeholdersAt`, `partOf`, `stepOf`); a text's `{{…}}` and their formats
(`pieces`, `formattedIn`, `FORMATS`, `formatsOf`); a rule's calculated facts
(`listsOf`, `fieldsFor`, `timesOf`, `parseWindow`, `termAt`, `replaceTerm`,
`termPart`, `valueTypeOf`, `withRuleFacts`, `renameFact`); the owner's
shared facts (`withSharedFacts`, `sharedUses`, `renameShared`,
`renameUses`); the checks (`problemsOf`); a draft's gaps (`gapsLeft`, `valueAt`); the
sentence (`sentenceOf`, `stepSentences`, `actionSentence`, `sayFormula`); the
choices as one picker draws them (`subjectGroups`, `factTree`,
`actionCatalogue`, `INTENT_OF`); and the summaries (`backtestSummary`, `runsOf`,
`versionRows`). A run's fold (`runsOf`, `runOf`) is the crate's
`RunView::runs_of` field for field — the crate's tests write the run it
folds, and the package's hold `runsOf` to it — so a host that folds on the
server answers the same JSON; each job keeps its `history`, every outcome
and quiet-hours wait in the order logged.

A condition the editor draws is clauses joined by `&&` — `vip == true`,
`district.name in ["North", "South"]`, `orders_30d > 0`,
`placed_at < now - duration("72h")`. One that is more (an `||`, an
arithmetic) is kept as the CEL it is and edited as text: no condition is
rewritten into another.

## Words and names

Every word is a message with a key, in English by default; none names a
product or an industry. Spanish is built in beside it (`builtinMessages.es`,
every key): a `locale` of `es` or `es-MX` says the views in Spanish with no
messages of the host's. A host rewords any of them, or says them in its
language, through `messages`, and calls its subjects, facts, values,
events, operations, documents, audiences and templates — and the lists a
calculated fact aggregates (`list`) — its own way through `names`:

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
it its own way. The keys are in `src/core/i18n.ts`. A job cancelled is said
by its cause — `log.outcome.cancelled.new_version`, `.deactivated`,
`.archived` — and its detail, when it has one, through
`log.outcome.cancelled.detail` (`{cause} It had failed: {detail}`).
The run that recorded a sweep's baseline, when its rule was activated or
edited, is said by `log.cause.baseline` — or
`log.cause.baseline.since`, with the version (`{since}`) the edited
condition was compared with — and ends with `log.finished.recorded`, a
plural by how many rows it recorded (`{n}`), or with that sentence
(`{recorded}`) in `log.finished.recorded.unread` when the condition before
the edit could not be read (`{reason}`).
How far a job's message got, as its provider told the host
(`Engine::record_delivery`), is said beside the job by its status —
`log.delivery.sent`, `.delivered`, `.read`, `.failed` — and a failure's
reason through `log.delivery.failed.reason` (`Not delivered: {reason}`);
`RunLog` says only the furthest, as the crate records it, so a read that
came before the delivery is still read
(`{ es: { 'log.delivery.delivered': 'Entregado', 'log.delivery.read': 'Leído' } }`).
A message that did not get through marks its job `failed` (`jobStateOf`).
A run whose page holds only what was logged after its start — a status
posted days later — is `partial`, said by `log.partial` rather than as
still running.

The server's refusal of a save (`invalid`) is said by its code: a host
that gives `refusal.<code>` — `refusal.time_zone`, `refusal.condition`,
one for each `InvalidCode` it wants in its language — has it said so, with
`{reason}` and `{part}`, and `{name}` and `{kind}` when it names a fact or a
subject that is not there (`refusal.unknown_fact`: "No existe el dato
{name}"); any other is said by the crate's reason, in English. A gap of an
AI's draft with a code is said the same way. What the editor finds before it sends is a `Problem` whose `code`
is the crate's (`InvalidCode`), or one that says more of it (`REFINED`:
`clause_value`, a `condition` whose clause lacks a value), and is said by
`problem.<code>`.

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
