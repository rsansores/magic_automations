//! What the Vue package (`vue/`) reads is what the crate serializes: its
//! types are generated here from the crate's own, and its fixtures are the
//! JSON of known values, checked by the package's type-check against those
//! types and read by its tests. A change on either side shows on the other.
//! `UPDATE_CONTRACT=1` writes them anew.

use super::check::{self, check, Invalid, Mode, MOST_FACTS, MOST_LISTED, MOST_TERMS};
use super::*;
use crate::catalog::tests::sample;
use crate::{Aggregation, FactKind, Facts, Formula, ListedFact, ListedRelation, ListedSubject};
use crate::{FieldKind, Function, Listing, Thresholds, Value, ValueType, Window};
use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};
use ts_rs::TS;

/// Holds `text` against `vue/src/core/contract/<file>`, the copy the package
/// builds and tests against; `UPDATE_CONTRACT=1` writes it.
fn matches_contract(file: &str, text: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("vue/src/core/contract")
        .join(file);
    if std::env::var_os("UPDATE_CONTRACT").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
    }
    let written = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        written == text,
        "{file} is not what the crate serializes: UPDATE_CONTRACT=1 rewrites it"
    );
}

/// Tuesday, 1 December 2026, 09:00 UTC, and a moment `minutes` after it.
fn at(minutes: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_796_115_600 + minutes * 60)
}

/// The sample catalogue, with a calculated fact and a registered one on
/// its customers.
pub(crate) fn facts() -> Facts {
    let mut facts = Facts::new(sample());
    facts
        .define(
            "customers",
            "orders_30d",
            Formula::from(
                Aggregation::count("orders_by_customer")
                    .within(Window::Days(30))
                    .by("placed_at"),
            ),
        )
        .unwrap();
    facts
        .register_fact(
            "customers",
            "initials",
            ValueType::String,
            &["name"],
            |_| Value::Null,
        )
        .unwrap();
    facts
}

