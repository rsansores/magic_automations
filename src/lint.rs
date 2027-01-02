use crate::model::Table;
use crate::Catalog;
use std::collections::BTreeSet;
use std::fmt;

/// What the application means by a table that is audited and a table that
/// emits events — the database cannot tell either by itself, so the linter
/// asks.
///
/// A table's triggers are on [`Table`], for a convention a trigger declares
/// (an audit trigger, an outbox trigger). An event raised from code — a
/// `magic_events` `emit` in the writing transaction — names its type and
/// subject, and nothing ties it to the table it is about: the application
/// names those tables itself, as the `lint_schema` example does.
pub trait Conventions {
    /// Whether changes to `table` are audited.
    fn is_audited(&self, table: &Table) -> bool;

    /// Whether changes to `table` emit an event an automation can be
    /// triggered by.
    fn emits(&self, table: &Table) -> bool;

    /// Whether an automation may sweep `table`, or read it from a sweep: it
    /// must then note its changes, or a rule that reads it reads every row.
    /// None, unless told.
    fn is_swept(&self, _table: &Table) -> bool {
        false
    }
}

/// One thing the linter found that keeps the schema from serving its
/// automations well.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Finding {
    /// The table is audited and emits no event: a change worth a record is
    /// one no automation can be triggered by.
    AuditedWithoutEvent {
        /// The table's schema.
        schema: String,
        /// The table.
        table: String,
    },
    /// The table emits events and is no subject — the role cannot read it, or
    /// its name is no name a fact path can say — so no condition can look at
    /// the row an event is about.
    UnreachableEmitter {
        /// The table's schema.
        schema: String,
        /// The table.
        table: String,
    },
    /// A column the role can read has no comment, so its fact has no
    /// description.
    UndescribedColumn {
        /// The table's schema.
        schema: String,
        /// The table.
        table: String,
        /// The column.
        column: String,
    },
    /// A foreign key between two subjects that no index of its table leads
    /// with: a walk from a referenced row to the rows that reference it —
    /// every aggregation over the one-to-many relation — scans the table.
    UnindexedForeignKey {
        /// The schema of the table that holds the key.
        schema: String,
        /// The table that holds the key.
        table: String,
        /// The key's constraint.
        constraint: String,
        /// Its columns, in the key's order.
        columns: Vec<String>,
    },
    /// A readable table, column or relation whose name a fact path cannot
    /// say — a name is an ASCII letter or `_`, then letters, digits and `_`,
    /// and none of the words CEL reserves (`in`, `null`, `package`…) — and
    /// that the catalogue leaves out; a relation's is given up for its
    /// constraint's, when that is a name.
    InvalidName {
        /// The schema of its table.
        schema: String,
        /// Its table.
        table: String,
        /// The name.
        name: String,
    },
    /// Two fields or relations of a subject share a name — a column and a
    /// relation named after another column, or two relations — so no path
    /// could tell them apart: each relation among them is named after its
    /// constraint instead, or left out when that is taken too.
    NameTaken {
        /// The subject's schema.
        schema: String,
        /// The subject.
        table: String,
        /// The name they share.
        name: String,
    },
    /// A view the role can read is neither `security_barrier` nor
    /// `security_invoker`. Row-level security of the tables under a view
    /// applies as the view's owner, not as the role, unless the view is
    /// `security_invoker`; a view that filters by tenant itself needs
    /// `security_barrier`, or a condition of the automation's can be
    /// evaluated before its filter and see the rows it hides.
    UnguardedView {
        /// The view's schema.
        schema: String,
        /// The view.
        view: String,
    },
    /// Automations sweep the table, and nothing notes its changes: a rule
    /// that reads it reads all its rows, a page at a time.
    /// `magic_automations.watch_table` makes a table note them, and
    /// [`View::over`](crate::View::over) says which table a view's are.
    UnwatchedTable {
        /// The table's schema.
        schema: String,
        /// The table, or the view.
        table: String,
    },
    /// Automations sweep the table, and no index leads with its owner's
    /// column and its key, in the order it is walked in
    /// ([`View::walked_by`](crate::View::walked_by)): a page of a small
    /// owner's rows reads the others'.
    UnindexedWalk {
        /// The table's schema.
        schema: String,
        /// The table, or the view.
        table: String,
        /// The columns an index would lead with, in order; a view's, as the
        /// table under it names them.
        columns: Vec<String>,
    },
    /// Automations sweep the table, and which of its rows they see cannot be
    /// told from the rows themselves, for what a policy of it, or the view
    /// itself, asks: another table, the time, or a function the application
    /// did not say it tells of
    /// ([`Introspection::announces`](crate::Introspection::announces)). A
    /// rule that reads it reads all its rows.
    UntoldVisibility {
        /// The table's schema.
        schema: String,
        /// The table, or the view.
        table: String,
        /// What is asked.
        why: String,
    },
}

