<script setup lang="ts">
// The facts a rule can use: each subject, its facts — fields, calculated
// facts, computed ones — with their types and descriptions, and the
// relations a path walks from it.
import { valueLabel } from '../core/catalogue.js'
import type { Listing } from '../core/contract/types.js'
import type { Messages } from '../core/i18n.js'
import type { Names } from '../core/names.js'
import { useFactCatalogue } from './useFactCatalogue.js'

const props = defineProps<{
  listing: Listing | null | undefined
  query?: string
  locale?: string
  messages?: Messages
  names?: Partial<Names>
}>()
const { subjects, t, names } = useFactCatalogue(() => props.listing, {
  query: () => props.query,
  locale: () => props.locale,
  messages: () => props.messages,
  names: () => props.names,
})
</script>

<template>
  <div class="ma-catalogue">
    <section v-for="subject in subjects" :key="subject.name" class="ma-subject">
      <h3>{{ names.subject(subject.name) }}</h3>
      <p v-if="subject.description">{{ subject.description }}</p>
      <h4>{{ t('facts.title') }}</h4>
      <table v-if="subject.facts.length > 0">
        <tbody>
          <tr
            v-for="fact in subject.facts"
            :key="fact.name"
            :data-kind="fact.kind"
            :data-usable="fact.value_type ? '' : undefined"
          >
            <th scope="row">{{ names.fact(subject.name, fact.name) }}</th>
            <td>{{ t(`facts.kind.${fact.kind}`) }}</td>
            <td>{{ t(fact.value_type ? `type.${fact.value_type}` : 'type.none') }}</td>
            <td>{{ fact.values.map((v) => valueLabel(fact, v) ?? v).join(', ') }}</td>
            <td>{{ fact.description }}</td>
          </tr>
        </tbody>
      </table>
      <p v-else class="ma-empty">{{ t('facts.none') }}</p>
      <template v-if="subject.relations.length > 0">
        <h4>{{ t('facts.relations') }}</h4>
        <ul>
          <li
            v-for="relation in subject.relations"
            :key="relation.name"
            :data-many="relation.many ? '' : undefined"
          >
            {{ relation.name }} → {{ names.subject(relation.target) }}
            <span v-if="relation.many">({{ t('facts.many') }})</span>
            <span v-if="relation.description">{{ relation.description }}</span>
          </li>
        </ul>
      </template>
    </section>
  </div>
</template>