/// A sweep, an event rule that asks the AI, and a rule run only when
/// asked: between them, every trigger, guard and action.
fn definitions() -> Vec<(&'static str, Definition)> {
    let lapsed = Definition::new(
        "customers",
        Trigger::sweep("daily 09:00".parse().unwrap()),
    )
    .condition(r#"vip == true && district.name in ["North", "South"] && orders_30d == 0"#)
    .guards(
        Guards::default()
            .cooldown(Interval::days(7))
            .max_per_run(500)
            .quiet_hours(QuietHours {
                from: "21:00".parse().unwrap(),
                to: "08:00".parse().unwrap(),
            }),
    )
    .action(Action::Document {
        kind: "statement".into(),
        then: vec![Action::Send {
            channel: Channel::Email,
            to: "accounts@example.com".into(),
            content: Content::Text {
                subject: Some("{{name}}'s statement".into()),
                text: "{{name}} has not ordered in 30 days: {{document.url}}".into(),
                html: Some(
                    "<p><strong>{{name}}</strong> has not ordered in 30 days: <a href=\"{{document.url}}\">statement</a></p>"
                        .into(),
                ),
            },
        }],
    })
    .action(Action::FollowUp {
        after: Interval::days(3),
        recheck: Some("orders_30d == 0".into()),
        then: vec![Action::notify("sales", "{{name}} still has not ordered", "{{name}}, of {{district.name}}, has not ordered in 33 days.")],
    })
    .time_zone("America/Mexico_City");

    let doubtful = Definition::new(
        "orders",
        Trigger::Event {
            types: vec!["order.placed.v1".into()],
            key: EventKey::Body("/order_id".into()),
        },
    )
    .condition(r#"total > 1000.0 && status == "open""#)
    .ask(
        AiCondition::new(
            "Does an order of {{total}} look like a mistake?",
            ["total", "customer.name"],
            0.8,
        )
        .extract(["reason"]),
    )
    .guards(Guards::default().max_per_hour(20))
    .action(Action::Approval {
        audience: "managers".into(),
        title: "Hold order {{id}}?".into(),
        message: "The AI says: {{ai.reason}}".into(),
        expires: Interval::hours(24),
        then: vec![Action::Execute {
            operation: "hold_order".into(),
            input: serde_json::json!({ "order": "{{id}}", "note": "{{ai.reason}}" }),
        }],
    })
    .action(Action::Ask {
        question: "Write one line to {{customer.name}} about their order.".into(),
        facts: vec!["customer.name".into(), "total".into()],
        then: vec![Action::Send {
            channel: Channel::WhatsApp,
            to: "+5215512345678".into(),
            content: Content::Template {
                name: "order_note".into(),
                language: Some("en".into()),
                variables: vec![Variable::new("1", "{{ai.answer}}")],
            },
        }],
    });

    let welcome = Definition::new("customers", Trigger::Manual)
        .action(Action::Send {
            channel: Channel::Chat,
            to: "sales".into(),
            content: Content::Text {
                subject: None,
                text: "Say hello to {{name}}.".into(),
                html: None,
            },
        })
        .action(Action::Send {
            channel: Channel::Email,
            to: "welcome@example.com".into(),
            content: Content::Blocks {
                subject: Some("Welcome, {{name}}".into()),
                body: vec![
                    Block::Heading {
                        text: "Welcome, {{name}}".into(),
                    },
                    Block::Paragraph {
                        text: "Your account is ready.\nThis is what we have:".into(),
                    },
                    Block::Table {
                        rows: vec![Row::new("Name", "{{name}}"), Row::new("Customer", "{{id}}")],
                    },
                    Block::Button {
                        label: "Open your account".into(),
                        url: "https://example.com/customers/{{id}}".into(),
                    },
                ],
            },
        })
        .action(Action::Notify {
            audience: "sales".into(),
            content: NoticeContent::Blocks {
                subject: "{{name}} joined".into(),
                body: vec![Block::Paragraph {
                    text: "Say hello to {{name}}.".into(),
                }],
            },
        });

    vec![
        ("Lapsed VIP customers", lapsed),
        ("Big orders the AI doubts", doubtful),
        ("Welcome", welcome),
    ]
}

fn rules() -> Vec<Rule> {
    definitions()
        .into_iter()
        .zip(1..)
        .map(|((name, definition), id)| Rule {
            id: RuleId(id),
            owner: "acme".into(),
            name: name.into(),
            version: if id == 1 { 3 } else { 1 },
            definition,
            active: id == 1 || id == 2,
            halted: id == 2,
            created_at: at(0),
            // The last is archived: what a list of the archived reads.
            archived_at: (id == 3).then(|| at(90)),
            archived_by: (id == 3).then(|| "ann".to_owned()),
            renames: 0,
            holding_of: None,
            baseline: false,
        })
        .collect()
}

fn versions() -> Vec<Version> {
    let rule = &rules()[0];
    let mut first = rule.definition.clone();
    first.guards = Guards::default();
    let mut second = rule.definition.clone();
    second.guards.quiet_hours = None;
    [
        (1, first, None),
        (2, second, Some("ann")),
        (3, rule.definition.clone(), Some("bob")),
    ]
    .into_iter()
    .map(|(version, definition, by)| Version {
        rule: rule.id,
        version,
        definition,
        created_by: by.map(str::to_owned),
        created_at: at(version as u64 * 60),
        // The last had a shared fact renamed in it since.
        renamed: (version == 3)
            .then(|| Renamed {
                subject: "customers".into(),
                from: "spent_7d".into(),
                to: "spent_week".into(),
                by: Some("ann".into()),
                at: at(240),
            })
            .into_iter()
            .collect(),
    })
    .collect()
}

/// One sweep of the first rule: one customer fires, one is held back by
/// the cooldown, one does not meet the condition; then what became of the
/// firing's jobs.
pub(crate) fn log() -> Vec<LogEntry> {
    let facts = |vip: bool, orders: i64| {
        BTreeMap::from([
            ("district.name".to_owned(), "North".into()),
            ("name".to_owned(), "Ann".into()),
            ("orders_30d".to_owned(), orders.into()),
            ("vip".to_owned(), vip.into()),
        ])
    };
    let entries = [
        (
            None,
            Entry::Triggered {
                by: Cause::Sweep { tick: at(0) },
            },
        ),
        (
            Some(1),
            Entry::Evaluated {
                holds: true,
                facts: facts(true, 0),
                error: None,
            },
        ),
        (
            Some(2),
            Entry::Evaluated {
                holds: true,
                facts: facts(true, 0),
                error: None,
            },
        ),
        (
            Some(3),
            Entry::Evaluated {
                holds: false,
                facts: facts(false, 2),
                error: None,
            },
        ),
        (
            Some(2),
            Entry::Held {
                guard: Guard::Cooldown {
                    until: at(60 * 24 * 3),
                },
            },
        ),
        (
            Some(1),
            Entry::Fired {
                window: "2026-12-01T15:00:00Z".into(),
                jobs: vec![JobId(7), JobId(8)],
            },
        ),
        (
            None,
            Entry::Finished {
                evaluated: 3,
                not_readable: 0,
                fired: 1,
                outcome: RunOutcome::Completed,
            },
        ),
        (
            Some(1),
            Entry::Action {
                job: JobId(7),
                step: "actions[0]".into(),
                action: "document".into(),
                outcome: Outcome::Done {
                    result: Some(
                        serde_json::json!({ "name": "statement.pdf", "url": "https://example.com/s/1" }),
                    ),
                    cost: None,
                },
            },
        ),
        (
            Some(1),
            Entry::Quiet {
                job: JobId(9),
                step: "actions[0].then[0]".into(),
                action: "send".into(),
                until: at(60 * 23),
            },
        ),
        (
            Some(1),
            Entry::Action {
                job: JobId(9),
                step: "actions[0].then[0]".into(),
                action: "send".into(),
                outcome: Outcome::Retrying {
                    attempt: 1,
                    at: at(60 * 23 + 1),
                    reason: "503".into(),
                },
            },
        ),
        (
            Some(1),
            Entry::Action {
                job: JobId(8),
                step: "actions[1]".into(),
                action: "follow_up".into(),
                outcome: Outcome::StillHolds,
            },
        ),
        (
            Some(1),
            Entry::Action {
                job: JobId(9),
                step: "actions[0].then[0]".into(),
                action: "send".into(),
                outcome: Outcome::Done {
                    result: None,
                    cost: None,
                },
            },
        ),
        (
            Some(1),
            Entry::Delivery {
                job: JobId(9),
                step: "actions[0].then[0]".into(),
                status: Delivery::Delivered,
                message_id: "wamid.9".into(),
                at: None,
                reason: None,
            },
        ),
        (
            Some(1),
            Entry::Delivery {
                job: JobId(9),
                step: "actions[0].then[0]".into(),
                status: Delivery::Read,
                message_id: "wamid.9".into(),
                at: Some(at(60 * 9)),
                reason: None,
            },
        ),
        (
            Some(1),
            Entry::Action {
                job: JobId(10),
                step: "actions[0].then[1]".into(),
                action: "send".into(),
                outcome: Outcome::Done {
                    result: None,
                    cost: None,
                },
            },
        ),
        (
            Some(1),
            Entry::Delivery {
                job: JobId(10),
                step: "actions[0].then[1]".into(),
                status: Delivery::Failed,
                message_id: "wamid.10".into(),
                at: None,
                reason: Some("131026: the number is not on WhatsApp".into()),
            },
        ),
    ];
    entries
        .into_iter()
        .zip(1..)
        .map(|((row, entry), id)| LogEntry {
            id,
            at: at(id as u64),
            run: RunId(41),
            rule: RuleId(1),
            version: 3,
            key: row.map(|r| vec![Value::Int(r)]),
            entry,
        })
        .collect()
}

/// A page of a rule's log, as `Engine::rule_log` reads it, the latest
/// first: a run whose start is no longer on it (partial), its message sent,
/// delivered, said to be sent again (which goes back, and counts for
/// nothing), failed for good, retried by hand (which starts its delivery
/// afresh) and sent; and a run with an entry about no row, and a row whose
/// key is past 2^53, written as JavaScript writes it.
pub(crate) fn page() -> Vec<LogEntry> {
    let send = |job: i64, outcome: Outcome| Entry::Action {
        job: JobId(job),
        step: "actions[0]".into(),
        action: "send".into(),
        outcome,
    };
    let delivery = |job: i64, status: Delivery| Entry::Delivery {
        job: JobId(job),
        step: "actions[0]".into(),
        status,
        message_id: format!("wamid.{job}"),
        at: None,
        reason: None,
    };
    let done = || Outcome::Done {
        result: None,
        cost: None,
    };
    let entries = [
        (51, Some(Value::Int(4)), send(20, done())),
        (51, Some(Value::Int(4)), delivery(20, Delivery::Sent)),
        (51, Some(Value::Int(4)), delivery(20, Delivery::Delivered)),
        (51, Some(Value::Int(4)), delivery(20, Delivery::Sent)),
        (
            51,
            Some(Value::Int(4)),
            send(
                20,
                Outcome::Dead {
                    reason: "the number is not on WhatsApp".into(),
                },
            ),
        ),
        (
            51,
            Some(Value::Int(4)),
            send(
                20,
                Outcome::Retrying {
                    attempt: 0,
                    at: at(60),
                    reason: "retried by hand".into(),
                },
            ),
        ),
        (51, Some(Value::Int(4)), send(20, done())),
        (51, Some(Value::Int(4)), delivery(20, Delivery::Sent)),
        (
            52,
            None,
            Entry::Triggered {
                by: Cause::Manual {
                    request: "r-52".into(),
                    by: Some("ann".into()),
                },
            },
        ),
        (52, None, Entry::NotReadable),
        (
            52,
            Some(Value::Int(9_007_199_254_740_994)),
            Entry::Evaluated {
                holds: false,
                facts: BTreeMap::new(),
                error: None,
            },
        ),
        (
            52,
            None,
            Entry::Finished {
                evaluated: 1,
                not_readable: 0,
                fired: 0,
                outcome: RunOutcome::Completed,
            },
        ),
    ];
    let mut page: Vec<LogEntry> = entries
        .into_iter()
        .zip(101..)
        .map(|((run, key, entry), id)| LogEntry {
            id,
            at: at(id as u64),
            run: RunId(run),
            rule: RuleId(1),
            version: 3,
            key: key.map(|k| vec![k]),
            entry,
        })
        .collect();
    // The latest first, as a page is read.
    page.reverse();
    page
}

/// The baseline of a rule activated: three rows its condition held of
/// already.
pub(crate) fn baseline_log() -> Vec<LogEntry> {
    let entries = [
        Entry::Triggered {
            by: Cause::Baseline { since: None },
        },
        Entry::Finished {
            evaluated: 3,
            not_readable: 0,
            fired: 0,
            outcome: RunOutcome::Recorded {
                rows: 3,
                unread: None,
            },
        },
    ];
    entries
        .into_iter()
        .zip(201..)
        .map(|(entry, id)| LogEntry {
            id,
            at: at(id as u64),
            run: RunId(61),
            rule: RuleId(1),
            version: 3,
            key: None,
            entry,
        })
        .collect()
}

/// What the second rule's AI and approvals log: every other entry and
/// outcome.
pub(crate) fn ai_log() -> Vec<LogEntry> {
    let entries = [
        Entry::Triggered {
            by: Cause::Event {
                id: "e-1".into(),
                ty: "order.placed.v1".into(),
            },
        },
        Entry::Evaluated {
            holds: true,
            facts: BTreeMap::from([
                ("customer.name".to_owned(), "Ann".into()),
                ("status".to_owned(), "open".into()),
                ("total".to_owned(), 1500.5.into()),
            ]),
            error: None,
        },
        Entry::NotReadable,
        Entry::Asked {
            holds: true,
            answer: true,
            confidence: 0.93,
            threshold: 0.8,
            fields: BTreeMap::from([("reason".to_owned(), "ten times the usual".to_owned())]),
            cost: Cost::new(1450, 40, 0.0002),
        },
        Entry::AskedBefore { holds: true },
        Entry::AskFailed {
            reason: "the provider timed out".into(),
        },
        Entry::Held {
            guard: Guard::MaxPerHour { most: 20 },
        },
        Entry::Entered,
        Entry::Repeated {
            window: "e-1".into(),
        },
        Entry::Action {
            job: JobId(12),
            step: "actions[0]".into(),
            action: "approval".into(),
            outcome: Outcome::Asked { until: at(60 * 24) },
        },
        Entry::Action {
            job: JobId(12),
            step: "actions[0]".into(),
            action: "approval".into(),
            outcome: Outcome::Approved { by: "carol".into() },
        },
        Entry::Action {
            job: JobId(13),
            step: "actions[1]".into(),
            action: "ask".into(),
            outcome: Outcome::Done {
                result: Some("Thank you, Ann.".into()),
                cost: Some(Cost::new(900, 20, 0.0001)),
            },
        },
        Entry::Action {
            job: JobId(14),
            step: "actions[0].then[0]".into(),
            action: "execute".into(),
            outcome: Outcome::Dead {
                reason: "refused: the order is paid".into(),
            },
        },
        Entry::Action {
            job: JobId(15),
            step: "actions[1].then[0]".into(),
            action: "send".into(),
            outcome: Outcome::Cancelled {
                cause: CancelCause::Deactivated,
                detail: None,
            },
        },
        Entry::Action {
            job: JobId(19),
            step: "actions[1]".into(),
            action: "follow_up".into(),
            outcome: Outcome::Cancelled {
                cause: CancelCause::NewVersion,
                detail: None,
            },
        },
        Entry::Action {
            job: JobId(20),
            step: "actions[1].then[0]".into(),
            action: "send".into(),
            outcome: Outcome::Cancelled {
                cause: CancelCause::Archived,
                detail: Some("503".into()),
            },
        },
        Entry::Action {
            job: JobId(16),
            step: "actions[0]".into(),
            action: "approval".into(),
            outcome: Outcome::Rejected { by: "dan".into() },
        },
        Entry::Action {
            job: JobId(17),
            step: "actions[0]".into(),
            action: "approval".into(),
            outcome: Outcome::Expired,
        },
        Entry::Action {
            job: JobId(18),
            step: "actions[1]".into(),
            action: "follow_up".into(),
            outcome: Outcome::NoLongerHolds,
        },
        Entry::Action {
            job: JobId(21),
            step: "actions[2]".into(),
            action: "follow_up".into(),
            outcome: Outcome::NotReadable,
        },
        Entry::Finished {
            evaluated: 1,
            not_readable: 1,
            fired: 1,
            outcome: RunOutcome::Failed {
                reason: "the database went away".into(),
            },
        },
    ];
    let order = "0b0f5a52-3c5e-4f6e-9d43-0d1b2c3d4e5f";
    entries
        .into_iter()
        .zip(100..)
        .map(|(entry, id)| LogEntry {
            id,
            at: at(id as u64),
            run: RunId(42),
            rule: RuleId(2),
            version: 1,
            key: (!matches!(entry, Entry::Triggered { .. } | Entry::Finished { .. }))
                .then(|| vec![Value::String(order.into())]),
            entry,
        })
        .collect()
}

pub(crate) fn backtest() -> Backtest {
    let firing = |minutes, id, name: &str| Firing {
        at: at(minutes),
        key: vec![Value::Int(id)],
        facts: BTreeMap::from([
            ("district.name".to_owned(), Value::String("North".into())),
            ("name".to_owned(), Value::String(name.into())),
            ("orders_30d".to_owned(), Value::Int(0)),
            ("vip".to_owned(), Value::Bool(true)),
        ]),
    };
    Backtest {
        rule: RuleId(1),
        version: 3,
        moments: 30,
        firings: vec![
            firing(0, 1, "Ann"),
            firing(60 * 24 * 3, 2, "Bob"),
            firing(60 * 24 * 10, 1, "Ann"),
        ],
        asks_ai: false,
        as_of: true,
    }
}

/// `value` as the fixture `file`, which satisfies `ty`: a type of
/// `types.ts`, or a list of one.
fn fixture(file: &str, ty: &str, value: impl serde::Serialize) {
    let json = serde_json::to_string_pretty(&value).unwrap();
    let name = ty.trim_start_matches("Array<").trim_end_matches('>');
    let text = format!(
        "// Generated by magic_automations' `the_json_the_package_reads_is_the_contract`: \
         UPDATE_CONTRACT=1 rewrites it.\n\
         import type {{ {name} }} from '../types.js'\n\n\
         export default {json} satisfies {ty}\n"
    );
    matches_contract(&format!("fixtures/{file}.ts"), &text);
}

/// Every fixture is what the crate serializes, and every rule of them is
/// one the engine saves.
#[test]
fn the_json_the_package_reads_is_the_contract() {
    let facts = facts();
    for (name, definition) in definitions() {
        check(&definition, &facts, &[], Mode::Run, None).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    let invalid = check(
        &Definition::new("customers", Trigger::Manual)
            .condition("orders_30d > \"many\"")
            .action(Action::notify("sales", "t", "b")),
        &facts,
        &[],
        Mode::Run,
        None,
    )
    .unwrap_err();
    assert_eq!(invalid.part(), "condition");
    fixture("listing", "Listing", facts.listing());
    fixture("rules", "Array<Rule>", rules());
    fixture("versions", "Array<Version>", versions());
    fixture("log", "Array<LogEntry>", log());
    fixture("ai_log", "Array<LogEntry>", ai_log());
    fixture("baseline_log", "Array<LogEntry>", baseline_log());
    fixture("page", "Array<LogEntry>", page());
    fixture("backtest", "Backtest", backtest());
    fixture("invalid", "Invalid", invalid);
    fixture("drafted", "Drafted", drafted());
    fixture(
        "waiting_approvals",
        "Array<WaitingApproval>",
        waiting_approvals(),
    );
}

/// A run as the crate folds its log is the run the package folds of it:
/// the package's tests hold its `runOf` of each log fixture to these, so
/// that a host that folds in Rust shows what one that folds in Vue does.
#[test]
fn a_run_folded_in_rust_is_the_run_the_package_folds() {
    for (file, entries) in [
        ("run_view", log()),
        ("ai_run_view", ai_log()),
        ("baseline_run_view", baseline_log()),
    ] {
        let view = RunView::of(&entries).unwrap();
        let json = serde_json::to_string_pretty(&view).unwrap();
        matches_contract(
            &format!("fixtures/{file}.ts"),
            &format!(
                "// Generated by magic_automations' `a_run_folded_in_rust_is_the_run_the_package_folds`: \
                 UPDATE_CONTRACT=1 rewrites it.\n\
                 import type {{ RunView }} from '../../log.js'\n\n\
                 export default {json} satisfies RunView\n"
            ),
        );
    }
    let json = serde_json::to_string_pretty(&RunView::runs_of(&page())).unwrap();
    matches_contract(
        "fixtures/page_runs.ts",
        &format!(
            "// Generated by magic_automations' `a_run_folded_in_rust_is_the_run_the_package_folds`: \
             UPDATE_CONTRACT=1 rewrites it.\n\
             import type {{ RunView }} from '../../log.js'\n\n\
             export default {json} satisfies RunView[]\n"
        ),
    );
}

/// The approvals the first rule asked of two customers, waiting.
fn waiting_approvals() -> Vec<WaitingApproval> {
    let rule = &rules()[0];
    [(41, "Ann", 1), (42, "Bob", 2)]
        .into_iter()
        .map(|(job, name, id)| WaitingApproval {
            job: JobId(job),
            rule: rule.id,
            rule_name: rule.name.clone(),
            version: rule.version,
            key: vec![Value::Int(id)],
            audience: "managers".into(),
            title: format!("Block {name}?"),
            message: format!("{name} owes."),
            expires_at: at(3 * 24 * 60),
        })
        .collect()
}

/// What a customer spent in the last 30 days.
fn spent_30d() -> Formula {
    Aggregation::sum("orders_by_customer", "total")
        .within(Window::Days(30))
        .by("placed_at")
        .into()
}

/// The facts the sample's owner shares: what a customer spent in 30 days,
/// named by two rules, and how many orders a district had.
fn shared() -> Vec<SharedFact> {
    vec![
        SharedFact::new("customers", "spent_30d", spent_30d())
            .description("What the customer spent in the last 30 days.")
            .rules(2)
            .switched_off(1),
        SharedFact::new(
            "districts",
            "customers_count",
            Aggregation::count("customers_by_district").into(),
        )
        .rules(0),
    ]
}

/// A rule an editor saves with a fact of its own, a shared fact it makes
/// and one it changes: what the engine takes, and a part it refuses.
#[test]
fn what_an_editor_saves_is_the_contract() {
    let facts = facts();
    let week = Aggregation::count("orders_by_customer")
        .within(Window::Days(7))
        .by("placed_at");
    let saving = Saving::new(
        Definition::new("customers", Trigger::Manual)
            .fact(CalculatedFact::new(
                "paid_7d",
                week.clone().filter("status == 'paid'").into(),
            ))
            .condition("spent_30d > 100.0 && orders_7d > 2 && paid_7d == 0")
            .action(Action::notify(
                "sales",
                "{{name}}",
                "{{district.customers_count}}",
            )),
    )
    .create(SharedFact::new("customers", "orders_7d", week.into()))
    .update(SharedFact::new(
        "districts",
        "customers_count",
        Aggregation::count("customers_by_district")
            .filter("vip == true")
            .into(),
    ));
    let after = check::saving(&saving, &facts, &shared(), None, Thresholds::ANY, None).unwrap();
    assert_eq!(after.len(), 3);
    let json = serde_json::to_value(&saving).unwrap();
    assert_eq!(Saving::from_json(json.clone()).unwrap(), saving);
    let mut typo = json;
    typo["create"][0]["widow"] = "30d".into();
    assert_eq!(
        Saving::from_json(typo).unwrap_err().part(),
        "create[0].widow"
    );
    fixture("saving", "Saving", &saving);
    let mut taken = saving.clone();
    taken.create[0].name = "spent_30d".into();
    let refused =
        check::saving(&taken, &facts, &shared(), None, Thresholds::ANY, None).unwrap_err();
    assert_eq!(refused.part(), "create[0].name");
    fixture("saving_invalid", "Invalid", refused);
}

/// Rules that name shared facts, which the package finds and renames as
/// the crate does: each rule, the shared facts it names, and the rule once
/// `spent_30d` is `spent_month`.
#[test]
fn the_package_finds_and_renames_shared_facts_as_the_crate_does() {
    let facts = facts();
    let shared = shared();
    let own = || CalculatedFact::new("spent_30d", Aggregation::count("orders_by_customer").into());
    let notify = |text: &str| Action::notify("sales", text, "-");
    let rules = [
        Definition::new("customers", Trigger::Manual)
            .condition("spent_30d > 100.0 && (vip == true || spent_30d < 1.0)")
            .ask(AiCondition::new(
                "Is {{ spent_30d }} a lot?",
                ["spent_30d", "name"],
                0.5,
            ))
            .action(Action::FollowUp {
                after: Interval::days(1),
                recheck: Some("spent_30d>200.0".into()),
                then: vec![
                    notify("{{spent_30d}} by {{name}}, 'spent_30d', {{ spent_30d | money }}"),
                    Action::Execute {
                        operation: "hold".into(),
                        input: serde_json::json!({"note": ["{{spent_30d}}", "{{spent_30d|number}}"]}),
                    },
                ],
            }),
        Definition::new("orders", Trigger::Manual)
            .condition(r#"customer.spent_30d > 1.0 && customer.name.startsWith("spent_30d")"#)
            .action(notify("{{customer.district.customers_count}}")),
        Definition::new("customers", Trigger::Manual)
            .fact(own())
            .condition("spent_30d > 2")
            .action(notify("{{spent_30d}}")),
        Definition::new("customers", Trigger::Manual)
            .condition("district.customers_count > 1")
            .action(notify("x")),
        // A condition that no longer checks still names what it names; an
        // operation's input is texts, whatever its keys.
        Definition::new("orders", Trigger::Manual)
            .condition("customer.spent_30d > 1.0 && customer.gone > 0")
            .action(Action::Execute {
                operation: "hold".into(),
                input: serde_json::json!({
                    "condition": "spent_30d > 1",
                    "facts": ["customer.spent_30d"],
                    "note": "{{customer.spent_30d}}",
                }),
            }),
    ];
    let cases: Vec<serde_json::Value> = rules
        .iter()
        .map(|rule| {
            serde_json::json!({
                "definition": rule,
                "uses": rule.shared_uses(&facts, &shared),
                "renamed": rule.rename_shared(&facts, &shared, "spent_30d", "spent_month"),
            })
        })
        .collect();
    assert_eq!(cases[0]["uses"], serde_json::json!(["spent_30d"]));
    assert_eq!(
        cases[1]["uses"],
        serde_json::json!(["spent_30d", "customers_count"])
    );
    assert_eq!(cases[2]["uses"], serde_json::json!([]));
    assert_eq!(cases[4]["uses"], serde_json::json!(["spent_30d"]));
    assert_eq!(
        cases[4]["renamed"]["condition"],
        "customer.spent_month > 1.0 && customer.gone > 0"
    );
    assert_eq!(
        cases[4]["renamed"]["actions"][0]["input"],
        serde_json::json!({
            "condition": "spent_30d > 1",
            "facts": ["customer.spent_30d"],
            "note": "{{customer.spent_month}}",
        })
    );
    let json = serde_json::to_string_pretty(&serde_json::json!({
        "shared": shared,
        "cases": cases,
    }))
    .unwrap();
    matches_contract(
        "fixtures/shared.ts",
        &format!(
            "// Generated by magic_automations' \
             `the_package_finds_and_renames_shared_facts_as_the_crate_does`: UPDATE_CONTRACT=1 \
             rewrites it.\n\
             import type {{ Definition, SharedFact }} from '../types.js'\n\n\
             export default {json} satisfies {{\n  shared: SharedFact[]\n  cases: {{ definition: \
             Definition; uses: string[]; renamed: Definition }}[]\n}}\n"
        ),
    );
}

/// Every rule of the fixtures reads as the crate reads a rule.
#[test]
fn every_rule_reads_strictly() {
    for (name, definition) in definitions() {
        let json = serde_json::to_value(&definition).unwrap();
        assert_eq!(Definition::from_json(json), Ok(definition), "{name}");
    }
}

/// A rule with a key no rule has — `widow` for `window` — is refused at
/// the key, which the package shows beside the calculated fact.
#[test]
fn a_rule_with_a_key_it_has_not_is_refused_at_the_key() {
    let paid = Aggregation::count("orders_by_customer")
        .filter("status == 'paid'")
        .within(Window::Days(30))
        .by("placed_at");
    let rule = Definition::new("customers", Trigger::Manual)
        .fact(CalculatedFact::new("paid", paid.into()))
        .condition("paid > 0")
        .action(Action::notify("sales", "{{name}} paid", "-"));
    let mut json = serde_json::to_value(&rule).unwrap();
    let aggregate = json["facts"][0]["formula"]["aggregate"]
        .as_object_mut()
        .unwrap();
    let window = aggregate.remove("window").unwrap();
    aggregate.insert("widow".into(), window);
    let invalid = Definition::from_json(json.clone()).unwrap_err();
    assert_eq!(invalid.part(), "facts[0].formula.aggregate.widow");
    let fixture = serde_json::json!({ "rule": json, "invalid": invalid });
    let json = serde_json::to_string_pretty(&fixture).unwrap();
    matches_contract(
        "fixtures/unknown_key.ts",
        &format!(
            "// Generated by magic_automations' `a_rule_with_a_key_it_has_not_is_refused_at_the_key`: \
             UPDATE_CONTRACT=1 rewrites it.\n\
             import type {{ Invalid }} from '../types.js'\n\n\
             export default {json} satisfies {{ rule: unknown; invalid: Invalid }}\n"
        ),
    );
}

/// The package refuses the descriptions the crate refuses.
#[test]
fn the_package_knows_the_longest_description() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("vue/src/core/describe.ts");
    let source = std::fs::read_to_string(path).unwrap();
    let most = super::describe::LONGEST_DESCRIPTION;
    assert!(source.contains(&format!("export const LONGEST_DESCRIPTION = {most}\n")));
}

/// The package bounds a rule as the crate does.
#[test]
fn the_package_bounds_a_rule_as_the_crate_does() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("vue/src/core/check.ts");
    let source = std::fs::read_to_string(path).unwrap();
    for (name, most) in [
        ("MOST_ACTIONS", check::MOST_ACTIONS),
        ("DEEPEST", check::DEEPEST),
        ("LONGEST_TEXT", check::LONGEST_TEXT),
        ("MOST_LISTED", MOST_LISTED),
    ] {
        let written: usize = source
            .split_once(&format!("export const {name} = "))
            .and_then(|(_, rest)| rest.lines().next())
            .map(|value| value.replace('_', ""))
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or_else(|| panic!("check.ts does not say {name}"));
        assert_eq!(written, most, "check.ts: {name}");
    }
}

/// The package names and bounds a rule's calculated facts as the crate
/// does.
#[test]
fn the_package_names_and_bounds_calculated_facts_as_the_crate_does() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("vue/src/core/formula.ts");
    let source = std::fs::read_to_string(path).unwrap();
    assert!(source.contains(&format!("export const MOST_FACTS = {MOST_FACTS}\n")));
    assert!(source.contains(&format!("export const MOST_TERMS = {MOST_TERMS}\n")));
    let listed = source
        .split_once("export const RESERVED: readonly string[] = [")
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(list, _)| list)
        .expect("formula.ts lists the reserved words");
    let words: Vec<&str> = listed
        .split(',')
        .map(|w| w.trim().trim_matches('\''))
        .filter(|w| !w.is_empty())
        .collect();
    assert_eq!(words, crate::catalog::RESERVED);
}

