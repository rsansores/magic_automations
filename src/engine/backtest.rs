//! A rule tested against the past: run as its trigger would have run it
//! over a period, its guards applied, and nothing done — no job, no log,
//! no AI asked.

use super::baseline::{condition_of, Pace};
use super::check;
use super::log::{key_text, plain};
use super::run::{held, prepare_query, Around};
use super::walk::{code_of, splits, Keys, PAGE};
use super::{time, Engine, Error, Invalid, InvalidCode, Rule, RuleId, Trigger};
use crate::value::rfc3339 as moment;
use crate::{At, Query, Row, Scope, Value};
use serde::Serialize;
use sqlx::PgConnection;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, SystemTime};

/// What PostgreSQL's `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` reported for a
/// rule's query, beside the conjuncts of its condition evaluated in memory.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Explain {
    /// The rule.
    pub rule: RuleId,
    /// The version explained: the current one.
    pub version: i32,
    /// The raw JSON plan array PostgreSQL returned, or `None` when
    /// `statement_timeout` cancelled the query.
    pub plan: Option<serde_json::Value>,
    /// Whether `statement_timeout` cancelled the query before it finished.
    pub timed_out: bool,
    /// The conjuncts of the rule's condition evaluated in memory rather than
    /// pushed down to PostgreSQL ([`Query::in_memory`](crate::Query::in_memory)).
    pub in_memory: Vec<String>,
}

impl Explain {
    /// What the plan comes to ([`PlanSummary`]): how long the query ran,
    /// the rows read without an index and the rows answered.
    pub fn summary(&self) -> PlanSummary {
        let root = self
            .plan
            .as_ref()
            .and_then(serde_json::Value::as_array)
            .and_then(|plans| plans.first());
        let top = root.and_then(|r| r.get("Plan"));
        PlanSummary {
            execution_ms: root
                .and_then(|r| r.get("Execution Time"))
                .and_then(serde_json::Value::as_f64)
                .filter(|ms| ms.is_finite() && *ms >= 0.0),
            timed_out: self.timed_out,
            seq_scan_rows: top.map_or(0, seq_scan_rows),
            rows: top
                .and_then(|p| p.get("Actual Rows"))
                .and_then(serde_json::Value::as_f64)
                .map_or(0, rounded),
            in_memory: self.in_memory.clone(),
        }
    }
}

/// What reading a rule's rows cost the database, as its plan says it
/// ([`Explain::summary`]): what an application grades a rule's cost by.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct PlanSummary {
    /// How long the query ran, in milliseconds: the plan's `Execution
    /// Time`; none when it did not finish, or the plan does not say.
    pub execution_ms: Option<f64>,
    /// Whether `statement_timeout` cancelled the query before it finished.
    pub timed_out: bool,
    /// How many rows the plan read table by table, without an index: of
    /// each `Seq Scan` node, the rows it kept and those its filter
    /// removed, times its loops.
    pub seq_scan_rows: u64,
    /// How many rows the query answered: its top node's `Actual Rows`.
    pub rows: u64,
    /// The conjuncts of the condition evaluated in memory.
    pub in_memory: Vec<String>,
}

/// `value` rounded to a whole number of rows: none below 0, none past the
/// most a 64-bit signed number holds.
fn rounded(value: f64) -> u64 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let most = i64::MAX as f64;
    if value.round() >= most {
        i64::MAX as u64
    } else {
        value.round() as u64
    }
}

/// The rows the `Seq Scan` nodes of `node` and of the nodes under it read.
fn seq_scan_rows(node: &serde_json::Value) -> u64 {
    let read = |key: &str, least: f64, absent: f64| {
        node.get(key)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(absent)
            .max(least)
    };
    let own = if node.get("Node Type").and_then(serde_json::Value::as_str) == Some("Seq Scan") {
        rounded(
            (read("Actual Rows", 0.0, 0.0) + read("Rows Removed by Filter", 0.0, 0.0))
                * read("Actual Loops", 1.0, 1.0),
        )
    } else {
        0
    };
    node.get("Plans")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .fold(own, |total, child| {
            total
                .saturating_add(seq_scan_rows(child))
                .min(i64::MAX as u64)
        })
}

