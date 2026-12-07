//! A rule tested against the past: run as its trigger would have run it
//! over a period, its guards applied, and nothing done — no job, no log,
//! no AI asked.

use super::log::{key_text, plain};
use super::run::{held, Around};
use super::{time, Engine, Error, Rule, RuleId, Trigger};
use crate::value::rfc3339 as moment;
use crate::{Scope, Value};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, SystemTime};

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
    /// history has no past of is read as it is now either way.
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

impl Engine {
    /// Tests `rule`'s current version against the period from `from` up to
    /// `to`: the rows it would have fired for, each time, had it been
    /// active — a sweep rule at each tick of its schedule, firing when a
    /// row entered the state; an event rule at each event the
    /// [`History`](super::History) has of the period for the rule's owner
    /// ([`History::events`](super::History::events)). Its cooldown, its
    /// most per hour and its most per run hold it back as they would have.
    /// Rows are read as the history has them at each moment
    /// ([`History::table_at`](super::History::table_at)), as they are now
    /// without one, aggregations by their time in either case. The shared
    /// facts it names are as its owner shares them now
    /// ([`SharedFacts`](super::SharedFacts)): a backtest says what a rule
    /// as it is would have done. A rule run only when asked has no moment
    /// of its own: it fires for nothing.
    ///
    /// # Errors
    ///
    /// [`Error::Period`] for a period that ends before it starts, ends after
    /// now, or holds more moments than the engine evaluates
    /// ([`Builder::most_moments`](super::Builder::most_moments));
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
        let sweep = matches!(definition.trigger, Trigger::Sweep { .. });
        let mut holding = BTreeSet::new();
        let mut last = BTreeMap::new();
        let mut hour: VecDeque<SystemTime> = VecDeque::new();
        let mut firings = Vec::new();
        for moment in &moments {
            let (rows, _) = self
                .read_as_of(
                    &rule,
                    definition,
                    definition.condition.as_deref(),
                    &moment.scope,
                    moment.at,
                    &around,
                )
                .await?;
            let holds: Vec<_> = rows.iter().filter(|r| r.holds()).collect();
            let candidates: Vec<_> = if sweep {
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
            as_of: past
                .as_ref()
                .is_some_and(|p| p.contains_key(&definition.subject)),
        })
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
            Trigger::Sweep { schedule } => {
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
                    if let Ok(keys) = super::run::keys_of(definition, &event) {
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
}