/// A host's vocabulary of every kind of thing it lists.
pub(crate) fn vocabulary() -> Vocabulary {
    Vocabulary::default()
        .event(
            EventType::new("order.placed.v1", Some("orders"))
                .label("An order is placed")
                .description("A customer placed an order."),
        )
        .event(
            EventType::new("order.delivered.v1", Some("orders"))
                .label("An order is delivered")
                .key(EventKey::Body("/ids".into()))
                .owner(OwnerAt::Body("/tenant".into())),
        )
        .event(EventType::new("order.paid.v1", Some("orders")).owner(OwnerAt::Attribute))
        .operation(
            Operation::new(
                "hold_order",
                Some("orders"),
                Some(serde_json::json!({
                    "type": "object",
                    "required": ["order"],
                    "properties": { "order": { "type": "string" } },
                })),
            )
            .method(Method::Update)
            .label("Hold the order")
            .description("Stops an order from shipping."),
        )
        .operation(
            Operation::new("add_note", Some("notes"), None)
                .method(Method::Create)
                .label("Add a note"),
        )
        .document(Named::new("statement").label("Statement"))
        .audience(Named::new("sales").description("The sales team."))
        .template(
            MessageTemplate::new("reminder", Some(Channel::WhatsApp), ["1", "2"])
                .label("Reminder")
                .description("A reminder of what is owed."),
        )
        .channels([Channel::Email, Channel::WhatsApp])
        .shared(
            SharedFact::new("customers", "spent_30d", spent_30d())
                .description("What the customer spent in the last 30 days.")
                .rules(2),
        )
}

