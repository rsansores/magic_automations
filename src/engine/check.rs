//! A rule checked before it is saved, so that a saved rule is one that
//! runs: its subject, trigger, conditions, guards, and every `{{…}}`.

use super::template::{self, is_context};
use super::{Action, ActionExecutor, Content, Definition, EventKey, Guards, Interval, Trigger};
use crate::catalog::is_name;
use crate::Facts;
use std::borrow::Cow;
use std::fmt;

/// The most actions a rule has, those that run after another included.
pub(crate) const MOST_ACTIONS: usize = 64;

/// The most actions deep a rule nests what runs after another.
pub(crate) const DEEPEST: usize = 4;

/// The longest text a rule holds, in characters.
pub(crate) const LONGEST_TEXT: usize = 10_000;

/// The most calculated facts a rule has of its own.
pub(crate) const MOST_FACTS: usize = 16;

/// The most aggregations and numbers one calculated fact's formula has.
pub(crate) const MOST_TERMS: usize = 16;

/// Why a rule cannot be saved: the part of it, and what is wrong there.
/// Serialized for a front end as `{"part": …, "reason": …}`, which an
/// editor shows beside the part.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Invalid {
    part: String,
    reason: String,
}

impl Invalid {
    pub(crate) fn new(part: impl Into<String>, reason: impl Into<String>) -> Self {
        Invalid {
            part: part.into(),
            reason: reason.into(),
        }
    }

    /// Where, as a path into the rule's JSON: `condition`,
    /// `actions[0].then[1].to`.
    pub fn part(&self) -> &str {
        &self.part
    }

    /// What is wrong.
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.part, self.reason)
    }
}

/// What a rule reads of a row: the facts its text and its questions use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Reads {
    pub(crate) paths: Vec<String>,
}

impl Reads {
    fn add(&mut self, path: &str) {
        if !self.paths.iter().any(|p| p == path) {
            self.paths.push(path.to_owned());
        }
    }
}

/// What a text may use besides the facts, where it is.
#[derive(Debug, Clone, Default)]
struct Scope {
    ai_fields: Vec<String>,
    answer: bool,
    document: bool,
}

impl Scope {
    fn allows(&self, name: &str) -> bool {
        match name.split_once('.') {
            Some(("ai", "answer")) => self.answer,
            Some(("ai", field)) => self.ai_fields.iter().any(|f| f == field),
            Some(("document", "name" | "url")) => self.document,
            _ => false,
        }
    }
}

/// Checks `definition` against `facts` (and the operations `executor`
/// knows, if any), and says what it reads, and the facts it is read
/// against: `facts` and the rule's own calculated facts.
pub(crate) fn check<'a>(
    definition: &Definition,
    facts: &'a Facts,
    executor: Option<&dyn ActionExecutor>,
) -> Result<(Reads, Cow<'a, Facts>), Invalid> {
    let (reads, facts, mut problems) = examine(definition, facts, executor);
    if problems.is_empty() {
        Ok((reads, facts))
    } else {
        Err(problems.remove(0))
    }
}

/// Everything wrong with `definition`, in the order [`check`] meets it —
/// a part may have more than one — and what it reads. A subject that
/// is not there is the only problem said, as nothing else can be checked.
pub(crate) fn problems(
    definition: &Definition,
    facts: &Facts,
    executor: Option<&dyn ActionExecutor>,
) -> (Reads, Vec<Invalid>) {
    let (reads, _, problems) = examine(definition, facts, executor);
    (reads, problems)
}

/// `facts` with the calculated facts of `definition` defined on its
/// subject, each that checks; and what is wrong with the others.
fn own_facts<'a>(definition: &Definition, facts: &'a Facts) -> (Cow<'a, Facts>, Vec<Invalid>) {
    if definition.facts.is_empty() {
        return (Cow::Borrowed(facts), Vec::new());
    }
    let mut own = facts.clone();
    let mut problems = Vec::new();
    if definition.facts.len() > MOST_FACTS {
        problems.push(Invalid::new(
            "facts",
            format!("a rule has {MOST_FACTS} calculated facts at most"),
        ));
    }
    for (i, fact) in definition.facts.iter().enumerate().take(MOST_FACTS) {
        let part = format!("facts[{i}]");
        if fact.formula.terms() > MOST_TERMS {
            problems.push(Invalid::new(
                format!("{part}.formula"),
                format!("a formula has {MOST_TERMS} aggregations and numbers at most"),
            ));
            continue;
        }
        let long = fact.formula.aggregations().into_iter().any(|a| {
            [Some(a.list()), a.field(), a.condition(), a.time()]
                .into_iter()
                .flatten()
                .any(|t| t.chars().count() > LONGEST_TEXT)
        });
        if long {
            problems.push(Invalid::new(
                format!("{part}.formula"),
                format!("it holds a text longer than {LONGEST_TEXT} characters"),
            ));
            continue;
        }
        if let Err(placed) = own.define_at(&definition.subject, &fact.name, fact.formula.clone()) {
            let (at, error) = *placed;
            problems.push(Invalid::new(format!("{part}{at}"), error.to_string()));
        }
    }
    (Cow::Owned(own), problems)
}

