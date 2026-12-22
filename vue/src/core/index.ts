// magic_automations_vue/core: what the crate serializes, typed, and what an
// editor works out from it and says — no framework.

export * from './contract/types.js'
export {
  BLOCK_KINDS,
  newBlock,
  addBlock,
  removeBlock,
  moveBlock,
  updateBlock,
  addRow,
  removeRow,
  updateRow,
  moveRow,
  insertValue,
  blocksOf,
  asBlocks,
  blocksText,
  blocksHtml,
} from './blocks.js'
export type { BlockKind } from './blocks.js'
export {
  subjectOf,
  ruleSubjects,
  eventsName,
  factsOf,
  factsToTell,
  namesARow,
  searchFacts,
  thresholdsOf,
  withinThresholds,
  factAt,
  valueLabel,
  eventsOf,
  operationsOf,
  templatesOf,
  channelsOf,
  inputFields,
} from './catalogue.js'
export type {
  Catalogue,
  EventType,
  OwnerAt,
  Operation,
  JsonSchema,
  Named,
  Template,
  FactOption,
  FactsOptions,
  InputField,
  ListedGroup,
  Method,
} from './catalogue.js'
export { subjectGroups, factTree, actionCatalogue, INTENTS, INTENT_OF } from './choices.js'
export type {
  SubjectGroup,
  RelatedBranch,
  CalculatedChoice,
  FactTree,
  FactTreeOptions,
  Intent,
  ActionChoice,
  ActionGroup,
  ActionCatalogueOptions,
} from './choices.js'
export {
  operandOf,
  operatorsOf,
  literalFits,
  clauseProblem,
  writeClause,
  writeCondition,
  readCondition,
  readConditionGroup,
} from './condition.js'
export type { Operator, Operand, Literal, Clause, Combinator, ConditionGroup } from './condition.js'
export {
  UNITS,
  MOST_TIMES,
  secondsOf,
  parseInterval,
  intervalOf,
  parseTimeOfDay,
  timeOfDayOf,
  parseSchedule,
  scheduleOf,
  WEEKDAYS,
} from './durations.js'
export type { Unit, Length, When, Weekday } from './durations.js'
export {
  STEPS,
  ACTION_KINDS,
  emptyDefinition,
  newTrigger,
  newAction,
  holdsThen,
  thenOf,
  actionAt,
  partOf,
  pathOf,
  stepOf,
  partIn,
  addAction,
  replaceAction,
  removeAction,
  moveAction,
  walkActions,
  placeholdersAt,
  placeholdersIn,
  formattedIn,
  pieceText,
  FORMATS,
  formatTakes,
  formatsOf,
  pieces,
  changedSteps,
  sameDefinition,
  keyText,
} from './rule.js'
export type { Step, ActionKind, ActionPath, TriggerKind, Piece } from './rule.js'
export {
  parseLiteral,
  parseList,
  literalText,
  offsetOf,
  momentFromInput,
  momentToInput,
  readLength,
  lengthText,
  readWhen,
} from './values.js'
export {
  FUNCTIONS,
  ARITHMETIC,
  WINDOW_UNITS,
  MOST_FACTS,
  MOST_TERMS,
  listsOf,
  walkList,
  rowFieldsOf,
  rowField,
  columnsOf,
  columnOf,
  fieldsFor,
  timesOf,
  parseWindow,
  windowOf,
  arithmeticOf,
  sidesOf,
  arithmetic,
  termAt,
  replaceTerm,
  termPart,
  termsOf,
  factParts,
  valueTypeOf,
  withRuleFacts,
  newAggregation,
  newField,
  nameTaken,
  freeName,
  withFunction,
  withList,
  withWindow,
  renameFact,
  isFactName,
  RESERVED,
} from './formula.js'
export type { Arithmetic, ListOption, WindowUnit, WindowLength, TermPath } from './formula.js'
export { valueAt, gapsLeft, draftedRule, gapMessage, LONGEST_DESCRIPTION } from './describe.js'
export {
  problemsOf,
  crateCode,
  isLink,
  REFINED,
  MOST_ACTIONS,
  DEEPEST,
  LONGEST_TEXT,
  MOST_LISTED,
} from './check.js'
export type { Problem, ProblemCode, Sharing } from './check.js'
export { withSharedFacts, sharedUses, renameShared, renameUses } from './shared.js'
export { namesOf } from './names.js'
export type { Names } from './names.js'
export {
  sentenceOf,
  stepSentences,
  actionSentence,
  sayClause,
  sayCondition,
  sayInterval,
  sayFormula,
} from './sentence.js'
export type { Say, Sentence, StepSentences } from './sentence.js'
export { backtestSummary, keyId } from './backtest.js'
export type { BacktestRow, BacktestSummary, ActionCount } from './backtest.js'
export { runsOf, runOf, jobStateOf } from './log.js'
export type { RunView, RowView, JobView, JobMoment, AiView, JobState, DeliveryView } from './log.js'
export { stateOf, statusOf, ruleRow, searchRules, fold, versionRows } from './rules.js'
export type { RuleState, RuleRow, VersionRow } from './rules.js'
export { parseMoment } from './time.js'
export { count, moment, amount, confidence, normalizeLocale } from './format.js'
export { builtinMessages, mergeMessages, translator } from './i18n.js'
export type { Messages, MessageTable, Message, Plural, Locale, Translate } from './i18n.js'