/// A host's vocabulary is the package's `Catalogue` but its facts: what
/// the crate serializes of one is a catalogue to the package's type-check,
/// and a catalogue's JSON is one to the crate.
#[test]
fn a_vocabulary_is_a_catalogue_without_its_facts() {
    let vocabulary = vocabulary();
    let mut catalogue = serde_json::to_value(&vocabulary).unwrap();
    catalogue["templates"][0]["language"] = "es_MX".into();
    catalogue["facts"] = serde_json::to_value(facts().listing()).unwrap();
    // What only a picker reads, a vocabulary takes and leaves.
    catalogue["groups"] = serde_json::json!([
        { "name": "sales", "label": "Sales", "subjects": ["orders", "customers"] },
    ]);
    let read: Vocabulary = serde_json::from_value(catalogue.clone()).unwrap();
    assert_eq!(read.operations, vocabulary.operations);
    let mut typo = catalogue.clone();
    typo["templates"][0]["langauge"] = "es_MX".into();
    let refused = serde_json::from_value::<Vocabulary>(typo).unwrap_err();
    assert!(
        refused.to_string().contains("unknown field `langauge`"),
        "{refused}"
    );
    typo = catalogue.clone();
    typo["audience"] = serde_json::json!([]);
    assert!(serde_json::from_value::<Vocabulary>(typo).is_err());
    assert_eq!(
        read.templates.as_ref().unwrap()[0].language.as_deref(),
        Some("es_MX")
    );
    assert_eq!(read.events, vocabulary.events);
    assert_eq!(read.shared, vocabulary.shared);
    // A list absent is unsaid, any name; one empty is none.
    let mut none = catalogue.clone();
    none["templates"] = serde_json::json!([]);
    none.as_object_mut().unwrap().remove("documents");
    let none: Vocabulary = serde_json::from_value(none).unwrap();
    assert_eq!((none.templates, none.documents), (Some(Vec::new()), None));
    assert_eq!(
        serde_json::to_value(Vocabulary::default().templates([]).documents([])).unwrap(),
        serde_json::json!({"templates": [], "documents": []})
    );
    let json = serde_json::to_string_pretty(&vocabulary).unwrap();
    matches_contract(
        "fixtures/vocabulary.ts",
        &format!(
            "// Generated by magic_automations' `a_vocabulary_is_a_catalogue_without_its_facts`: \
             UPDATE_CONTRACT=1 rewrites it.\n\
             import type {{ Catalogue }} from '../../catalogue.js'\n\n\
             export default {json} satisfies Omit<Catalogue, 'facts'>\n"
        ),
    );
}