fn examine<'a>(
    definition: &Definition,
    facts: &'a Facts,
    executor: Option<&dyn ActionExecutor>,
) -> (Reads, Cow<'a, Facts>, Vec<Invalid>) {
    let subject = match facts.catalog().subject(&definition.subject) {
        Some(subject) => subject,
        None => {
            let unknown = format!("no subject is named `{}`", definition.subject);
            return (
                Reads::default(),
                Cow::Borrowed(facts),
                vec![Invalid::new("subject", unknown)],
            );
        }
    };
    let Some(key) = subject.primary_key() else {
        let unkeyed = format!(
            "`{}` has no primary key the role can read",
            definition.subject
        );
        return (
            Reads::default(),
            Cow::Borrowed(facts),
            vec![Invalid::new("subject", unkeyed)],
        );
    };
    let key = key.len();
    let (own, mut found) = own_facts(definition, facts);
    let mut checker = Checker {
        facts: &own,
        definition,
        executor,
        count: 0,
        reads: Reads::default(),
        problems: Vec::new(),
    };
    checker.report(
        crate::query::time_zone(&definition.time_zone)
            .map(drop)
            .map_err(|e| Invalid::new("time_zone", e.to_string())),
    );
    checker.report(trigger(&definition.trigger, key));
    checker.problems.append(&mut found);
    if let Some(condition) = &definition.condition {
        checker.report(
            checker
                .facts
                .check(&definition.subject, condition)
                .map(drop)
                .map_err(|e| Invalid::new("condition", e.to_string())),
        );
    }
    checker.report(guards(&definition.guards));

    let mut scope = Scope::default();
    if let Some(ask) = &definition.ask {
        checker.report(text("ask.question", &ask.question));
        if !(0.0..=1.0).contains(&ask.threshold) {
            checker.report(Err(Invalid::new(
                "ask.threshold",
                "a confidence is from 0 to 1",
            )));
        }
        for (i, path) in ask.facts.iter().enumerate() {
            let fact = checker.fact(&format!("ask.facts[{i}]"), path);
            checker.report(fact);
        }
        for (i, name) in ask.fields.iter().enumerate() {
            if !is_name(name) || ask.fields[..i].contains(name) {
                checker.report(Err(Invalid::new(
                    format!("ask.fields[{i}]"),
                    format!("`{name}` is no field name, or one named twice"),
                )));
            }
        }
        let uses = checker.uses(
            "ask.question",
            &ask.question,
            &Scope::default(),
            Some(&ask.facts),
        );
        checker.report(uses);
        scope.ai_fields.clone_from(&ask.fields);
    }

    if definition.actions.is_empty() {
        checker.report(Err(Invalid::new(
            "actions",
            "a rule does something: it has an action",
        )));
    }
    checker.actions("actions", &definition.actions, &scope, 1);
    let (reads, problems) = (checker.reads, checker.problems);
    (reads, own, problems)
}

fn trigger(trigger: &Trigger, key_columns: usize) -> Result<(), Invalid> {
    match trigger {
        Trigger::Event { types, key } => {
            if types.is_empty() {
                return Err(Invalid::new(
                    "trigger.types",
                    "an event rule listens to a type",
                ));
            }
            for (i, ty) in types.iter().enumerate() {
                if ty.is_empty() || ty.len() > 255 || !ty.chars().all(|c| matches!(c, '!'..='~')) {
                    return Err(Invalid::new(
                        format!("trigger.types[{i}]"),
                        "an event type is printable ASCII, without spaces, of 255 bytes at most",
                    ));
                }
            }
            if key_columns != 1 {
                return Err(Invalid::new(
                    "trigger.key",
                    "an event names rows by one value, and the subject's primary key has \
                     several columns",
                ));
            }
            if let EventKey::Body(pointer) = key {
                if !pointer.is_empty() && !pointer.starts_with('/') {
                    return Err(Invalid::new(
                        "trigger.key.body",
                        "a JSON pointer is empty or starts with `/`",
                    ));
                }
            }
        }
        Trigger::Sweep { schedule } => {
            if !schedule.is_valid() {
                return Err(Invalid::new(
                    "trigger.schedule",
                    format!("`{schedule}` is no schedule"),
                ));
            }
        }
        Trigger::Manual => {}
    }
    Ok(())
}

