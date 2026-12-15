//! The calculated and owner's facts a rule names, wherever it names them —
//! its condition, its question to the AI and the facts it is told, every
//! `{{…}}` of its actions, its follow-ups' rechecks — and those names
//! rewritten: what an owner needs to know which rules use a shared fact,
//! and to rename one, and which of its own facts a rule reads.

use super::check;
use super::template::{is_context, split, Bindings};
use super::{Action, Definition, OwnerFact, SharedFact};
use crate::expr;
use crate::facts::Target;
use crate::model::Subject;
use crate::{Facts, Formula};
use serde_json::Value;

impl Definition {
    /// The names of the facts of `shared` — the facts the rule's owner
    /// shares — that the rule names, in the order of `shared`: in its
    /// condition, its question to the AI and the facts it is told, the
    /// `{{…}}` of its actions and its follow-ups' rechecks, a path from its
    /// subject (`spent_30d`) or through its relations
    /// (`customer.spent_30d`). A fact of its own names nothing shared, nor
    /// does a text that does not check against `facts`.
    ///
    /// What an application counts to say how many rules use a shared fact,
    /// which ones, and whether it may be archived.
    ///
    /// ```
    /// use magic_automations::engine::{Action, Definition, SharedFact, Trigger};
    /// use magic_automations::{Aggregation, Facts};
    ///
    /// # fn f(facts: &Facts) {
    /// let shared = [SharedFact::new("customers", "spent", Aggregation::sum("orders_by_customer", "total").into())];
    /// let rule = Definition::new("orders", Trigger::Manual).condition("customer.spent > 1000.0");
    /// assert_eq!(rule.shared_uses(facts, &shared), ["spent"]);
    /// # }
    /// ```
    pub fn shared_uses(&self, facts: &Facts, shared: &[SharedFact]) -> Vec<String> {
        let mut named = Vec::new();
        rewrite(self, facts, shared, |target, subject, name| {
            if is_calculated(target) && !self.owns(subject, name) {
                named.push((subject.to_owned(), name.to_owned()));
            }
            None
        });
        shared
            .iter()
            .filter(|s| {
                named
                    .iter()
                    .any(|(sub, n)| *sub == s.subject && *n == s.name)
            })
            .map(|s| s.name.clone())
            .collect()
    }