/// A rule drafted from "tell sales about big orders that look odd": the
/// audience left to the person, a fact the AI made up taken out.
pub(crate) fn drafted() -> Drafted {
    let definition = Definition::new(
        "orders",
        Trigger::Event {
            types: vec!["order.placed.v1".into()],
            key: EventKey::Subject,
        },
    )
    .condition("total > 1000.0")
    .ask(AiCondition::new(
        "Does an order of {{total}} look odd?",
        ["total"],
        0.8,
    ))
    .action(Action::notify(
        String::new(),
        "Order {{id}} looks odd",
        String::new(),
    ));
    // The description states its time zone, and no limit.
    let definition = DraftDefinition {
        subject: definition.subject,
        trigger: definition.trigger,
        facts: definition.facts,
        condition: definition.condition,
        ask: definition.ask,
        guards: None,
        actions: definition.actions,
        time_zone: Some("America/Mexico_City".into()),
    };
    Drafted {
        definition,
        missing: vec![
            Missing {
                part: "actions[0].audience".into(),
                kind: MissingKind::Unresolved,
                detail: "Who should be told?".into(),
                code: None,
                unlisted: None,
            },
            Missing {
                part: "actions[0].body".into(),
                kind: MissingKind::Refused,
                detail: "`total_margin`: `orders` has no field or relation `total_margin`".into(),
                code: Some(InvalidCode::Placeholder),
                unlisted: Some(Unlisted::new(UnlistedKind::Fact, "total_margin")),
            },
        ],
        cost: Cost::new(3120, 410, 0.0153),
    }
}