fn guards(guards: &Guards) -> Result<(), Invalid> {
    if guards.cooldown.is_some_and(|c| !c.is_valid()) {
        return Err(Invalid::new(
            "guards.cooldown",
            "an interval is from 1 second to 10 years",
        ));
    }
    for (part, most) in [
        ("guards.max_per_hour", guards.max_per_hour),
        ("guards.max_per_run", guards.max_per_run),
    ] {
        if most == Some(0) {
            return Err(Invalid::new(
                part,
                "a most is 1 or more: a rule that never fires is inactive",
            ));
        }
    }
    if guards.quiet_hours.is_some_and(|q| !q.is_valid()) {
        return Err(Invalid::new(
            "guards.quiet_hours",
            "quiet hours end at another time than they start",
        ));
    }
    Ok(())
}

fn interval(part: &str, interval: Interval) -> Result<(), Invalid> {
    if interval.is_valid() {
        Ok(())
    } else {
        Err(Invalid::new(
            part,
            "an interval is from 1 second to 10 years",
        ))
    }
}

fn text(part: &str, text: &str) -> Result<(), Invalid> {
    if text.trim().is_empty() {
        return Err(Invalid::new(part, "it is empty"));
    }
    if text.chars().count() > LONGEST_TEXT {
        return Err(Invalid::new(
            part,
            format!("it is longer than {LONGEST_TEXT} characters"),
        ));
    }
    Ok(())
}

/// What checks a rule's actions, and gathers what they read.
struct Checker<'a> {
    facts: &'a Facts,
    definition: &'a Definition,
    executor: Option<&'a dyn ActionExecutor>,
    count: usize,
    reads: Reads,
    problems: Vec<Invalid>,
}

