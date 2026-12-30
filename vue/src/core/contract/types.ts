// Generated from magic_automations by its test `the_packages_types_are_generated_from_these`: UPDATE_CONTRACT=1 rewrites it.

/**
 * A rule, as data: what it is about, what sets it off, the conditions a
 * subject must meet, the limits on how often it acts, and what it does.
 * Stored as JSON, one version per edit.
 *
 * ```
 * use magic_automations::engine::{Action, Definition, Guards, Interval, Schedule, Trigger};
 *
 * let rule = Definition::new("customers", Trigger::sweep("daily 09:00".parse().unwrap()))
 *     .condition("days_overdue > 0")
 *     .guards(Guards::default().cooldown(Interval::days(7)).max_per_run(500))
 *     .action(Action::notify("collections", "{{name}} is overdue", "{{name}} owes {{balance}}."))
 *     .time_zone("America/Mexico_City");
 * let json = serde_json::to_string(&rule).unwrap();
 * assert_eq!(serde_json::from_str::<Definition>(&json).unwrap(), rule);
 * ```
 */
export type Definition = { 
/**
 * The subject the rule is about: a table of the catalogue, with a
 * primary key. Each run is about rows of it.
 */
subject: string, 
/**
 * What sets it off.
 */
trigger: Trigger, 
/**
 * Its own calculated facts: each a fact of the subject, by its name,
 * for this rule alone — its conditions, its question to the AI and
 * its texts name it as any other.
 */
facts?: Array<CalculatedFact>, 
/**
 * The deterministic filter: a CEL condition about a row of the
 * subject ([`Facts::check`](crate::Facts::check)). None holds of
 * every row.
 */
condition?: string | null, 
/**
 * A question to the AI, asked only of the rows the condition holds of.
 */
ask?: AiCondition | null, 
/**
 * How often it may act.
 */
guards: Guards, 
/**
 * What it does for each row it fires for, each action a job of its own.
 */
actions: Array<Action>, 
/**
 * The time zone of its schedule, its quiet hours and the days its
 * facts' windows count: a zone name or an ISO 8601 offset, as
 * [`At::in_time_zone`](crate::At::in_time_zone) takes. UTC by default.
 */
time_zone: string, };

/**
 * What sets a rule off. Any rule also runs when it is asked to
 * (`Engine::run`).
 */
export type Trigger = { "on": "event", 
/**
 * The event types it listens to.
 */
types: Array<string>, 
/**
 * Where the event names the rows it is about.
 */
key: EventKey, } | { "on": "sweep", 
/**
 * When it sweeps.
 */
schedule: Schedule, 
/**
 * Which rows a sweep fires for: those that entered the state since
 * the last one, unless it says every one.
 */
fires?: SweepFires, } | { "on": "manual" };

/**
 * A calculated fact of a rule: a name on the rule's subject, the value of
 * a formula for each of its rows, checked as
 * `Facts::define` checks one. It is the rule's
 * alone: no other rule names it, and the application's facts are
 * unchanged by it.
 *
 * ```
 * use magic_automations::engine::{CalculatedFact, Definition, Trigger};
 * use magic_automations::{Aggregation, Window};
 *
 * // A customer's invoices sent in the last 30 days and not paid.
 * let unpaid = Aggregation::count("invoices_by_customer")
 *     .filter("status == 'sent'")
 *     .within(Window::Days(30))
 *     .by("issued_on");
 * let rule = Definition::new("customers", Trigger::Manual)
 *     .fact(CalculatedFact::new("unpaid", unpaid.into()))
 *     .condition("unpaid >= 3");
 * # let _ = rule;
 * ```
 */
export type CalculatedFact = { 
/**
 * Its name, beside the subject's fields: an ASCII letter or `_`, then
 * letters, digits and `_`, and no word CEL reserves (`in`, `null`…) or
 * `now`; no field, relation or fact of the subject has it.
 */
name: string, 
/**
 * What it is.
 */
formula: Formula, };

/**
 * A calculated fact an owner shares among its rules: a name on a
 * subject, the value of a formula for each of its rows, which any rule of
 * the owner names as it names a field. The application keeps the owner's
 * shared facts and hands them to the engine (`SharedFacts`),
 * which reads each rule with those of its owner: a change to one changes
 * every rule that names it, from its next run.
 *
 * Its name is unique among the owner's shared facts, and no field,
 * relation or fact of its subject has it.
 *
 * ```
 * use magic_automations::engine::SharedFact;
 * use magic_automations::{Aggregation, Window};
 *
 * let spent = Aggregation::sum("orders_by_customer", "total")
 *     .within(Window::Days(30))
 *     .by("placed_at");
 * let fact = SharedFact::new("customers", "spent_30d", spent.into())
 *     .description("What the customer spent in the last 30 days");
 * # let _ = fact;
 * ```
 */