/// What a rule would have done over a period. Serialized for a front end,
/// each moment in RFC 3339 and each row's key and facts as the JSON of
/// their values.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[non_exhaustive]
pub struct Backtest {
    /// The rule.
    pub rule: RuleId,
    /// The version tested: the current one.
    pub version: i32,
    /// How many moments it was evaluated at: the ticks of a sweep, the
    /// events of an event rule.
    pub moments: usize,
    /// Every time it would have fired, in order.
    pub firings: Vec<Firing>,
    /// Whether the rule asks the AI, which a backtest never does: each
    /// firing is a row the AI would have been asked about, and fired only
    /// on its yes.
    pub asks_ai: bool,
    /// Whether the rule's subject was read as it was at each moment
    /// ([`History::table_at`](super::History::table_at)); otherwise as it
    /// is now, aggregations alone by their time. A related subject the
    /// history has no past of is read as it is now either way: a row that is
    /// in the state for what it is now was in it from the start. Of a sweep
    /// that fires on entering read as it is now, the firings hold the rows
    /// its condition held of before the period, which an activation at its
    /// start would have recorded without firing.
    pub as_of: bool,
}

/// A row a rule would have fired for.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[non_exhaustive]
pub struct Firing {
    /// When.
    #[serde(with = "moment")]
    #[cfg_attr(test, ts(type = "string"))]
    pub at: SystemTime,
    /// The row, by its primary key.
    #[serde(serialize_with = "plain::key")]
    #[cfg_attr(test, ts(type = "Array<unknown>"))]
    pub key: Vec<Value>,
    /// The facts the rule read of it then.
    #[serde(serialize_with = "plain::facts")]
    #[cfg_attr(test, ts(type = "Record<string, unknown>"))]
    pub facts: BTreeMap<String, Value>,
}

/// One moment a rule is evaluated at, and the rows it is about.
struct Moment {
    at: SystemTime,
    scope: Scope,
}

/// How a backtest reads: how many keys at a time, and how many rows it read
/// of those it may.
struct Reads {
    pace: Pace,
    rows: u64,
    most: u64,
}

impl Reads {
    /// It read `rows` more: an error once they are more than it may.
    fn add(&mut self, rows: usize) -> Result<(), Error> {
        let rows = u64::try_from(rows).unwrap_or(u64::MAX);
        self.rows = self.rows.saturating_add(rows);
        if self.rows > self.most {
            return Err(Error::Period(format!(
                "the period reads more than {} rows: test a shorter one",
                self.most
            )));
        }
        Ok(())
    }
}

/// Why a period cannot be tested, for a read that took too long.
fn too_slow(error: Error) -> Error {
    if code_of(&error).as_deref() == Some("57014") {
        let why = format!("the rows of a moment take too long to read: {error}");
        Error::Period(why)
    } else {
        error
    }
}