/// Every form of clause the package's editor writes (`vue/src/core/condition.ts`),
/// each one the crate checks and takes: the package reads each back into
/// its clause and writes it again as it is, so the two never part.
#[test]
fn the_conditions_the_editor_writes_are_conditions() {
    let facts = facts();
    let conditions: Vec<(&str, &str)> = vec![
        ("customers", "vip == true"),
        ("customers", "vip == false"),
        ("customers", "initials == null"),
        ("customers", "initials != null"),
        ("customers", r#"name == "Ann""#),
        ("customers", r#"name != "O\"Neil""#),
        ("customers", "orders_30d == 0"),
        ("customers", "orders_30d > 0"),
        ("customers", "orders_30d >= 2"),
        ("customers", "orders_30d < 5"),
        ("customers", "orders_30d <= -1"),
        ("customers", r#"district.name in ["North", "South"]"#),
        ("customers", r#"!(district.name in ["North"])"#),
        ("customers", r#"name.contains("n")"#),
        ("customers", r#"name.startsWith("A")"#),
        ("customers", r#"name.endsWith("n")"#),
        ("customers", r#"birthday < now - duration("72h")"#),
        ("customers", r#"birthday >= now - duration("90m")"#),
        (
            "customers",
            r#"birthday < timestamp("2026-12-01T00:00:00Z")"#,
        ),
        (
            "customers",
            r#"birthday > timestamp("2026-12-01T00:00:00Z")"#,
        ),
        (
            "customers",
            r#"vip == true && district.name in ["North", "South"] && orders_30d == 0"#,
        ),
        ("orders", "total > 1000.0"),
        ("orders", "total <= 0.5"),
        ("orders", r#"status in ["open", "paid"]"#),
        ("orders", r#"customer.district.name == "North""#),
    ];
    for (subject, condition) in &conditions {
        facts
            .check(subject, condition)
            .unwrap_or_else(|e| panic!("{subject}: {condition}: {e}"));
        // And, of the fields alone, a calculated fact's filter of the rows
        // of a list.
        if Facts::new(sample()).check(subject, condition).is_err() {
            continue;
        }
        let (anchor, list) = match *subject {
            "customers" => ("districts", "customers_by_district"),
            _ => ("customers", "orders_by_customer"),
        };
        Facts::new(sample())
            .define(
                anchor,
                "kept",
                Aggregation::count(list).filter(condition).into(),
            )
            .unwrap_or_else(|e| panic!("{list}: {condition}: {e}"));
    }
    let json = serde_json::to_string_pretty(
        &conditions
            .iter()
            .map(|(subject, condition)| serde_json::json!({ "subject": subject, "condition": condition }))
            .collect::<Vec<_>>(),
    )
    .unwrap();
    matches_contract(
        "fixtures/conditions.ts",
        &format!(
            "// Generated by magic_automations' `the_conditions_the_editor_writes_are_conditions`: \
             UPDATE_CONTRACT=1 rewrites it.\n\n\
             export default {json} satisfies Array<{{ subject: string; condition: string }}>\n"
        ),
    );
}

/// Every format a `{{path | format}}` names, in the crate's order: what
/// the package offers (`FORMATS`), held to it by its tests.
#[test]
fn the_package_offers_every_format() {
    let json = serde_json::to_string_pretty(&template::Format::ALL).unwrap();
    matches_contract(
        "fixtures/formats.ts",
        &format!(
            "// Generated by magic_automations' `the_package_offers_every_format`: \
             UPDATE_CONTRACT=1 rewrites it.\n\
             import type {{ Format }} from '../types.js'\n\n\
             export default {json} satisfies Format[]\n"
        ),
    );
}

/// What the crate refuses of a rule, and where, on what the package's own
/// checks (`problemsOf`) must say the same of: the edges of `{{…}}`, a
/// field named `answer`, an empty recheck, a value of another type.
#[test]
fn the_package_refuses_what_the_crate_refuses() {
    let facts = facts();
    let notify = |body: &str| Action::notify("sales", "t", body);
    let manual = || Definition::new("customers", Trigger::Manual);
    let asking = || {
        manual()
            .ask(AiCondition::new("Is {{name}} late?", ["name"], 0.5).extract(["answer", "why"]))
    };
    let cases: Vec<(&str, Definition)> = vec![
        ("a fact", manual().action(notify("Hi {{name}}"))),
        ("three braces", manual().action(notify("Hi {{{name}}}"))),
        ("a brace inside", manual().action(notify("Hi {{a}b}}"))),
        ("an unclosed one", manual().action(notify("Hi {{name"))),
        (
            "facts formatted",
            manual().action(notify(
                "{{orders_30d | number}} {{ orders_30d|percent }} {{birthday | date}}",
            )),
        ),
        (
            "an unknown format",
            manual().action(notify("{{orders_30d | currency}}")),
        ),
        (
            "no format after the bar",
            manual().action(notify("{{name |}}")),
        ),
        (
            "money of a text",
            manual().action(notify("{{name | money}}")),
        ),
        (
            "a date of a number",
            manual().action(notify("{{orders_30d | date}}")),
        ),
        (
            "a number of what the AI said",
            asking().action(notify("{{ai.why | number}}")),
        ),
        (
            "a format of no fact",
            manual().action(notify("{{nothing | money}}")),
        ),
        (
            "a formatted fact the AI is not told",
            manual()
                .ask(AiCondition::new(
                    "Are {{orders_30d | number}} many?",
                    ["name"],
                    0.5,
                ))
                .action(notify("x")),
        ),
        (
            "a field named answer, outside an ask",
            asking().action(notify("{{ai.answer}}")),
        ),
        (
            "a field named answer, after an ask",
            asking().action(Action::Ask {
                question: "Why?".into(),
                facts: vec![],
                then: vec![notify("{{ai.answer}} {{ai.why}}")],
            }),
        ),
        (
            "a fact the AI condition quotes and is not told",
            manual()
                .ask(AiCondition::new("Is {{name}} late?", ["vip"], 0.5))
                .action(notify("x")),
        ),
        (
            "a fact an ask quotes and is not told",
            manual().action(Action::Ask {
                question: "Write to {{name}}".into(),
                facts: vec!["vip".into()],
                then: vec![notify("{{ai.answer}}")],
            }),
        ),
        (
            "an empty recheck",
            manual().action(Action::FollowUp {
                after: Interval::days(1),
                recheck: Some(String::new()),
                then: vec![notify("again")],
            }),
        ),
        (
            "a value of another type",
            manual()
                .condition(r#"orders_30d > "many""#)
                .action(notify("x")),
        ),
        (
            "a double for an int",
            manual().condition("orders_30d > 1.5").action(notify("x")),
        ),
    ];
    let open = || {
        Aggregation::count("orders_by_customer")
            .filter(r#"status == "open""#)
            .within(Window::Days(30))
            .by("placed_at")
    };
    let spent = || Aggregation::sum("orders_by_customer", "total");
    let fact = |name: &str, formula: Formula| {
        manual()
            .fact(CalculatedFact::new(name, formula))
            .action(notify("x"))
    };
    let mut too_many = manual().action(notify("x"));
    for i in 0..=MOST_FACTS {
        too_many = too_many.fact(CalculatedFact::new(format!("n{i}"), open().into()));
    }
    let mut long = Formula::from(open());
    for _ in 0..MOST_TERMS {
        long = long + 1.0;
    }
    let cases = cases.into_iter().chain([
        (
            "a rule's own calculated fact, in its condition and its text",
            manual()
                .fact(CalculatedFact::new("open_30d", open().into()))
                .fact(CalculatedFact::new(
                    "average",
                    Formula::from(spent())
                        / (Formula::from(Aggregation::count("orders_by_customer")) + 1.0),
                ))
                .fact(CalculatedFact::new(
                    "latest",
                    Aggregation::last("orders_by_customer", "status")
                        .by("placed_at")
                        .into(),
                ))
                .condition(r#"open_30d >= 2 && average > 10.5 && latest == "open""#)
                .action(notify("{{open_30d}} open, {{latest}}")),
        ),
        (
            "every window and function",
            manual()
                .fact(CalculatedFact::new(
                    "a",
                    Aggregation::avg("orders_by_customer", "total")
                        .within(Window::Hours(24))
                        .by("placed_at")
                        .into(),
                ))
                .fact(CalculatedFact::new(
                    "b",
                    Aggregation::min("orders_by_customer", "placed_at")
                        .within(Window::SameWeekday(4))
                        .by("placed_at")
                        .into(),
                ))
                .fact(CalculatedFact::new(
                    "c",
                    Aggregation::max("district.customers_by_district", "name")
                        .filter("vip == true")
                        .into(),
                ))
                .action(notify("x")),
        ),
        ("a fact named as a field", fact("name", open().into())),
        (
            "a fact named as the application's",
            fact("orders_30d", open().into()),
        ),
        ("a fact named as no name", fact("open 30d", open().into())),
        ("a fact named now", fact("now", open().into())),
        (
            "a fact named as a reserved word",
            fact("null", open().into()),
        ),
        (
            "a fact named twice",
            manual()
                .fact(CalculatedFact::new("n", open().into()))
                .fact(CalculatedFact::new("n", spent().into()))
                .action(notify("x")),
        ),
        (
            "a list that is not there",
            fact("n", Aggregation::count("purchases").into()),
        ),
        (
            "a list of one row",
            fact("n", Aggregation::count("district").into()),
        ),
        (
            "a count of a field",
            fact(
                "n",
                serde_json::from_value(serde_json::json!({"aggregate": {
                    "function": "count", "list": "orders_by_customer", "field": "total"
                }}))
                .unwrap(),
            ),
        ),
        (
            "a sum of no field",
            fact(
                "n",
                serde_json::from_value(serde_json::json!({"aggregate": {
                    "function": "sum", "list": "orders_by_customer"
                }}))
                .unwrap(),
            ),
        ),
        (
            "a sum of a text",
            fact("n", Aggregation::sum("orders_by_customer", "status").into()),
        ),
        (
            "a field that is not there",
            fact("n", Aggregation::max("orders_by_customer", "price").into()),
        ),
        (
            "a window without a time",
            fact(
                "n",
                Aggregation::count("orders_by_customer")
                    .within(Window::Days(7))
                    .into(),
            ),
        ),
        (
            "a last without a time",
            fact("n", Aggregation::last("orders_by_customer", "total").into()),
        ),
        (
            "a time that is no moment",
            fact(
                "n",
                Aggregation::count("orders_by_customer")
                    .within(Window::Days(7))
                    .by("total")
                    .into(),
            ),
        ),
        (
            "a filter about what the rows do not have",
            fact(
                "n",
                Aggregation::count("orders_by_customer")
                    .filter("vip == true")
                    .into(),
            ),
        ),
        (
            "a filter with a value of another type",
            fact(
                "n",
                Aggregation::count("orders_by_customer")
                    .filter(r#"total > "x""#)
                    .into(),
            ),
        ),
        (
            "arithmetic over a text",
            fact(
                "n",
                Formula::from(Aggregation::max("orders_by_customer", "status"))
                    + Formula::from(open()),
            ),
        ),
        (
            "a fact of the row's own fields",
            manual()
                .fact(CalculatedFact::new(
                    "gap",
                    Formula::field("id") - Formula::field("district_id"),
                ))
                .fact(CalculatedFact::new("called", Formula::field("name")))
                .condition(r#"gap > 500.0 && called == "Ann""#)
                .action(notify("{{gap}}")),
        ),
        (
            "a field of the row that is not there",
            fact("n", Formula::field("credit") - Formula::field("id")),
        ),
        (
            "a field of the row through a relation",
            fact("n", Formula::field("district.name")),
        ),
        (
            "arithmetic over a text field of the row",
            fact("n", Formula::field("name") + 1.0),
        ),
        ("too many calculated facts", too_many),
        (
            "too many event types",
            Definition::new(
                "customers",
                Trigger::Event {
                    types: (0..=MOST_LISTED)
                        .map(|i| format!("customer.{i}.v1"))
                        .collect(),
                    key: EventKey::Subject,
                },
            )
            .action(notify("x")),
        ),
        (
            "too long a text of an input",
            manual().action(Action::Execute {
                operation: "hold".into(),
                input: serde_json::json!({"note": "x".repeat(check::LONGEST_TEXT + 1)}),
            }),
        ),
        (
            "too many keys of an input",
            manual().action(Action::Execute {
                operation: "hold".into(),
                input: serde_json::json!({"lines": [(0..=MOST_LISTED)
                    .map(|i| (format!("k{i}"), serde_json::Value::from(i)))
                    .collect::<serde_json::Map<_, _>>()]}),
            }),
        ),
        (
            "too long a key of an input",
            manual().action(Action::Execute {
                operation: "hold".into(),
                input: serde_json::json!({ "x".repeat(check::LONGEST_TEXT + 1): 1 }),
            }),
        ),
        (
            "too many variables",
            manual().action(Action::Send {
                channel: Channel::WhatsApp,
                to: "x".into(),
                content: Content::Template {
                    name: "t".into(),
                    language: None,
                    variables: (0..=MOST_LISTED)
                        .map(|i| Variable::new(i.to_string(), "v"))
                        .collect(),
                },
            }),
        ),
        (
            "too many blocks",
            manual().action(Action::Send {
                channel: Channel::Email,
                to: "x@y.z".into(),
                content: Content::Blocks {
                    subject: Some("s".into()),
                    body: vec![Block::Heading { text: "h".into() }; MOST_LISTED + 1],
                },
            }),
        ),
        (
            "too many rows",
            manual().action(Action::Notify {
                audience: "a".into(),
                content: NoticeContent::Blocks {
                    subject: "s".into(),
                    body: vec![Block::Table {
                        rows: vec![Row::new("l", "v"); MOST_LISTED + 1],
                    }],
                },
            }),
        ),
        (
            "a notice with no title",
            manual().action(Action::Notify {
                audience: "a".into(),
                content: NoticeContent::Text {
                    subject: " ".into(),
                    text: "t".into(),
                    html: None,
                },
            }),
        ),
        ("too long a formula", fact("n", long)),
    ]);
    let verdicts: Vec<serde_json::Value> = cases
        .into_iter()
        .map(|(case, definition)| {
            let refused = check(&definition, &facts, &[], Mode::Save(None, Thresholds::ANY), None).err();
            let part = refused.as_ref().map(Invalid::part);
            let code = refused.as_ref().map(Invalid::code);
            serde_json::json!({ "case": case, "definition": definition, "refused": part, "code": code })
        })
        .collect();
    let json = serde_json::to_string_pretty(&verdicts).unwrap();
    matches_contract(
        "fixtures/verdicts.ts",
        &format!(
            "// Generated by magic_automations' `the_package_refuses_what_the_crate_refuses`: \
             UPDATE_CONTRACT=1 rewrites it.\n\
             import type {{ Definition, InvalidCode }} from '../types.js'\n\n\
             export default {json} satisfies Array<{{ case: string; definition: Definition; refused: string | null; code: InvalidCode | null }}>\n"
        ),
    );
}

/// `docs` with each intra-doc link as the code it names: `` [`Engine::run`](super::Engine::run) ``
/// and `` [`Facts`] `` read `` `Engine::run` `` and `` `Facts` ``.
fn plain_links(docs: &str) -> String {
    let mut out = String::with_capacity(docs.len());
    let mut rest = docs;
    while let Some(start) = rest.find("[`") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find("`]") else {
            out.push_str(&rest[start..]);
            return out;
        };
        out.push_str(&after[..end + 1]);
        rest = &after[end + 2..];
        if rest.starts_with('(') {
            if let Some(close) = rest.find(')') {
                rest = &rest[close + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The package's types for what the crate serializes are these types,
/// generated: a field renamed, added or typed otherwise here changes them
/// there, and the package's type-check reads its fixtures against them.
#[test]
fn the_packages_types_are_generated_from_these() {
    let cfg = ts_rs::Config::new().with_large_int("number");
    let decls = [
        (Definition::docs(), Definition::decl(&cfg)),
        (Trigger::docs(), Trigger::decl(&cfg)),
        (CalculatedFact::docs(), CalculatedFact::decl(&cfg)),
        (SharedFact::docs(), SharedFact::decl(&cfg)),
        (Saving::docs(), Saving::decl(&cfg)),
        (Formula::docs(), Formula::decl(&cfg)),
        (Aggregation::docs(), Aggregation::decl(&cfg)),
        (Function::docs(), Function::decl(&cfg)),
        (Window::docs(), Window::decl(&cfg)),
        (EventKey::docs(), EventKey::decl(&cfg)),
        (Schedule::docs(), Schedule::decl(&cfg)),
        (SweepFires::docs(), SweepFires::decl(&cfg)),
        (TimeOfDay::docs(), TimeOfDay::decl(&cfg)),
        (Interval::docs(), Interval::decl(&cfg)),
        (Guards::docs(), Guards::decl(&cfg)),
        (QuietHours::docs(), QuietHours::decl(&cfg)),
        (AiCondition::docs(), AiCondition::decl(&cfg)),
        (Action::docs(), Action::decl(&cfg)),
        (Channel::docs(), Channel::decl(&cfg)),
        (Content::docs(), Content::decl(&cfg)),
        (NoticeContent::docs(), NoticeContent::decl(&cfg)),
        (Block::docs(), Block::decl(&cfg)),
        (Row::docs(), Row::decl(&cfg)),
        (Variable::docs(), Variable::decl(&cfg)),
        (RuleId::docs(), RuleId::decl(&cfg)),
        (JobId::docs(), JobId::decl(&cfg)),
        (RunId::docs(), RunId::decl(&cfg)),
        (Rule::docs(), Rule::decl(&cfg)),
        (RuleStatus::docs(), RuleStatus::decl(&cfg)),
        (Existing::docs(), Existing::decl(&cfg)),
        (Version::docs(), Version::decl(&cfg)),
        (Renamed::docs(), Renamed::decl(&cfg)),
        (Invalid::docs(), Invalid::decl(&cfg)),
        (InvalidCode::docs(), InvalidCode::decl(&cfg)),
        (Format::docs(), Format::decl(&cfg)),
        (WaitingApproval::docs(), WaitingApproval::decl(&cfg)),
        (LogEntry::docs(), LogEntry::decl(&cfg)),
        (Entry::docs(), Entry::decl(&cfg)),
        (Cause::docs(), Cause::decl(&cfg)),
        (Guard::docs(), Guard::decl(&cfg)),
        (Outcome::docs(), Outcome::decl(&cfg)),
        (Delivery::docs(), Delivery::decl(&cfg)),
        (CancelCause::docs(), CancelCause::decl(&cfg)),
        (RunOutcome::docs(), RunOutcome::decl(&cfg)),
        (Cost::docs(), Cost::decl(&cfg)),
        (Drafted::docs(), Drafted::decl(&cfg)),
        (DraftDefinition::docs(), DraftDefinition::decl(&cfg)),
        (Missing::docs(), Missing::decl(&cfg)),
        (MissingKind::docs(), MissingKind::decl(&cfg)),
        (Unlisted::docs(), Unlisted::decl(&cfg)),
        (UnlistedKind::docs(), UnlistedKind::decl(&cfg)),
        (Backtest::docs(), Backtest::decl(&cfg)),
        (Firing::docs(), Firing::decl(&cfg)),
        (Listing::docs(), Listing::decl(&cfg)),
        (Thresholds::docs(), Thresholds::decl(&cfg)),
        (ListedSubject::docs(), ListedSubject::decl(&cfg)),
        (ListedFact::docs(), ListedFact::decl(&cfg)),
        (FactKind::docs(), FactKind::decl(&cfg)),
        (FieldKind::docs(), FieldKind::decl(&cfg)),
        (ListedRelation::docs(), ListedRelation::decl(&cfg)),
        (ValueType::docs(), ValueType::decl(&cfg)),
    ];
    let mut text = "// Generated from magic_automations by its test \
         `the_packages_types_are_generated_from_these`: UPDATE_CONTRACT=1 rewrites it.\n"
        .to_owned();
    for (docs, decl) in decls {
        text.push('\n');
        // Rust's intra-doc links read as plain code in TypeScript.
        text.push_str(&plain_links(&docs.unwrap_or_default()));
        text.push_str("export ");
        text.push_str(&decl);
        text.push('\n');
    }
    matches_contract("types.ts", &text);
}

/// What a calculated fact of each subject of `base` can aggregate, as the
/// crate takes it: each list two relations deep at most — `offered` when
/// its last relation leads to many rows, the lists an editor offers — and,
/// by function, each field or keyed value of a row of it, through two
/// many-to-one relations at most, and each time a window goes by. The
/// package's pickers offer exactly these (`vue/src/core/formula.ts`).
fn aggregations(base: &Facts) -> String {
    let catalog = base.catalog();
    let listing = base.listing();
    let takes = |subject: &str, formula: Formula| {
        let mut facts = base.clone();
        facts.define(subject, "fact", formula).is_ok()
    };
    let fields_of = |element: &str| {
        let mut found = Vec::new();
        let mut level = vec![(element.to_owned(), String::new())];
        for depth in 0..=2 {
            let mut next = Vec::new();
            for (name, via) in &level {
                let at = catalog.subject(name).unwrap();
                let listed = listing.subjects.iter().find(|s| &s.name == name).unwrap();
                found.extend(
                    listed
                        .facts
                        .iter()
                        .filter(|f| matches!(f.kind, FactKind::Field | FactKind::Keyed))
                        .map(|f| format!("{via}{}", f.name)),
                );
                if depth == 2 {
                    continue;
                }
                for r in at.relations() {
                    if r.cardinality() == crate::Cardinality::ManyToOne {
                        next.push((r.target().to_owned(), format!("{via}{}.", r.name())));
                    }
                }
            }
            level = next;
        }
        found
    };
    let mut takes_all = Vec::new();
    for subject in catalog
        .subjects()
        .iter()
        .filter(|s| s.primary_key().is_some())
    {
        let mut lists = Vec::new();
        for first in subject.relations() {
            let many = first.cardinality() == crate::Cardinality::OneToMany;
            lists.push((first.name().to_owned(), many));
            for second in catalog.subject(first.target()).unwrap().relations() {
                let many = second.cardinality() == crate::Cardinality::OneToMany;
                lists.push((format!("{}.{}", first.name(), second.name()), many));
            }
        }
        for (list, offered) in lists {
            if !takes(subject.name(), Aggregation::count(&list).into()) {
                continue;
            }
            let element = catalog
                .walk(subject.name(), &list)
                .unwrap()
                .subject()
                .name()
                .to_owned();
            let fields = fields_of(&element);
            let times: Vec<&String> = fields
                .iter()
                .filter(|t| {
                    takes(
                        subject.name(),
                        Aggregation::count(&list)
                            .within(Window::Days(1))
                            .by(t)
                            .into(),
                    )
                })
                .collect();
            let by = |function: Function| -> Vec<&String> {
                fields
                    .iter()
                    .filter(|f| {
                        let a = match function {
                            Function::Sum => Aggregation::sum(&list, f),
                            Function::Avg => Aggregation::avg(&list, f),
                            Function::Min => Aggregation::min(&list, f),
                            Function::Max => Aggregation::max(&list, f),
                            _ => match times.first() {
                                Some(time) => Aggregation::last(&list, f).by(time),
                                None => return false,
                            },
                        };
                        takes(subject.name(), a.into())
                    })
                    .collect()
            };
            takes_all.push(serde_json::json!({
                "subject": subject.name(),
                "list": list,
                "offered": offered,
                "fields": {
                    "count": [],
                    "sum": by(Function::Sum),
                    "avg": by(Function::Avg),
                    "min": by(Function::Min),
                    "max": by(Function::Max),
                    "last": by(Function::Last),
                },
                "times": times,
            }));
        }
    }
    assert!(takes_all.iter().any(|t| t["offered"] == false));
    serde_json::to_string_pretty(&takes_all).unwrap()
}

/// [`aggregations`] as the fixture `file`.
fn aggregations_fixture(file: &str, json: &str) {
    matches_contract(
        &format!("fixtures/{file}.ts"),
        &format!(
            "// Generated by magic_automations' `what_an_aggregation_takes_is_what_the_editor_offers`: \
             UPDATE_CONTRACT=1 rewrites it.\n\
             import type {{ AggregateFunction }} from '../types.js'\n\n\
             export default {json} satisfies Array<{{\n  subject: string\n  list: string\n  offered: boolean\n  fields: Record<AggregateFunction, string[]>\n  times: string[]\n}}>\n"
        ),
    );
}

/// The facts of a catalogue whose customers and orders have values by
/// field, with a keyed value of each type an owner declares.
pub(crate) fn owned() -> Facts {
    use crate::{KeyedChoice, KeyedType, KeyedValue};
    let mut facts = Facts::new(crate::catalog::tests::with_values());
    let customer = |key: &str, ty| {
        KeyedValue::new("customer_values_by_customer", "field_id", key, "value", ty)
    };
    let uuid = |n: u8| format!("00000000-0000-4000-8000-0000000000{n:02}");
    for (name, value) in [
        (
            "tier",
            customer(
                &uuid(1),
                KeyedType::List(vec!["gold".into(), "silver".into()]),
            )
            .description("The customer's tier"),
        ),
        ("visits", customer(&uuid(2), KeyedType::Integer)),
        ("score", customer(&uuid(3), KeyedType::Decimal)),
        ("joined", customer(&uuid(4), KeyedType::Date)),
        ("trusted", customer(&uuid(5), KeyedType::Boolean)),
        ("code", customer(&uuid(6), KeyedType::Text)),
        (
            "segment",
            customer(
                &uuid(7),
                KeyedType::Choice(vec![
                    KeyedChoice::new(uuid(11), "Retail"),
                    KeyedChoice::new(uuid(12), "Wholesale"),
                ]),
            )
            .native()
            .description("The customer's segment"),
        ),
        ("noted", customer(&uuid(8), KeyedType::Present)),
    ] {
        facts.define_keyed("customers", name, value).unwrap();
    }
    facts
        .define_keyed(
            "orders",
            "express",
            KeyedValue::new(
                "order_values_by_order",
                "field_id",
                "1",
                "value",
                KeyedType::Boolean,
            ),
        )
        .unwrap();
    facts
}

#[test]
fn what_an_aggregation_takes_is_what_the_editor_offers() {
    aggregations_fixture("aggregations", &aggregations(&Facts::new(sample())));
    aggregations_fixture("owned_aggregations", &aggregations(&owned()));
}

/// An owner's facts are listed as the editor reads them: a keyed value of
/// each type, a list's options its values.
#[test]
fn the_package_lists_an_owners_facts_as_the_crate_does() {
    let facts = owned();
    let rule = Definition::new("orders", Trigger::Manual)
        .condition("customer.tier in ['gold'] && customer.visits > 2 && express")
        .action(Action::notify(
            "sales",
            "{{customer.code}}",
            "{{customer.joined}}",
        ));
    check(&rule, &facts, &[], Mode::Run, None).unwrap();
    fixture("owned_listing", "Listing", facts.listing());
}