export type SharedFact = { 
/**
 * The subject it is a fact of.
 */
subject: string, 
/**
 * Its name: an ASCII letter or `_`, then letters, digits and `_`, and
 * no word CEL reserves or `now`.
 */
name: string, 
/**
 * What it is.
 */
formula: Formula, 
/**
 * What it means, in words, for a person who picks it.
 */
description?: string | null, 
/**
 * How many of the owner's rules name it, as the application counts
 * them ([`Definition::shared_uses`]): what an editor says before it is
 * changed. The engine reads nothing of it.
 */
rules?: number | null, 
/**
 * How many of the rules [`SharedFact::rules`] counts — every rule of
 * the owner that names it, the one being edited among them — a change
 * to it switches off, as the application decides (one that holds its
 * rules to a test before they run again, say): what an editor says
 * beside the count before it is changed. The engine reads nothing of
 * it, and switches nothing off.
 */
switched_off?: number | null, };

/**
 * What an editor saves: a rule, and the shared facts it creates or
 * changes on the way — a fact made in the rule for every rule of the
 * owner, a private one shared, a shared one edited from inside the rule.
 * `Engine::check_saving` checks it whole;
 * the application stores the shared facts, then the rule.
 */
export type Saving = { 
/**
 * The rule.
 */
definition: Definition, 
/**
 * The shared facts it creates: no shared fact has the name of one.
 */
create?: Array<SharedFact>, 
/**
 * The shared facts it changes, each by its name: what it is from now
 * on, for every rule that names it.
 */
update?: Array<SharedFact>, };

/**
 * A calculated fact's formula, stored as data: aggregations, the row's own
 * fields, numbers, and arithmetic between them — no other language. Built
 * with `+`, `-`, `*` and `/`; a division by zero has no value (null).
 *
 * ```
 * use magic_automations::{Aggregation, Formula, Window};
 *
 * let spent = |window| Aggregation::sum("orders_by_customer", "total").within(window).by("placed_at");
 * let (month, weekday) = (spent(Window::Days(30)), spent(Window::SameWeekday(4)));
 * // This month's spend against the average of the same weekday in the last four weeks.
 * let ratio = Formula::from(month) / (Formula::from(weekday) / 4.0);
 * // What a customer may still spend: two columns of its own row.
 * let left = Formula::field("credit_limit") - Formula::field("balance");
 * # let _ = (ratio, left);
 * ```
 */
export type Formula = { "aggregate": Aggregation } | { "field": string } | { "number": number } | { "add": [Formula, Formula] } | { "subtract": [Formula, Formula] } | { "multiply": [Formula, Formula] } | { "divide": [Formula, Formula] };

/**
 * An aggregation over a related list, stored as data: a `Function` of
 * the rows a list path reaches from its subject (`orders_by_customer`),
 * of a field of theirs, the rows a filter keeps, within a window of their
 * time — the one field that dates a row, which a window and `last` go by
 * (`Aggregation::by`).
 *
 * ```
 * use magic_automations::{Aggregation, Window};
 *
 * // A customer's paid orders in the last 30 days, and what they came to.
 * let paid = Aggregation::count("orders_by_customer")
 *     .filter("status == 'paid'")
 *     .within(Window::Days(30))
 *     .by("placed_at");
 * let spent = Aggregation::sum("orders_by_customer", "total")
 *     .within(Window::Days(30))
 *     .by("placed_at");
 * // The total of the latest one.
 * let latest = Aggregation::last("orders_by_customer", "total").by("placed_at");
 * # let _ = (paid, spent, latest);
 * ```
 */
export type Aggregation = { 
/**
 * What it makes of the rows.
 */
function: AggregateFunction, 
/**
 * The relation path, from the subject, to the rows it aggregates.
 */
list: string, 
/**
 * The fact path, from a row of the list, of what it aggregates; none
 * for a count.
 */
field?: string | null, 
/**
 * A CEL condition about a row of the list, which the rows it keeps
 * hold.
 */
filter?: string | null, 
/**
 * How far back it looks, by the time of a row.
 */
window?: TimeWindow | null, 
/**
 * The fact path, from a row of the list, of the time the window and
 * `last` go by.
 */
time?: string | null, };

/**
 * What an `Aggregation` makes of the rows of its list.
 */
export type AggregateFunction = "count" | "sum" | "avg" | "min" | "max" | "last";

/**
 * How far back an aggregation looks from the moment it is read
 * (`At`), over a time field of the rows it aggregates. Rows
 * after that moment are never in it, so a read of the past sees what was
 * known then.
 *
 * Written `24h`, `30d` and `4sw` (`FromStr`, `Display`),
 * and stored so.
 */
export type TimeWindow = string;

/**
 * Where an event names the rows of the subject it is about: a value of the
 * subject's primary key, which has one column, or a list of them.
 */
export type EventKey = "subject" | { "body": string };

/**
 * When a sweep runs.
 */
export type Schedule = string;

/**
 * Which rows a sweep fires for.
 */
export type SweepFires = "entering" | "every_run";

/**
 * A time of day, to the minute: `09:00`, `21:30`.
 */
