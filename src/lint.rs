use crate::model::{Cardinality, Table};
use crate::Catalog;
use std::collections::BTreeSet;
use std::fmt;

/// What the application means by a table that is audited and a table that
/// emits events — the database cannot tell either by itself, so the linter
/// asks.
///
/// A table's triggers are on [`Table`], for a convention a trigger declares
/// (an audit trigger, an outbox trigger). An event raised from code — a
/// `magic_events` `emit` in the writing transaction — leaves no mark in the
/// database: the application names those tables itself, as the
/// `lint_schema` example does.
pub trait Conventions {
    /// Whether changes to `table` are audited.
    fn is_audited(&self, table: &Table) -> bool;

    /// Whether changes to `table` emit an event an automation can be
    /// triggered by.
    fn emits(&self, table: &Table) -> bool;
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
    /// The table emits events and no subject reaches it — the role cannot
    /// read it, so no condition can look at the row an event is about.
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
}

impl Finding {
    /// What names this finding across runs, for [`Report::accept`]:
    /// `audited-without-event:<schema>.<table>`,
    /// `unreachable-emitter:<schema>.<table>`,
    /// `undescribed-column:<schema>.<table>.<column>`,
    /// `unindexed-foreign-key:<schema>.<table>.<constraint>`.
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
                write!(
                    f,
                    "{schema}.{table} emits events and the role cannot read it"
                )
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
    /// a key that names none is [`stale`](Report::stale).
    pub fn accept<I, S>(mut self, keys: I) -> Report
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let keys: BTreeSet<String> = keys.into_iter().map(|k| k.as_ref().to_owned()).collect();
        let found: BTreeSet<String> = self.findings.iter().map(Finding::key).collect();
        self.findings.retain(|f| !keys.contains(&f.key()));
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
    /// audited and what emits:
    ///
    /// - [`Finding::AuditedWithoutEvent`]: a table audited that emits
    ///   nothing;
    /// - [`Finding::UnreachableEmitter`]: a table that emits, and is no
    ///   subject;
    /// - [`Finding::UndescribedColumn`]: a field of a subject with no
    ///   comment;
    /// - [`Finding::UnindexedForeignKey`]: a relation between subjects whose
    ///   key no index of its table leads with.
    ///
    /// Reads nothing: what it lints is what the catalogue read.
    pub fn lint(&self, conventions: &dyn Conventions) -> Report {
        let mut findings = Vec::new();
        for t in &self.tables {
            let (schema, table) = (t.schema.clone(), t.name.clone());
            let emits = conventions.emits(t);
            if conventions.is_audited(t) && !emits {
                findings.push(Finding::AuditedWithoutEvent {
                    schema: schema.clone(),
                    table: table.clone(),
                });
            }
            if emits && !t.readable {
                findings.push(Finding::UnreachableEmitter { schema, table });
            }
        }
        for s in &self.subjects {
            for f in s.fields.iter().filter(|f| f.description.is_none()) {
                findings.push(Finding::UndescribedColumn {
                    schema: s.schema.clone(),
                    table: s.name.clone(),
                    column: f.name.clone(),
                });
            }
            for r in &s.relations {
                if r.cardinality == Cardinality::ManyToOne && !r.indexed {
                    findings.push(Finding::UnindexedForeignKey {
                        schema: s.schema.clone(),
                        table: s.name.clone(),
                        constraint: r.constraint.clone(),
                        columns: r.columns.clone(),
                    });
                }
            }
        }
        findings.sort();
        Report {
            findings,
            stale: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::tests::sample;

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