    /// The facts of `owned` — the facts the rule's owner declares of its
    /// own ([`OwnerFacts`](super::OwnerFacts)) — that the rule names, in the
    /// order of `owned`, wherever [`Definition::shared_uses`] looks: a path
    /// from its subject (`region`) or through its relations
    /// (`company.region`), the value a method is called on included
    /// (`company.region.startsWith('N')`); and in the field and the filter
    /// of an aggregation, from a row of its list, of a fact of the rule's
    /// own the rule names or of a shared fact the rule names. An owner's fact that one of
    /// `shared` or a fact of the rule's own takes the place of is not named,
    /// nor is a name in a quoted text, nor anything a text that does not
    /// parse names. Of two of `owned` of one subject and name, the first.
    /// `facts` are those the owner's rules are read with,
    /// [`Engine::facts_for`](super::Engine::facts_for)`(owned)`.
    ///
    /// What an application asks to say which of its own values a rule
    /// reads: one the rule's runs cannot read reads as nothing.
    ///
    /// ```
    /// use magic_automations::engine::{Definition, OwnerFact, Trigger};
    /// use magic_automations::{Facts, KeyedValue};
    ///
    /// # fn f(facts: &Facts, value: KeyedValue) {
    /// let owned = [OwnerFact::new("customers", "region", value)];
    /// let rule = Definition::new("orders", Trigger::Manual)
    ///     .condition("customer.region.startsWith('N')");
    /// assert_eq!(rule.owner_uses(facts, &[], &owned), [&owned[0]]);
    /// # }
    /// ```
    pub fn owner_uses<'o>(
        &self,
        facts: &Facts,
        shared: &[SharedFact],
        owned: &'o [OwnerFact],
    ) -> Vec<&'o OwnerFact> {
        let mut named = Vec::new();
        let mut calculated = Vec::new();
        let context = check::context(self, facts, shared);
        rewrite_in(self, &context, |target, subject, name| {
            let at = (subject.to_owned(), name.to_owned());
            match target {
                Target::Keyed(k) if k.owned => named.push(at),
                Target::Calculated(_) => calculated.push(at),
                _ => {}
            }
            None
        });
        let names = |subject: &str, name: &str| {
            calculated
                .iter()
                .any(|(sub, n)| sub == subject && n == name)
        };
        let own = self
            .facts
            .iter()
            .filter(|f| names(&self.subject, &f.name))
            .map(|f| (self.subject.as_str(), &f.formula));
        let shared = shared
            .iter()
            .filter(|s| !self.owns(&s.subject, &s.name) && names(&s.subject, &s.name))
            .map(|s| (s.subject.as_str(), &s.formula));
        for (anchor, formula) in own.chain(shared) {
            owners_in(&context, anchor, formula, &mut named);
        }
        owned
            .iter()
            .enumerate()
            .filter(|(i, o)| {
                !owned[..*i]
                    .iter()
                    .any(|p| p.subject == o.subject && p.name == o.name)
                    && named
                        .iter()
                        .any(|(sub, n)| *sub == o.subject && *n == o.name)
            })
            .map(|(_, o)| o)
            .collect()
    }

    /// The rule with every path that names the shared fact `from` — one
    /// of `shared`, as the owner shares them before it is renamed — naming
    /// it `to`, where [`Definition::shared_uses`] finds it: what
    /// [`Engine::rename_shared_in`](super::Engine::rename_shared_in) makes of
    /// each version of each rule that names a shared fact renamed, in the
    /// transaction that renames the shared fact. A fact of the rule's
    /// own named `from` is not that fact, and what names it is left as it
    /// is. `to` is written as it is: it is checked as the shared fact
    /// renamed is ([`Engine::check_shared`](super::Engine::check_shared)).
    ///
    /// ```
    /// use magic_automations::engine::{Definition, SharedFact, Trigger};
    /// use magic_automations::{Aggregation, Facts};
    ///
    /// # fn f(facts: &Facts) {
    /// let shared = [SharedFact::new("customers", "spent", Aggregation::sum("orders_by_customer", "total").into())];
    /// let rule = Definition::new("orders", Trigger::Manual).condition("customer.spent > 1000.0");
    /// let renamed = rule.rename_shared(facts, &shared, "spent", "spent_ever");
    /// assert_eq!(renamed.condition.as_deref(), Some("customer.spent_ever > 1000.0"));
    /// # }
    /// ```
    #[must_use]
    pub fn rename_shared(
        &self,
        facts: &Facts,
        shared: &[SharedFact],
        from: &str,
        to: &str,
    ) -> Definition {
        let Some(fact) = shared.iter().find(|s| s.name == from) else {
            return self.clone();
        };
        rewrite(self, facts, shared, |target, subject, name| {
            (is_calculated(target)
                && subject == fact.subject
                && name == from
                && !self.owns(subject, name))
            .then(|| to.to_owned())
        })
    }

    /// Whether `name` of `subject` is a fact of the rule's own.
    fn owns(&self, subject: &str, name: &str) -> bool {
        subject == self.subject && self.facts.iter().any(|f| f.name == name)
    }
}

/// The owner's facts — subject and name — that `formula`, a fact of
/// `anchor`, reads: those its aggregations' fields and filters name, from a
/// row of the list. A path that does not resolve names nothing.
fn owners_in(context: &Facts, anchor: &str, formula: &Formula, named: &mut Vec<(String, String)>) {
    for aggregation in formula.aggregations() {
        let Ok(walk) = context.catalog().walk(anchor, aggregation.list()) else {
            continue;
        };
        let field = aggregation
            .field()
            .map(|path| path.split('.').map(str::to_owned).collect::<Vec<_>>());
        let filter = aggregation
            .condition()
            .and_then(expr::paths_written)
            .unwrap_or_default()
            .into_iter()
            .map(|segments| segments.into_iter().map(|(n, _)| n).collect());
        for path in field.into_iter().chain(filter) {
            let names: Vec<&str> = path.iter().map(String::as_str).collect();
            match resolve(context, walk.subject(), &names, true) {
                Some((Target::Keyed(k), subject, last)) if k.owned => {
                    named.push((subject.to_owned(), last.to_owned()));
                }
                _ => {}
            }
        }
    }
}

