//! How a sweep finds its rows: what its condition reads, whether the
//! changes of all of it are noted, and the watch that has them noted
//! (`watch_table` of the engine's schema).
//!
//! A rule is read whole, a page at a time, until its tables are watched for
//! certain and it was walked once since: every doubt leaves it so.

use super::notes::{limit, LONGEST_READ};
use super::run::{prepare_query, Course};
use super::{check, Definition, Engine, Error, Rule, RuleId, RunId, RunOutcome};
use crate::sources::Sources;
use crate::until::Timing;
use crate::value::clamped;
use crate::{Facts, Query};
use sqlx::{PgConnection, Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

/// What a plan is derived by: raised when the same rule comes to another, so
/// that each is watched and walked anew.
pub(crate) const PLAN: u32 = 1;

/// How often an engine says it runs, at most.
const BEAT: Duration = Duration::from_secs(60);

/// How many rows one statement takes away.
const BATCH: i64 = 10_000;

/// What a run reads its rule with, resolved once: the shared and the owner's
/// facts as they are when it begins.
pub(crate) struct Lens {
    pub(crate) facts: Facts,
    /// The facts the rule's texts read.
    pub(crate) paths: Vec<String>,
    /// Those of them written as days.
    pub(crate) days: Vec<String>,
}

impl Lens {
    /// Of the condition alone: what the plan, the lifts and the keys are
    /// written from.
    pub(crate) fn condition<'l>(&'l self, definition: &Definition) -> Result<Query<'l>, Error> {
        let condition = definition.condition.as_deref();
        prepare_query(&self.facts, definition, condition, &[], None)
    }

    /// Of the condition and every fact the rule's texts read: what a page is
    /// read with.
    pub(crate) fn page<'l>(&'l self, definition: &Definition) -> Result<Query<'l>, Error> {
        let condition = definition.condition.as_deref();
        prepare_query(&self.facts, definition, condition, &self.paths, None)
    }
}

/// How a rule's rows are found.
#[derive(Debug)]
pub(crate) enum Way {
    /// By what changes in its tables, once they are watched.
    Noted(Plan),
    /// Read whole, and why.
    Walked(String),
}

/// What a rule's tables are watched for.
#[derive(Debug)]
pub(crate) struct Plan {
    /// All that decides which rows the rule finds, as text: another one is
    /// watched and walked anew.
    pub(crate) print: String,
    pub(crate) sources: Sources,
    /// Of each node of `sources`, in order.
    pub(crate) watched: Vec<WatchedNode>,
}

/// What of a table is noted for a place it is read at, in the names of the
/// table itself.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct WatchedNode {
    /// What its triggers call the table.
    pub(crate) source: String,
    /// The columns its rows are reached by.
    pub(crate) columns: Vec<String>,
    /// Those whose change is noted.
    pub(crate) compared: Vec<String>,
}

/// Whether a rule's changes are noted for certain, and whether they are all
/// there is to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Watched {
    pub(crate) sure: bool,
    pub(crate) noted: bool,
}

impl Watched {
    const NOT: Watched = Watched {
        sure: false,
        noted: false,
    };
}

/// How the rows of `definition`, whose condition is `query`'s, are found, the
/// application's own code being at `revision`.
pub(crate) fn plan(query: &Query<'_>, definition: &Definition, revision: Option<&str>) -> Way {
    planned(query, definition, revision).map_or_else(Way::Walked, Way::Noted)
}