export type TimeOfDay = string;

/**
 * A length of time a rule states: a cooldown, a follow-up's wait, an
 * approval's expiry. Written as a whole number and a unit — `90s`, `15m`,
 * `24h`, `7d` — and stored that way; a day is 24 hours.
 */
export type Interval = string;

/**
 * How often a rule may act. None limits it by default.
 */
export type Guards = { 
/**
 * How long after it fired for a row it does not fire for that row
 * again, whatever sets it off.
 */
cooldown?: Interval | null, 
/**
 * How many times it fires in the last hour, at most, for every row.
 */
max_per_hour?: number | null, 
/**
 * How many rows one run fires for, at most: a sweep that finds more
 * stops there, and the rest fire at the next one.
 */
max_per_run?: number | null, 
/**
 * When a message ([`Action::Send`]) waits, rather than goes: it goes
 * once they are over.
 */
quiet_hours?: QuietHours | null, };

/**
 * The hours from `from` to `to` of each day, in the rule's time zone:
 * across midnight when `to` is earlier (`21:00` to `08:00`).
 */
export type QuietHours = { 
/**
 * When they start.
 */
from: TimeOfDay, 
/**
 * When they end.
 */
to: TimeOfDay, };

/**
 * A yes-or-no question to the AI about a row the condition holds of, and
 * the answer's least confidence for the rule to fire.
 */
export type AiCondition = { 
/**
 * The question, in plain words; `{{path}}` puts in it a fact of
 * `facts`, and no other.
 */
question: string, 
/**
 * The facts the AI is told, by path: only these leave the database.
 */
facts: Array<string>, 
/**
 * What the AI extracts when it answers yes (`date`, `amount`): each
 * `{{ai.<name>}}` in the actions.
 */
fields: Array<string>, 
/**
 * The least confidence of a yes that fires: from 0 to 1, or within
 * the range the application allows when the rule is saved
 * ([`Builder::thresholds`](super::Builder::thresholds)).
 */
threshold: number, };

/**
 * What a rule does for a row it fires for. Each is a durable job: retried
 * when it fails for a while, set aside when it fails for good, and never
 * run twice for one firing. Text may hold `{{path}}`, a fact of the row
 * (read when it fired); `{{ai.<field>}}`, what the AI condition
 * extracted; and in what an action runs after, its result.
 */
export type Action = { "do": "notify", 
/**
 * Who: a name the notifier knows (a role, a group, a user).
 */
audience: string, 
/**
 * What it says, as a message written in the rule says it, with a
 * title.
 */
content: NoticeContent, } | { "do": "send", 
/**
 * Email, WhatsApp or chat.
 */
channel: Channel, 
/**
 * The recipient: an address, a phone number in E.164, a chat
 * channel.
 */
to: string, 
/**
 * What it says.
 */
content: Content, } | { "do": "execute", 
/**
 * The operation, by the name the executor knows it.
 */
operation: string, 
/**
 * Its input: every string in it may hold `{{…}}`.
 */
input: unknown, } | { "do": "document", 
/**
 * Which document, by the name the application knows it.
 */
kind: string, 
/**
 * What runs once it is generated.
 */
then: Array<Action>, } | { "do": "ask", 
/**
 * The question; a `{{path}}` in it is one of `facts`.
 */
question: string, 
/**
 * The facts the AI is told, by path.
 */
facts: Array<string>, 
/**
 * What runs with the answer.
 */
then: Array<Action>, } | { "do": "follow_up", 
/**
 * How long it waits.
 */
after: Interval, 
/**
 * The condition checked again; the rule's when none.
 */
recheck?: string | null, 
/**
 * What runs if it holds.
 */
then: Array<Action>, } | { "do": "approval", 
/**
 * Who may approve.
 */
audience: string, 
/**
 * The request's title.
 */
title: string, 
/**
 * What they are asked.
 */
message: string, 
/**
 * How long it waits for an answer.
 */
expires: Interval, 
/**
 * What runs once approved.
 */
then: Array<Action>, };

/**
 * The channel a message goes by.
 */
export type Channel = "email" | "whatsapp" | "chat";

/**
 * What a message says.
 */
export type Content = { "template": { 
/**
 * Its name.
 */
name: string, 
/**
 * Its language, when the provider asks.
 */
language?: string | null, 
/**
 * Each variable it uses and its value.
 */
variables: Array<Variable>, } } | { "text": { 
/**
 * The subject, for an email.
 */
subject?: string | null, 
/**
 * The text.
 */
text: string, 
/**
 * An HTML version of the message, for an email: every `{{…}}` fills
 * as in `text`, with each interpolated value HTML-escaped so row
 * data cannot inject markup.
 */
html?: string | null, } } | { "blocks": { 
/**
 * The subject, for an email.
 */
subject?: string | null, 
/**
 * Its blocks, in order.
 */
body: Array<Block>, } };

