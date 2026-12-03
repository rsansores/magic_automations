<script setup lang="ts">
// Every view over the crate's fixtures: the rules, one open in the editor
// beside its sentence and backtest, a run's log and the facts. Unstyled, as
// the package ships them.
import { ref } from 'vue'
import {
  BacktestPanel,
  FactCatalogue,
  RuleEditor,
  RuleList,
  RuleSentence,
  RuleVersions,
  RunLog,
  type Catalogue,
  type Definition,
  type Rule,
} from '../src/index.js'
import backtest from '../src/core/contract/fixtures/backtest.js'
import listing from '../src/core/contract/fixtures/listing.js'
import log from '../src/core/contract/fixtures/log.js'
import rules from '../src/core/contract/fixtures/rules.js'
import versions from '../src/core/contract/fixtures/versions.js'

const catalogue: Catalogue = {
  facts: listing,
  events: [{ type: 'order.placed.v1', subject: 'orders' }],
  operations: [
    {
      name: 'hold_order',
      subject: 'orders',
      input: { type: 'object', properties: { order: { type: 'string' }, note: { type: 'string' } } },
    },
  ],
  documents: [{ name: 'statement' }],
  audiences: [{ name: 'sales' }, { name: 'managers' }],
  templates: [{ name: 'order_note', channel: 'whatsapp', variables: ['1'] }],
}

const open = ref<Rule>(rules[0]!)
const draft = ref<Definition>(open.value.definition)
const query = ref('')
</script>

<template>
  <main>
    <input v-model="query" type="search" placeholder="Search" />
    <RuleList :rules="rules" :query="query" :catalogue="catalogue" @open="open = $event" />
    <h2>{{ open.name }}</h2>
    <RuleVersions v-if="open.id === 1" :versions="versions" />
    <RuleEditor :definition="open.definition" :catalogue="catalogue" @change="draft = $event">
      <template #runs-as>Runs as the automations’ role.</template>
      <template #aside="{ editor }">
        <RuleSentence :sentence="editor.sentence.value" :title="editor.t('sentence.title')" />
        <BacktestPanel :backtest="backtest" :definition="draft" />
      </template>
    </RuleEditor>
    <pre>{{ JSON.stringify(draft, null, 2) }}</pre>
    <RunLog :entries="log" />
    <FactCatalogue :listing="listing" />
  </main>
</template>