fn planned(
    query: &Query<'_>,
    definition: &Definition,
    revision: Option<&str>,
) -> Result<Plan, String> {
    if let Timing::Unknown(why) = query.timing(&definition.time_zone) {
        return Err(why);
    }
    let sources = query.sources();
    if sources.registered && revision.is_none() {
        return Err("it reads a registered fact, and the engine has no revision".to_owned());
    }
    let catalog = query.facts.catalog();
    let subject = |name: &str| catalog.subject(name).expect("a subject of the catalogue");
    let mut watched = Vec::with_capacity(sources.nodes.len());
    let mut visible = Vec::new();
    for node in &sources.nodes {
        let of = subject(&node.subject);
        let name = of.name();
        let watch = of
            .watch
            .as_ref()
            .ok_or_else(|| format!("nothing notes the changes of {name}"))?;
        if let Some(why) = &of.visible.untold {
            return Err(format!(
                "which rows of {name} it sees cannot be told: {why}"
            ));
        }
        if node.link.is_empty() {
            return Err(format!("{name} has no key"));
        }
        let parent = node.parent.map(|p| subject(&sources.nodes[p].subject));
        let links = node.link.iter().map(|column| (of, column));
        let joined = node
            .parent_columns
            .iter()
            .filter_map(|c| Some((parent?, c)));
        for (of, column) in links.chain(joined) {
            if of.field(column).is_none_or(|f| f.declared.is_none()) {
                return Err(format!(
                    "the role may not name the type of {}.{column}",
                    of.name()
                ));
            }
        }
        let mut columns = Vec::with_capacity(node.link.len());
        for column in &node.link {
            let of_table = watch.column(column);
            if of_table.is_empty() {
                return Err(format!("{name} makes its column {column} itself"));
            }
            columns.push(of_table.to_owned());
        }
        // One the view makes itself is of columns that are among those that
        // decide what is seen.
        let reads = node.reads.iter().map(|column| watch.column(column));
        let compared: BTreeSet<&str> = reads
            .chain(of.visible.columns.iter().map(String::as_str))
            .filter(|column| !column.is_empty())
            .collect();
        watched.push(WatchedNode {
            source: watch.source.clone(),
            columns,
            compared: compared.into_iter().map(str::to_owned).collect(),
        });
        visible.push(&of.visible.rules);
    }
    let print = serde_json::json!({
        "plan": PLAN,
        "revision": revision,
        "subject": definition.subject,
        "condition": definition.condition,
        "time_zone": definition.time_zone,
        "sources": sources,
        "watched": watched,
        "visible": visible,
    })
    .to_string();
    Ok(Plan {
        print,
        sources,
        watched,
    })
}

/// What a link is watched for.
#[derive(Debug, Default)]
struct Minded<'p> {
    compared: BTreeSet<&'p str>,
    /// The nodes read by it.
    nodes: Vec<usize>,
}

/// The links a plan is watched by, in the order they are locked in: by
/// table, then by columns.
fn links(watched: &[WatchedNode]) -> BTreeMap<(&str, &[String]), Minded<'_>> {
    let mut links: BTreeMap<_, Minded<'_>> = BTreeMap::new();
    for (i, node) in watched.iter().enumerate() {
        let link = (node.source.as_str(), node.columns.as_slice());
        let minded = links.entry(link).or_default();
        let compared = node.compared.iter().map(String::as_str);
        minded.compared.extend(compared);
        minded.nodes.push(i);
    }
    links
}

/// The node of each place of `rule`'s plan, by `watching.id`.
pub(crate) async fn places(
    conn: &mut PgConnection,
    rule: RuleId,
) -> Result<HashMap<i64, usize>, sqlx::Error> {
    let places: Vec<(i64, i32)> =
        sqlx::query_as("SELECT id, node FROM magic_automations.watching WHERE rule_id = $1")
            .bind(rule.0)
            .fetch_all(conn)
            .await?;
    let places = places.into_iter();
    Ok(places
        .filter_map(|(id, node)| Some((id, usize::try_from(node).ok()?)))
        .collect())
}

impl Engine {
    /// What `definition` of `rule` is read with now, checked as a run checks
    /// it.
    pub(crate) async fn lens(&self, rule: &Rule, definition: &Definition) -> Result<Lens, Error> {
        let shared = self.shared_now(&rule.owner).await?;
        let owned = self.owned_now(&rule.owner).await?;
        let facts = self.facts_for(&owned);
        let (reads, facts) = check::check(
            definition,
            &facts,
            &shared,
            check::Mode::Run,
            self.0.executor.as_deref(),
        )?;
        Ok(Lens {
            facts: facts.into_owned(),
            paths: reads.paths,
            days: reads.days,
        })
    }