/**
 * What a notice says: a message written in the rule, text or blocks, and
 * its subject, which is the notice's title. Never a provider's template.
 */
export type NoticeContent = { "text": { 
/**
 * The notice's title.
 */
subject: string, 
/**
 * The text.
 */
text: string, 
/**
 * An HTML version of it, filled as [`Content::Text`]'s.
 */
html?: string | null, } } | { "blocks": { 
/**
 * The notice's title.
 */
subject: string, 
/**
 * Its blocks, in order.
 */
body: Array<Block>, } };

/**
 * A part of a message written as `Content::Blocks`: every text of it
 * may hold `{{…}}`, filled as any other.
 */
export type Block = { "block": "heading", 
/**
 * Its text.
 */
text: string, } | { "block": "paragraph", 
/**
 * Its text.
 */
text: string, } | { "block": "table", 
/**
 * The rows, in order.
 */
rows: Array<Row>, } | { "block": "button", 
/**
 * What it says.
 */
label: string, 
/**
 * Where it goes: `https://`, `http://` or `mailto:`, once filled.
 */
url: string, };

/**
 * A row of a `Block::Table`.
 */
export type Row = { 
/**
 * What the value is.
 */
label: string, 
/**
 * The value.
 */
value: string, };

/**
 * A template's variable and its value.
 */
export type Variable = { 
/**
 * The variable, as the template names it (`1`, `name`).
 */
name: string, 
/**
 * Its value.
 */
value: string, };

/**
 * A rule's id.
 */
export type RuleId = number;

/**
 * A job's id: one action of one firing.
 */
export type JobId = number;

/**
 * A run's id: one trigger of one rule, and the log of it.
 */
export type RunId = number;

/**
 * A rule as it is now: its current version's definition, and its
 * switches. Serialized for a front end, its moment in RFC 3339.
 */
export type Rule = { 
/**
 * Its id.
 */
id: RuleId, 
/**
 * Whose it is, as the application names them: a tenant, an account.
 * No two live rules of one owner have one name: an archived rule's
 * name is free.
 */
owner: string, 
/**
 * Its name.
 */
name: string, 
/**
 * Its current version, from 1.
 */
version: number, 
/**
 * What the current version says.
 */
definition: Definition, 
/**
 * Whether its triggers run it.
 */
active: boolean, 
/**
 * Whether its kill switch is on: nothing fires and none of its jobs
 * runs until it is off.
 */
halted: boolean, 
/**
 * When it was created.
 */
created_at: string, 
/**
 * When it was archived ([`Engine::archive_in`]); none for a live rule.
 * An archived rule is inactive, and nothing runs it until it is
 * restored and activated again.
 */
archived_at: string | null, 
/**
 * Who archived it, if the application said.
 */
archived_by: string | null, };

/**
 * Which of an owner's rules `Engine::rules` reads.
 */
export type RuleStatus = "live" | "archived";

/**
 * What activating a sweep that fires on entering does with the rows its
 * condition holds of already (`Engine::activate`). It says nothing to a
 * rule of another trigger, nor to a sweep that fires at every run.
 *
 * ```no_run
 * # use magic_automations::engine::{Engine, Error, Existing, RuleId};
 * # async fn activate(engine: &Engine, rule: RuleId, tell_of_them: bool) -> Result<(), Error> {
 * // "12 customers owe already. Tell me of them too?"
 * let already = engine.count_holding(rule).await?;
 * # let _ = already;
 * let existing = if tell_of_them { Existing::Include } else { Existing::Skip };
 * engine.activate(rule, existing).await?;
 * # Ok(())
 * # }
 * ```
 */
export type Existing = "skip" | "include";

/**
 * One version of a rule, as it was saved, with the shared facts renamed
 * in it since (`Version::renamed`). Serialized for a front end, its
 * moment in RFC 3339.
 */
export type Version = { 
/**
 * The rule.
 */
rule: RuleId, 
/**
 * The version, from 1.
 */
version: number, 
/**
 * What it says.
 */
definition: Definition, 
/**
 * Who saved it, if the application said.
 */
created_by: string | null, 
/**
 * When.
 */
created_at: string, 
/**
 * The shared facts renamed in it since it was saved
 * ([`Engine::rename_shared_in`]), in order: what it says names them so.
 */
renamed: Array<Renamed>, };

/**
 * A shared fact renamed in a version of a rule
 * (`Engine::rename_shared_in`): the version keeps its number, its jobs
 * and all that is tied to it, and what it says names the fact anew.
 * Serialized for a front end, its moment in RFC 3339.
 */
export type Renamed = { 
/**
 * The subject the shared fact is of.
 */
subject: string, 
/**
 * Its name before.
 */
from: string, 
/**
 * Its name since.
 */
to: string, 
/**
 * Who renamed it, if the application said.
 */
by: string | null, 
/**
 * When.
 */
at: string, };

