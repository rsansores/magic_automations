<script setup lang="ts">
// A rule's versions, the latest first: who saved each, the steps it
// changed, and the shared facts renamed in it since. Picking one says
// `select`, for the host to show or restore it.
import { computed } from 'vue'
import type { Version } from '../core/contract/types.js'
import { moment } from '../core/format.js'
import type { Messages } from '../core/i18n.js'
import type { Names } from '../core/names.js'
import { versionRows, type VersionRow } from '../core/rules.js'
import { useSpeech } from './i18n.js'

const props = defineProps<{
  versions: Version[]
  current?: number
  locale?: string
  messages?: Messages
  names?: Partial<Names>
}>()
const emit = defineEmits<{ select: [version: VersionRow] }>()
const {
  t,
  locale: lang,
  names,
} = useSpeech({ locale: () => props.locale, messages: () => props.messages, names: () => props.names })
const rows = computed(() => versionRows(props.versions, props.current))
const changed = (row: VersionRow) =>
  row.changed === null
    ? t('versions.first')
    : row.changed.length === 0
      ? t('versions.same')
      : t('versions.changed', {
          steps: new Intl.ListFormat(lang.value).format(row.changed.map((s) => t(`step.${s}`))),
        })
</script>

<template>
  <ol class="ma-versions">
    <li v-for="row in rows" :key="row.version" :data-current="row.current ? '' : undefined">
      <button type="button" @click="emit('select', row)">
        {{ t('versions.version', { n: row.version }) }}
      </button>
      <span v-if="row.by">{{ t('versions.by', { by: row.by }) }}</span>
      <time v-if="row.at != null">{{ moment(row.at, lang) }}</time>
      <span>{{ changed(row) }}</span>
      <span v-for="(r, i) in row.renamed" :key="i" class="ma-renamed">
        {{ t('versions.renamed', { from: names.fact(r.subject, r.from), to: names.fact(r.subject, r.to) }) }}
      </span>
    </li>
  </ol>
</template>
