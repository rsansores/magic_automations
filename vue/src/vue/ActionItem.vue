<script setup lang="ts">
// One action, its fields drawn by its kind and filled from the catalogue —
// who, which channel and template, which operation and its input, which
// document — and, inside it, what runs after it: a follow-up's (if its
// condition still holds), an approval's, a document's, an answer's.
import { computed, useId } from 'vue'
import type { InputField } from '../core/catalogue.js'
import type { Action, Content } from '../core/contract/types.js'
import { holdsThen, type ActionPath } from '../core/rule.js'
import ActionList from './ActionList.vue'
import ConditionClauses from './ConditionClauses.vue'
import IntervalInput from './IntervalInput.vue'
import TextField from './TextField.vue'
import { useCondition } from './useCondition.js'
import type { RuleEditor } from './useRuleEditor.js'

const props = defineProps<{ editor: RuleEditor; path: ActionPath; count: number }>()
const e = props.editor
const t = e.t
const action = computed(() => e.action(props.path)!)
const part = computed(() => props.path.map((i, d) => `${d === 0 ? 'actions' : 'then'}[${i}]`).join('.'))
const problem = (field: string) => e.problemAt(`${part.value}.${field}`)
const placeholders = computed(() => e.placeholders(props.path))
const factName = (path: string) => e.names.value.fact(e.draft.value.subject, path)
const set = (fields: Record<string, unknown>) => e.patch(props.path, fields)
const index = computed(() => props.path[props.path.length - 1]!)
const group = useId()

// A follow-up's own condition, as clauses.
const recheck = useCondition({
  condition: () => (action.value?.do === 'follow_up' ? action.value.recheck : null),
  set: (text) => set({ recheck: text }),
  facts: () => e.facts.value,
})

const send = computed(() => (action.value.do === 'send' ? action.value : null))
const template = computed(() =>
  send.value && 'template' in send.value.content ? send.value.content.template : null,
)
const text = computed(() => (send.value && 'text' in send.value.content ? send.value.content.text : null))
const setContent = (content: Content) => set({ content })
function pickTemplate(name: string) {
  const known = e.templates(send.value?.channel ?? '').find((x) => x.name === name)
  setContent({
    template: {
      name,
      ...(known?.language ? { language: known.language } : {}),
      variables: (known?.variables ?? []).map((v) => ({
        name: v,
        value: template.value?.variables.find((w) => w.name === v)?.value ?? '',
      })),
    },
  })
}

const execute = computed(() => (action.value.do === 'execute' ? action.value : null))
const input = computed(() => (execute.value?.input ?? {}) as Record<string, unknown>)
const fields = computed<InputField[]>(() => (execute.value ? e.inputOf(execute.value.operation) : []))
function setInput(field: InputField, value: unknown) {
  const next = { ...input.value }
  if (value === '' || value === undefined) delete next[field.name]
  else next[field.name] = value
  set({ input: next })
}
function setJson(field: InputField, textValue: string) {
  try {
    setInput(field, textValue.trim() === '' ? undefined : JSON.parse(textValue))
  } catch {
    setInput(field, textValue)
  }
}

function toggleFact(path: string, on: boolean) {
  if (action.value.do !== 'ask') return
  const facts = action.value.facts.filter((f) => f !== path)
  set({ facts: on ? [...facts, path] : facts })
}
const thenLabel = (a: Action) => t(`action.then.${a.do}`)
const audience = computed(() => ('audience' in action.value ? action.value.audience : ''))
</script>