/**
 * Why a rule cannot be saved: the part of it, a code a front end words
 * in its language, what is wrong there, in English, and what it names
 * that the application does not have, when that is what is wrong.
 * Serialized for a front end as `{"part": …, "code": …, "reason": …}`,
 * with `"unlisted": {"kind": …, "name": …}` when it names one, which an
 * editor shows beside the part.
 */
export type Invalid = { part: string, code: InvalidCode, reason: string, unlisted?: Unlisted | null, };

/**
 * What is wrong with a part of a rule, as a code that stays the same
 * whatever the reason says: what a front end words in its language
 * (`Invalid::code`).
 */
export type InvalidCode = "unknown_key" | "missing_key" | "unknown_variant" | "two_variants" | "malformed" | "unknown_subject" | "unkeyed_subject" | "no_event" | "event_type" | "composite_key" | "pointer" | "schedule" | "time_zone" | "condition" | "unknown_fact" | "placeholder" | "untold_fact" | "unknown_format" | "format_type" | "empty" | "too_long" | "threshold" | "field_name" | "no_action" | "no_follow_up_action" | "no_approved_action" | "too_deep" | "too_many" | "variable_name" | "interval" | "most" | "quiet_hours" | "operation" | "too_many_facts" | "too_many_terms" | "fact_name" | "fact_name_taken" | "shared_name_taken" | "unknown_shared_fact" | "subject_changed" | "unknown_list" | "not_a_list" | "not_own_list" | "not_a_column" | "key_type" | "value_column_type" | "count_field" | "missing_field" | "unknown_field" | "field_type" | "window" | "missing_time" | "time_type" | "not_a_number" | "number" | "not_a_sweep" | "not_listed" | "no_blocks" | "link";

/**
 * How a `{{path | format}}` of a text writes its fact: what the
 * application's `Formatter` is asked for, in the language, currency and
 * conventions it chooses. A format takes a fact of some types only, and
 * a rule that asks one of another is refused when it is checked
 * (`InvalidCode::FormatType`); one
 * that is none of these, as
 * `InvalidCode::UnknownFormat`.
 */
export type Format = "number" | "money" | "percent" | "date" | "datetime";

/**
 * An approval that waits for an answer (`Engine::waiting_approvals`):
 * what an application lists for whoever answers it. Serialized for a
 * front end, its moment in RFC 3339 and the row's key as the JSON of its
 * values.
 */
export type WaitingApproval = { 
/**
 * Its job: what [`Engine::approve_in`] and [`Engine::reject_in`] answer.
 */
job: JobId, 
/**
 * The rule that asked it.
 */
rule: RuleId, 
/**
 * The rule's name.
 */
rule_name: string, 
/**
 * The version of the rule that asked it.
 */
version: number, 
/**
 * The row it is about, by its primary key.
 */
key: Array<unknown>, 
/**
 * Who answers it, as its notice said.
 */
audience: string, 
/**
 * Its notice's title.
 */
title: string, 
/**
 * Its notice's message.
 */
message: string, 
/**
 * When it expires, unanswered.
 */
expires_at: string, };

/**
 * One entry of the log. Serialized for a front end, its moment in RFC
 * 3339 and the row's key as the JSON of its values; read back from that
 * JSON — what a test of an application's own view of a run builds its
 * entries from — each value of the key as the log stores it (a whole
 * number, a number, a text, a boolean).
 */
export type LogEntry = { 
/**
 * Its id: a run's entries are in the order of their ids.
 */
id: number, 
/**
 * When.
 */
at: string, 
/**
 * The run it belongs to: a job's entries belong to the run that fired it.
 */
run: RunId, 
/**
 * The rule.
 */
rule: RuleId, 
/**
 * The version that ran.
 */
version: number, 
/**
 * The row it is about, by its primary key; none for what is about the
 * whole run.
 */
key: Array<unknown> | null, 
/**
 * What happened.
 */
entry: Entry, };

/**
 * What happened, in a run or to a job of it.
 */
