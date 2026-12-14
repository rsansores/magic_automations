// The package's own words, in English, and how one is said: every message
// is a whole sentence, a whole phrase or a whole label, and a count picks
// its form by the locale's plural rules. They name no product and no
// industry: a host says its own things — in its own language, of its own
// subjects — through `messages`, key by key, and calls its things by its
// own names (`Names`).

import { count, normalizeLocale, pluralRules } from './format.js'

/** A message that depends on a count `n`: one form per plural category the
 * locale uses (`Intl.PluralRules`), `other` always. */
export type Plural = { [K in Intl.LDMLPluralRule]?: string } & { other: string }
export type Message = string | Plural
export type MessageTable = Record<string, Message>
export type Locale = 'en' | (string & {})
export type Messages = Partial<Record<Locale, MessageTable>>
/** A message by key: `params.n` picks a plural's form, and every number is
 * written the locale's way. */
export type Translate = (key: string, params?: Record<string, string | number>) => string

const plural = (one: string, other: string): Plural => ({ one, other })

const en: MessageTable = {
  // The steps.
  'step.when': 'When',
  'step.only_if': 'Only if',
  'step.ask': 'Ask the AI',
  'step.do': 'Do this',
  'step.limits': 'Limits',

  // When.
  'trigger.event': 'An event',
  'trigger.sweep': 'A schedule',
  'trigger.manual': 'Only when asked',
  'trigger.subject': 'About',
  'trigger.events': 'Events',
  'trigger.schedule.every': 'Every',
  'trigger.schedule.daily': 'Every day at',
  'trigger.sweep.detail':
    'Fires when the condition becomes true of a row: once each time it does, not at every sweep it stays true.',
  'trigger.time_zone': 'Time zone',

  // Only if.
  'text.insert': 'Insert…',
  'text.as_read': 'as it reads',
  'condition.add': 'Add a condition',
  'condition.remove': 'Remove',
  'condition.and': 'and',
  'condition.or': 'or',
  'condition.match': 'Match',
  'condition.match.all': 'All (AND)',
  'condition.match.any': 'Any (OR)',
  'condition.none': 'Every row.',
  'condition.raw': 'Written as an expression',
  'condition.raw.detail': 'This condition is more than simple conditions: it is kept as written.',
  'condition.fact': 'Fact',
  'condition.operator': 'Operator',
  'condition.value': 'Value',
  'op.eq': 'is',
  'op.ne': 'is not',
  'op.gt': 'is more than',
  'op.ge': 'is at least',
  'op.lt': 'is less than',
  'op.le': 'is at most',
  'op.in': 'is one of',
  'op.not_in': 'is none of',
  'op.is_true': 'is true',
  'op.is_false': 'is false',
  'op.is_null': 'is empty',
  'op.is_not_null': 'is not empty',
  'op.contains': 'contains',
  'op.starts_with': 'starts with',
  'op.ends_with': 'ends with',
  'op.older_than': 'is longer ago than',
  'op.within_last': 'is within the last',
  'op.before': 'is before',
  'op.after': 'is after',
  'value.true': 'yes',
  'value.false': 'no',

  // Calculated facts of a rule's own.
  'calculated.title': 'Calculated facts',
  'calculated.hint':
    'How many related rows there are, or the sum, average, least, greatest or latest of a field of theirs, and arithmetic with the row’s own fields — named here, and used in the conditions like any other fact.',
  'calculated.add': 'Add a calculated fact',
  'calculated.remove': 'Remove',
  'calculated.name': 'Name',
  'calculated.function': 'What',
  'calculated.list': 'Of',
  'calculated.field': 'Field',
  'calculated.filter': 'Only the rows where',
  'calculated.window': 'Within',
  'calculated.window.all': 'all time',
  'calculated.window.n': 'How many',
  'calculated.time': 'Dated by',
  'calculated.number': 'Number',
  'calculated.combine': 'Combine with…',
  'calculated.keep': 'Keep only this side',
  'calculated.term': 'Term',
  'calculated.term.aggregate': 'Related rows',
  'calculated.term.field': 'A field of its own',
  'calculated.term.number': 'A number',
  'calculated.column': 'Field',
  'calculated.share': 'Use it in other rules',
  'calculated.shared': 'Used in other rules',
  'calculated.changes_all': {
    one: 'A change to it changes the other rule that uses it.',
    other: 'A change to it changes the {n} other rules that use it.',
  },
  'calculated.discard': 'Discard the change',
  'calculated.shared_title': 'Shared facts this rule uses',
  'calculated.edit': 'Edit',
  // Before a shared fact other rules use is changed: {n} is how many other
  // rules use it, {count} how many do, this one included.
  'calculated.shared_warning': {
    one: 'This fact is used by {n} other rule, and the change applies to it too. Continue, or save it as a copy for this rule only?',
    other:
      'This fact is used by {n} other rules, and the change applies to all of them. Continue, or save it as a copy for this rule only?',
  },
  'calculated.shared_warning_all': {
    one: 'This fact is used by {n} other rule, and the change applies to it too. Continue?',
    other: 'This fact is used by {n} other rules, and the change applies to all of them. Continue?',
  },
  // The same, when the host says how many of the {count} rules the change
  // switches off (`SharedFact.switched_off`): {off}.
  'calculated.shared_warning_off': {
    one: 'This fact is used by this rule and {n} other, and the change applies to both; {off} of the {count} will be switched off until tested. Continue, or save it as a copy for this rule only?',
    other:
      'This fact is used by {count} rules, this one included, and the change applies to all of them; {off} of the {count} will be switched off until tested. Continue, or save it as a copy for this rule only?',
  },
  'calculated.shared_warning_all_off': {
    one: 'This fact is used by this rule and {n} other, and the change applies to both; {off} of the {count} will be switched off until tested. Continue?',
    other:
      'This fact is used by {count} rules, this one included, and the change applies to all of them; {off} of the {count} will be switched off until tested. Continue?',
  },
  'calculated.change_all': 'Change it everywhere',
  'calculated.copy': 'Save a copy for this rule only',
  'calculated.cancel': 'Cancel',
  'function.count': 'How many',
  'function.sum': 'The sum of',
  'function.avg': 'The average of',
  'function.min': 'The least',
  'function.max': 'The greatest',
  'function.last': 'The latest',
  'arithmetic.add': 'plus',
  'arithmetic.subtract': 'minus',
  'arithmetic.multiply': 'times',
  'arithmetic.divide': 'divided by',
  'window.h': 'hours',
  'window.d': 'days',
  'window.sw': 'weeks, the same weekday',

  // A rule described in words, drafted by the AI.
  'describe.title': 'Describe it',
  'describe.label': 'What should it do?',
  'describe.placeholder': 'When this happens, and only if that holds, do this.',
  'describe.hint':
    'Say in your own words when it runs, what it looks at and what it does: the AI drafts the steps below, and you check them before saving.',
  'describe.submit': 'Draft the steps',
  'describe.busy': 'Drafting…',
  'describe.cancel': 'Cancel',
  'describe.done': 'The steps below are the draft.',
  'describe.left': plural(
    'One thing is left to you, marked below.',
    '{n} things are left to you, marked below.',
  ),
  'describe.failed': 'The AI could not draft it: {reason}',
  'describe.too_long': 'Say it in {most} characters at most.',
  'describe.stale': 'The draft came after the steps below changed, and did not replace them.',
  'describe.fill_anyway': 'Use the draft',
  'describe.cost': 'AI: {amount}',
  'describe.unresolved': 'To say: {detail}',
  'describe.refused': 'Taken out: {detail}',
  'describe.unlisted.subject': 'Taken out: there is no subject {name}.',
  'describe.unlisted.event': 'Taken out: there is no event {name} of this subject.',
  'describe.unlisted.fact': 'Taken out: there is no fact {name}.',
  'describe.unlisted.audience': 'Taken out: there is no audience {name}.',
  'describe.unlisted.operation': 'Taken out: there is no operation {name} on this subject.',
  'describe.unlisted.document': 'Taken out: there is no document {name}.',
  'describe.unlisted.template': 'Taken out: there is no template {name} of this channel.',
  'describe.unlisted.variable': 'Taken out: the template has no variable {name}.',
  'describe.unlisted.channel': 'Taken out: the channel {name} is not set.',

  // Ask the AI.
  'ask.add': 'Ask the AI',
  'ask.remove': 'Do not ask the AI',
  'ask.question': 'Question',
  'ask.facts': 'Facts it is told',
  'ask.fields': 'What a yes extracts',
  'ask.fields.add': 'Add a field',
  'ask.threshold': 'Least confidence',
  'tell.none': 'None yet.',
  'tell.add': 'Add a fact',
  'tell.no_match': 'No fact matches.',
  'tell.remove': 'Take out {name}',
  'tell.remove.mark': '×',
  'ask.detail': 'Asked only of the rows the conditions above hold of.',
  'ask.none': 'The AI is not asked.',

  // Do this.
  'action.count': plural('This rule has {n} step.', 'This rule has {n} steps.'),
  'action.step': 'Step {index} of {total}',
  'action.add': 'Add an action',
  'action.add_after': 'Add what runs after',
  'action.remove': 'Remove',
  'action.up': 'Move up',
  'action.down': 'Move down',
  'action.notify': 'Notify',
  'action.notify.detail': 'Send an in-app notice to a team or person.',
  'action.send': 'Send a message',
  'action.send.detail': 'Send an email, WhatsApp or chat message.',
  'action.execute': 'Run an operation',
  'action.execute.detail': 'Run an application action on the matching row.',
  'action.execute.create': 'Create a {subject}',
  'action.execute.update': 'Change this {subject}',
  'intent.communicate': 'Tell someone',
  'intent.change': 'Change data',
  'intent.decide': 'Wait and decide',
  'action.document': 'Generate a document',
  'action.document.detail': 'Generate a document to use in the steps that follow.',
  'action.ask': 'Ask the AI',
  'action.ask.detail': 'Ask the AI to analyze or draft text using the row’s facts.',
  'action.follow_up': 'Look again later',
  'action.follow_up.detail': 'Wait, check the condition again, and continue if it still holds.',
  'action.approval': 'Ask for approval',
  'action.approval.detail': 'Pause until someone approves, then run the next steps.',
  'action.audience': 'Who',
  'action.title': 'Title',
  'action.body': 'Text',
  'action.channel': 'Channel',
  'action.to': 'To',
  'action.content.text': 'Written text',
  'action.content.template': 'A template',
  'action.subject': 'Subject',
  'action.template': 'Template',
  'action.language': 'Language',
  'action.operation': 'Operation',
  'action.input': 'Input',
  'action.kind': 'Document',
  'action.question': 'Question',
  'action.facts': 'Facts it is told',
  'action.after': 'After',
  'action.recheck': 'If still',
  'action.recheck.rule': 'The rule’s condition',
  'action.recheck.own': 'A condition of its own',
  'action.message': 'Message',
  'action.expires': 'Expires after',
  'action.then': 'Then',
  'action.then.follow_up': 'If it still holds',
  'action.then.approval': 'Once approved',
  'action.then.document': 'With the document',
  'action.then.ask': 'With the answer',
  'action.none': 'Nothing yet.',
  'channel.email': 'Email',
  'channel.whatsapp': 'WhatsApp',
  'channel.chat': 'Chat',

  // Limits.
  'guards.cooldown': 'Not again for the same row within',
  'guards.max_per_hour': 'At most per hour',
  'guards.max_per_run': 'At most per run',
  'guards.quiet_hours': 'No messages between',
  'guards.quiet_hours.to': 'and',
  'guards.none': 'No limits.',

  // Lengths of time.
  'interval.s': plural('{n} second', '{n} seconds'),
  'interval.m': plural('{n} minute', '{n} minutes'),
  'interval.h': plural('{n} hour', '{n} hours'),
  'interval.d': plural('{n} day', '{n} days'),
  'unit.s': 'seconds',
  'unit.m': 'minutes',
  'unit.h': 'hours',
  'unit.d': 'days',

  // The sentence a rule reads as.
  'sentence.title': 'It reads',
  'sentence.when.every': 'Every {interval}',
  'sentence.when.daily': 'Every day at {times}',
  'sentence.when.event': 'When {events} comes',
  'sentence.when.manual': 'When asked',
  'sentence.subject': 'for each row of {subject}',
  'sentence.where': 'where {conditions}',
  'sentence.enters': 'once each time that becomes true',
  'sentence.clause.eq': '{fact} is {value}',
  'sentence.clause.ne': '{fact} is not {value}',
  'sentence.clause.gt': '{fact} is more than {value}',
  'sentence.clause.ge': '{fact} is at least {value}',
  'sentence.clause.lt': '{fact} is less than {value}',
  'sentence.clause.le': '{fact} is at most {value}',
  'sentence.clause.in': '{fact} is {value}',
  'sentence.clause.not_in': '{fact} is none of {value}',
  'sentence.clause.is_true': '{fact}',
  'sentence.clause.is_false': 'not {fact}',
  'sentence.clause.is_null': '{fact} is empty',
  'sentence.clause.is_not_null': '{fact} is not empty',
  'sentence.clause.contains': '{fact} contains “{value}”',
  'sentence.clause.starts_with': '{fact} starts with “{value}”',
  'sentence.clause.ends_with': '{fact} ends with “{value}”',
  'sentence.clause.older_than': '{fact} is more than {value} ago',
  'sentence.clause.within_last': '{fact} is within the last {value}',
  'sentence.clause.before': '{fact} is before {value}',
  'sentence.clause.after': '{fact} is after {value}',
  'sentence.raw': 'its condition holds',
  'sentence.format.number': '{fact} as a number',
  'sentence.format.money': '{fact} as money',
  'sentence.format.percent': '{fact} as a percentage',
  'sentence.format.date': '{fact} as a date',
  'sentence.format.datetime': '{fact} as a date and time',
  'sentence.calculated': '{fact} ({formula})',
  'sentence.fact': '{fact} is {formula}',
  'sentence.aggregate.count': 'the number of {list}',
  'sentence.aggregate.sum': 'the sum of the {field} of {list}',
  'sentence.aggregate.avg': 'the average {field} of {list}',
  'sentence.aggregate.min': 'the least {field} of {list}',
  'sentence.aggregate.max': 'the greatest {field} of {list}',
  'sentence.aggregate.last': 'the {field} of the latest of {list}',
  'sentence.list.where': '{list} where {conditions}',
  'sentence.last.by': '{aggregate} by {time}',
  'sentence.window.today': '{aggregate} whose {time} is today',
  'sentence.window.h': plural(
    '{aggregate} whose {time} is within the last hour',
    '{aggregate} whose {time} is within the last {n} hours',
  ),
  'sentence.window.d': plural(
    '{aggregate} whose {time} is today or yesterday',
    '{aggregate} whose {time} is today or in the {n} days before',
  ),
  'sentence.window.sw': plural(
    '{aggregate} whose {time} is on this weekday last week',
    '{aggregate} whose {time} is on this weekday in each of the last {n} weeks',
  ),
  'sentence.arithmetic.add': '{left} plus {right}',
  'sentence.arithmetic.subtract': '{left} minus {right}',
  'sentence.arithmetic.multiply': '{left} times {right}',
  'sentence.arithmetic.divide': '{left} divided by {right}',
  'sentence.group': '({formula})',
  'sentence.ask': 'if the AI answers yes, at least {threshold} sure, to “{question}”',
  'sentence.action.notify': 'notify {audience}',
  'sentence.action.send.email': 'email {to}',
  'sentence.action.send.whatsapp': 'send {to} a WhatsApp message',
  'sentence.action.send.chat': 'post in {to}',
  'sentence.action.template': '{action} with the template {template}',
  'sentence.action.execute': 'run {operation}',
  'sentence.action.document': 'generate {document}',
  'sentence.action.ask': 'ask the AI',
  'sentence.action.follow_up': 'after {after}, if it still holds',
  'sentence.action.follow_up.recheck': 'after {after}, if {recheck}',
  'sentence.action.approval': 'ask {audience} for approval',
  'sentence.then.document': '{action}, and {then}',
  'sentence.then.ask': '{action}, and {then}',
  'sentence.then.follow_up': '{action}, {then}',
  'sentence.then.approval': '{action}, and once approved {then}',
  'sentence.action.nothing': 'do nothing',
  'sentence.separator': '; ',
  'sentence.limit.cooldown': 'never more than once in {interval} for one row',
  'sentence.limit.max_per_hour': plural('at most {n} time an hour', 'at most {n} times an hour'),
  'sentence.limit.max_per_run': plural('at most {n} row a run', 'at most {n} rows a run'),
  'sentence.limit.quiet_hours': 'no messages from {from} to {to}',
  'sentence.whole': '{opening}: {actions}.',
  'sentence.limits': '{limits}.',
  'sentence.step': '{text}.',
  'sentence.step.every_row': 'For every row.',
  'sentence.step.no_ask': 'The AI is not asked.',

  // The list of rules.
  'list.rule': 'Rule',
  'list.when': 'When',
  'list.state': 'State',
  'list.activity': 'Activity',
  'list.none': 'No rules yet.',
  'list.ai': 'AI',
  'list.restore': 'Restore',
  'state.active': 'Active',
  'state.inactive': 'Inactive',
  'state.halted': 'Halted',
  'state.archived': 'Archived',

  // Versions.
  'versions.title': 'Versions',
  'versions.version': 'Version {n}',
  'versions.by': 'by {by}',
  'versions.first': 'The first version.',
  'versions.changed': 'Changed: {steps}',
  'versions.same': 'Nothing changed.',
  'versions.renamed': 'Since renamed: {from} is {to}.',

  // The backtest.
  'backtest.title': 'Had it been active',
  'backtest.run': 'Test it against the past',
  'backtest.firings': plural('fired {n} time', 'fired {n} times'),
  'backtest.rows': plural('for {n} row', 'for {n} rows'),
  'backtest.moments': plural('{n} moment evaluated', '{n} moments evaluated'),
  'backtest.none': 'It would have fired for no row.',
  'backtest.asks_ai': 'Each firing is a row the AI would have been asked about: it fires only on a yes.',
  'backtest.now': 'Rows were read as they are now, not as they were then.',
  'backtest.row': 'Row',
  'backtest.times': 'Times',
  'backtest.last': 'Last',
  'backtest.action': plural('{n} time', '{n} times'),
  'backtest.action.at_most': plural('up to {n} time', 'up to {n} times'),

  // A run's log.
  'log.title': 'Run {run}',
  'log.cause.event': 'Event {type} ({id})',
  'log.cause.sweep': 'Sweep of {tick}',
  'log.cause.manual': 'Asked by {by}',
  'log.cause.manual.anonymous': 'Asked',
  'log.evaluated': plural('{n} row evaluated', '{n} rows evaluated'),
  'log.fired': plural('{n} fired', '{n} fired'),
  'log.cost': 'AI: {amount}',
  'log.row': 'Row {key}',
  'log.run': 'The run',
  'log.holds': 'The condition holds.',
  'log.does_not_hold': 'The condition does not hold.',
  'log.error': 'The condition could not be evaluated: {error}',
  'log.asked': 'The AI answered {answer}, {confidence} sure (at least {threshold}).',
  'log.asked.yes': 'yes',
  'log.asked.no': 'no',
  'log.asked_before': 'The AI was asked before in this window.',
  'log.ask_failed': 'The AI could not be asked: {reason}',
  'log.held.cooldown': 'Held back: it fired for this row lately, and may again {until}.',
  'log.held.max_per_hour': 'Held back: it fired its most, {most}, in the last hour.',
  'log.fired.row': 'Fired.',
  'log.entered': 'Another sweep found it first.',
  'log.repeated': 'It fired already in this window.',
  'log.quiet': 'A message waits for the quiet hours to end, until {until}.',
  'log.outcome.done': 'Done.',
  'log.outcome.retrying': 'Failed, attempt {attempt}: {reason}. Again at {at}.',
  'log.outcome.dead': 'Failed for good: {reason}',
  'log.outcome.cancelled.new_version': 'Cancelled: a new version of the rule was saved.',
  'log.outcome.cancelled.deactivated': 'Cancelled: the rule was deactivated.',
  'log.outcome.cancelled.archived': 'Cancelled: the rule was archived.',
  'log.outcome.cancelled.detail': '{cause} It had failed: {detail}',
  'log.outcome.asked': 'Waiting for approval until {until}.',
  'log.outcome.approved': 'Approved by {by}.',
  'log.outcome.rejected': 'Rejected by {by}.',
  'log.outcome.expired': 'Nobody answered in time.',
  'log.outcome.still_holds': 'It still holds.',
  'log.outcome.no_longer_holds': 'It no longer holds.',
  'log.delivery.sent': 'The provider sent it.',
  'log.delivery.failed': 'Not delivered.',
  'log.delivery.failed.reason': 'Not delivered: {reason}',
  'log.delivery.delivered': 'Delivered.',
  'log.delivery.read': 'Read.',
  'log.finished.completed': 'Finished.',
  'log.finished.limit_reached': 'It fired its most for one run; the rest wait for the next.',
  'log.finished.halted': 'Halted.',
  'log.finished.deactivated': 'The rule was deactivated while it ran.',
  'log.finished.archived': 'The rule was archived while it ran.',
  'log.finished.superseded': 'A new version was saved, or a shared fact renamed, while it ran.',
  'log.finished.stopped': 'The engine stopped while it ran.',
  'log.finished.lease_lost': 'Another sweep took the rule.',
  'log.finished.failed': 'It failed: {reason}',
  'log.running': 'Still running.',
  'log.partial': 'Logged since the run began; the run is further back.',
  'log.none': 'Nothing logged.',

  // The facts.
  'facts.title': 'Facts',
  'facts.relations': 'Relations',
  'facts.none': 'No facts.',
  'facts.kind.field': 'Field',
  'facts.kind.calculated': 'Calculated',
  'facts.kind.registered': 'Computed',
  'facts.kind.keyed': 'Custom',
  'facts.many': 'a list',
  'facts.search': 'Search',
  'type.bool': 'yes or no',
  'type.int': 'whole number',
  'type.double': 'number',
  'type.string': 'text',
  'type.timestamp': 'moment',
  'type.none': 'cannot be compared',
  'format.number': 'as a number',
  'format.money': 'as money',
  'format.percent': 'as a percentage',
  'format.date': 'as a date',
  'format.datetime': 'as a date and time',

  // What keeps a draft from being saved.
  'problem.unknown_subject': 'There is no subject {subject}.',
  'problem.unkeyed_subject': '{subject} has no key that names a row.',
  'problem.no_event': 'Pick an event it listens to.',
  'problem.composite_key':
    'An event names one row by one value, and the key of {subject} has several columns.',
  'problem.event_type': '“{type}” is no event type.',
  'problem.pointer': '“{pointer}” is no JSON pointer: it starts with /.',
  'problem.schedule': '“{schedule}” is no schedule.',
  'problem.unknown_fact': 'There is no fact {fact}.',
  'problem.clause_value': 'Give {fact} a value of its type.',
  'problem.empty': 'It is empty.',
  'problem.too_long': 'It is longer than {most} characters.',
  'problem.threshold': 'A confidence is from {least} to {most}.',
  'problem.field_name': '“{name}” is no field name, or one named twice.',
  'problem.placeholder': '{{{name}}} has no value here.',
  'problem.untold_fact': '{{{name}}} is not among the facts the AI is told: add it, or take it out.',
  'problem.unknown_format': '“{format}” is no format: write one of {formats}.',
  'problem.format_type': '{name} cannot be written as {format}.',
  'problem.no_action': 'A rule does something: add an action.',
  'problem.too_deep': 'Actions nest {most} deep at most.',
  'problem.too_many': 'This holds {most} at most.',
  'problem.too_many_actions': 'A rule has {most} actions at most.',
  'problem.variable_name': 'A variable has a name, and no other has it.',
  'problem.interval': '“{value}” is no length of time.',
  'problem.no_follow_up_action': 'A follow-up does something.',
  'problem.no_approved_action': 'An approval approves something.',
  'problem.most': 'A most is 1 or more.',
  'problem.quiet_hours': 'Quiet hours end at another time than they start.',
  'problem.too_many_facts': 'A rule has {most} calculated facts at most.',
  'problem.too_many_terms': 'A calculated fact is {most} terms at most.',
  'problem.fact_name':
    '“{name}” is no name: letters, digits and _, not starting with a digit, and no reserved word such as now, in or null.',
  'problem.fact_name_taken': 'Another fact is named {name} already.',
  'problem.shared_name_taken': 'A shared fact is named {name} already.',
  'problem.unknown_list': 'There is no list {list}.',
  'problem.not_a_list': '{list} is one row, not a list: pick a list.',
  'problem.count_field': 'A count counts rows: it takes no field.',
  'problem.missing_field': 'Pick the field it takes.',
  'problem.unknown_field': 'The rows have no field {field}.',
  'problem.field_type': 'It takes a number, and {field} is not one.',
  'problem.window': '“{window}” is no window of time.',
  'problem.missing_time': 'Pick what dates a row: a window, and the latest, go by it.',
  'problem.time_type': '{field} is no moment or date.',
  'problem.not_a_number': 'Arithmetic takes numbers, and this is not one.',
  'problem.number': 'It is no number.',
}

