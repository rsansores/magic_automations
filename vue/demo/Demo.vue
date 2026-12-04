<script setup lang="ts">
// The demo: a made-up invoicing app whose users write their own
// automations. Every view of the package, styled by demo.css over the
// `ma-*` classes, over made-up data; the backtest runs in the browser
// (ledger.ts) where an app would call its server.
import { computed, onBeforeUnmount, reactive, ref, shallowReactive, shallowRef } from 'vue'
import {
  BacktestPanel,
  DescribeBox,
  FactCatalogue,
  RuleEditor,
  RuleList,
  RuleSentence,
  RuleVersions,
  RunLog,
  emptyDefinition,
  type Backtest,
  type Definition,
  type Drafted,
  type Messages,
  type Rule,
  type RuleStatus,
  type Saving,
  type SharedFact,
} from '../src/index.js'
import { catalogue, listing, names, shared } from './catalogue.js'
import { draft as drafter, example } from './describe.js'
import { backtest } from './ledger.js'
import { log, rules, versions } from './rules.js'

type Route =
  | { view: 'rules' }
  | { view: 'facts' }
  | { view: 'new' }
  | { view: 'rule'; id: number; tab: 'steps' | 'run' | 'history' }

function parse(hash: string): Route {
  const [, first, id, tab] = hash.replace(/^#/, '').split('/')
  if (first === 'facts') return { view: 'facts' }
  if (first === 'new') return { view: 'new' }
  if (first === 'rules' && rules.some((r) => r.id === Number(id)))
    return { view: 'rule', id: Number(id), tab: tab === 'run' || tab === 'history' ? tab : 'steps' }
  return { view: 'rules' }
}
const route = shallowRef(parse(location.hash))
const follow = () => (route.value = parse(location.hash))
window.addEventListener('hashchange', follow)
onBeforeUnmount(() => window.removeEventListener('hashchange', follow))

const query = ref('')
// The live automations, or the archived; restoring one brings it back
// inactive, as the engine does.
const status = ref<RuleStatus>('live')
const listed = reactive(rules)
const restore = (r: Rule) => {
  r.archived_at = null
  r.archived_by = null
}
const factQuery = ref('')
const rule = computed<Rule | null>(() => {
  const r = route.value
  return r.view === 'rule' ? (rules.find((x) => x.id === r.id) ?? null) : null
})
const tab = computed(() => (route.value.view === 'rule' ? route.value.tab : null))
// Each rule's draft, kept while the tabs change and handed back to the
// editor: an edit stays on screen, and the backtest tests what is shown.
const drafts = shallowReactive(new Map<number, Definition>())
const draft = computed(() => (rule.value ? (drafts.get(rule.value.id) ?? rule.value.definition) : null))

// What each running rule did lately: made up, as the ledger is — its own
// definition tested over the last 30 days.
const activity = new Map(
  rules
    .filter((r) => r.active && !r.halted)
    .map((r) => [r.id, backtest(r.definition, 30, r.id, r.version, shared).firings.length]),
)

// What the editor on screen would save: the shared facts it makes or
// changes are tested as they would be, beside the app's.
const saving = shallowRef<Saving | null>(null)
const sharedNow = computed<SharedFact[]>(() => {
  const changed = [...(saving.value?.update ?? []), ...(saving.value?.create ?? [])]
  return [...shared.filter((s) => !changed.some((c) => c.name === s.name)), ...changed]
})

function run(days: number): Promise<Backtest> {
  const tested = draft.value!
  const { id, version } = rule.value!
  const facts = sharedNow.value
  return new Promise((resolve, reject) =>
    setTimeout(() => {
      try {
        resolve(backtest(tested, days, id, version, facts))
      } catch (e) {
        reject(e)
      }
    }, 450),
  )
}

const money = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' })
const shown = (path: string, value: unknown) =>
  typeof value === 'number' && /balance|total/.test(path) ? money.format(value) : String(value)
// The host's words over the package's: its events read as "an invoice is paid",
// and a backtest counts invoices, or customers.
const messages: Messages = {
  en: {
    'sentence.when.event': 'When {events}',
    'backtest.firings': { one: 'time it would have fired', other: 'times it would have fired' },
    'backtest.rows': { one: 'invoice', other: 'different invoices' },
    'backtest.row': 'Invoice',
  },
}
const customerMessages: Messages = {
  en: {
    ...messages.en,
    'backtest.rows': { one: 'customer', other: 'different customers' },
    'backtest.row': 'Customer',
  },
}
const wordsFor = (definition: Definition | null) =>
  definition?.subject === 'customers' ? customerMessages : messages
// A new rule, described in words: the stand-in for the AI answers after a
// moment, as a server would.
const fresh = ref<Definition>(emptyDefinition('invoices'))
const description = ref('')
const describe = (text: string) =>
  new Promise<Drafted>((resolve) => setTimeout(() => resolve(drafter(text)), 700))
function runFresh(days: number): Promise<Backtest> {
  const tested = fresh.value
  const facts = sharedNow.value
  return new Promise((resolve, reject) =>
    setTimeout(() => {
      try {
        resolve(backtest(tested, days, 0, 1, facts))
      } catch (e) {
        reject(e)
      }
    }, 450),
  )
}

const factsShown = (facts: Record<string, unknown>) =>
  Object.entries(facts).filter(([path]) => path !== 'number' && path !== 'customer.name')
const open = (r: Rule) => (location.hash = `#/rules/${r.id}`)
</script>

<template>
  <div class="demo">
    <header class="demo-bar">
      <a class="demo-brand" href="#/"><span class="demo-logo" aria-hidden="true">⚡</span> Acme Invoicing</a>
      <nav class="demo-nav">
        <a href="#/" :aria-current="route.view !== 'facts' ? 'page' : undefined">Automations</a>
        <a href="#/facts" :aria-current="route.view === 'facts' ? 'page' : undefined">Facts</a>
      </nav>
      <a class="demo-source" href="https://github.com/rsansores/magic_automations"
        >magic_automations on GitHub</a
      >
    </header>
    <p class="demo-note">
      A made-up invoicing app whose users write their own automations, with the
      <strong>magic_automations</strong> editor. Everything runs in your browser on made-up data: nothing is
      saved or sent.
    </p>

    <main class="demo-main">
      <section v-if="route.view === 'rules'" class="demo-card">
        <div class="demo-head">
          <h1>Automations</h1>
          <input v-model="query" type="search" class="demo-search" placeholder="Search rules" />
          <select v-model="status" class="demo-search" aria-label="Status">
            <option value="live">Live</option>
            <option value="archived">Archived</option>
          </select>
          <a class="demo-new" href="#/new">New automation</a>
        </div>
        <RuleList
          :rules="listed"
          :query="query"
          :status="status"
          restorable
          :catalogue="catalogue"
          :names="names"
          :messages="messages"
          @open="open"
          @restore="restore"
        >
          <template #activity="{ row }">
            <span v-if="activity.has(row.id)" class="demo-activity">
              would have fired {{ activity.get(row.id) }} times in the last 30 days
            </span>
            <span v-else class="demo-muted">—</span>
          </template>
        </RuleList>
      </section>

      <section v-else-if="route.view === 'facts'" class="demo-card">
        <div class="demo-head">
          <h1>What a rule can look at</h1>
          <input v-model="factQuery" type="search" class="demo-search" placeholder="Search facts" />
        </div>
        <p class="demo-muted">
          Read from the database itself: the tables and columns the automations’ role may read, their
          comments, and the relations their foreign keys make.
        </p>
        <FactCatalogue :listing="listing" :query="factQuery" :names="names" />
      </section>

      <template v-else-if="route.view === 'new'">
        <a class="demo-back" href="#/">← All automations</a>
        <div class="demo-title">
          <h1>New automation</h1>
          <span class="demo-muted">a draft: nothing is saved</span>
        </div>
        <RuleEditor
          :definition="fresh"
          :catalogue="catalogue"
          :names="names"
          :messages="messages"
          @change="fresh = $event"
          @saving="saving = $event"
        >
          <template #describe="{ editor }">
            <div class="demo-describe">
              <DescribeBox v-model:text="description" :editor="editor" :describe="describe" />
              <p v-if="description === ''" class="demo-try">
                Try:
                <button type="button" class="demo-link" @click="description = example">
                  “{{ example }}”
                </button>
              </p>
            </div>
          </template>
          <template #aside="{ editor }">
            <div class="demo-aside">
              <RuleSentence :sentence="editor.sentence.value" :title="editor.t('sentence.title')" />
              <BacktestPanel
                v-if="editor.ready.value"
                :definition="fresh"
                :run="runFresh"
                :messages="wordsFor(fresh)"
              />
            </div>
          </template>
        </RuleEditor>
      </template>

      <template v-else-if="rule && draft">
        <a class="demo-back" href="#/">← All automations</a>
        <div class="demo-title">
          <h1>{{ rule.name }}</h1>
          <span class="ma-state" :data-state="rule.halted ? 'halted' : rule.active ? 'active' : 'inactive'">
            {{ rule.halted ? 'Halted' : rule.active ? 'Active' : 'Inactive' }}
          </span>
          <span class="demo-muted">version {{ rule.version }}</span>
        </div>
        <nav class="demo-tabs">
          <a :href="`#/rules/${rule.id}`" :aria-current="tab === 'steps' ? 'page' : undefined">Steps</a>
          <a :href="`#/rules/${rule.id}/run`" :aria-current="tab === 'run' ? 'page' : undefined">Last run</a>
          <a :href="`#/rules/${rule.id}/history`" :aria-current="tab === 'history' ? 'page' : undefined"
            >History</a
          >
        </nav>

        <RuleEditor
          v-if="tab === 'steps'"
          :key="rule.id"
          :definition="draft"
          :catalogue="catalogue"
          :names="names"
          :messages="messages"
          @change="drafts.set(rule.id, $event)"
          @saving="saving = $event"
        >
          <template #runs-as>
            <p class="ma-hint">
              Runs as the automations’ database role: it sees only the rows that role may.
            </p>
          </template>
          <template #aside="{ editor }">
            <div class="demo-aside">
              <RuleSentence :sentence="editor.sentence.value" :title="editor.t('sentence.title')" />
              <BacktestPanel :definition="draft" :run="run" :messages="wordsFor(draft)">
                <template #row="{ row }">
                  <template v-if="row.facts.number != null">
                    <span class="demo-invoice">{{ row.facts.number }}</span>
                    <span class="demo-muted">{{ row.facts['customer.name'] }}</span>
                  </template>
                  <span v-else class="demo-invoice">{{ row.facts.name }}</span>
                </template>
              </BacktestPanel>
            </div>
          </template>
        </RuleEditor>

        <section v-else-if="tab === 'run'" class="demo-card">
          <RunLog v-if="rule.id === 1" :entries="log" :messages="messages">
            <template #row="{ row }">
              {{ row.facts.number }} <span class="demo-muted">· {{ row.facts['customer.name'] }}</span>
            </template>
            <template #facts="{ row }">
              <dl class="ma-facts">
                <div v-for="[path, value] in factsShown(row.facts)" :key="path">
                  <dt>{{ names.fact!('invoices', path) }}</dt>
                  <dd>{{ shown(path, value) }}</dd>
                </div>
              </dl>
            </template>
          </RunLog>
          <RunLog v-else :entries="[]" />
        </section>

        <section v-else class="demo-card">
          <RuleVersions v-if="rule.id === 1" :versions="versions" :current="rule.version" />
          <p v-else class="ma-empty">One version: the first.</p>
        </section>
      </template>
    </main>
  </div>
</template>