export type Entry = { "kind": "triggered", 
/**
 * What it was.
 */
by: Cause, } | { "kind": "evaluated", 
/**
 * Whether it held.
 */
holds: boolean, 
/**
 * The facts read, by path: those the condition reads and those
 * the actions use.
 */
facts: Record<string, unknown>, 
/**
 * Why it could not be evaluated, when it could not: it did not
 * hold.
 */
error?: string | null, } | { "kind": "not_readable" } | { "kind": "asked", 
/**
 * Whether it held: a yes of at least the threshold.
 */
holds: boolean, 
/**
 * The AI's yes or no.
 */
answer: boolean, 
/**
 * How sure it said it was.
 */
confidence: number, 
/**
 * The least confidence of a yes that fires.
 */
threshold: number, 
/**
 * What it extracted.
 */
fields: { [key in string]: string }, 
/**
 * What it cost.
 */
cost: Cost, } | { "kind": "asked_before", 
/**
 * Whether it held.
 */
holds: boolean, } | { "kind": "ask_failed", 
/**
 * Why.
 */
reason: string, } | { "kind": "held", 
/**
 * Which.
 */
guard: Guard, } | { "kind": "fired", 
/**
 * The firing's window, in its idempotency key.
 */
window: string, 
/**
 * The jobs, one per action.
 */
jobs: Array<JobId>, } | { "kind": "entered" } | { "kind": "repeated", 
/**
 * The window that fired: this one, or the earlier firing's.
 */
window: string, } | { "kind": "quiet", 
/**
 * Its job.
 */
job: JobId, 
/**
 * The action's place in the rule; empty in an entry logged before
 * 0.26, which named the job alone.
 */
step: string, 
/**
 * Its kind (`send`); empty in an entry logged before 0.26.
 */
action: string, 
/**
 * When it goes.
 */
until: string, } | { "kind": "action", 
/**
 * The job.
 */
job: JobId, 
/**
 * The action's place in the rule.
 */
step: string, 
/**
 * Its kind (`send`, `notify`…).
 */
action: string, 
/**
 * What became of it.
 */
outcome: Outcome, } | { "kind": "delivery", 
/**
 * The job.
 */
job: JobId, 
/**
 * The action's place in the rule.
 */
step: string, 
/**
 * How far it got.
 */
status: Delivery, 
/**
 * The provider's id of the message.
 */
message_id: string, 
/**
 * When it got there, as the provider says, where it does: the
 * entry's own moment is when the status was told.
 */
at?: string | null, 
/**
 * Why it failed, in the provider's words, when it did.
 */
reason?: string | null, } | { "kind": "finished", 
/**
 * How many rows its condition was evaluated for.
 */
evaluated: number, 
/**
 * How many rows it names it could not read
 * ([`Entry::NotReadable`]); 0 in a run logged before 0.22.
 */
not_readable: number, 
/**
 * How many fired.
 */
fired: number, 
/**
 * How it ended.
 */
outcome: RunOutcome, };

/**
 * What set a run off.
 */
export type Cause = { "trigger": "event", 
/**
 * Its id.
 */
id: string, 
/**
 * Its type.
 */
type: string, } | { "trigger": "sweep", 
/**
 * The moment.
 */
tick: string, } | { "trigger": "manual", 
/**
 * The request's id: one request runs once.
 */
request: string, 
/**
 * Who asked, if the application said.
 */
by?: string | null, } | { "trigger": "baseline", 
/**
 * The version whose condition the edited one was compared with.
 * None when there was none to compare it with, and every row the
 * condition holds of is recorded: the rule was activated, or an
 * edit gave it another subject or made a sweep of it.
 */
since?: number | null, };

/**
 * A guard that held a row back.
 */
export type Guard = { "name": "cooldown", 
/**
 * When the row may fire again.
 */
until: string, } | { "name": "max_per_hour", 
/**
 * The most.
 */
most: number, };

/**
 * What became of a job.
 */
export type Outcome = { "outcome": "done", 
/**
 * What the application answered, if anything.
 */
result?: unknown, 
/**
 * What the AI cost, for an `ask`.
 */
cost?: Cost | null, } | { "outcome": "retrying", 
/**
 * Which attempt failed, from 1; `0` for a dead job retried by hand
 * ([`Engine::retry`]), whose message's status starts afresh.
 */
attempt: number, 
/**
 * When it runs again.
 */
at: string, 
/**
 * Why it failed.
 */
reason: string, } | { "outcome": "dead", 
/**
 * Why.
 */
reason: string, } | { "outcome": "cancelled", 
/**
 * Why: what a front end words in its language.
 */
cause: CancelCause, 
/**
 * What else there is to say, as the engine words it: the failure
 * a retry cancelled would have run again for.
 */
detail?: string | null, } | { "outcome": "asked", 
/**
 * Until when.
 */
until: string, } | { "outcome": "approved", 
/**
 * By whom, as the application names them.
 */
by: string, } | { "outcome": "rejected", 
/**
 * By whom.
 */
by: string, } | { "outcome": "expired" } | { "outcome": "still_holds" } | { "outcome": "no_longer_holds" } | { "outcome": "not_readable" };

/**
 * How far the message a job sent has got, as its provider tells it
 * (`Engine::record_delivery`). The statuses are in the order a message
 * goes through them, and a job's never goes back: one recorded is replaced
 * only by one after it — a read that arrives before the delivery keeps
 * the message read. A failure comes after the provider took it and before
 * it reached anyone: a message delivered or read that the provider then
 * says failed stays delivered or read, and one that failed and is then
 * delivered is delivered.
 */
export type Delivery = "sent" | "failed" | "delivered" | "read";

/**
 * Why a job was cancelled.
 */
export type CancelCause = "new_version" | "deactivated" | "archived";

/**
 * How a run ended.
 */