export const builtinMessages: Messages = { en }

/** The table for a locale: its own, else its language's (`pt-BR` → `pt`). */
function tableFor(messages: Messages, locale: string): MessageTable | undefined {
  return messages[locale] ?? messages[locale.split('-')[0]!]
}

/** The built-in messages with the host's laid over them, key by key. */
export function mergeMessages(over: Messages | undefined): Messages {
  if (!over) return builtinMessages
  const merged: Messages = { ...builtinMessages }
  for (const locale of Object.keys(over)) merged[locale] = { ...builtinMessages[locale], ...over[locale] }
  return merged
}

/** How the package says things in `locale` (normalized first), from the
 * built-in messages with `over`'s laid over them; English stands in for a
 * key the locale lacks. */
export function translator(locale: string, over?: Messages): Translate {
  const messages = mergeMessages(over)
  const tag = normalizeLocale(locale)
  const table = tableFor(messages, tag)
  return (key, params) => {
    const message = table?.[key] ?? messages.en?.[key] ?? key
    const n = params?.n
    const form =
      typeof message === 'string'
        ? message
        : ((typeof n === 'number' ? message[pluralRules(tag).select(n)] : undefined) ?? message.other)
    if (!params) return form
    return form.replace(/\{(\w+)\}/g, (whole, name: string) => {
      const value = params[name]
      return value === undefined ? whole : typeof value === 'number' ? count(value, tag) : value
    })
  }
}
