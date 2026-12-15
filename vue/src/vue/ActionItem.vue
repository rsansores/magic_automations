<script setup lang="ts">
// One action, its fields drawn by its kind and filled from the catalogue —
// who, which channel and template, which operation and its input, which
// document — and, inside it, what runs after it: a follow-up's (if its
// condition still holds), an approval's, a document's, an answer's. Every
// change is the editor's; this only binds it.
import { computed, useId } from 'vue'
import type { InputField } from '../core/catalogue.js'
import { blocksText } from '../core/blocks.js'
import type { Action } from '../core/contract/types.js'
import { holdsThen, partOf, type ActionPath } from '../core/rule.js'
import ActionList from './ActionList.vue'
import ConditionClauses from './ConditionClauses.vue'
import FactPicker from './FactPicker.vue'
import IntervalInput from './IntervalInput.vue'
import ProblemList from './ProblemList.vue'
import TextField from './TextField.vue'
import type { RuleEditor } from './useRuleEditor.js'
import NumberInput from './NumberInput.vue'

const props = defineProps<{ editor: RuleEditor; path: ActionPath; count: number }>()
defineSlots<{
  'email-preview'?: (props: {
    subject: string
    text: string
    html: string | null
    path: ActionPath
    update: (change: { subject?: string | null; text?: string; html?: string | null }) => void
  }) => unknown
}>()
const e = props.editor
const t = e.t
const action = computed(() => e.action(props.path)!)
const part = computed(() => partOf(props.path))
const problem = (field: string) => e.problemAt(`${part.value}.${field}`)
const placeholders = computed(() => e.placeholders(props.path))
const factName = (path: string) => e.names.value.fact(e.draft.value.subject, path)
const set = (fields: Record<string, unknown>) => e.patch(props.path, fields)
const index = computed(() => props.path[props.path.length - 1]!)
const group = useId()

const audience = computed(() => ('audience' in action.value ? action.value.audience : ''))
const send = computed(() => (action.value.do === 'send' ? action.value : null))
const template = computed(() =>
  send.value && 'template' in send.value.content ? send.value.content.template : null,
)
const text = computed(() => (send.value && 'text' in send.value.content ? send.value.content.text : null))
const execute = computed(() => (action.value.do === 'execute' ? action.value : null))
const input = computed(() => (execute.value?.input ?? {}) as Record<string, unknown>)
const fields = computed<InputField[]>(() => (execute.value ? e.inputOf(execute.value.operation) : []))
const fieldValue = (field: InputField) => (field.name === '' ? execute.value?.input : input.value[field.name])
const jsonText = (value: unknown) =>
  value === undefined || (typeof value === 'object' && value !== null && Object.keys(value).length === 0)
    ? ''
    : typeof value === 'string'
      ? value
      : JSON.stringify(value)
const recheck = computed(() => (action.value.do === 'follow_up' ? e.recheck(props.path) : null))
const subtitle = computed(() => {
  const key = `action.${action.value.do}.detail`
  const value = t(key)
  return value === key || value.trim() === '' ? null : value
})

function updateTextContent(change: { subject?: string | null; text?: string; html?: string | null }) {
  if (!text.value) return
  const next: { subject?: string | null; text: string; html?: string | null } = {
    ...text.value,
    ...(change.text !== undefined ? { text: change.text } : {}),
  }
  if ('subject' in change) {
    if (change.subject == null || change.subject.trim() === '') delete next.subject
    else next.subject = change.subject
  }
  if ('html' in change) {
    if (change.html == null || change.html.trim() === '') delete next.html
    else next.html = change.html
  }
  e.setContent(props.path, { text: next })
}

const notice = computed(() =>
  action.value.do === 'notify' && 'text' in action.value.content ? action.value.content.text : null,
)
const noticeTitle = computed(() => {
  if (action.value.do !== 'notify') return ''
  const content = action.value.content
  return ('text' in content ? content.text : content.blocks).subject
})
/** What a message or a notice written as blocks says, as any channel but
 * email gets it: shown, not edited, here. */