    /// Says that an engine runs, for the application's tables to note their
    /// changes: before anything that counts on them. One that none said for
    /// half an hour may have gone unheard, and its changes unnoted: every
    /// watch is forgotten, and each rule is watched and walked anew.
    pub(crate) async fn beat(&self) -> Result<(), Error> {
        if !self.0.beats.beaten.passed(BEAT) {
            return Ok(());
        }
        const BEATS: &str = "UPDATE magic_automations.engine SET beat_at = now() \
                             WHERE id = 1 AND beat_at > now() - interval '30 minutes'";
        let mut tx = self.pool().begin().await?;
        limit(&mut tx, LONGEST_READ).await?;
        if sqlx::query(BEATS).execute(&mut *tx).await?.rows_affected() == 0 {
            sqlx::query("SELECT id FROM magic_automations.engine WHERE id = 1 FOR UPDATE")
                .execute(&mut *tx)
                .await?;
            // Another process may have said it meanwhile, and forgotten them.
            if sqlx::query(BEATS).execute(&mut *tx).await?.rows_affected() == 0 {
                sqlx::query(
                    "UPDATE magic_automations.rules \
                     SET plan = NULL, watch_since = NULL, watch_on = false, noted = false, \
                         walk = NULL \
                     WHERE plan IS NOT NULL",
                )
                .execute(&mut *tx)
                .await?;
                sqlx::query("DELETE FROM magic_automations.watching")
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("UPDATE magic_automations.engine SET beat_at = now() WHERE id = 1")
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        self.0.beats.beaten.mark();
        Ok(())
    }

    /// Has the tables of `rule`, whose lease `run` holds, watched for what
    /// `way` says: whether its changes are noted for certain, and whether
    /// they are all there is to read. Nothing of either for a rule no longer
    /// `run`'s, or saved anew since it was read.
    ///
    /// For a run with no turn of its own, a baseline's: it waits for a slot
    /// where there is much to take away.
    pub(crate) async fn watched(
        &self,
        rule: &Rule,
        run: RunId,
        way: &Way,
    ) -> Result<Watched, Error> {
        let watched = self.watches(rule, run, way, None).await?;
        // Unreached: only a sweep gives a turn back, and may end there.
        Ok(watched.unwrap_or(Watched::NOT))
    }

    /// The same for a sweep, which gives its turn back while there is much to
    /// take away: why the run ends, if it does.
    pub(crate) async fn watched_by(
        &self,
        course: &mut Course<'_>,
        way: &Way,
    ) -> Result<Result<Watched, RunOutcome>, Error> {
        let (rule, run) = (course.rule, course.run);
        self.watches(rule, run, way, Some(course)).await
    }

    async fn watches(
        &self,
        rule: &Rule,
        run: RunId,
        way: &Way,
        course: Option<&mut Course<'_>>,
    ) -> Result<Result<Watched, RunOutcome>, Error> {
        let (plan, mut drawn, mut on, waits): (Option<String>, bool, bool, bool) = sqlx::query_as(
            "SELECT plan, \
                    COALESCE(watch_since < pg_snapshot_xmax(pg_current_snapshot()), false), \
                    watch_on, \
                    EXISTS (SELECT 1 FROM magic_automations.spread s WHERE s.rule_id = r.id) \
             FROM magic_automations.rules r WHERE id = $1",
        )
        .bind(rule.id.0)
        .fetch_one(self.pool())
        .await?;
        let next = match way {
            Way::Walked(why) => {
                if plan.is_some() {
                    tracing::info!(rule = %rule.id, "automations: a rule's rows are all read from here on: {why}");
                    if let Some(tx) = self.unwatched(rule, run).await? {
                        tx.commit().await?;
                    }
                }
                // What was noted for it means nothing any more; left there,
                // it would have each walk begin again at the first row. Also
                // when a run before ended between the two.
                if plan.is_some() || waits {
                    // Its lease lost, what the run does next finds why.
                    let _ = self.clear_spread(rule, run).await?;
                }
                return Ok(Ok(Watched::NOT));
            }
            Way::Noted(next) => next,
        };
        if plan.as_deref() != Some(next.print.as_str()) {
            match self.publish(rule, run, next, course).await? {
                Ok(true) => {}
                Ok(false) => return Ok(Ok(Watched::NOT)),
                Err(ended) => return Ok(Err(ended)),
            }
            (drawn, on) = (false, false);
        }
        if !drawn {
            // In a transaction begun once the watch was committed: whoever
            // wrote without seeing it has a lower id.
            let mut tx = self.keeping().await?;
            let drew = sqlx::query(
                "UPDATE magic_automations.rules \
                 SET watch_since = pg_current_xact_id(), watch_on = false, noted = false \
                 WHERE id = $1 AND sweep_run = $2 AND version = $3 AND plan IS NOT NULL",
            )
            .bind(rule.id.0)
            .bind(run.0)
            .bind(rule.version)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            if drew.rows_affected() == 0 {
                return Ok(Ok(Watched::NOT));
            }
            on = false;
        }
        if !on {
            // Every transaction before the draw ended.
            let mut tx = self.keeping().await?;
            sqlx::query(
                "UPDATE magic_automations.rules SET watch_on = true \
                 WHERE id = $1 AND sweep_run = $2 AND version = $3 AND NOT watch_on \
                   AND watch_since <= pg_snapshot_xmin(pg_current_snapshot())",
            )
            .bind(rule.id.0)
            .bind(run.0)
            .bind(rule.version)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        }
        let every = self.0.settings.review_every;
        let overdue = every.and_then(|every| self.now().checked_sub(every));
        let (sure, noted): (bool, bool) = sqlx::query_as(
            "SELECT watch_on, \
                    noted AND NOT COALESCE(walked_at <= $2::timestamptz, false) \
                    AND NOT EXISTS (SELECT 1 FROM magic_automations.spread s \
                                    WHERE s.rule_id = r.id AND s.place = 0) \
             FROM magic_automations.rules r WHERE id = $1",
        )
        .bind(rule.id.0)
        .bind(overdue.map(clamped))
        .fetch_one(self.pool())
        .await?;
        Ok(Ok(Watched { sure, noted }))
    }

    /// A transaction in which `rule` is watched for nothing, its row locked;
    /// none when it is no longer `run`'s, or was saved anew.
    async fn unwatched(
        &self,
        rule: &Rule,
        run: RunId,
    ) -> Result<Option<Transaction<'static, Postgres>>, sqlx::Error> {
        let mut tx = self.keeping().await?;
        let cleared = sqlx::query(
            "UPDATE magic_automations.rules \
             SET plan = NULL, watch_since = NULL, watch_on = false, noted = false, walk = NULL \
             WHERE id = $1 AND sweep_run = $2 AND version = $3",
        )
        .bind(rule.id.0)
        .bind(run.0)
        .bind(rule.version)
        .execute(&mut *tx)
        .await?;
        if cleared.rows_affected() == 0 {
            return Ok(None);
        }
        sqlx::query("DELETE FROM magic_automations.watching WHERE rule_id = $1")
            .bind(rule.id.0)
            .execute(&mut *tx)
            .await?;
        Ok(Some(tx))
    }

    /// Has the changes `plan` minds noted for `rule`, rather than those of
    /// the plan before: whether it did, or why the run ends. A run that ends
    /// half way leaves no plan, and the next begins again.
    async fn publish(
        &self,
        rule: &Rule,
        run: RunId,
        plan: &Plan,
        mut course: Option<&mut Course<'_>>,
    ) -> Result<Result<bool, RunOutcome>, Error> {
        let Some(tx) = self.unwatched(rule, run).await? else {
            return Ok(Ok(false));
        };
        tx.commit().await?;
        if self.clear_spread(rule, run).await?.is_some() {
            return Ok(Ok(false));
        }
        // As long as the table, maybe, and of another subject's keys: a batch
        // a turn, for others to read between two.
        loop {
            let _slot = match course {
                Some(_) => None,
                None => Some(self.0.turns.slot(self.pool()).await),
            };
            let Some(mut tx) = self.held_as_read(rule, run).await? else {
                return Ok(Ok(false));
            };
            let gone = sqlx::query(
                "DELETE FROM magic_automations.due WHERE ctid = ANY (ARRAY( \
                     SELECT ctid FROM magic_automations.due WHERE rule_id = $1 LIMIT $2))",
            )
            .bind(rule.id.0)
            .bind(BATCH)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            if gone.rows_affected() < BATCH.unsigned_abs() {
                break;
            }
            if let Some(course) = course.as_deref_mut() {
                course.used = true;
                if let Some(ended) = self.turn_over(course, Duration::ZERO).await? {
                    return Ok(Err(ended));
                }
            }
        }
        let Some(mut tx) = self.held_as_read(rule, run).await? else {
            return Ok(Ok(false));
        };
        sqlx::query("UPDATE magic_automations.rules SET plan = $2 WHERE id = $1")
            .bind(rule.id.0)
            .bind(&plan.print)
            .execute(&mut *tx)
            .await?;
        for ((source, columns), minded) in links(&plan.watched) {
            let compared: Vec<&str> = minded.compared.into_iter().collect();
            let link: i32 = sqlx::query_scalar(
                "INSERT INTO magic_automations.links (source, columns, compared) \
                 VALUES ($1, $2, ARRAY(SELECT DISTINCT c FROM unnest($3::text[]) c ORDER BY 1)) \
                 ON CONFLICT (source, columns) DO UPDATE SET compared = ARRAY( \
                     SELECT DISTINCT c FROM unnest(links.compared || excluded.compared) c \
                      ORDER BY 1) \
                 RETURNING id",
            )
            .bind(source)
            .bind(columns)
            .bind(compared)
            .fetch_one(&mut *tx)
            .await?;
            for node in minded.nodes {
                sqlx::query(
                    "INSERT INTO magic_automations.watching \
                         (rule_id, node, link_id, owner, compared) \
                     VALUES ($1, $2, $3, $4, $5)",
                )
                .bind(rule.id.0)
                .bind(i32::try_from(node).unwrap_or(i32::MAX))
                .bind(link)
                .bind(&rule.owner)
                .bind(&plan.watched[node].compared)
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        Ok(Ok(true))
    }

    /// A transaction that holds `rule`'s row, which is `run`'s and as it was
    /// read; none when it no longer is.
    async fn held_as_read(
        &self,
        rule: &Rule,
        run: RunId,
    ) -> Result<Option<Transaction<'static, Postgres>>, sqlx::Error> {
        let mut tx = self.keeping().await?;
        let held = sqlx::query(
            "SELECT id FROM magic_automations.rules \
             WHERE id = $1 AND sweep_run = $2 AND version = $3 FOR NO KEY UPDATE",
        )
        .bind(rule.id.0)
        .bind(run.0)
        .bind(rule.version)
        .fetch_optional(&mut *tx)
        .await?;
        Ok(held.map(|_| tx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::tests::{sample, swept, watch};
    use crate::catalog::RawDetail;
    use crate::engine::Trigger;
    use crate::model::{Visible, Watch};
    use crate::{Aggregation, Catalog, Value, ValueType};

    /// [`sample`], each of its tables noting its changes and its columns'
    /// types all named.
    fn noted() -> Catalog {
        let mut catalog = sample();
        for subject in &mut catalog.subjects {
            subject.watch = Some(Watch {
                source: format!("public.{}", subject.name),
                table: subject.name.clone(),
                ..watch()
            });
            for field in &mut subject.fields {
                field.declared = Some("\"pg_catalog\".\"text\"".into());
            }
        }
        catalog
    }

    fn rule(subject: &str, condition: &str) -> Definition {
        Definition::new(subject, Trigger::sweep("daily 09:00".parse().unwrap()))
            .condition(condition)
    }

    fn way(facts: &Facts, definition: &Definition, revision: Option<&str>) -> Way {
        let condition = definition.condition.as_deref();
        let query = prepare_query(facts, definition, condition, &[], None).unwrap();
        plan(&query, definition, revision)
    }

    fn plan_of(facts: &Facts, definition: &Definition) -> Plan {
        match way(facts, definition, None) {
            Way::Noted(plan) => plan,
            Way::Walked(why) => panic!("walked: {why}"),
        }
    }

    fn why(facts: &Facts, definition: &Definition) -> String {
        match way(facts, definition, None) {
            Way::Walked(why) => why,
            Way::Noted(plan) => panic!("noted: {plan:?}"),
        }
    }

    #[test]
    fn a_rule_over_watched_tables_is_noted_by_each_it_reads() {
        let mut catalog = noted();
        let customers = catalog.subjects.iter_mut().find(|s| s.name == "customers");
        customers.unwrap().visible = Visible {
            columns: BTreeSet::from(["archived_at".to_owned()]),
            rules: vec!["(archived_at IS NULL)".into()],
            untold: None,
        };
        let facts = Facts::new(catalog);
        let definition = rule("orders", "customer.name == 'Ann' && total > 10.0");
        let plan = plan_of(&facts, &definition);
        let node = |source: &str, columns: &[&str], compared: &[&str]| WatchedNode {
            source: source.into(),
            columns: columns.iter().map(|c| (*c).to_owned()).collect(),
            compared: compared.iter().map(|c| (*c).to_owned()).collect(),
        };
        assert_eq!(
            plan.watched,
            [
                node("public.orders", &["id"], &["customer_id", "id", "total"]),
                // What decides which are seen is minded wherever it is read.
                node("public.customers", &["id"], &["archived_at", "id", "name"]),
            ]
        );
    }

    #[test]
    fn a_plan_is_another_when_what_decides_its_rows_is() {
        let facts = Facts::new(noted());
        let definition = rule("orders", "total > 10.0");
        let print = |definition: &Definition| plan_of(&facts, definition).print;
        let first = print(&definition);
        assert_eq!(print(&definition), first);
        let mut told = definition.clone();
        told.guards.max_per_run = Some(1);
        assert_eq!(print(&told), first, "its guards find no row");
        assert_ne!(print(&rule("orders", "total > 11.0")), first);
        assert_ne!(print(&definition.clone().time_zone("-06:00")), first);

        let mut catalog = noted();
        for subject in &mut catalog.subjects {
            subject.visible.rules = vec!["(tenant = 1)".into()];
        }
        assert_ne!(plan_of(&Facts::new(catalog), &definition).print, first);
        match way(&facts, &definition, Some("2")) {
            Way::Noted(plan) => assert_ne!(plan.print, first),
            Way::Walked(why) => panic!("{why}"),
        }
    }

    #[test]
    fn whatever_cannot_be_told_has_every_row_read() {
        let orders = rule("orders", "customer.name == 'Ann'");
        assert!(why(&Facts::new(sample()), &orders).contains("nothing notes"));

        let change = |change: fn(&mut crate::Subject)| {
            let mut catalog = noted();
            let customers = catalog.subjects.iter_mut().find(|s| s.name == "customers");
            change(customers.unwrap());
            why(&Facts::new(catalog), &orders)
        };
        let untold = change(|s| s.visible.untold = Some("a policy reads members".into()));
        assert!(untold.contains("a policy reads members"), "{untold}");
        let unnamed = change(|s| s.fields.iter_mut().for_each(|f| f.declared = None));
        assert!(unnamed.contains("customers.id"), "{unnamed}");
        let made = change(|s| {
            let watch = s.watch.as_mut().unwrap();
            watch.columns = BTreeMap::from([("id".to_owned(), String::new())]);
        });
        assert!(made.contains("itself"), "{made}");

        let timed = rule("orders", "int(now) - int(placed_at) > 3");
        let timed = why(&Facts::new(noted()), &timed);
        assert!(timed.contains("now"), "{timed}");
    }

    #[test]
    fn a_registered_fact_is_told_of_by_a_revision() {
        let mut facts = Facts::new(noted());
        facts
            .register_fact("orders", "band", ValueType::Int, &["total"], |_| {
                Value::Int(1)
            })
            .unwrap();
        let definition = rule("orders", "band > 0");
        assert!(why(&facts, &definition).contains("revision"));
        assert!(matches!(way(&facts, &definition, Some("1")), Way::Noted(_)));
    }

    #[test]
    fn places_of_one_link_share_it_and_what_it_compares() {
        let facts = Facts::new(noted());
        let both = "origin.name == 'North' || destination.id == 3";
        let plan = plan_of(&facts, &rule("transfers", both));
        assert_eq!(plan.watched.len(), 3);
        let links = links(&plan.watched);
        assert_eq!(links.len(), 2);
        let ((source, columns), minded) = links.first_key_value().unwrap();
        assert_eq!(*source, "public.districts");
        assert_eq!(*columns, ["id"]);
        assert_eq!(minded.compared, BTreeSet::from(["id", "name"]));
        assert_eq!(minded.nodes, [1, 2]);
    }

    #[test]
    fn a_list_is_reached_by_what_its_rows_name_their_parent_by() {
        let mut facts = Facts::new(noted());
        let placed = Aggregation::count("orders_by_customer");
        facts.define("customers", "placed", placed.into()).unwrap();
        let plan = plan_of(&facts, &rule("customers", "placed == 0"));
        assert_eq!(plan.watched[1].source, "public.orders");
        assert_eq!(plan.watched[1].columns, ["customer_id"]);
    }

    #[test]
    fn a_views_columns_are_noted_by_its_tables() {
        let mut of = watch();
        of.columns = BTreeMap::from([("id".to_owned(), "uid".to_owned())]);
        let named = |ty: &str| format!("\"pg_catalog\".\"{ty}\"");
        let facts = Facts::new(swept(RawDetail {
            types: BTreeMap::from([("id".into(), named("int4"))]),
            watch: Some(of),
            ..RawDetail::default()
        }));
        let plan = plan_of(&facts, &rule("a", "tenant_id == 7"));
        assert_eq!(plan.watched[0].columns, ["uid"]);
        assert_eq!(plan.watched[0].compared, ["tenant_id", "uid"]);
    }
}