impl Finding {
    /// What names this finding across runs, for [`Report::accept`]:
    /// `audited-without-event:<schema>.<table>`,
    /// `unreachable-emitter:<schema>.<table>`,
    /// `undescribed-column:<schema>.<table>.<column>`,
    /// `unindexed-foreign-key:<schema>.<table>.<constraint>`,
    /// `invalid-name:<schema>.<table>.<name>`,
    /// `name-taken:<schema>.<table>.<name>`,
    /// `unguarded-view:<schema>.<view>`,
    /// `unwatched-table:<schema>.<table>`,
    /// `unindexed-walk:<schema>.<table>`,
    /// `untold-visibility:<schema>.<table>`.
    pub fn key(&self) -> String {
        match self {
            Finding::AuditedWithoutEvent { schema, table } => {
                format!("audited-without-event:{schema}.{table}")
            }
            Finding::UnreachableEmitter { schema, table } => {
                format!("unreachable-emitter:{schema}.{table}")
            }
            Finding::UndescribedColumn {
                schema,
                table,
                column,
            } => {
                format!("undescribed-column:{schema}.{table}.{column}")
            }
            Finding::UnindexedForeignKey {
                schema,
                table,
                constraint,
                ..
            } => format!("unindexed-foreign-key:{schema}.{table}.{constraint}"),
            Finding::InvalidName {
                schema,
                table,
                name,
            } => {
                format!("invalid-name:{schema}.{table}.{name}")
            }
            Finding::NameTaken {
                schema,
                table,
                name,
            } => {
                format!("name-taken:{schema}.{table}.{name}")
            }
            Finding::UnguardedView { schema, view } => {
                format!("unguarded-view:{schema}.{view}")
            }
            Finding::UnwatchedTable { schema, table } => {
                format!("unwatched-table:{schema}.{table}")
            }
            Finding::UnindexedWalk { schema, table, .. } => {
                format!("unindexed-walk:{schema}.{table}")
            }
            Finding::UntoldVisibility { schema, table, .. } => {
                format!("untold-visibility:{schema}.{table}")
            }
        }
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Finding::AuditedWithoutEvent { schema, table } => {
                write!(f, "{schema}.{table} is audited and emits no event")
            }
            Finding::UnreachableEmitter { schema, table } => {
                write!(f, "{schema}.{table} emits events and is no subject")
            }
            Finding::UndescribedColumn {
                schema,
                table,
                column,
            } => {
                write!(f, "{schema}.{table}.{column} has no comment")
            }
            Finding::UnindexedForeignKey {
                schema,
                table,
                constraint,
                columns,
            } => write!(
                f,
                "{schema}.{table}.{constraint} ({}) has no index that leads with its columns",
                columns.join(", ")
            ),
            Finding::InvalidName {
                schema,
                table,
                name,
            } => {
                write!(
                    f,
                    "{schema}.{table}: `{name}` is no name a fact path can say"
                )
            }
            Finding::NameTaken {
                schema,
                table,
                name,
            } => write!(
                f,
                "{schema}.{table}: `{name}` names more than one field or relation"
            ),
            Finding::UnguardedView { schema, view } => write!(
                f,
                "{schema}.{view} is a view neither security_barrier nor security_invoker"
            ),
            Finding::UnwatchedTable { schema, table } => {
                write!(f, "{schema}.{table} is swept and nothing notes its changes")
            }
            Finding::UnindexedWalk {
                schema,
                table,
                columns,
            } => write!(
                f,
                "{schema}.{table} is swept and has no index that leads with ({})",
                columns.join(", ")
            ),
            Finding::UntoldVisibility { schema, table, why } => write!(
                f,
                "{schema}.{table} is swept and which of its rows are seen cannot be told: \
                 {why}"
            ),
        }
    }
}