impl Engine {
    /// Tests `rule`'s current version against the period from `from` up to
    /// `to`: the rows it would have fired for, each time, had it been
    /// activated at `from` — a sweep rule at each tick of its schedule,
    /// firing when a row entered the state, or for every row in it for one
    /// that fires at every run; an event rule at each event the
    /// [`History`](super::History) has of the period for the rule's owner
    /// ([`History::events`](super::History::events)). Its cooldown, its
    /// most per hour and its most per run hold it back as they would have.
    /// Rows are read as the history has them at each moment
    /// ([`History::table_at`](super::History::table_at)), as they are now
    /// without one, aggregations by their time in either case. A sweep that
    /// fires on entering fires nothing for the rows its condition held of
    /// at `from`, as one activated then would not
    /// ([`Existing::Skip`](super::Existing::Skip)) — where the history has
    /// its subject's past: without it, which rows those were is not known,
    /// and the first moment fires for every row its condition holds of
    /// ([`Backtest::as_of`]). The shared facts it names are as its owner
    /// shares them now ([`SharedFacts`](super::SharedFacts)): a backtest
    /// says what a rule as it is would have done. A rule run only when asked
    /// has no moment of its own: it fires for nothing.
    ///
    /// # Errors
    ///
    /// [`Error::Period`] for a period that ends before it starts, ends after
    /// now, holds more moments than the engine evaluates
    /// ([`Builder::most_moments`](super::Builder::most_moments)) or reads
    /// more rows than it may over all of them
    /// ([`Builder::most_backtest_rows`](super::Builder::most_backtest_rows)),
    /// or whose rows take too long to read;
    /// [`Error::NoHistory`] for an event rule, without a history;
    /// [`Error::Failure`] when the history or the shared facts fail.
    pub async fn backtest(
        &self,
        rule: RuleId,
        from: SystemTime,
        to: SystemTime,
    ) -> Result<Backtest, Error> {
        if to <= from {
            return Err(Error::Period("a period ends after it starts".to_owned()));
        }
        if to > self.now() {
            return Err(Error::Period(
                "a backtest tests the past: its period ends by now".to_owned(),
            ));
        }
        let rule = self.rule(rule).await?;
        let moments = self.moments(&rule, from, to).await?;
        let past = self.0.history.as_ref().map(|history| {
            self.facts()
                .catalog()
                .subjects()
                .iter()
                .filter_map(|s| Some((s.name().to_owned(), history.table_at(s)?)))
                .collect::<BTreeMap<_, _>>()
        });
        let past = past.filter(|p| !p.is_empty());
        let shared = self.shared_now(&rule.owner).await?;
        let owned = self.owned_now(&rule.owner).await?;
        let around = Around {
            shared: &shared,
            owned: &owned,
            past: past.as_ref(),
        };
        let definition = &rule.definition;
        let guards = &definition.guards;
        let entering = definition.trigger.fires_on_entering();
        let as_of = past
            .as_ref()
            .is_some_and(|p| p.contains_key(&definition.subject));
        let mut reads = Reads {
            pace: Pace::default(),
            rows: 0,
            most: self.0.settings.most_backtest_rows,
        };
        // Read as they are now, every row is read a page at a time, by one
        // query for every moment. As they were, at once: paging through what
        // tells the past would read it all for each page.
        let pages = definition.trigger.sweeps() && !as_of && !moments.is_empty();
        let facts = self.facts_for(&owned);
        let checked = match pages {
            true => Some(check::check(
                definition,
                &facts,
                &shared,
                check::Mode::Run,
                self.0.executor.as_deref(),
            )?),
            false => None,
        };
        let query = match &checked {
            Some((read, facts)) => {
                let condition = definition.condition.as_deref();
                let past = past.as_ref();
                let query = prepare_query(facts, definition, condition, &read.paths, past)?;
                Some(query)
            }
            None => None,
        };
        let mut holding = BTreeSet::new();
        if entering && as_of && !moments.is_empty() {
            let only = condition_of(definition);
            let condition = only.condition.as_deref();
            let _turn = self.0.turns.of(self.pool(), &rule.owner).await;
            let (rows, _) = self
                .read_as_of(&rule, &only, condition, &Scope::All, from, &around)
                .await
                .map_err(too_slow)?;
            reads.add(rows.len())?;
            let held = rows.iter().filter(|r| r.holds());
            holding.extend(held.map(|r| key_text(r.key())));
        }
        let mut last = BTreeMap::new();
        let mut hour: VecDeque<SystemTime> = VecDeque::new();
        let mut firings = Vec::new();
        for moment in &moments {
            let rows = match &query {
                Some(query) => self
                    .read_pages(&rule, query, (moment.at, past.is_some()), &mut reads)
                    .await
                    .map_err(too_slow)?,
                None => {
                    let _turn = self.0.turns.of(self.pool(), &rule.owner).await;
                    let (rows, _) = self
                        .read_as_of(
                            &rule,
                            definition,
                            definition.condition.as_deref(),
                            &moment.scope,
                            moment.at,
                            &around,
                        )
                        .await
                        .map_err(too_slow)?;
                    reads.add(rows.len())?;
                    rows
                }
            };
            let holds: Vec<_> = rows.iter().filter(|r| r.holds()).collect();
            let candidates: Vec<_> = if entering {
                // The rows still in the state stay; those that entered join
                // them as they are decided, as a sweep records them.
                let now: BTreeSet<String> = holds.iter().map(|r| key_text(r.key())).collect();
                holding.retain(|k| now.contains(k));
                holds
                    .into_iter()
                    .filter(|r| !holding.contains(&key_text(r.key())))
                    .collect()
            } else {
                holds
            };
            let mut fired = 0;
            for row in candidates {
                if guards.max_per_run.is_some_and(|most| fired >= most) {
                    break;
                }
                while hour
                    .front()
                    .is_some_and(|t| *t + Duration::from_secs(60 * 60) <= moment.at)
                {
                    hour.pop_front();
                }
                let key = key_text(row.key());
                let in_last_hour = i64::try_from(hour.len()).unwrap_or(i64::MAX);
                if let Some(guard) = held(guards, last.get(&key).copied(), in_last_hour, moment.at)
                {
                    if guard.keeps_state() {
                        holding.insert(key);
                    }
                    continue;
                }
                last.insert(key.clone(), moment.at);
                holding.insert(key);
                hour.push_back(moment.at);
                fired += 1;
                firings.push(Firing {
                    at: moment.at,
                    key: row.key().to_vec(),
                    facts: row.facts().clone(),
                });
            }
        }
        Ok(Backtest {
            rule: rule.id,
            version: rule.version,
            moments: moments.len(),
            firings,
            asks_ai: definition.ask.is_some(),
            as_of,
        })
    }