export type RunOutcome = { "outcome": "completed" } | { "outcome": "recorded", 
/**
 * How many it recorded: every row the condition held of or, when
 * it was compared with the one before, those that one did not.
 */
rows: number, 
/**
 * Why the condition before the edit could not be read, when it
 * could not: which rows it held of is not known then, and every row
 * is recorded, those that waited for the next sweep among them.
 */
unread?: string | null, } | { "outcome": "limit_reached" } | { "outcome": "halted" } | { "outcome": "deactivated" } | { "outcome": "archived" } | { "outcome": "superseded" } | { "outcome": "stopped" } | { "outcome": "lease_lost" } | { "outcome": "failed", 
/**
 * Why.
 */
reason: string, };

/**
 * What it cost to ask the AI: the tokens, and what they cost, in the
 * currency the implementation bills in. Recorded, never limited.
 */
export type Cost = { 
/**
 * The tokens of the question.
 */
input_tokens: number, 
/**
 * The tokens of the answer.
 */
output_tokens: number, 
/**
 * What they cost.
 */
amount: number, };

/**
 * A rule drafted from a description (`Engine::describe`): never saved,
 * never active. Serialized for a front end.
 */
export type Drafted = { 
/**
 * The draft. Every fact, event, operation and name in it is one the
 * catalogue and the vocabulary have; what is missing is empty.
 */
definition: DraftDefinition, 
/**
 * What the person still has to say, and what was taken out, in the
 * order of the steps.
 */
missing: Array<Missing>, 
/**
 * What asking the AI cost.
 */
cost: Cost, };

/**
 * A rule as the AI drafted it: a `Definition` whose texts and lists may
 * be empty where the person still has something to say (each said in
 * `Drafted::missing`), and whose limits and time zone are absent when
 * the description states none, so that the application tells "not said"
 * from a stated UTC or a stated "no limit". With the `utoipa` feature its
 * schema is `AutomationDraftDefinition`.
 */
export type DraftDefinition = { 
/**
 * The subject the rule is about; empty when the AI named none there
 * is, and then the rest of the draft is empty too.
 */
subject: string, 
/**
 * What sets it off; manual when what the AI wrote was refused.
 */
trigger: Trigger, 
/**
 * Its own calculated facts.
 */
facts?: Array<CalculatedFact>, 
/**
 * The deterministic filter. None holds of every row.
 */
condition?: string | null, 
/**
 * A question to the AI, asked only of the rows the condition holds of.
 */
ask?: AiCondition | null, 
/**
 * How often it may act, as the description states it; none when it
 * states no limit — the application's own, then.
 */
guards?: Guards | null, 
/**
 * What it does for each row it fires for.
 */
actions: Array<Action>, 
/**
 * Its time zone, as the description states it; none when it states
 * none — the application's own, then.
 */
time_zone?: string | null, };

/**
 * Something a draft lacks, at a part of it.
 */
export type Missing = { 
/**
 * Where, as a path into the rule's JSON, as an `Invalid` names it:
 * `trigger.types`, `actions[1].audience`; empty for what the AI wrote
 * that no part of a rule has a place for.
 */
part: string, 
/**
 * Whether the description left it out, or the AI wrote what the rule
 * cannot hold.
 */
kind: MissingKind, 
/**
 * The AI's question to the person, or why what it wrote was taken out,
 * in English.
 */
detail: string, 
/**
 * Why, as the code of what the checks found there, to word in any
 * language: of a part refused, and of a part the checks found empty
 * (`empty`, `no_action`); none of a question the AI asked, nor of a
 * draft left out whole because it could not be made to check.
 */
code?: InvalidCode | null, 
/**
 * What the AI named that the application does not have, when that is
 * why the part was refused: a fact, an event, a template…, and its
 * name.
 */
unlisted?: Unlisted | null, };

/**
 * Why a part of a draft is missing.
 */
export type MissingKind = "unresolved" | "refused";

/**
 * Something a rule names that the application does not have — a fact, a
 * subject, or what a drafted rule names of the vocabulary: what kind of
 * thing, and the name as it was written.
 */
export type Unlisted = { 
/**
 * What kind of thing.
 */
kind: UnlistedKind, 
/**
 * Its name, as it was written: a subject, an event type, a fact's
 * path, an audience, an operation, a document, a template, a
 * template's variable, a channel.
 */
name: string, };

/**
 * The kinds of thing a rule may name that the application does not have:
 * a subject or a fact, of any rule; the rest, of a drafted one, by the
 * vocabulary (`Vocabulary`).
 */
export type UnlistedKind = "subject" | "event" | "fact" | "audience" | "operation" | "document" | "template" | "variable" | "channel";

/**
 * What a rule would have done over a period. Serialized for a front end,
 * each moment in RFC 3339 and each row's key and facts as the JSON of
 * their values.
 */
