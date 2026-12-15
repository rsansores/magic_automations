// magic_automations_vue: the editor of magic_automations' rules, for Vue 3.
//
// Views without a look of their own — semantic markup, `ma-*` classes, and
// a slot wherever a host draws its own — that a design system wraps; and
// the composables under them, for a host that draws everything itself.
// Every word is a message a host rewords (`messages`), and every thing a
// name it calls its own way (`names`).

export { default as RuleList } from './vue/RuleList.vue'
export { default as RuleEditor } from './vue/RuleEditor.vue'
export { default as WhenStep } from './vue/WhenStep.vue'
export { default as OnlyIfStep } from './vue/OnlyIfStep.vue'
export { default as AskStep } from './vue/AskStep.vue'
export { default as DoStep } from './vue/DoStep.vue'
export { default as LimitsStep } from './vue/LimitsStep.vue'
export { default as ActionList } from './vue/ActionList.vue'
export { default as ActionItem } from './vue/ActionItem.vue'
export { default as ConditionClauses } from './vue/ConditionClauses.vue'
export { default as CalculatedFacts } from './vue/CalculatedFacts.vue'
export { default as FormulaTerm } from './vue/FormulaTerm.vue'
export { default as IntervalInput } from './vue/IntervalInput.vue'
export { default as NumberInput } from './vue/NumberInput.vue'
export { default as TextField } from './vue/TextField.vue'
export { default as FactPicker } from './vue/FactPicker.vue'
export { default as ProblemList } from './vue/ProblemList.vue'
export { default as RuleSentence } from './vue/RuleSentence.vue'
export { default as RuleVersions } from './vue/RuleVersions.vue'
export { default as BacktestPanel } from './vue/BacktestPanel.vue'
export { default as RunLog } from './vue/RunLog.vue'
export { default as FactCatalogue } from './vue/FactCatalogue.vue'
export { default as DescribeBox } from './vue/DescribeBox.vue'

export { useRuleEditor } from './vue/useRuleEditor.js'
export type {
  RuleEditor as RuleEditorState,
  RuleEditorOptions,
  Said,
  FactScope,
} from './vue/useRuleEditor.js'
export { useCondition } from './vue/useCondition.js'
export { useFactPicker } from './vue/useFactPicker.js'
export type { FactPickerOptions } from './vue/useFactPicker.js'
export type { ConditionEditor, ConditionOptions } from './vue/useCondition.js'
export { useRuleList } from './vue/useRuleList.js'
export type { RuleList as RuleListState, RuleListOptions } from './vue/useRuleList.js'
export { useBacktest } from './vue/useBacktest.js'
export type { BacktestPanelState, BacktestOptions } from './vue/useBacktest.js'
export { useRunLog } from './vue/useRunLog.js'
export type { RunLog as RunLogState } from './vue/useRunLog.js'
export { useFactCatalogue } from './vue/useFactCatalogue.js'
export type { FactCatalogue as FactCatalogueState, FactCatalogueOptions } from './vue/useFactCatalogue.js'
export { useDescribe } from './vue/useDescribe.js'
export type {
  Describe as DescribeState,
  DescribeContext,
  DescribeOptions,
  DescribePhase,
  MissingItem,
} from './vue/useDescribe.js'
export { useBlocks } from './vue/useBlocks.js'
export type { Blocks as BlocksState, BlocksEditor, BlockText } from './vue/useBlocks.js'
export { useSpeech } from './vue/i18n.js'
export type { Speech } from './vue/i18n.js'

// Everything framework-free, also as `magic_automations_vue/core`.
export * from './core/index.js'