    /// The rows the condition of `query`, `rule`'s, holds of at the moment
    /// of `when`, read a page at a time; `when` says too whether a subject
    /// it reads is as it was then. A page that fails for what some of its
    /// rows have is read again of fewer.
    async fn read_pages(
        &self,
        rule: &Rule,
        query: &Query<'_>,
        when: (SystemTime, bool),
        reads: &mut Reads,
    ) -> Result<Vec<Row>, Error> {
        let mut holds = Vec::new();
        let mut after: Option<Vec<Value>> = None;
        loop {
            let size = reads.pace.size;
            // Given back with each page, for others to read between two.
            let _turn = self.0.turns.of(self.pool(), &rule.owner).await;
            let mut conn = self.pool().acquire().await?;
            let from = (after.as_deref(), size);
            let page = self.page_at(&mut conn, rule, query, from, when).await;
            drop(conn);
            let (keys, rows) = match page {
                Err(e) if size > 1 && splits(&e) => {
                    reads.pace.halve(size as usize);
                    continue;
                }
                page => page?,
            };
            let rows = match rows {
                Err(e) if (keys.keys.len() > 1 || size == PAGE) && splits(&e) => {
                    reads.pace.halve(keys.keys.len());
                    continue;
                }
                rows => rows?,
            };
            reads.pace.went_well();
            reads.add(keys.keys.len())?;
            holds.extend(rows.into_iter().filter(Row::holds));
            if keys.last {
                return Ok(holds);
            }
            after = keys.keys.into_iter().next_back();
        }
    }

    /// The page of `most` keys after `after` of `rule`'s subject, and its
    /// rows at `at` by `query`, in one transaction of the rule's session,
    /// told the moment when a subject it reads is as it was then.
    async fn page_at(
        &self,
        conn: &mut PgConnection,
        rule: &Rule,
        query: &Query<'_>,
        (after, most): (Option<&[Value]>, u32),
        (at, told): (SystemTime, bool),
    ) -> Result<(Keys, Result<Vec<Row>, Error>), Error> {
        let (mut tx, keys) = self.page(conn, rule, None, query, after, most).await?;
        if keys.keys.is_empty() {
            return Ok((keys, Ok(Vec::new())));
        }
        if told {
            sqlx::query("SELECT set_config('magic_automations.at', $1, true)")
                .bind(crate::value::rfc3339(at))
                .execute(&mut *tx)
                .await?;
        }
        let of = keys.keys.clone();
        let only = &rule.definition;
        let rows = self.rows_of(&mut tx, query, only, of, at).await;
        Ok((keys, rows))
    }

    /// The moments `rule` would have run at from `from` up to `to`.
    async fn moments(
        &self,
        rule: &Rule,
        from: SystemTime,
        to: SystemTime,
    ) -> Result<Vec<Moment>, Error> {
        let most = self.0.settings.most_moments;
        let too_many = || {
            Error::Period(format!(
                "the period holds more than {most} moments to evaluate the rule at: test a \
                 shorter one"
            ))
        };
        let definition = &rule.definition;
        let moments = match &definition.trigger {
            Trigger::Sweep { schedule, .. } => {
                let mut conn = self.pool().acquire().await?;
                time::ticks(
                    &mut conn,
                    schedule,
                    &definition.time_zone,
                    from,
                    to,
                    most + 1,
                )
                .await?
                .into_iter()
                .map(|at| Moment {
                    at,
                    scope: Scope::All,
                })
                .collect()
            }
            Trigger::Event { types, .. } => {
                let history = self.0.history.as_ref().ok_or(Error::NoHistory)?;
                let events = history
                    .events(&rule.owner, types, from, to)
                    .await
                    .map_err(Error::Failure)?;
                let mut moments = Vec::new();
                for event in events {
                    let Some(at) = event.time.filter(|t| (from..=to).contains(t)) else {
                        continue;
                    };
                    if event.owner != rule.owner || !types.contains(&event.ty) {
                        continue;
                    }
                    if let Ok(keys) =
                        super::run::keys_of(definition, &event, self.event_type(&event.ty))
                    {
                        moments.push(Moment {
                            at,
                            scope: Scope::Keys(keys),
                        });
                    }
                }
                moments.sort_by_key(|m| m.at);
                moments
            }
            Trigger::Manual => Vec::new(),
        };
        if moments.len() > most {
            return Err(too_many());
        }
        Ok(moments)
    }