export type Backtest = { 
/**
 * The rule.
 */
rule: RuleId, 
/**
 * The version tested: the current one.
 */
version: number, 
/**
 * How many moments it was evaluated at: the ticks of a sweep, the
 * events of an event rule.
 */
moments: number, 
/**
 * Every time it would have fired, in order.
 */
firings: Array<Firing>, 
/**
 * Whether the rule asks the AI, which a backtest never does: each
 * firing is a row the AI would have been asked about, and fired only
 * on its yes.
 */
asks_ai: boolean, 
/**
 * Whether the rule's subject was read as it was at each moment
 * ([`History::table_at`](super::History::table_at)); otherwise as it
 * is now, aggregations alone by their time. A related subject the
 * history has no past of is read as it is now either way. Of a sweep
 * that fires on entering read as it is now, the firings hold the rows
 * its condition held of before the period, which an activation at its
 * start would have recorded without firing.
 */
as_of: boolean, };

/**
 * A row a rule would have fired for.
 */
export type Firing = { 
/**
 * When.
 */
at: string, 
/**
 * The row, by its primary key.
 */
key: Array<unknown>, 
/**
 * The facts the rule read of it then.
 */
facts: Record<string, unknown>, };

/**
 * What `Facts::listing` answers: every subject of the catalogue, in the
 * catalogue's order.
 */
export type Listing = { 
/**
 * The subjects.
 */
subjects: Array<ListedSubject>, 
/**
 * The confidences an AI condition's threshold may be: what the
 * engine takes as `ask.threshold` when a rule is saved, the
 * application's, and what an editor offers. From 0 to 1 in what
 * `Facts::listing` answers; the engine's in what `Engine::listing`
 * does.
 */
thresholds: Thresholds, };

/**
 * The confidences an AI condition's threshold may be, from `least` to
 * `most`, both included: from 0 to 1 unless the application narrows them
 * (`Builder::thresholds`).
 */
export type Thresholds = { 
/**
 * The least, from 0.
 */
least: number, 
/**
 * The most, to 1.
 */
most: number, };

/**
 * A subject, as a front end lists it.
 */
export type ListedSubject = { 
/**
 * Its name: what a rule's `subject` says.
 */
name: string, 
/**
 * Its table's comment, if any.
 */
description: string | null, 
/**
 * Its primary key's columns, in the key's order: what names one of
 * its rows. None when it has none the role can read all of, and no
 * rule can be about it; an event rule's subject has a key of one
 * column, which an event names.
 */
key: Array<string> | null, 
/**
 * Its fields, in the table's order, then the facts defined on it, by
 * name.
 */
facts: Array<ListedFact>, 
/**
 * Its relations, by name.
 */
relations: Array<ListedRelation>, };

/**
 * A fact of a subject: a field, or one defined on it.
 */
export type ListedFact = { 
/**
 * Its name, the last segment of a path that reaches it.
 */
name: string, 
/**
 * What it is.
 */
kind: FactKind, 
/**
 * The CEL type of its values; none for a field no condition can use
 * (JSON, an array, another type).
 */
value_type: ValueType | null, 
/**
 * A field's type, as the catalogue reads it, and a keyed value's as
 * it is declared (a list's an enum); none for another defined fact.
 */
field_type: FieldKind | null, 
/**
 * An enum field's values, in the type's order, and a keyed list's
 * options; empty for any other.
 */
values: Array<string>, 
/**
 * What a person calls each of [`values`](Self::values), in their
 * order: a keyed choice's labels ([`KeyedType::Choice`](crate::KeyedType::Choice));
 * empty for any other, whose values are their own names, and left
 * out of the JSON.
 */
labels?: Array<string>, 
/**
 * Whether it may be null: a field's column, a keyed value as
 * declared, or any other defined fact.
 */
nullable: boolean, 
/**
 * The column's comment, or a keyed value's description, if any.
 */
description: string | null, };

/**
 * What a fact is.
 */
export type FactKind = "field" | "calculated" | "registered" | "keyed";

/**
 * A field's type, as the catalogue reads it (`FieldType`,
 * without an enum's values or another type's name).
 */
export type FieldKind = "text" | "integer" | "decimal" | "boolean" | "timestamp" | "date" | "uuid" | "json" | "enum" | "other";

/**
 * A relation of a subject, as a path walks it.
 */
export type ListedRelation = { 
/**
 * Its name: a segment of a path.
 */
name: string, 
/**
 * The subject it leads to.
 */
target: string, 
/**
 * The subject's columns it joins on, in the key's order: of a
 * relation to one row, its foreign key's, which name that row rather
 * than say anything of the subject's own; of a list, the subject's
 * key, which the list's rows name.
 */
columns: Array<string>, 
/**
 * Whether it leads to many rows: a list, which only an aggregation
 * reads, and no condition walks.
 */
many: boolean, 
/**
 * The constraint's comment, if any.
 */
description: string | null, };

/**
 * What a fact is, in a condition: the CEL type its values have.
 *
 * A field's comes from its `FieldType`: text, an enum and a uuid are
 * strings, an integer is an `int`, a decimal a `double`, a timestamp and a
 * date (at midnight UTC) a `timestamp`. A JSON field and one of another
 * type are no fact a condition can use.
 */
export type ValueType = "bool" | "int" | "double" | "string" | "timestamp";