<template>
  <article
    class="ma-action"
    :data-action="action.do"
    :data-invalid="e.problemsIn(path).length > 0 ? '' : undefined"
  >
    <header class="ma-action-header">
      <span class="ma-action-kind">{{ t(`action.${action.do}`) }}</span>
      <button type="button" :disabled="index === 0" @click="e.move(path, -1)">{{ t('action.up') }}</button>
      <button type="button" :disabled="index === count - 1" @click="e.move(path, 1)">
        {{ t('action.down') }}
      </button>
      <button type="button" class="ma-remove" @click="e.remove(path)">{{ t('action.remove') }}</button>
    </header>

    <template v-if="action.do === 'notify' || action.do === 'approval'">
      <label class="ma-field">
        <span class="ma-label">{{ t('action.audience') }}</span>
        <select
          v-if="e.audiences.value.length > 0"
          :value="action.audience"
          @change="set({ audience: ($event.target as HTMLSelectElement).value })"
        >
          <option value="" disabled />
          <option v-if="audience && !e.audiences.value.some((a) => a.name === audience)" :value="audience">
            {{ audience }}
          </option>
          <option v-for="a in e.audiences.value" :key="a.name" :value="a.name">
            {{ e.names.value.audience(a.name) }}
          </option>
        </select>
        <input
          v-else
          type="text"
          :value="action.audience"
          @input="set({ audience: ($event.target as HTMLInputElement).value })"
        />
        <span v-if="problem('audience')" class="ma-problem" role="alert">{{ problem('audience') }}</span>
      </label>
      <TextField
        :model-value="action.title"
        :label="t('action.title')"
        :placeholders="placeholders"
        :problem="problem('title')"
        :t="t"
        :fact-name="factName"
        @update:model-value="set({ title: $event })"
      />
      <TextField
        v-if="action.do === 'notify'"
        :model-value="action.body"
        :label="t('action.body')"
        multiline
        :placeholders="placeholders"
        :problem="problem('body')"
        :t="t"
        :fact-name="factName"
        @update:model-value="set({ body: $event })"
      />
      <template v-else>
        <TextField
          :model-value="action.message"
          :label="t('action.message')"
          multiline
          :placeholders="placeholders"
          :problem="problem('message')"
          :t="t"
          :fact-name="factName"
          @update:model-value="set({ message: $event })"
        />
        <label class="ma-field">
          <span class="ma-label">{{ t('action.expires') }}</span>
          <IntervalInput
            :model-value="action.expires"
            :label="t('action.expires')"
            :t="t"
            @update:model-value="set({ expires: $event })"
          />
          <span v-if="problem('expires')" class="ma-problem" role="alert">{{ problem('expires') }}</span>
        </label>
      </template>
    </template>

    <template v-else-if="send">
      <label class="ma-field">
        <span class="ma-label">{{ t('action.channel') }}</span>
        <select :value="send.channel" @change="set({ channel: ($event.target as HTMLSelectElement).value })">
          <option v-for="c in e.channels.value" :key="c" :value="c">{{ t(`channel.${c}`) }}</option>
        </select>
      </label>
      <TextField
        :model-value="send.to"
        :label="t('action.to')"
        :placeholders="placeholders"
        :problem="problem('to')"
        :t="t"
        :fact-name="factName"
        @update:model-value="set({ to: $event })"
      />
      <fieldset class="ma-choices">
        <label
          ><input
            type="radio"
            :name="`${group}-content`"
            :checked="text !== null"
            @change="setContent({ text: { text: '' } })"
          />
          {{ t('action.content.text') }}</label
        >
        <label
          ><input
            type="radio"
            :name="`${group}-content`"
            :checked="template !== null"
            @change="setContent({ template: { name: '', variables: [] } })"
          />
          {{ t('action.content.template') }}</label
        >
      </fieldset>
      <template v-if="text">
        <TextField
          v-if="send.channel === 'email'"
          :model-value="text.subject ?? ''"
          :label="t('action.subject')"
          :placeholders="placeholders"
          :t="t"
          :fact-name="factName"
          @update:model-value="setContent({ text: { ...text, subject: $event } })"
        />
        <TextField
          :model-value="text.text"
          :label="t('action.body')"
          multiline
          :placeholders="placeholders"
          :problem="problem('content')"
          :t="t"
          :fact-name="factName"
          @update:model-value="setContent({ text: { ...text, text: $event } })"
        />
      </template>
      <template v-else-if="template">
        <label class="ma-field">
          <span class="ma-label">{{ t('action.template') }}</span>
          <select
            v-if="e.templates(send.channel).length > 0"
            :value="template.name"
            @change="pickTemplate(($event.target as HTMLSelectElement).value)"
          >
            <option value="" disabled />
            <option v-for="x in e.templates(send.channel)" :key="x.name" :value="x.name">
              {{ e.names.value.template(x.name) }}
            </option>
          </select>
          <input
            v-else
            type="text"
            :value="template.name"
            @input="
              setContent({ template: { ...template, name: ($event.target as HTMLInputElement).value } })
            "
          />
          <span v-if="problem('content.name')" class="ma-problem" role="alert">{{
            problem('content.name')
          }}</span>
        </label>
        <TextField
          v-for="(variable, i) in template.variables"
          :key="variable.name"
          :model-value="variable.value"
          :label="variable.name"
          :placeholders="placeholders"
          :problem="problem(`content.variables[${i}]`)"
          :t="t"
          :fact-name="factName"
          @update:model-value="
            setContent({
              template: {
                ...template,
                variables: template.variables.map((v, j) => (j === i ? { ...v, value: $event } : v)),
              },
            })
          "
        />
      </template>
    </template>

    <template v-else-if="execute">
      <label class="ma-field">
        <span class="ma-label">{{ t('action.operation') }}</span>
        <select
          :value="execute.operation"
          @change="set({ operation: ($event.target as HTMLSelectElement).value, input: {} })"
        >
          <option value="" disabled />
          <option
            v-if="execute.operation && !e.operations.value.some((o) => o.name === execute!.operation)"
            :value="execute.operation"
          >
            {{ execute.operation }}
          </option>
          <option v-for="o in e.operations.value" :key="o.name" :value="o.name">
            {{ e.names.value.operation(o.name) }}
          </option>
        </select>
        <span v-if="problem('operation')" class="ma-problem" role="alert">{{ problem('operation') }}</span>
      </label>
      <fieldset v-if="fields.length > 0" class="ma-field">
        <legend class="ma-label">{{ t('action.input') }}</legend>
        <template v-for="field in fields" :key="field.name">
          <label v-if="field.type === 'boolean'" class="ma-field">
            <input
              type="checkbox"
              :checked="input[field.name] === true"
              @change="setInput(field, ($event.target as HTMLInputElement).checked)"
            />
            <span class="ma-label">{{ field.title ?? field.name }}</span>
          </label>
          <label v-else-if="field.values.length > 0" class="ma-field">
            <span class="ma-label">{{ field.title ?? field.name }}</span>
            <select
              :value="input[field.name]"
              @change="setInput(field, ($event.target as HTMLSelectElement).value)"
            >
              <option value="" />
              <option v-for="v in field.values" :key="String(v)" :value="v">{{ v }}</option>
            </select>
          </label>
          <label v-else-if="field.type === 'number' || field.type === 'integer'" class="ma-field">
            <span class="ma-label">{{ field.title ?? field.name }}</span>
            <input
              type="number"
              :step="field.type === 'integer' ? 1 : 'any'"
              :value="input[field.name]"
              @input="
                setInput(
                  field,
                  ($event.target as HTMLInputElement).value === ''
                    ? undefined
                    : Number(($event.target as HTMLInputElement).value),
                )
              "
            />
          </label>
          <label v-else-if="field.type === 'json'" class="ma-field">
            <span class="ma-label">{{ field.title ?? field.name }}</span>
            <textarea
              :value="input[field.name] === undefined ? '' : JSON.stringify(input[field.name])"
              @change="setJson(field, ($event.target as HTMLTextAreaElement).value)"
            />
          </label>
          <TextField
            v-else
            :model-value="typeof input[field.name] === 'string' ? (input[field.name] as string) : ''"
            :label="field.title ?? field.name"
            :placeholders="placeholders"
            :t="t"
            :fact-name="factName"
            @update:model-value="setInput(field, $event)"
          />
        </template>
      </fieldset>
      <span v-if="problem('input')" class="ma-problem" role="alert">{{ problem('input') }}</span>
    </template>

    <template v-else-if="action.do === 'document'">
      <label class="ma-field">
        <span class="ma-label">{{ t('action.kind') }}</span>
        <select
          v-if="e.documents.value.length > 0"
          :value="action.kind"
          @change="set({ kind: ($event.target as HTMLSelectElement).value })"
        >
          <option value="" disabled />
          <option v-for="d in e.documents.value" :key="d.name" :value="d.name">
            {{ e.names.value.document(d.name) }}
          </option>
        </select>
        <input
          v-else
          type="text"
          :value="action.kind"
          @input="set({ kind: ($event.target as HTMLInputElement).value })"
        />
        <span v-if="problem('kind')" class="ma-problem" role="alert">{{ problem('kind') }}</span>
      </label>
    </template>

    <template v-else-if="action.do === 'ask'">
      <TextField
        :model-value="action.question"
        :label="t('action.question')"
        multiline
        :placeholders="placeholders"
        :problem="problem('question')"
        :t="t"
        :fact-name="factName"
        @update:model-value="set({ question: $event })"
      />
      <fieldset class="ma-field">
        <legend class="ma-label">{{ t('action.facts') }}</legend>
        <label v-for="fact in e.facts.value" :key="fact.path">
          <input
            type="checkbox"
            :checked="action.facts.includes(fact.path)"
            @change="toggleFact(fact.path, ($event.target as HTMLInputElement).checked)"
          />
          {{ factName(fact.path) }}
        </label>
      </fieldset>
    </template>

    <template v-else-if="action.do === 'follow_up'">
      <label class="ma-field">
        <span class="ma-label">{{ t('action.after') }}</span>
        <IntervalInput
          :model-value="action.after"
          :label="t('action.after')"
          :t="t"
          @update:model-value="set({ after: $event })"
        />
        <span v-if="problem('after')" class="ma-problem" role="alert">{{ problem('after') }}</span>
      </label>
      <fieldset class="ma-field">
        <legend class="ma-label">{{ t('action.recheck') }}</legend>
        <label
          ><input
            type="radio"
            :name="`${group}-recheck`"
            :checked="action.recheck == null"
            @change="set({ recheck: null })"
          />
          {{ t('action.recheck.rule') }}</label
        >
        <label
          ><input
            type="radio"
            :name="`${group}-recheck`"
            :checked="action.recheck != null"
            @change="set({ recheck: e.draft.value.condition ?? '' })"
          />
          {{ t('condition.add') }}</label
        >
        <ConditionClauses
          v-if="action.recheck != null"
          :condition="recheck"
          :facts="e.facts.value"
          :subject="e.draft.value.subject"
          :t="t"
          :names="e.names.value"
          :problem="problem('recheck')"
        />
      </fieldset>
    </template>

    <ul
      v-if="e.problemsIn(path).some((p) => p.part === part || p.part === `${part}.then`)"
      class="ma-problems"
      role="alert"
    >
      <li
        v-for="p in e.problemsIn(path).filter((p) => p.part === part || p.part === `${part}.then`)"
        :key="p.part"
      >
        {{ p.message }}
      </li>
    </ul>

    <div v-if="holdsThen(action)" class="ma-then">
      <span class="ma-label">{{ thenLabel(action) }}</span>
      <ActionList :editor="editor" :parent="path" />
    </div>
  </article>
</template>