    /// Runs `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` on `rule`'s current
    /// version at `at` over every row its session sees ([`Scope::All`]),
    /// inside a rolled-back read-only transaction guarded by `timeout`
    /// (`SET LOCAL statement_timeout`).
    ///
    /// Evaluates the same query a sweep runs — selecting every fact the rule's
    /// condition, AI question and actions read, with the owner's current
    /// shared and owner-declared facts — and verifies that the session's role
    /// enforces row-level security. Durations below 1 ms are clamped to 1 ms
    /// (PostgreSQL treats `0` as no timeout), and durations above `i32::MAX`
    /// ms are clamped to `i32::MAX` ms. When `statement_timeout` cancels the
    /// query (SQLSTATE `57014`), returns an [`Explain`] with `timed_out: true`
    /// and `plan: None` rather than an error.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`] when `rule` does not exist; [`Error::Invalid`]
    /// when the rule's definition does not check against the current facts;
    /// [`Error::Facts`] when the session's role is unknown or bypasses
    /// row-level security, or when PostgreSQL refuses the `EXPLAIN` query
    /// (any non-`57014` error from [`Query::explain`](crate::Query::explain));
    /// [`Error::Database`] for engine-level database operations (loading the
    /// rule, transaction begin/rollback, [`Session::begin`](super::Session::begin),
    /// and setting `statement_timeout`); [`Error::Failure`] when reading
    /// shared or owner facts fails.
    pub async fn explain(
        &self,
        rule: RuleId,
        at: SystemTime,
        timeout: Duration,
    ) -> Result<Explain, Error> {
        let rule = self.rule(rule).await?;
        let shared = self.shared_now(&rule.owner).await?;
        let owned = self.owned_now(&rule.owner).await?;
        let facts = self.facts_for(&owned);
        let (reads, facts) = check::check(
            &rule.definition,
            &facts,
            &shared,
            check::Mode::Run,
            self.0.executor.as_deref(),
        )?;
        let query = prepare_query(
            &facts,
            &rule.definition,
            rule.definition.condition.as_deref(),
            &reads.paths,
            None,
        )?;
        let in_memory: Vec<String> = query.in_memory().into_iter().map(str::to_owned).collect();
        let at = At::new(at)
            .in_time_zone(&rule.definition.time_zone)
            .map_err(|e| Invalid::new(InvalidCode::TimeZone, "time_zone", e.to_string()))?;
        let timeout_ms = timeout.as_millis().clamp(1, i32::MAX as u128);
        let _turn = self.0.turns.of(self.pool(), &rule.owner).await;
        let mut tx = self.pool().begin().await?;
        sqlx::query("SET TRANSACTION READ ONLY")
            .execute(&mut *tx)
            .await?;
        self.0.session.begin(&mut tx, &rule).await?;
        crate::role::holds_row_security(&mut tx, None).await?;
        sqlx::query(
            "SELECT set_config('statement_timeout', $1, true), \
                    set_config('max_parallel_workers_per_gather', '0', true)",
        )
        .bind(format!("{timeout_ms}ms"))
        .execute(&mut *tx)
        .await?;
        match query.explain(&mut *tx, &Scope::All, &at).await {
            Ok(plan) => {
                tx.rollback().await?;
                Ok(Explain {
                    rule: rule.id,
                    version: rule.version,
                    plan: Some(plan),
                    timed_out: false,
                    in_memory,
                })
            }
            Err(crate::Error::Database(sqlx::Error::Database(ref db_err)))
                if db_err.code().as_deref() == Some("57014") =>
            {
                let _ = tx.rollback().await;
                Ok(Explain {
                    rule: rule.id,
                    version: rule.version,
                    plan: None,
                    timed_out: true,
                    in_memory,
                })
            }
            Err(other) => {
                let _ = tx.rollback().await;
                Err(other.into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backtest_reads_as_many_rows_as_it_may() {
        let mut reads = Reads {
            pace: Pace::default(),
            rows: 0,
            most: 1_000,
        };
        for _ in 0..2 {
            reads.add(500).unwrap();
        }
        reads.add(0).unwrap();
        let more = reads.add(1).unwrap_err();
        assert!(matches!(&more, Error::Period(why) if why.contains("more than 1000 rows")));
    }

    #[test]
    fn what_fails_otherwise_says_nothing_of_the_period() {
        let lost = too_slow(Error::Database(sqlx::Error::PoolTimedOut));
        assert!(matches!(lost, Error::Database(_)), "{lost}");
    }
}