/// What the path `names`, from `root`, ends on, the subject it is of and
/// its last name; `None` for a path with an empty name or that does not
/// resolve. `fields` as [`Facts::resolve_fact`] takes it.
fn resolve<'c, 'n>(
    context: &'c Facts,
    root: &Subject,
    names: &[&'n str],
    fields: bool,
) -> Option<(Target<'c>, &'c str, &'n str)> {
    if names.iter().any(|n| n.is_empty()) {
        return None;
    }
    let resolved = context.resolve_fact(root, names, fields).ok()?;
    Some((resolved.target, resolved.subject.name(), names.last()?))
}

/// Whether a path ends on a calculated fact.
pub(crate) fn is_calculated(target: Target<'_>) -> bool {
    matches!(target, Target::Calculated(_))
}

/// `definition` with each path that names a fact — a field, a keyed value,
/// a calculated or a registered fact — named anew where `rename` says,
/// given what the path ends on, the subject it is of and its name.
pub(crate) fn rewrite(
    definition: &Definition,
    facts: &Facts,
    shared: &[SharedFact],
    rename: impl FnMut(Target<'_>, &str, &str) -> Option<String>,
) -> Definition {
    rewrite_in(
        definition,
        &check::context(definition, facts, shared),
        rename,
    )
}

/// [`rewrite`] in `context`, the facts `definition` is checked against.
fn rewrite_in(
    definition: &Definition,
    context: &Facts,
    rename: impl FnMut(Target<'_>, &str, &str) -> Option<String>,
) -> Definition {
    let Some(root) = context.catalog().subject(&definition.subject) else {
        return definition.clone();
    };
    let mut rewriter = Rewriter {
        context,
        root,
        rename,
    };
    let mut json = serde_json::to_value(definition).expect("a rule serializes");
    if let Value::Object(parts) = &mut json {
        for (key, value) in parts.iter_mut() {
            match key.as_str() {
                // A formula names no defined fact; the keyed values it
                // reads, `Definition::owner_uses` reads off the formula.
                "facts" | "subject" | "trigger" | "guards" | "time_zone" => {}
                "condition" => rewriter.condition(value),
                _ => rewriter.walk(value),
            }
        }
    }
    serde_json::from_value(json).expect("a rule rewritten reads")
}

/// The jobs of a version whose definition is `definition` — each its id,
/// its action and the facts it is filled with — with every path that names
/// the shared fact `from`, one of `shared`, naming it `to`, as
/// [`Definition::rename_shared`] renames the version: what a rename of a
/// shared fact does to the jobs of a rule that have not run, so that what
/// they say and what they were filled with name it alike. Only those of
/// them it renamed, in order.
pub(crate) fn rename_jobs<J>(
    definition: &Definition,
    facts: &Facts,
    shared: &[SharedFact],
    (from, to): (&str, &str),
    jobs: impl IntoIterator<Item = (J, Action, Bindings)>,
) -> Vec<(J, Action, Bindings)> {
    let Some(fact) = shared.iter().find(|s| s.name == from) else {
        return Vec::new();
    };
    let context = check::context(definition, facts, shared);
    let Some(root) = context.catalog().subject(&definition.subject) else {
        return Vec::new();
    };
    let mut rewriter = Rewriter {
        context: &context,
        root,
        rename: |target: Target<'_>, subject: &str, name: &str| {
            (is_calculated(target)
                && subject == fact.subject
                && name == from
                && !definition.owns(subject, name))
            .then(|| to.to_owned())
        },
    };
    let mut found = Vec::new();
    for (id, action, bindings) in jobs {
        let mut json = serde_json::to_value(&action).expect("an action serializes");
        rewriter.walk(&mut json);
        let renamed_action: Action =
            serde_json::from_value(json).expect("an action rewritten reads");
        let mut renamed = bindings.clone();
        let mut key = |path: &String| match rewriter.renamed(path) {
            Some(name) => with_last(path, &name),
            None => path.clone(),
        };
        renamed.facts = bindings
            .facts
            .iter()
            .map(|(path, value)| (key(path), value.clone()))
            .collect();
        renamed.days = bindings.days.iter().map(&mut key).collect();
        if renamed_action != action || renamed != bindings {
            found.push((id, renamed_action, renamed));
        }
    }
    found
}

/// `path` with its last segment `name`.
fn with_last(path: &str, name: &str) -> String {
    match path.rsplit_once('.') {
        Some((head, _)) => format!("{head}.{name}"),
        None => name.to_owned(),
    }
}

struct Rewriter<'a, F> {
    context: &'a Facts,
    root: &'a Subject,
    rename: F,
}

impl<F: FnMut(Target<'_>, &str, &str) -> Option<String>> Rewriter<'_, F> {
    /// The new name of what `path` ends on, when `rename` renames it.
    fn renamed(&mut self, path: &str) -> Option<String> {
        let names: Vec<&str> = path.split('.').collect();
        let (target, subject, last) = resolve(self.context, self.root, &names, false)?;
        (self.rename)(target, subject, last)
    }

    /// Every string under `value`, a part of a rule: a list of facts told
    /// the AI (`facts`), a recheck, or a text and its `{{…}}` — and only
    /// texts in an operation's input, whatever its keys.
    fn walk(&mut self, value: &mut Value) {
        match value {
            Value::Object(map) => {
                for (key, inner) in map.iter_mut() {
                    match (key.as_str(), inner) {
                        ("input", inner) => self.texts(inner),
                        ("recheck", inner) => self.condition(inner),
                        ("facts", Value::Array(paths)) => {
                            for path in paths.iter_mut() {
                                if let Value::String(p) = path {
                                    if let Some(name) = self.renamed(p) {
                                        *p = with_last(p, &name);
                                    }
                                }
                            }
                        }
                        (_, inner) => self.walk(inner),
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|v| self.walk(v)),
            Value::String(text) => *text = self.text(text),
            _ => {}
        }
    }

    /// Every string under `value`, a text.
    fn texts(&mut self, value: &mut Value) {
        match value {
            Value::Object(map) => map.values_mut().for_each(|v| self.texts(v)),
            Value::Array(items) => items.iter_mut().for_each(|v| self.texts(v)),
            Value::String(text) => *text = self.text(text),
            _ => {}
        }
    }

    /// `text` with each `{{path}}` that names a fact renamed, and each
    /// `{{path | format}}`, its format kept.
    fn text(&mut self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(open) = rest.find("{{") {
            let Some(close) = rest[open + 2..].find("}}") else {
                break;
            };
            let inner = &rest[open + 2..open + 2 + close];
            let (path, _) = split(inner.trim());
            out.push_str(&rest[..open + 2]);
            match (!is_context(path)).then(|| self.renamed(path)).flatten() {
                Some(name) => out.push_str(&inner.replacen(path, &with_last(path, &name), 1)),
                None => out.push_str(inner),
            }
            out.push_str("}}");
            rest = &rest[open + 2 + close + 2..];
        }
        out.push_str(rest);
        out
    }

    /// A condition, each path that names a fact renamed where it is
    /// written: each path resolved on its own, so what else the condition
    /// names — a fact since taken away — hides none of them. One that does
    /// not parse is left as it is.
    fn condition(&mut self, value: &mut Value) {
        let Value::String(source) = value else {
            return;
        };
        let Some(paths) = expr::paths_written(source) else {
            return;
        };
        let mut chars: Vec<char> = source.chars().collect();
        let mut edits: Vec<(usize, usize, String)> = Vec::new();
        for segments in paths {
            let path: Vec<&str> = segments.iter().map(|(n, _)| n.as_str()).collect();
            let Some(name) = self.renamed(&path.join(".")) else {
                continue;
            };
            let (last, at) = &segments[segments.len() - 1];
            let length = last.chars().count();
            let written = chars
                .get(*at..at + length)
                .is_some_and(|w| w.iter().copied().eq(last.chars()));
            if written {
                edits.push((*at, length, name));
            }
        }
        edits.sort_by_key(|e| std::cmp::Reverse(e.0));
        for (at, length, name) in edits {
            chars.splice(at..at + length, name.chars());
        }
        *source = chars.into_iter().collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::tests::sample;
    use crate::engine::{Action, AiCondition, CalculatedFact, Trigger};
    use crate::{Aggregation, Window};

    fn spent() -> SharedFact {
        SharedFact::new(
            "customers",
            "spent",
            Aggregation::sum("orders_by_customer", "total").into(),
        )
    }

    fn paid() -> SharedFact {
        SharedFact::new(
            "customers",
            "paid",
            Aggregation::count("orders_by_customer")
                .filter("status == 'paid'")
                .into(),
        )
    }

    fn notify(text: &str) -> Action {
        Action::notify("sales", text, "-")
    }

    fn everywhere(subject: &str, path: &str) -> Definition {
        Definition::new(subject, Trigger::Manual)
            .condition(format!(
                "{path} != null && {path} > 10.0 && ({path} < 1000.0)"
            ))
            .ask(AiCondition::new(
                format!("Is {{{{ {path} }}}} a lot?"),
                [path],
                0.5,
            ))
            .action(Action::FollowUp {
                after: crate::engine::Interval::days(1),
                recheck: Some(format!("{path}  >  20.0")),
                then: vec![
                    notify(&format!(
                        "{{{{{path}}}}} spent, {{{{name}}}}, {{{{ {path} | money }}}}"
                    )),
                    Action::Execute {
                        operation: "hold".into(),
                        input: serde_json::json!({"why": [format!("{{{{{path}}}}}")]}),
                    },
                    Action::Ask {
                        question: "?".into(),
                        facts: vec![path.into()],
                        then: vec![],
                    },
                ],
            })
    }

    #[test]
    fn a_rule_says_which_shared_facts_it_names_wherever_it_names_them() {
        let facts = Facts::new(sample());
        let shared = [paid(), spent()];
        let rule = everywhere("customers", "spent");
        assert!(check::check(&rule, &facts, &shared, check::Mode::Run, None).is_ok());
        assert_eq!(rule.shared_uses(&facts, &shared), ["spent"]);
        let through = Definition::new("orders", Trigger::Manual)
            .condition("customer.paid > 0")
            .action(notify("{{customer.spent}}"));
        assert_eq!(through.shared_uses(&facts, &shared), ["paid", "spent"]);
        assert!(Definition::new("orders", Trigger::Manual)
            .condition("total > 1.0")
            .shared_uses(&facts, &shared)
            .is_empty());
        // A fact of its own of the same name is not the shared one.
        let own = rule.clone().fact(CalculatedFact::new(
            "spent",
            Aggregation::count("orders_by_customer").into(),
        ));
        assert!(own.shared_uses(&facts, &shared).is_empty());
    }

    #[test]
    fn a_job_is_renamed_as_its_version_is_and_its_facts_with_it() {
        use crate::engine::template::Bindings;
        let facts = Facts::new(sample());
        let shared = [paid(), spent()];
        let rule = everywhere("orders", "customer.spent");
        let mut bindings = Bindings::default();
        for (path, value) in [("customer.spent", 12.5), ("customer.paid", 2.0)] {
            bindings.facts.insert(path.into(), value.into());
        }
        bindings.days.insert("customer.spent".into());
        bindings
            .context
            .insert("ai.answer".into(), "customer.spent".into());
        let names = ("spent", "spent_ever");
        let hello = notify("{{customer.name}}");
        let jobs = || {
            vec![
                (1, rule.actions[0].clone(), bindings.clone()),
                (2, hello.clone(), Bindings::default()),
            ]
        };
        // Only the job that names it, renamed.
        let renamed = rename_jobs(&rule, &facts, &shared, names, jobs());
        assert_eq!(renamed.len(), 1);
        let (id, action, filled) = &renamed[0];
        assert_eq!(*id, 1);
        assert_eq!(
            *action,
            everywhere("orders", "customer.spent_ever").actions[0]
        );
        assert_eq!(
            filled.facts.keys().collect::<Vec<_>>(),
            ["customer.paid", "customer.spent_ever"]
        );
        assert_eq!(filled.facts["customer.spent_ever"], serde_json::json!(12.5));
        assert_eq!(
            filled.days.iter().collect::<Vec<_>>(),
            ["customer.spent_ever"]
        );
        assert_eq!(filled.context, bindings.context);
        assert!(rename_jobs(&rule, &facts, &shared, ("nothing", "x"), jobs()).is_empty());
        // A fact of the version's own of that name is its own.
        let own = everywhere("customers", "spent").fact(CalculatedFact::new(
            "spent",
            Aggregation::count("orders_by_customer").into(),
        ));
        let mine = vec![(1, own.actions[0].clone(), bindings.clone())];
        assert!(rename_jobs(&own, &facts, &shared, names, mine).is_empty());
    }

    #[test]
    fn a_shared_fact_renamed_is_renamed_wherever_a_rule_names_it() {
        let facts = Facts::new(sample());
        let shared = [paid(), spent()];
        let renamed =
            everywhere("customers", "spent").rename_shared(&facts, &shared, "spent", "spent_ever");
        assert_eq!(renamed, everywhere("customers", "spent_ever"));
        assert_eq!(renamed.shared_uses(&facts, &shared), Vec::<String>::new());
        let through = everywhere("orders", "customer.spent").rename_shared(
            &facts,
            &shared,
            "spent",
            "spent_ever",
        );
        assert_eq!(through, everywhere("orders", "customer.spent_ever"));
        // Another fact, a field and a string that says the name stay.
        let others = Definition::new("customers", Trigger::Manual)
            .condition("paid > 0 && name == 'spent' && spent>1.0")
            .action(notify("spent: {{spent}} {{ai.spent}} {{spent|money}}"));
        let renamed = others.rename_shared(&facts, &shared, "spent", "total_spent");
        assert_eq!(
            renamed.condition.as_deref(),
            Some("paid > 0 && name == 'spent' && total_spent>1.0")
        );
        assert_eq!(
            renamed.actions,
            [notify(
                "spent: {{total_spent}} {{ai.spent}} {{total_spent|money}}"
            )]
        );
        // A fact of the rule's own of that name is its own.
        let own = everywhere("customers", "spent").fact(CalculatedFact::new(
            "spent",
            Aggregation::sum("orders_by_customer", "total")
                .within(Window::Days(7))
                .by("placed_at")
                .into(),
        ));
        assert_eq!(own.rename_shared(&facts, &shared, "spent", "x"), own);
        // A shared fact of another name, or none, renames nothing.
        let rule = everywhere("customers", "spent");
        assert_eq!(rule.rename_shared(&facts, &shared, "nothing", "x"), rule);
        assert_eq!(rule.rename_shared(&facts, &[], "spent", "x"), rule);
    }

    #[test]
    fn a_rule_says_which_owner_facts_it_names_wherever_it_names_them() {
        use crate::catalog::tests::with_values;
        use crate::{KeyedType, KeyedValue};
        let value = |list: &str, ty| {
            let key = match list {
                "customer_values_by_customer" => "6f1b0c2e-8a7d-4c1e-9b3a-0d2e4f6a8b9c",
                _ => "3",
            };
            KeyedValue::new(list, "field_id", key, "value", ty)
        };
        let owned = [
            OwnerFact::new(
                "customers",
                "tier",
                value("customer_values_by_customer", KeyedType::Text),
            ),
            OwnerFact::new(
                "customers",
                "visits",
                value("customer_values_by_customer", KeyedType::Integer),
            ),
            OwnerFact::new(
                "orders",
                "express",
                value("order_values_by_order", KeyedType::Boolean),
            ),
        ];
        let facts = check::owned(&Facts::new(with_values()), &owned);
        let names = |rule: &Definition, shared: &[SharedFact]| -> Vec<String> {
            rule.owner_uses(&facts, shared, &owned)
                .iter()
                .map(|f| format!("{}.{}", f.subject, f.name))
                .collect()
        };
        // Through a relation, and the value a method is called on.
        let rule = Definition::new("orders", Trigger::Manual)
            .condition("express && customer.tier.startsWith('g') && name != 'visits'");
        assert_eq!(names(&rule, &[]), ["customers.tier", "orders.express"]);
        // In a text, a question to the AI and a recheck, in the order of `owned`.
        let elsewhere = Definition::new("customers", Trigger::Manual)
            .ask(AiCondition::new("Loyal?", ["visits"], 0.5))
            .action(notify("{{tier}}"));
        assert_eq!(
            names(&elsewhere, &[]),
            ["customers.tier", "customers.visits"]
        );
        assert_eq!(
            names(&everywhere("orders", "customer.visits"), &[]),
            ["customers.visits"]
        );
        // A fact of the rule's own, or a shared one, of its name takes its place.
        let own = Definition::new("customers", Trigger::Manual)
            .condition("visits > 2 && tier == 'gold'")
            .fact(CalculatedFact::new(
                "visits",
                Aggregation::count("orders_by_customer").into(),
            ));
        assert_eq!(names(&own, &[]), ["customers.tier"]);
        let visits = SharedFact::new(
            "customers",
            "visits",
            Aggregation::count("orders_by_customer").into(),
        );
        let rule = Definition::new("customers", Trigger::Manual).condition("visits > 2");
        assert!(names(&rule, &[visits]).is_empty());
        // A text that does not parse names nothing.
        let broken = Definition::new("customers", Trigger::Manual).condition("tier ==");
        assert!(names(&broken, &[]).is_empty());
        // In an aggregation's filter or field, of a fact of the rule's own…
        let same_day = Definition::new("customers", Trigger::Manual)
            .fact(CalculatedFact::new(
                "same_day",
                Aggregation::count("orders_by_customer")
                    .filter("express")
                    .into(),
            ))
            .condition("same_day >= 1");
        assert_eq!(names(&same_day, &[]), ["orders.express"]);
        let rule = Definition::new("orders", Trigger::Manual).condition("customer.most > 1");
        let most = SharedFact::new(
            "customers",
            "most",
            Aggregation::max("orders_by_customer", "customer.visits")
                .filter("customer.tier == 'gold'")
                .into(),
        );
        // …or of a shared fact the rule names, and not of one it does not.
        assert_eq!(
            names(&rule, std::slice::from_ref(&most)),
            ["customers.tier", "customers.visits"]
        );
        assert_eq!(names(&same_day, &[most]), ["orders.express"]);
        // Not of a fact of the rule's own the rule does not name.
        let unnamed = Definition::new("customers", Trigger::Manual)
            .fact(CalculatedFact::new(
                "same_day",
                Aggregation::count("orders_by_customer")
                    .filter("express")
                    .into(),
            ))
            .condition("tier == 'gold'");
        assert_eq!(names(&unnamed, &[]), ["customers.tier"]);
        // Of two of one subject and name, the first.
        let twice = [owned[2].clone(), owned[2].clone()];
        let uses = same_day.owner_uses(&facts, &[], &twice);
        assert_eq!(uses.len(), 1);
        assert!(std::ptr::eq(uses[0], &twice[0]));
        // An application-wide keyed value of the same name is not the owner's.
        let mut wide = Facts::new(with_values());
        wide.define_keyed(
            "customers",
            "tier",
            value("customer_values_by_customer", KeyedType::Text),
        )
        .unwrap();
        let wide = check::owned(&wide, &owned);
        let rule =
            Definition::new("customers", Trigger::Manual).condition("tier == 'gold' && visits > 2");
        let uses = rule.owner_uses(&wide, &[], &owned);
        assert_eq!(uses.len(), 1);
        assert!(std::ptr::eq(uses[0], &owned[1]));
    }

    #[test]
    fn html_content_placeholders_are_tracked_and_renamed() {
        let facts = Facts::new(sample());
        let shared = [spent()];
        let rule = Definition::new("customers", Trigger::Manual).action(Action::Send {
            channel: crate::engine::Channel::Email,
            to: "a@example.com".into(),
            content: crate::engine::Content::Text {
                subject: Some("Summary".into()),
                text: "Plain text".into(),
                html: Some("<p>Spent: <strong>{{spent | money}}</strong></p>".into()),
            },
        });
        assert_eq!(rule.shared_uses(&facts, &shared), ["spent"]);
        let renamed = rule.rename_shared(&facts, &shared, "spent", "spent_total");
        assert_eq!(
            renamed.actions[0],
            Action::Send {
                channel: crate::engine::Channel::Email,
                to: "a@example.com".into(),
                content: crate::engine::Content::Text {
                    subject: Some("Summary".into()),
                    text: "Plain text".into(),
                    html: Some("<p>Spent: <strong>{{spent_total | money}}</strong></p>".into()),
                },
            }
        );
    }
}