const blocksSaid = computed(() => {
  const now = action.value
  return (now.do === 'send' || now.do === 'notify') && 'blocks' in now.content
    ? blocksText(now.content.blocks.body)
    : null
})

/** A notice's title or text changed; one written as blocks keeps them, its
 * title its subject. */
function updateNotice(change: { subject?: string; text?: string }) {
  if (action.value.do !== 'notify') return
  const content = action.value.content
  if ('blocks' in content) {
    e.setContent(props.path, {
      blocks: { ...content.blocks, subject: change.subject ?? content.blocks.subject },
    })
    return
  }
  e.setContent(props.path, { text: { ...content.text, ...change } })
}

/** The fields this action draws, by its kind: what is wrong with each is
 * shown beside it, and the rest of the action's problems are listed. */
const shown = computed(() => {
  const own = (names: string[]) => names.map((n) => `${part.value}.${n}`)
  switch (action.value.do) {
    case 'notify':
      return own(['audience', 'content', 'content.subject', 'content.text'])
    case 'approval':
      return own(['audience', 'title', 'message', 'expires'])
    case 'send':
      return own([
        'to',
        'content',
        'content.subject',
        'content.text',
        'content.html',
        'content.name',
        ...(template.value?.variables ?? []).map((_, i) => `content.variables[${i}]`),
      ])
    case 'execute':
      return own(['operation'])
    case 'document':
      return own(['kind'])
    case 'ask':
      return own(['question', 'facts'])
    case 'follow_up':
      return own(['after', 'recheck'])
  }
  return []
})
const left = computed(() => e.problemsIn(props.path).filter((p) => !shown.value.includes(p.part)))
const thenLabel = (a: Action) => t(`action.then.${a.do}`)
</script>