/// What the linter found: [`Report::accept`] the findings an application
/// lives with, and assert the rest away in a test.
///
/// ```no_run
/// # fn check(catalog: &magic_automations::Catalog, conventions: &dyn magic_automations::Conventions) {
/// catalog
///     .lint(conventions)
///     .accept(["undescribed-column:public.orders.legacy_ref"])
///     .assert_clean();
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    findings: Vec<Finding>,
    accepted: Vec<Finding>,
    stale: Vec<String>,
}

impl Report {
    /// What it found and was not accepted, in a stable order.
    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }

    /// The keys accepted that name no finding: what was fixed since, to
    /// take off the list.
    pub fn stale(&self) -> &[String] {
        &self.stale
    }

    /// Takes off the findings whose [`key`](Finding::key) is one of `keys`;
    /// a key that names no finding of the lint, accepted or not, is
    /// [`stale`](Report::stale).
    pub fn accept<I, S>(mut self, keys: I) -> Report
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let keys: BTreeSet<String> = keys.into_iter().map(|k| k.as_ref().to_owned()).collect();
        let (accepted, kept) = self
            .findings
            .into_iter()
            .partition(|f| keys.contains(&f.key()));
        self.findings = kept;
        self.accepted.extend::<Vec<Finding>>(accepted);
        let found: BTreeSet<String> = self.accepted.iter().map(Finding::key).collect();
        self.stale
            .extend(keys.into_iter().filter(|k| !found.contains(k)));
        self.stale.sort();
        self.stale.dedup();
        self
    }

    /// Whether nothing is left: no finding, no stale acceptance.
    pub fn is_clean(&self) -> bool {
        self.findings.is_empty() && self.stale.is_empty()
    }

    /// Panics, listing them, when anything is left.
    #[track_caller]
    pub fn assert_clean(&self) {
        assert!(self.is_clean(), "the schema lint found:\n{self}");
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for finding in &self.findings {
            writeln!(f, "- {finding} [{}]", finding.key())?;
        }
        for key in &self.stale {
            writeln!(f, "- accepted and not found: {key}")?;
        }
        Ok(())
    }
}

impl Catalog {
    /// Lints the schema for its automations, with what `conventions` say is
    /// audited, what emits and what is swept:
    ///
    /// - [`Finding::AuditedWithoutEvent`]: a table audited that emits
    ///   nothing;
    /// - [`Finding::UnreachableEmitter`]: a table that emits, and is no
    ///   subject;
    /// - [`Finding::UndescribedColumn`]: a field of a subject with no
    ///   comment;
    /// - [`Finding::UnindexedForeignKey`]: a key between subjects no index
    ///   of its table leads with;
    /// - [`Finding::InvalidName`] and [`Finding::NameTaken`]: what the
    ///   catalogue left out, or named after its constraint, for its name;
    /// - [`Finding::UnguardedView`]: a view of the subjects that is neither
    ///   `security_barrier` nor `security_invoker`;
    /// - [`Finding::UnwatchedTable`]: a subject swept whose changes nothing
    ///   notes;
    /// - [`Finding::UnindexedWalk`] and [`Finding::UntoldVisibility`]: one
    ///   whose changes are noted, and that no index serves the walk of, or
    ///   that is seen by more than its own rows say.
    ///
    /// Reads nothing: what it lints is what the catalogue read.
    pub fn lint(&self, conventions: &dyn Conventions) -> Report {
        let mut findings = self.findings.clone();
        for t in &self.tables {
            if t.subject && conventions.is_swept(t) {
                findings.extend(t.unswept.iter().cloned());
            }
            let (schema, table) = (t.schema.clone(), t.name.clone());
            let emits = conventions.emits(t);
            if conventions.is_audited(t) && !emits {
                findings.push(Finding::AuditedWithoutEvent {
                    schema: schema.clone(),
                    table: table.clone(),
                });
            }
            if emits && !t.subject {
                findings.push(Finding::UnreachableEmitter { schema, table });
            }
        }
        findings.sort();
        Report {
            findings,
            accepted: Vec::new(),
            stale: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::tests::{sample, swept, watch};
    use crate::catalog::RawDetail;
    use crate::model::Visible;

    struct Named {
        audited: &'static [&'static str],
        emitting: &'static [&'static str],
    }