impl Checker<'_> {
    /// Keeps what `checked` found wrong, if anything.
    fn report(&mut self, checked: Result<(), Invalid>) {
        if let Err(problem) = checked {
            self.problems.push(problem);
        }
    }

    /// Checks `path` as a fact of the rule's subject, and reads it.
    fn fact(&mut self, part: &str, path: &str) -> Result<(), Invalid> {
        self.facts
            .query(&self.definition.subject)
            .map_err(|e| Invalid::new(part, e.to_string()))?
            .select(path)
            .map_err(|e| Invalid::new(part, format!("`{path}`: {e}")))?;
        self.reads.add(path);
        Ok(())
    }

    /// Checks every `{{…}}` of `text`: a fact, or what `scope` has. In a
    /// question to the AI (`told`), a fact is one of those it is told: no
    /// other leaves the database.
    fn uses(
        &mut self,
        part: &str,
        text: &str,
        scope: &Scope,
        told: Option<&[String]>,
    ) -> Result<(), Invalid> {
        for name in template::names(text) {
            if is_context(&name) {
                if !scope.allows(&name) {
                    return Err(Invalid::new(
                        part,
                        format!(
                            "`{name}` has no value here: the AI condition's fields are \
                             `ai.<field>`, an `ask`'s answer `ai.answer` and a document \
                             `document.name` and `document.url`, in what runs after them"
                        ),
                    ));
                }
            } else {
                self.fact(part, &name)?;
                if told.is_some_and(|told| !told.contains(&name)) {
                    return Err(Invalid::new(
                        part,
                        format!(
                            "`{name}` is quoted, and is not among the facts the AI is told: \
                             list it, or take it out of the question"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    fn actions(&mut self, part: &str, actions: &[Action], scope: &Scope, depth: usize) {
        if depth > DEEPEST && !actions.is_empty() {
            self.report(Err(Invalid::new(
                part,
                format!("actions nest {DEEPEST} deep at most"),
            )));
            return;
        }
        for (i, action) in actions.iter().enumerate() {
            let part = format!("{part}[{i}]");
            self.count += 1;
            if self.count > MOST_ACTIONS {
                self.report(Err(Invalid::new(
                    part,
                    format!("a rule has {MOST_ACTIONS} actions at most"),
                )));
                return;
            }
            let told = match action {
                Action::Ask { facts, .. } => Some(facts.as_slice()),
                _ => None,
            };
            for (field, value) in template::texts(action) {
                let at = format!("{part}.{field}");
                if self.problems.iter().any(|p| p.part == at) {
                    continue;
                }
                let checked = if field == "input" {
                    Ok(())
                } else {
                    text(&at, &value)
                }
                .and_then(|()| self.uses(&at, &value, scope, told));
                self.report(checked);
            }
            let inner = self.action(&part, action, scope);
            self.actions(&format!("{part}.then"), action.then(), &inner, depth + 1);
        }
    }

    /// Checks what is particular to `action`, and says what what runs after
    /// it may use.
    fn action(&mut self, part: &str, action: &Action, scope: &Scope) -> Scope {
        let mut inner = scope.clone();
        match action {
            Action::Send {
                content:
                    Content::Template {
                        name, variables, ..
                    },
                ..
            } => {
                self.report(text(&format!("{part}.content.name"), name));
                for (j, v) in variables.iter().enumerate() {
                    if v.name.trim().is_empty() || variables[..j].iter().any(|w| w.name == v.name) {
                        self.report(Err(Invalid::new(
                            format!("{part}.content.variables[{j}]"),
                            "a variable has a name, and no other has it",
                        )));
                    }
                }
            }
            Action::Execute { operation, input } => {
                let at = format!("{part}.operation");
                let checked = text(&at, operation).and_then(|()| match self.executor {
                    Some(executor) => executor
                        .check(operation, input)
                        .map_err(|why| Invalid::new(&at, why)),
                    None => Ok(()),
                });
                self.report(checked);
            }
            Action::Document { kind, .. } => {
                self.report(text(&format!("{part}.kind"), kind));
                inner.document = true;
            }
            Action::Ask { facts: told, .. } => {
                for (j, path) in told.iter().enumerate() {
                    let fact = self.fact(&format!("{part}.facts[{j}]"), path);
                    self.report(fact);
                }
                inner.answer = true;
            }
            Action::FollowUp {
                after,
                recheck,
                then,
            } => {
                self.report(interval(&format!("{part}.after"), *after));
                if let Some(recheck) = recheck {
                    self.report(
                        self.facts
                            .check(&self.definition.subject, recheck)
                            .map(drop)
                            .map_err(|e| Invalid::new(format!("{part}.recheck"), e.to_string())),
                    );
                }
                if then.is_empty() {
                    self.report(Err(Invalid::new(
                        format!("{part}.then"),
                        "a follow-up does something",
                    )));
                }
            }
            Action::Approval { expires, then, .. } => {
                self.report(interval(&format!("{part}.expires"), *expires));
                if then.is_empty() {
                    self.report(Err(Invalid::new(
                        format!("{part}.then"),
                        "an approval approves something",
                    )));
                }
            }
            Action::Send { .. } | Action::Notify { .. } => {}
        }
        inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::tests::sample;
    use crate::engine::{AiCondition, Channel, Interval, Variable};
    use serde_json::json;

    fn facts() -> Facts {
        Facts::new(sample())
    }

    fn notify(text: &str) -> Action {
        Action::Notify {
            audience: "sales".into(),
            title: text.into(),
            body: "-".into(),
        }
    }

    fn rule() -> Definition {
        Definition::new(
            "orders",
            Trigger::Event {
                types: vec!["order.placed.v1".into()],
                key: EventKey::Body("/id".into()),
            },
        )
        .condition("total > 100.0")
    }

    fn part(definition: &Definition) -> String {
        check(definition, &facts(), None)
            .map(|(reads, _)| reads)
            .unwrap_err()
            .part()
            .to_owned()
    }

    #[test]
    fn a_rule_reads_the_facts_its_text_and_questions_use() {
        let definition = rule()
            .ask(
                AiCondition::new(
                    "Is {{customer.name}} new?",
                    ["customer.vip", "customer.name"],
                    0.7,
                )
                .extract(["why"]),
            )
            .action(notify(
                "{{status}} order of {{customer.name}}, because {{ai.why}}",
            ));
        let (reads, _) = check(&definition, &facts(), None).unwrap();
        assert_eq!(reads.paths, ["customer.vip", "customer.name", "status"]);
    }

    #[test]
    fn what_an_action_says_is_used_only_after_it() {
        let document = rule().action(Action::Document {
            kind: "invoice".into(),
            then: vec![Action::Ask {
                question: "Summarise {{document.name}}".into(),
                facts: vec![],
                then: vec![notify("{{ai.answer}} {{document.url}}")],
            }],
        });
        assert!(check(&document, &facts(), None).is_ok());
        assert_eq!(
            part(&rule().action(notify("{{document.url}}"))),
            "actions[0].title"
        );
        assert_eq!(
            part(&rule().action(notify("{{ai.answer}}"))),
            "actions[0].title"
        );
        assert_eq!(
            part(&rule().action(notify("{{ai.why}}"))),
            "actions[0].title"
        );
    }

    #[test]
    fn a_rule_is_refused_naming_its_part() {
        assert_eq!(part(&rule()), "actions");
        let valid = rule().action(notify("hi"));
        let mut unknown = valid.clone();
        unknown.subject = "planets".into();
        assert_eq!(part(&unknown), "subject");
        assert_eq!(
            part(&valid.clone().condition("colour == 'red'")),
            "condition"
        );
        assert_eq!(part(&valid.clone().time_zone("UTC+6")), "time_zone");
        assert_eq!(
            part(&valid.clone().guards(Guards::default().max_per_run(0))),
            "guards.max_per_run"
        );
        assert_eq!(
            part(
                &valid
                    .clone()
                    .guards(Guards::default().cooldown(Interval::days(0)))
            ),
            "guards.cooldown"
        );
        let unsure = valid
            .clone()
            .ask(AiCondition::new("Sure?", Vec::<String>::new(), 1.5));
        assert_eq!(part(&unsure), "ask.threshold");
        let mut untyped = valid.clone();
        untyped.trigger = Trigger::Event {
            types: vec!["order placed".into()],
            key: EventKey::Subject,
        };
        assert_eq!(part(&untyped), "trigger.types[0]");
        let mut pointer = valid.clone();
        pointer.trigger = Trigger::Event {
            types: vec!["order.placed.v1".into()],
            key: EventKey::Body("id".into()),
        };
        assert_eq!(part(&pointer), "trigger.key.body");
        let twice = valid.clone().action(Action::Send {
            channel: Channel::WhatsApp,
            to: "{{customer.name}}".into(),
            content: Content::Template {
                name: "hello".into(),
                language: None,
                variables: vec![Variable::new("1", "a"), Variable::new("1", "b")],
            },
        });
        assert_eq!(part(&twice), "actions[1].content.variables[1]");
        let empty = valid.clone().action(Action::FollowUp {
            after: Interval::days(1),
            recheck: Some("status == 'paid'".into()),
            then: vec![],
        });
        assert_eq!(part(&empty), "actions[1].then");
        let recheck = valid.clone().action(Action::FollowUp {
            after: Interval::days(1),
            recheck: Some("status == 'lost'".into()),
            then: vec![notify("x")],
        });
        assert_eq!(part(&recheck), "actions[1].recheck");
        let mut deep = notify("deep");
        for _ in 0..DEEPEST {
            deep = Action::Ask {
                question: "?".into(),
                facts: vec![],
                then: vec![deep],
            };
        }
        assert_eq!(
            part(&rule().action(deep)),
            "actions[0].then[0].then[0].then[0].then"
        );
    }

    #[test]
    fn an_operation_the_executor_does_not_know_is_refused() {
        struct Known;
        #[async_trait::async_trait]
        impl ActionExecutor for Known {
            async fn execute(
                &self,
                _: &super::super::Execution,
            ) -> Result<serde_json::Value, super::super::Failure> {
                Ok(json!(null))
            }
            fn check(&self, operation: &str, _: &serde_json::Value) -> Result<(), String> {
                (operation == "ship")
                    .then_some(())
                    .ok_or_else(|| "unknown".to_owned())
            }
        }
        let write = |operation: &str| {
            rule().action(Action::Execute {
                operation: operation.into(),
                input: json!({"order": "{{id}}", "note": ["{{customer.name}}"]}),
            })
        };
        let (reads, _) = check(&write("ship"), &facts(), Some(&Known)).unwrap();
        assert_eq!(reads.paths, ["customer.name", "id"]);
        let refused = check(&write("sink"), &facts(), Some(&Known)).unwrap_err();
        assert_eq!(
            (refused.part(), refused.reason()),
            ("actions[0].operation", "unknown")
        );
        assert_eq!(
            part(&write("{{status}}").action(notify("{{nothing}}"))),
            "actions[1].title"
        );
    }

    #[test]
    fn a_rules_own_calculated_fact_is_a_fact_of_its_subject_for_it_alone() {
        use crate::engine::CalculatedFact;
        use crate::{Aggregation, Formula, Window};
        let paid = Aggregation::count("orders_by_customer")
            .filter("status == 'paid'")
            .within(Window::Days(30))
            .by("placed_at");
        let spent = Aggregation::sum("orders_by_customer", "total");
        let definition = Definition::new("customers", Trigger::Manual)
            .fact(CalculatedFact::new("paid_30d", paid.clone().into()))
            .fact(CalculatedFact::new(
                "average",
                Formula::from(spent) / Formula::from(paid),
            ))
            .condition("paid_30d >= 3 && average > 100.0")
            .action(notify("{{name}} paid {{paid_30d}} orders"));
        let facts = facts();
        let (reads, own) = check(&definition, &facts, None).unwrap();
        assert_eq!(reads.paths, ["name", "paid_30d"]);
        assert!(own.defined("customers", "paid_30d").is_some());
        assert!(facts.defined("customers", "paid_30d").is_none());

        let wrong = |fact: CalculatedFact| {
            let definition = Definition::new("customers", Trigger::Manual)
                .fact(fact)
                .action(notify("x"));
            let error = check(&definition, &facts, None).unwrap_err();
            (error.part().to_owned(), error.reason().to_owned())
        };
        let count = || Formula::from(Aggregation::count("orders_by_customer"));
        assert_eq!(
            wrong(CalculatedFact::new("name", count())).0,
            "facts[0].name"
        );
        assert_eq!(wrong(CalculatedFact::new("2x", count())).0, "facts[0].name");
        assert_eq!(
            wrong(CalculatedFact::new(
                "x",
                Aggregation::count("purchases").into()
            ))
            .0,
            "facts[0].formula.aggregate.list"
        );
        let (part, reason) = wrong(CalculatedFact::new(
            "x",
            count() / Formula::from(Aggregation::sum("orders_by_customer", "status")),
        ));
        assert_eq!(part, "facts[0].formula.divide[1].aggregate.field");
        assert_eq!(reason, "sum does not take `status`, a string");
        assert_eq!(
            wrong(CalculatedFact::new(
                "x",
                (count()
                    + Formula::from(
                        Aggregation::last("orders_by_customer", "status").by("placed_at")
                    ))
                    * 2.0
            ))
            .0,
            "facts[0].formula.multiply[0].add[1].aggregate"
        );
        assert_eq!(
            wrong(CalculatedFact::new(
                "x",
                Aggregation::count("orders_by_customer")
                    .within(Window::Days(1))
                    .into()
            ))
            .0,
            "facts[0].formula.aggregate.time"
        );
        assert_eq!(
            wrong(CalculatedFact::new(
                "x",
                Aggregation::count("orders_by_customer")
                    .filter("total > 'x'")
                    .into()
            ))
            .0,
            "facts[0].formula.aggregate.filter"
        );
        assert_eq!(
            wrong(CalculatedFact::new("x", count() + f64::INFINITY)).0,
            "facts[0].formula.add[1].number"
        );
        let mut long = count();
        for _ in 0..MOST_TERMS {
            long = long + 1.0;
        }
        assert_eq!(wrong(CalculatedFact::new("x", long)).0, "facts[0].formula");

        let twice = Definition::new("customers", Trigger::Manual)
            .fact(CalculatedFact::new("n", count()))
            .fact(CalculatedFact::new("n", count()))
            .action(notify("x"));
        assert_eq!(
            check(&twice, &facts, None).unwrap_err().part(),
            "facts[1].name"
        );
        let mut many = Definition::new("customers", Trigger::Manual).action(notify("x"));
        for i in 0..=MOST_FACTS {
            many = many.fact(CalculatedFact::new(format!("n{i}"), count()));
        }
        assert_eq!(check(&many, &facts, None).unwrap_err().part(), "facts");
        // A fact that does not check is no fact: the condition naming it is
        // refused too.
        let broken = Definition::new("customers", Trigger::Manual)
            .fact(CalculatedFact::new(
                "x",
                Aggregation::count("purchases").into(),
            ))
            .condition("x > 0")
            .action(notify("x"));
        let parts: Vec<String> = problems(&broken, &facts, None)
            .1
            .iter()
            .map(|p| p.part().to_owned())
            .collect();
        assert_eq!(parts, ["facts[0].formula.aggregate.list", "condition"]);
    }
}