<template>
  <article
    class="ma-action"
    :data-action="action.do"
    :data-step-index="index + 1"
    :data-step-count="count"
    :data-invalid="e.problemsIn(path).length > 0 ? '' : undefined"
  >
    <header class="ma-action-header">
      <span class="ma-action-step-badge" aria-hidden="true">{{ index + 1 }}</span>
      <div class="ma-action-heading">
        <span class="ma-action-kind">
          <span class="ma-action-step-label">{{ t('action.step', { index: index + 1, total: count }) }}</span>
          {{ t(`action.${action.do}`) }}
        </span>
        <span v-if="subtitle" class="ma-action-subtitle">{{ subtitle }}</span>
      </div>
      <div class="ma-action-controls">
        <button type="button" :disabled="index === 0" @click="e.move(path, -1)">{{ t('action.up') }}</button>
        <button type="button" :disabled="index === count - 1" @click="e.move(path, 1)">
          {{ t('action.down') }}
        </button>
        <button type="button" class="ma-remove" @click="e.remove(path)">{{ t('action.remove') }}</button>
      </div>
    </header>

    <template v-if="action.do === 'notify' || action.do === 'approval'">
      <label class="ma-field" :data-invalid="problem('audience') ? '' : undefined">
        <span class="ma-label">{{ t('action.audience') }}</span>
        <select
          v-if="e.audiences.value.length > 0"
          :value="audience"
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
          :value="audience"
          @input="set({ audience: ($event.target as HTMLInputElement).value })"
        />
        <span v-if="problem('audience')" class="ma-problem" role="alert">{{ problem('audience') }}</span>
      </label>
      <template v-if="action.do === 'notify'">
        <fieldset class="ma-choices">
          <label>
            <input
              type="radio"
              :name="`${group}-content`"
              :checked="notice !== null"
              @change="e.setContentKind(path, 'text')"
            />
            {{ t('action.content.text') }}
          </label>
          <label>
            <input
              type="radio"
              :name="`${group}-content`"
              :checked="blocksSaid !== null"
              :disabled="notice?.html != null"
              @change="e.setContentKind(path, 'blocks')"
            />
            {{ t('action.content.blocks') }}
          </label>
        </fieldset>
        <TextField
          :model-value="noticeTitle"
          :label="t('action.title')"
          :placeholders="placeholders"
          :problem="problem('content.subject')"
          :t="t"
          :fact-name="factName"
          @update:model-value="updateNotice({ subject: $event })"
        />
        <TextField
          v-if="notice"
          :model-value="notice.text"
          :label="t('action.body')"
          multiline
          :placeholders="placeholders"
          :problem="problem('content.text')"
          :t="t"
          :fact-name="factName"
          @update:model-value="updateNotice({ text: $event })"
        />
        <pre v-else-if="blocksSaid !== null" class="ma-blocks">{{ blocksSaid }}</pre>
      </template>
      <template v-else>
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
          :model-value="action.message"
          :label="t('action.message')"
          multiline
          :placeholders="placeholders"
          :problem="problem('message')"
          :t="t"
          :fact-name="factName"
          @update:model-value="set({ message: $event })"
        />
        <label class="ma-field" :data-invalid="problem('expires') ? '' : undefined">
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
        <select
          :value="send.channel"
          @change="e.setChannel(path, ($event.target as HTMLSelectElement).value)"
        >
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
        <label>
          <input
            type="radio"
            :name="`${group}-content`"
            :checked="text !== null"
            @change="e.setContentKind(path, 'text')"
          />
          {{ t('action.content.text') }}
        </label>
        <label>
          <input
            type="radio"
            :name="`${group}-content`"
            :checked="template !== null"
            @change="e.setContentKind(path, 'template')"
          />
          {{ t('action.content.template') }}
        </label>
        <label>
          <input
            type="radio"
            :name="`${group}-content`"
            :checked="blocksSaid !== null"
            :disabled="text?.html != null"
            @change="e.setContentKind(path, 'blocks')"
          />
          {{ t('action.content.blocks') }}
        </label>
      </fieldset>
      <pre v-if="blocksSaid !== null" class="ma-blocks">{{ blocksSaid }}</pre>
      <template v-if="text">
        <TextField
          v-if="send.channel === 'email'"
          :model-value="text.subject ?? ''"
          :label="t('action.subject')"
          :placeholders="placeholders"
          :problem="problem('content.subject')"
          :t="t"
          :fact-name="factName"
          @update:model-value="updateTextContent({ subject: $event })"
        />
        <TextField
          :model-value="text.text"
          :label="t('action.body')"
          multiline
          :placeholders="placeholders"
          :problem="problem('content.text') ?? problem('content')"
          :t="t"
          :fact-name="factName"
          @update:model-value="e.setContent(path, { text: { ...text, text: $event } })"
        />
        <span v-if="problem('content.html')" class="ma-problem" role="alert">
          {{ problem('content.html') }}
        </span>
        <slot
          v-if="send.channel === 'email'"
          name="email-preview"
          :subject="text.subject ?? ''"
          :text="text.text"
          :html="text.html ?? null"
          :path="path"
          :update="updateTextContent"
        />
      </template>
      <template v-else-if="template">
        <label class="ma-field" :data-invalid="problem('content.name') ? '' : undefined">
          <span class="ma-label">{{ t('action.template') }}</span>
          <select
            v-if="e.templatesListed.value"
            :value="template.name"
            @change="e.setTemplate(path, ($event.target as HTMLSelectElement).value)"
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
            @input="e.setTemplate(path, ($event.target as HTMLInputElement).value)"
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
          @update:model-value="e.setVariable(path, i, $event)"
        />
      </template>
    </template>

    <template v-else-if="execute">
      <label class="ma-field" :data-invalid="problem('operation') ? '' : undefined">
        <span class="ma-label">{{ t('action.operation') }}</span>
        <select
          :value="execute.operation"
          @change="e.setOperation(path, ($event.target as HTMLSelectElement).value)"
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
      <fieldset v-if="execute.operation" class="ma-field">
        <legend class="ma-label">{{ t('action.input') }}</legend>
        <template v-for="field in fields" :key="field.name">
          <label v-if="field.type === 'boolean'" class="ma-field">
            <input
              type="checkbox"
              :checked="fieldValue(field) === true"
              @change="e.setInputField(path, field.name, ($event.target as HTMLInputElement).checked)"
            />
            <span class="ma-label">{{ field.title ?? field.name }}</span>
          </label>
          <label v-else-if="field.values.length > 0" class="ma-field">
            <span class="ma-label">{{ field.title ?? field.name }}</span>
            <select
              :value="field.values.indexOf(fieldValue(field))"
              @change="
                e.setInputField(
                  path,
                  field.name,
                  field.values[Number(($event.target as HTMLSelectElement).value)],
                )
              "
            >
              <option :value="-1" />
              <option v-for="(v, i) in field.values" :key="i" :value="i">{{ v }}</option>
            </select>
          </label>
          <label v-else-if="field.type === 'number' || field.type === 'integer'" class="ma-field">
            <span class="ma-label">{{ field.title ?? field.name }}</span>
            <NumberInput
              :step="field.type === 'integer' ? 1 : 'any'"
              :model-value="fieldValue(field)"
              @update:model-value="e.setInputNumber(path, field.name, $event)"
            />
          </label>
          <label v-else-if="field.type === 'json'" class="ma-field">
            <span class="ma-label">{{ field.title ?? (field.name || t('action.input')) }}</span>
            <textarea
              :value="jsonText(fieldValue(field))"
              @change="e.setInputJson(path, field.name, ($event.target as HTMLTextAreaElement).value)"
            />
          </label>
          <TextField
            v-else
            :model-value="typeof fieldValue(field) === 'string' ? (fieldValue(field) as string) : ''"
            :label="field.title ?? field.name"
            :placeholders="placeholders"
            :t="t"
            :fact-name="factName"
            @update:model-value="e.setInputField(path, field.name, $event)"
          />
        </template>
      </fieldset>
    </template>

    <template v-else-if="action.do === 'document'">
      <label class="ma-field" :data-invalid="problem('kind') ? '' : undefined">
        <span class="ma-label">{{ t('action.kind') }}</span>
        <select
          v-if="e.documentsListed.value"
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
      <FactPicker
        :chosen="action.facts"
        :offered="e.tellable.value"
        :label="t('action.facts')"
        :t="t"
        :fact-name="factName"
        :problem="problem('facts')"
        @add="e.toggleActionFact(path, $event, true)"
        @remove="e.toggleActionFact(path, $event, false)"
      />
    </template>

    <template v-else-if="action.do === 'follow_up' && recheck">
      <label class="ma-field" :data-invalid="problem('after') ? '' : undefined">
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
        <label>
          <input
            type="radio"
            :name="`${group}-recheck`"
            :checked="!recheck.own()"
            @change="recheck.setOwn(false)"
          />
          {{ t('action.recheck.rule') }}
        </label>
        <label>
          <input
            type="radio"
            :name="`${group}-recheck`"
            :checked="recheck.own()"
            @change="recheck.setOwn(true)"
          />
          {{ t('action.recheck.own') }}
        </label>
        <ConditionClauses
          v-if="recheck.own()"
          :condition="recheck.editor"
          :facts="e.facts.value"
          :subject="e.draft.value.subject"
          :t="t"
          :names="e.names.value"
          :problem="problem('recheck')"
        />
      </fieldset>
    </template>

    <ProblemList :problems="left" />

    <div v-if="holdsThen(action)" class="ma-then">
      <span class="ma-label">{{ thenLabel(action) }}</span>
      <ActionList :editor="editor" :parent="path">
        <template v-if="$slots['email-preview']" #email-preview="slotProps">
          <slot name="email-preview" v-bind="slotProps" />
        </template>
      </ActionList>
    </div>
  </article>
</template>