    impl Conventions for Named {
        fn is_audited(&self, table: &Table) -> bool {
            self.audited.contains(&table.name())
        }
        fn emits(&self, table: &Table) -> bool {
            self.emitting.contains(&table.name())
        }
    }

    #[test]
    fn an_audited_table_must_emit_and_an_emitting_one_be_readable() {
        let catalog = sample();
        let conventions = Named {
            audited: &["orders", "customers"],
            emitting: &["orders", "payouts"],
        };
        let report = catalog.lint(&conventions);
        assert_eq!(
            report.findings(),
            [
                Finding::AuditedWithoutEvent {
                    schema: "public".into(),
                    table: "customers".into(),
                },
                Finding::UnreachableEmitter {
                    schema: "public".into(),
                    table: "payouts".into(),
                },
            ]
        );
    }

    #[test]
    fn an_accepted_finding_goes_and_an_acceptance_that_names_none_stays() {
        let conventions = Named {
            audited: &["customers"],
            emitting: &[],
        };
        let report = sample().lint(&conventions);
        assert!(!report.is_clean());
        let accepted = report
            .clone()
            .accept(["audited-without-event:public.customers"]);
        assert!(accepted.is_clean());
        accepted.assert_clean();
        let again = accepted.accept(["audited-without-event:public.customers"]);
        assert!(again.is_clean(), "{again}");

        let stale = report.accept([
            "audited-without-event:public.customers",
            "undescribed-column:public.orders.x",
        ]);
        assert!(stale.findings().is_empty());
        assert_eq!(stale.stale(), ["undescribed-column:public.orders.x"]);
        assert_eq!(
            stale.to_string(),
            "- accepted and not found: undescribed-column:public.orders.x\n"
        );
    }

    /// Automations sweep every table there is.
    struct Swept;

    impl Conventions for Swept {
        fn is_audited(&self, _: &Table) -> bool {
            false
        }
        fn emits(&self, _: &Table) -> bool {
            false
        }
        fn is_swept(&self, _: &Table) -> bool {
            true
        }
    }

    #[test]
    fn a_subject_swept_must_note_its_changes() {
        let keys = |catalog: &Catalog, conventions: &dyn Conventions| -> Vec<String> {
            let report = catalog.lint(conventions);
            report.findings().iter().map(Finding::key).collect()
        };
        // The payouts are no subject: no automation reads them.
        assert_eq!(
            keys(&sample(), &Swept),
            [
                "unwatched-table:public.customers",
                "unwatched-table:public.districts",
                "unwatched-table:public.orders",
                "unwatched-table:public.transfers",
            ]
        );
        // Nothing is swept unless the application says so.
        let quiet = Named {
            audited: &[],
            emitting: &[],
        };
        assert!(keys(&sample(), &quiet).is_empty());
    }

    #[test]
    fn a_subject_watched_is_linted_for_its_walk_and_for_who_sees_it() {
        let detail = RawDetail {
            watch: Some(watch()),
            visible: Visible {
                untold: Some("a policy reads public.b".into()),
                ..Visible::default()
            },
            ..RawDetail::default()
        };
        assert_eq!(
            swept(detail).lint(&Swept).to_string(),
            "- public.a is swept and has no index that leads with (tenant_id, id) \
             [unindexed-walk:public.a]\n\
             - public.a is swept and which of its rows are seen cannot be told: \
             a policy reads public.b [untold-visibility:public.a]\n"
        );
        let detail = RawDetail {
            watch: Some(watch()),
            indexes: vec![vec!["tenant_id".into(), "id".into()]],
            ..RawDetail::default()
        };
        swept(detail).lint(&Swept).assert_clean();
    }

    #[test]
    #[should_panic(
        expected = "- public.customers is audited and emits no event [audited-without-event:public.customers]"
    )]
    fn a_report_with_findings_is_not_clean() {
        let conventions = Named {
            audited: &["customers"],
            emitting: &[],
        };
        sample().lint(&conventions).assert_clean();
    }
}
