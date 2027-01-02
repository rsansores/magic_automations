//! A run: a rule set off by an event, a sweep or a request, its facts read
//! for the rows it is about, its condition and its AI question decided,
//! its guards applied, and the actions of every row that fires made jobs —
//! each step logged.

use super::jobs::{self, Firing};
use super::log::{self, key_text, Place};
use super::notes::{file, limit, Filed, LONGEST_READ};
use super::plan::{plan, Way};
use super::template::{self, Bindings};
use super::turns::Turn;
use super::walk::{is_slow, Key, Look, Walk, PAGE};
use super::{
    check, lease, reading, time, Action, Cause, Definition, Engine, Entry, Error, Event, EventKey,
    EventType, Failure, Guard, Guards, Invalid, InvalidCode, Origin, OwnerFact, Question, Rule,
    RuleId, RunId, RunOutcome, SharedFact, Trigger,
};
use crate::until::Timing;
use crate::value::clamped;
use crate::{At, Query, Row, Scope, Value};
use chrono::{DateTime, Utc};
use sqlx::{Connection, PgConnection, Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::watch;
use tokio::task::{AbortHandle, JoinSet};

/// The rows a run is about.
#[derive(Clone)]
pub(crate) enum Rows {
    /// These rows, all in one window: an event's, a request's.
    Keys {
        keys: Vec<Vec<Value>>,
        window: String,
    },
    /// Every row the condition holds of: a sweep, firing for those that
    /// entered the state since the last one, or for each.
    Sweep { tick: SystemTime },
}

/// Whether the engine is stopping, for a run to stop between rows.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stop(Option<watch::Receiver<bool>>);

impl Stop {
    /// Stopping when `stopping` says so.
    pub(crate) fn on(stopping: watch::Receiver<bool>) -> Self {
        Stop(Some(stopping))
    }

    pub(crate) fn requested(&self) -> bool {
        self.0.as_ref().is_some_and(|s| *s.borrow())
    }

    /// Waits until it is.
    pub(crate) async fn asked(&self) {
        match self.0.clone() {
            // The engine gone is one that stops too.
            Some(mut stopping) => drop(stopping.wait_for(|asked| *asked).await),
            None => std::future::pending().await,
        }
    }
}

/// The lock class of a rule's firings, so that two processes deciding for
/// one rule decide one after the other ("AU").
const FIRING_LOCK: i32 = 0x4155;

/// The guard that holds a row back, if any: the rule fired for it `last`,
/// and `in_last_hour` times for every row in the hour before `now`.
pub(crate) fn held(
    guards: &Guards,
    last: Option<SystemTime>,
    in_last_hour: i64,
    now: SystemTime,
) -> Option<Guard> {
    if let (Some(cooldown), Some(last)) = (guards.cooldown, last) {
        let until = last + cooldown.duration();
        if until > now {
            return Some(Guard::Cooldown { until });
        }
    }
    match guards.max_per_hour {
        Some(most) if in_last_hour >= i64::from(most) => Some(Guard::MaxPerHour { most }),
        _ => None,
    }
}

/// How many times, at least, and for how long an event is handed again for
/// its rows that took too long to read: a lock may hold them, or the database
/// be busy. Past both, they are what takes long, and would delay every event
/// after it for as long as it is handed again. Few, for each reads them as
/// long as a read may take: the JetStream listener hands one seven times in
/// that hour.
const MOST_HANDED: i64 = 5;
const LONGEST_HANDED: Duration = Duration::from_secs(60 * 60);

/// Whether an event handed `times` lately, the `first` of them then, is
/// handed no more for its slow rows at `now`.
fn given_up(times: i64, first: Option<SystemTime>, now: SystemTime) -> bool {
    times >= MOST_HANDED && first.is_some_and(|first| first + LONGEST_HANDED <= now)
}

/// How a key reads, to compare one an event names with one the database
/// read: `"42"` names the row whose key is the integer 42.
fn same_key(a: &[Value], b: &[Value]) -> bool {
    let text = |k: &[Value]| -> Vec<String> {
        k.iter()
            .map(|v| match log::json(v) {
                serde_json::Value::String(s) => s,
                other => other.to_string(),
            })
            .collect()
    };
    text(a) == text(b)
}

/// The rows of `rule`'s subject `event` names: at the key its type is
/// registered with, `registered`, if it says one, else at the rule's.
pub(crate) fn keys_of(
    definition: &Definition,
    event: &Event,
    registered: Option<&EventType>,
) -> Result<Vec<Vec<Value>>, String> {
    let Trigger::Event { key, .. } = &definition.trigger else {
        return Err("the rule listens to no event".to_owned());
    };
    if let Some(subject) = registered.and_then(|t| t.subject.as_ref()) {
        if *subject != definition.subject {
            return Err(format!(
                "the event names rows of {subject}, and the rule is about {}",
                definition.subject
            ));
        }
    }
    let key = registered.and_then(|t| t.key.as_ref()).unwrap_or(key);
    let value = match key {
        EventKey::Subject => event
            .subject
            .clone()
            .map(serde_json::Value::String)
            .ok_or("the event has no subject, and the rule reads its row there")?,
        EventKey::Body(pointer) => event
            .body
            .pointer(pointer)
            .cloned()
            .ok_or_else(|| format!("the event's body has nothing at `{pointer}`"))?,
    };
    let one = |v: &serde_json::Value| match v {
        serde_json::Value::String(s) => Ok(vec![Value::String(s.clone())]),
        serde_json::Value::Number(n) => Ok(vec![n
            .as_i64()
            .map(Value::Int)
            .unwrap_or_else(|| Value::String(n.to_string()))]),
        other => Err(format!(
            "the event names a row by {other}, not by a string or a number"
        )),
    };
    let mut keys = match &value {
        serde_json::Value::Array(items) => items.iter().map(one).collect::<Result<Vec<_>, _>>()?,
        other => vec![one(other)?],
    };
    let mut seen = BTreeSet::new();
    keys.retain(|k| seen.insert(key_text(k)));
    Ok(keys)
}

/// What a read is made with besides its rule: the owner's shared facts and
/// the facts it declares, and the rows as they were at the moment read when
/// `past` is given — what [`History::table_at`](super::History::table_at)
/// reads, by subject.
pub(crate) struct Around<'a> {
    pub(crate) shared: &'a [SharedFact],
    pub(crate) owned: &'a [OwnerFact],
    pub(crate) past: Option<&'a std::collections::BTreeMap<String, String>>,
}

/// Builds the [`Query`] a rule evaluates over `facts`: its
/// subject, every fact path `paths` reads, its optional `condition`, and the
/// historical `past` relations when backtesting.
pub(crate) fn prepare_query<'f>(
    facts: &'f crate::Facts,
    definition: &Definition,
    condition: Option<&str>,
    paths: &[String],
    past: Option<&BTreeMap<String, String>>,
) -> Result<Query<'f>, Error> {
    let mut query = facts
        .query(&definition.subject)
        .map_err(|e| Invalid::new(InvalidCode::UnknownSubject, "subject", e.to_string()))?;
    for path in paths {
        query = query
            .select(path)
            .map_err(|e| Invalid::new(InvalidCode::UnknownFact, "actions", e.to_string()))?;
    }
    if let Some(condition) = condition {
        query = query
            .filter(condition)
            .map_err(|e| check::expression("condition", &e))?;
    }
    if let Some(past) = past {
        query = query.reading(past.clone());
    }
    Ok(query)
}

/// The moment `at`, its days those of `definition`'s time zone.
fn moment_of(definition: &Definition, at: SystemTime) -> Result<At, Invalid> {
    At::new(at)
        .in_time_zone(&definition.time_zone)
        .map_err(|e| Invalid::new(InvalidCode::TimeZone, "time_zone", e.to_string()))
}

/// A run on its way: what it is, and what it keeps from one page to the next.
pub(crate) struct Course<'a> {
    pub(crate) rule: &'a Rule,
    pub(crate) run: RunId,
    /// Whether it is a sweep, which holds its rule's lease.
    pub(crate) sweep: bool,
    /// The window of its firings' idempotency keys.
    window: &'a str,
    /// The facts its texts write as days.
    days: &'a [String],
    pub(crate) stop: &'a Stop,
    pub(crate) decided: &'a Decided,
    /// Its owner's turn: a sweep's, but while it waits for another.
    turn: Option<Turn>,
    /// Whether it read a page in this turn.
    pub(crate) used: bool,
    /// When its lease was last renewed.
    renewed: Instant,
    /// How many keys it reads at a time: fewer once a read failed for what
    /// some row has.
    pub(crate) size: u32,
    /// How many reads went well since that changed.
    good: u32,
    /// How often each row it reads could not be read before, if it could not.
    pub(crate) tries: HashMap<String, i32>,
    /// How many rows could not be read for the first time.
    pub(crate) newly: usize,
}

impl Course<'_> {
    /// How many reads have to go well for the next to be twice as large.
    const GOOD: u32 = 4;

    /// A read of as many keys as it may went well.
    pub(crate) fn went_well(&mut self) {
        self.good += 1;
        if self.good >= Self::GOOD {
            self.good = 0;
            self.size = (self.size * 2).min(PAGE);
        }
    }

    /// A read of `keys` keys failed for what some of them have.
    pub(crate) fn halve(&mut self, keys: u32) {
        self.good = 0;
        self.size = (keys / 2).clamp(1, PAGE);
    }
}

/// What deciding a page came to.
pub(crate) struct Paged {
    pub(crate) outcome: RunOutcome,
    /// No more rows are worth handing it in this run: its most per run was
    /// reached, the most per hour was, or the AI is away.
    pub(crate) full: bool,
}

impl Paged {
    /// The run ends so.
    fn ended(outcome: RunOutcome) -> Self {
        Paged {
            outcome,
            full: true,
        }
    }
}

impl Engine {
    /// The facts of the rows of `scope` of `rule`'s subject at `at`, as its
    /// session reads them: those `definition` reads, and those `condition`
    /// reads, which every row of a sweep returned holds unless it says
    /// otherwise — a keyed read returns every row of its keys it can read,
    /// [`Row::holds`] saying which `condition` holds of; and which of them
    /// its texts write as days.
    pub(crate) async fn read(
        &self,
        rule: &Rule,
        definition: &Definition,
        condition: Option<&str>,
        scope: &Scope,
        at: SystemTime,
    ) -> Result<(Vec<Row>, Vec<String>), Error> {
        let shared = self.shared_now(&rule.owner).await?;
        let owned = self.owned_now(&rule.owner).await?;
        let around = Around {
            shared: &shared,
            owned: &owned,
            past: None,
        };
        let _turn = self.0.named.of(self.pool(), &rule.owner).await;
        self.read_as_of(rule, definition, condition, scope, at, &around)
            .await
    }

    /// The same, `around` as given, in the turn of whoever asks.
    pub(crate) async fn read_as_of(
        &self,
        rule: &Rule,
        definition: &Definition,
        condition: Option<&str>,
        scope: &Scope,
        at: SystemTime,
        around: &Around<'_>,
    ) -> Result<(Vec<Row>, Vec<String>), Error> {
        let mut conn = self.pool().acquire().await?;
        let mut tx = self.opened(&mut conn, rule, None).await?;
        let read = self
            .read_in(&mut tx, definition, condition, scope, at, around)
            .await?;
        tx.rollback().await?;
        Ok(read)
    }

    /// The transaction `rule` reads in, on `conn`, as its session sets it
    /// up. One of `run` bears its name in the database ([`reading::name`]),
    /// and whatever is read in it is read as of one moment. No statement of
    /// it takes longer than [`LONGEST_READ`], nor is shared among processors.
    pub(crate) async fn opened<'c>(
        &self,
        conn: &'c mut PgConnection,
        rule: &Rule,
        run: Option<RunId>,
    ) -> Result<Transaction<'c, Postgres>, Error> {
        let mut tx = self.begun(conn, run).await?;
        self.0.session.begin(&mut tx, rule).await?;
        // After the session, which may change `current_user`, and on the
        // read's own connection: RLS applies to the role the read runs as.
        crate::role::holds_row_security(&mut tx, None).await?;
        limit(&mut tx, LONGEST_READ).await?;
        Ok(tx)
    }

    /// The same, before its session: bearing the name of `run`, if it is one's.
    pub(crate) async fn begun<'c>(
        &self,
        conn: &'c mut PgConnection,
        run: Option<RunId>,
    ) -> Result<Transaction<'c, Postgres>, sqlx::Error> {
        let mut tx = conn.begin().await?;
        if let Some(run) = run {
            // No `SELECT` before the session, which may set the
            // transaction's isolation: it can only before the first.
            let named = format!("SET LOCAL application_name = '{}'", reading::name(run));
            let named = sqlx::query(&named).persistent(false);
            named.execute(&mut *tx).await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
                .execute(&mut *tx)
                .await?;
        }
        Ok(tx)
    }

    /// The rows of `keys` by `query`, one of `definition`'s, at `at`: in the
    /// transaction `conn` is in.
    pub(crate) async fn rows_of(
        &self,
        conn: &mut PgConnection,
        query: &Query<'_>,
        definition: &Definition,
        keys: Vec<Vec<Value>>,
        at: SystemTime,
    ) -> Result<Vec<Row>, Error> {
        let at = moment_of(definition, at)?;
        Ok(query.fetch(conn, &Scope::Keys(keys), &at).await?)
    }

    /// The same facts of the same rows as [`Engine::read_as_of`], in the
    /// transaction `conn` is in.
    pub(crate) async fn read_in(
        &self,
        conn: &mut PgConnection,
        definition: &Definition,
        condition: Option<&str>,
        scope: &Scope,
        at: SystemTime,
        around: &Around<'_>,
    ) -> Result<(Vec<Row>, Vec<String>), Error> {
        let (shared, past) = (around.shared, around.past);
        let facts = self.facts_for(around.owned);
        let (reads, facts) = check::check(
            definition,
            &facts,
            shared,
            check::Mode::Run,
            self.0.executor.as_deref(),
        )?;
        let mut query = prepare_query(&facts, definition, condition, &reads.paths, past)?;
        // A keyed read selects its condition rather than filtering by it, so
        // that a key it returns no row of is one the reader cannot read.
        if matches!(scope, Scope::Keys(_)) {
            query = query.unfiltered();
        }
        let at = moment_of(definition, at)?;
        if past.is_some() {
            sqlx::query("SELECT set_config('magic_automations.at', $1, true)")
                .bind(crate::value::rfc3339(at.now()))
                .execute(&mut *conn)
                .await?;
        }
        let rows = query.fetch(conn, scope, &at).await?;
        Ok((rows, reads.days))
    }

    /// Runs the rules of the event's owner ([`Event::owner`]) that listen
    /// to `event` for the rows it names, each rule a run of its own: a rule
    /// fires once for an event however often it is handed, its id the
    /// window of its idempotency key. Another owner's rules never run for
    /// it, nor log it, and neither do the owner's while [`Owners`](super::Owners) holds it
    /// back.
    ///
    /// # Errors
    ///
    /// The error of a run that could not decide every row — the database
    /// away, the AI failing, a row that took too long to read, though the
    /// others were decided — once every rule ran: one of taking too long, if
    /// there is any, else the first. Hand the event again later, and what
    /// fired does not fire again. Rows that still take too long an hour after
    /// the event was first handed, and five times at least, are given up:
    /// their run ends as [`Failed`](RunOutcome::Failed), and is no error.
    pub async fn handle(&self, event: &Event) -> Result<Vec<RunId>, Error> {
        let listening = self.listening(&event.owner, &event.ty).await?;
        if listening.is_empty() || !self.runs(&event.owner).await? {
            return Ok(Vec::new());
        }
        let mut runs = Vec::new();
        let mut failed: Option<Error> = None;
        for rule in listening {
            let cause = Cause::Event {
                id: event.id.clone(),
                ty: event.ty.clone(),
            };
            let rows = match keys_of(&rule.definition, event, self.event_type(&event.ty)) {
                Ok(keys) => Rows::Keys {
                    keys,
                    window: format!("event:{}", event.id),
                },
                Err(reason) => {
                    runs.push(self.refuse(&rule, cause, reason).await?);
                    continue;
                }
            };
            let run = self.new_run().await?;
            match self
                .go(&rule, run, cause, rows, &Stop::default(), Take::Nothing)
                .await
            {
                Ok(run) => runs.push(run),
                // One too slow above all: it says to wait longer, or its
                // rows would be read again as often as for any other.
                Err(e) => {
                    if failed.as_ref().is_none_or(|f| !is_slow(f) && is_slow(&e)) {
                        failed = Some(e);
                    }
                }
            }
        }
        failed.map_or(Ok(runs), Err)
    }

    /// Runs the active `rule` now for the rows of `keys`, unless its kill
    /// switch is on: `request` is the window of its idempotency key, so a
    /// request made twice fires once. `by` is who asked, as the application
    /// names them.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`], [`Error::Archived`], [`Error::Inactive`];
    /// and as [`Engine::handle`].
    pub async fn run(
        &self,
        rule: RuleId,
        keys: Vec<Vec<Value>>,
        request: &str,
        by: Option<&str>,
    ) -> Result<RunId, Error> {
        let rule = self.rule(rule).await?;
        if rule.is_archived() {
            return Err(Error::Archived(rule.id));
        }
        if !rule.active {
            return Err(Error::Inactive(rule.id));
        }
        let cause = Cause::Manual {
            request: request.to_owned(),
            by: by.map(str::to_owned),
        };
        let rows = Rows::Keys {
            keys,
            window: format!("request:{request}"),
        };
        let run = self.new_run().await?;
        self.go(&rule, run, cause, rows, &Stop::default(), Take::Nothing)
            .await
    }

    /// Sweeps the active `rule` now, off its schedule: it fires for the rows
    /// its condition became true of since its last sweep — or, before the
    /// first, since it was activated ([`Engine::activate_in`]).
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] for a rule that is no sweep, [`Error::Archived`],
    /// [`Error::Inactive`], [`Error::BaselinePending`] until the rows the
    /// condition held of already are recorded ([`Engine::take_baseline`]),
    /// [`Error::Sweeping`] while another sweep of it runs; and as
    /// [`Engine::handle`].
    pub async fn sweep(&self, rule: RuleId) -> Result<RunId, Error> {
        let rule = self.rule(rule).await?;
        if !matches!(rule.definition.trigger, Trigger::Sweep { .. }) {
            return Err(Invalid::new(
                InvalidCode::NotASweep,
                "trigger",
                "only a sweep rule is swept",
            )
            .into());
        }
        if rule.is_archived() {
            return Err(Error::Archived(rule.id));
        }
        if !rule.active {
            return Err(Error::Inactive(rule.id));
        }
        if rule.awaits_baseline() {
            return Err(Error::BaselinePending(rule.id));
        }
        let run = self.new_run().await?;
        let tick = self.now();
        let rows = Rows::Sweep { tick };
        let cause = Cause::Sweep { tick };
        let swept = self
            .go(&rule, run, cause, rows, &Stop::default(), Take::Rule)
            .await;
        match swept {
            // Edited since it was read, it is swept as it is now.
            Err(Error::Sweeping(id)) if self.rule(id).await?.version != rule.version => {
                Box::pin(self.sweep(id)).await
            }
            swept => swept,
        }
    }

    /// Sweeps every active sweep rule whose tick is due, each tick once in
    /// however many processes: ticks missed while nothing ran are swept
    /// once, at the latest of them. A rule whose owner [`Owners`](super::Owners) holds
    /// back is not swept and stays due, as does one whose baseline is not
    /// recorded yet: an application that sweeps by itself, without
    /// [`Engine::start`], calls [`Engine::take_baselines`] too.
    ///
    /// # Errors
    ///
    /// The first error of a sweep, once every due rule was swept.
    pub async fn sweep_due(&self) -> Result<Vec<RunId>, Error> {
        self.sweep_due_until(&Stop::default(), false).await
    }

    /// The same, until `stop` is asked: the rows not decided by then are
    /// decided at the next tick. Every rule due is swept at once, each
    /// waiting for its owner's turn before each page it reads. If `looks`
    /// says so, those that come due meanwhile are swept beside them, and it
    /// answers no run; if not, what changed is told to the rules first, as
    /// no other loop may.
    pub(crate) async fn sweep_due_until(
        &self,
        stop: &Stop,
        looks: bool,
    ) -> Result<Vec<RunId>, Error> {
        let mut failed = match looks {
            true => None,
            false => self.absorb_all().await.err(),
        };
        // In the order the rules were due.
        let mut runs = BTreeMap::new();
        let mut begun = 0_usize;
        let mut sweeping = JoinSet::new();
        let mut flying: HashMap<RuleId, AbortHandle> = HashMap::new();
        let mut due = self.sweeps_due(&flying, stop, &mut failed).await?;
        let poll = self.0.settings.poll;
        let mut look = tokio::time::Instant::now() + poll;
        loop {
            // The engine's own pass may last: what failed is said as it does.
            if let Some(e) = failed.take_if(|_| looks) {
                tracing::warn!("automations: a sweep failed, and runs again at its next tick: {e}");
            }
            while let Some((rule, owner)) = due.pop_front() {
                if stop.requested() {
                    break;
                }
                let (engine, stop, nth) = (self.clone(), stop.clone(), begun);
                begun += 1;
                let task = sweeping.spawn(async move {
                    let swept = engine.sweep_tick(rule, &owner, &stop).await;
                    (nth, swept)
                });
                flying.insert(rule, task);
            }
            let swept = tokio::select! {
                swept = sweeping.join_next() => swept,
                () = tokio::time::sleep_until(look), if looks => {
                    flying.retain(|_, task| !task.is_finished());
                    match self.sweeps_due(&flying, stop, &mut failed).await {
                        Ok(now) => due = now,
                        Err(e) => drop(failed.get_or_insert(e)),
                    }
                    look = tokio::time::Instant::now() + poll;
                    continue;
                }
            };
            match swept {
                None => break,
                Some(Ok((nth, Ok(Some(run))))) if !looks => drop(runs.insert(nth, run)),
                Some(Ok((_, Ok(_) | Err(Error::Sweeping(_))))) => {}
                Some(Ok((_, Err(e)))) => drop(failed.get_or_insert(e)),
                Some(Err(e)) => tracing::error!("automations: a sweep's task failed: {e}"),
            }
        }
        failed.map_or_else(|| Ok(runs.into_values().collect()), Err)
    }

    /// The rules whose tick is due and that are not `flying`, of the owners
    /// whose rules run now, the longest due first, each with its owner.
    async fn sweeps_due(
        &self,
        flying: &HashMap<RuleId, AbortHandle>,
        stop: &Stop,
        failed: &mut Option<Error>,
    ) -> Result<VecDeque<(RuleId, String)>, Error> {
        let mut due: Vec<(i64, String)> = sqlx::query_as(
            "SELECT id, owner FROM magic_automations.rules \
             WHERE active AND NOT halted AND next_tick <= $1 AND baseline_at IS NULL \
               AND NOT (SELECT halted FROM magic_automations.engine WHERE id = 1) \
             ORDER BY next_tick, id",
        )
        .bind(clamped(self.now()))
        .fetch_all(self.pool())
        .await?;
        due.retain(|(id, _)| !flying.contains_key(&RuleId(*id)));
        let owners = self.owners_running(&due, stop, failed).await;
        let running = due
            .iter()
            .filter(|(_, owner)| owners.get(owner.as_str()) == Some(&true));
        Ok(running
            .map(|(id, owner)| (RuleId(*id), owner.clone()))
            .collect())
    }

    /// Sweeps `rule`, one of `owner`'s, at its latest tick once it is its
    /// turn; none when there is no tick to sweep, or `stop` was asked first.
    async fn sweep_tick(
        &self,
        rule: RuleId,
        owner: &str,
        stop: &Stop,
    ) -> Result<Option<RunId>, Error> {
        // Before the tick is taken, so that it is not late by the wait.
        let turn = tokio::select! {
            biased;
            () = stop.asked() => return Ok(None),
            turn = self.0.turns.of(self.pool(), owner) => turn,
        };
        let rule = self.rule(rule).await?;
        let Trigger::Sweep { schedule, .. } = &rule.definition.trigger else {
            return Ok(None);
        };
        let now = self.now();
        let zone = &rule.definition.time_zone;
        let mut conn = self.pool().acquire().await?;
        let tick = time::latest_tick(&mut conn, schedule, zone, now).await?;
        let next = time::next_tick(&mut conn, schedule, zone, now).await?;
        let run = next_run(&mut conn).await?;
        drop(conn);
        let Some(tick) = tick else { return Ok(None) };
        // The tick and the rule's sweep lease at once, by the run: a tick
        // whose rule another sweep holds stays due.
        let take = Take::Tick {
            version: rule.version,
            next: clamped(next),
            now: clamped(now),
            turn,
        };
        let cause = Cause::Sweep { tick };
        self.go(&rule, run, cause, Rows::Sweep { tick }, stop, take)
            .await
            .map(Some)
    }

    /// Whether each owner of the rules `due` has its rules run now, asked
    /// once a pass before any of its rules is read: a held one's are skipped
    /// unread, as are those of one that could not be asked, the first of
    /// which `failed` keeps. Those not asked by the time `stop` is are not
    /// among them.
    pub(crate) async fn owners_running<'a>(
        &self,
        due: &'a [(i64, String)],
        stop: &Stop,
        failed: &mut Option<Error>,
    ) -> HashMap<&'a str, bool> {
        let mut owners: HashMap<&str, bool> = HashMap::new();
        for (_, owner) in due {
            if stop.requested() {
                break;
            }
            if owners.contains_key(owner.as_str()) {
                continue;
            }
            let told = match self.runs(owner).await {
                Ok(told) => told,
                Err(e) => {
                    failed.get_or_insert(e);
                    false
                }
            };
            owners.insert(owner, told);
        }
        owners
    }

    /// A run that cannot read the rows an event names: logged, never
    /// retried.
    async fn refuse(&self, rule: &Rule, cause: Cause, reason: String) -> Result<RunId, Error> {
        let mut conn = self.pool().acquire().await?;
        let run = next_run(&mut conn).await?;
        let place = Place {
            run,
            rule: rule.id,
            version: rule.version,
            subject: None,
        };
        let now = self.now();
        log::write(&mut conn, now, place, &Entry::Triggered { by: cause }).await?;
        let finished = Entry::Finished {
            evaluated: 0,
            not_readable: 0,
            fired: 0,
            outcome: RunOutcome::Failed { reason },
        };
        log::write(&mut conn, now, place, &finished).await?;
        Ok(run)
    }

    /// A new run's id.
    async fn new_run(&self) -> Result<RunId, Error> {
        Ok(next_run(&mut *self.pool().acquire().await?).await?)
    }

    /// One run of `rule`, of id `run`: a sweep's holds its rule's sweep
    /// lease. The run is a task of its own from its first entry to its last
    /// and its lease's release, so that a caller that stops waiting for it
    /// does not cut it short.
    async fn go(
        &self,
        rule: &Rule,
        run: RunId,
        cause: Cause,
        rows: Rows,
        stop: &Stop,
        take: Take,
    ) -> Result<RunId, Error> {
        let (engine, rule, stop) = (self.clone(), rule.clone(), stop.clone());
        tokio::spawn(async move { engine.whole_run(&rule, run, cause, rows, &stop, take).await })
            .await
            .unwrap_or_else(|e| {
                let reason = format!(
                "the run failed before its end was recorded ({e}): its lease, if any, runs out \
                 by itself"
            );
                Err(Error::Failure(Failure::transient(reason)))
            })
    }

    /// The run `go` spawns: its lease taken first, if it takes one, then
    /// logged from what set it off to how it ended, its lease released on
    /// every path. [`Error::Sweeping`] when the rule's lease, or its tick,
    /// could not be taken — another sweep holds the rule, or the tick was
    /// taken, the rule deactivated, archived or saved anew since it was
    /// due; a sweep asked for of a rule deactivated, archived or edited
    /// since it was read answers [`Error::Inactive`], [`Error::Archived`]
    /// or [`Error::BaselinePending`]: nothing ran.
    async fn whole_run(
        &self,
        rule: &Rule,
        run: RunId,
        cause: Cause,
        rows: Rows,
        stop: &Stop,
        take: Take,
    ) -> Result<RunId, Error> {
        let mut turn = None;
        let asked = matches!(take, Take::Rule);
        let taken = match take {
            Take::Nothing => true,
            Take::Rule => {
                let mut tx = self.keeping().await?;
                let taken = lease::take(&mut tx, (rule.id, rule.version), run).await?;
                if !taken {
                    // Archived, deactivated or edited since it was read, it
                    // is not swept.
                    let now = self.rule_in(&mut tx, rule.id).await?;
                    if now.is_archived() {
                        return Err(Error::Archived(rule.id));
                    }
                    if !now.active {
                        return Err(Error::Inactive(rule.id));
                    }
                    if now.awaits_baseline() {
                        return Err(Error::BaselinePending(rule.id));
                    }
                }
                tx.commit().await?;
                taken
            }
            Take::Tick {
                version,
                next,
                now,
                turn: its,
            } => {
                turn = Some(its);
                // In everybody's slot: whoever holds the rule's row for long
                // has the tick stay due, for the next poll to take.
                let mut tx = self.pool().begin().await?;
                limit(&mut tx, LONGEST_READ).await?;
                let taken = lease::take_tick(&mut tx, rule.id, run, version, next, now).await?;
                tx.commit().await?;
                taken
            }
        };
        if !taken {
            return Err(Error::Sweeping(rule.id));
        }
        if asked {
            // Its lease lost meanwhile, it finds so before it writes.
            let waits = self.0.turns.of(self.pool(), &rule.owner);
            turn = self.while_held(rule, run, waits).await.ok();
        }
        let now = self.now();
        let place = place_of(run, rule, None);
        let decided = Arc::new(Decided::default());
        let triggered = async {
            let mut conn = self.pool().acquire().await?;
            log::write(&mut conn, now, place, &Entry::Triggered { by: cause }).await
        }
        .await;
        // Decided apart, so that a run that panics still frees its rule and
        // says how it ended.
        let decision = match triggered {
            Ok(()) => {
                let (engine, rule, rows, stop, decided) = (
                    self.clone(),
                    rule.clone(),
                    rows.clone(),
                    stop.clone(),
                    Arc::clone(&decided),
                );
                tokio::spawn(async move {
                    let told = (&stop, &*decided);
                    engine.decide(&rule, run, &rows, now, turn, told).await
                })
                .await
            }
            Err(e) => Ok(Err(e.into())),
        };
        // Its turn, if it has it, is another's once its end is written.
        let (outcome, mut failed, _turn) = match decision {
            Ok(Ok((outcome, turn))) => (outcome, decided.failure().map(Error::Failure), turn),
            Ok(Err(e)) => {
                let reason = e.to_string();
                (
                    RunOutcome::Failed { reason },
                    worth_retrying(&e).then_some(e),
                    None,
                )
            }
            Err(e) => {
                let reason = if e.is_panic() {
                    tracing::error!(rule = %rule.id, %run, "automations: a run panicked: {e}");
                    "it panicked".to_owned()
                } else {
                    // Unreached: nothing aborts the task, and a runtime
                    // shutting down drops this one with it.
                    "it was cancelled".to_owned()
                };
                // What fired does not fire again: the run is worth handing
                // again for what it had not decided.
                let failure = Failure::transient(format!("the run {reason}"));
                let failed = Some(Error::Failure(failure));
                (RunOutcome::Failed { reason }, failed, None)
            }
        };
        let ended = async {
            // First, for whoever reads that it ended to find the rule free.
            let freed = match rows {
                Rows::Sweep { .. } => self.freed(rule.id, run).await,
                Rows::Keys { .. } => Ok(()),
            };
            let mut conn = self.pool().acquire().await?;
            let finished = Entry::Finished {
                evaluated: decided.evaluated.load(Ordering::Relaxed),
                not_readable: decided.not_readable.load(Ordering::Relaxed),
                fired: decided.fired.load(Ordering::Relaxed),
                outcome,
            };
            log::write(&mut conn, self.now(), place, &finished).await?;
            freed
        }
        .await;
        if let Err(e) = ended {
            tracing::warn!(rule = %rule.id, %run, "automations: a run's end could not be recorded, or its rule freed — its lease runs out by itself: {e}");
            failed.get_or_insert(e.into());
        }
        failed.map_or(Ok(run), Err)
    }

    /// Frees `rule`, if `run` holds it.
    async fn freed(&self, rule: RuleId, run: RunId) -> Result<(), sqlx::Error> {
        let mut tx = self.keeping().await?;
        lease::release(&mut tx, rule, run).await?;
        tx.commit().await
    }

    /// Decides every row of a run, and says how it ended; and its turn, if
    /// it still has it.
    async fn decide(
        &self,
        rule: &Rule,
        run: RunId,
        rows: &Rows,
        now: SystemTime,
        turn: Option<Turn>,
        told: (&Stop, &Decided),
    ) -> Result<(RunOutcome, Option<Turn>), Error> {
        if rule.halted || self.is_halted().await? {
            return Ok((RunOutcome::Halted, turn));
        }
        match rows {
            Rows::Keys { keys, window } => {
                let outcome = self.named(rule, run, (keys, window), now, told).await?;
                Ok((outcome, turn))
            }
            Rows::Sweep { tick } => self.swept(rule, run, *tick, turn, told).await,
        }
    }

    /// Decides the rows of `keys`, which an event or a request names, read as
    /// many at a time as they can be: one that cannot is logged, and the
    /// others are decided. When none could be read, or some took too long to,
    /// the run then fails as its read did, for the event to be handed again
    /// if that may help.
    async fn named(
        &self,
        rule: &Rule,
        run: RunId,
        (keys, window): (&[Vec<Value>], &str),
        now: SystemTime,
        (stop, decided): (&Stop, &Decided),
    ) -> Result<RunOutcome, Error> {
        let definition = &rule.definition;
        let lens = self.lens(rule, definition).await?;
        // Its condition selected rather than filtered by, so that a key it
        // returns no row of is one the reader cannot read.
        let query = lens.page(definition)?.unfiltered();
        // Refuses a key that is none of the subject's, which `look` would
        // take for that of a row that is gone.
        query.statement(&Scope::Keys(keys.to_vec()), &moment_of(definition, now)?)?;
        let mut course = Course {
            rule,
            run,
            sweep: false,
            window,
            days: &lens.days,
            stop,
            decided,
            turn: None,
            used: false,
            renewed: Instant::now(),
            size: PAGE,
            good: 0,
            tries: HashMap::new(),
            newly: 0,
        };
        let asked: Vec<Key> = keys.iter().map(|k| (k.clone(), key_text(k))).collect();
        let look = match self.look(&mut course, &query, asked, now).await? {
            Ok(look) => look,
            // Unreached: only a sweep is stopped, or loses its rule.
            Err(ended) => return Ok(ended),
        };
        let Look {
            rows,
            read,
            unread: mut errors,
            stuck,
        } = look;
        let unread: BTreeMap<String, String> = errors
            .iter()
            .map(|(subject, e)| (subject.clone(), e.to_string()))
            .collect();
        // Any row that took too long may be read later, whatever the others
        // failed for.
        let slow = errors.iter().position(|(_, e)| is_slow(e));
        let again = slow.is_some() && !self.handed_enough(rule, window).await?;
        let mut why = match slow {
            Some(at) => Some(errors.swap_remove(at).1),
            None => errors.pop().map(|(_, e)| e),
        };
        if read.is_empty() {
            if let Some(e) = why.take_if(|_| again || slow.is_none()) {
                return Err(e);
            }
        }
        let given_up = why.as_ref().filter(|_| slow.is_some() && !again);
        let failed = stuck.clone().or(given_up.map(|e| e.to_string()));
        let read: BTreeSet<String> = read.into_iter().collect();

        let mut conn = self.pool().acquire().await?;
        let mut holding = Vec::new();
        let mut recorded = false;
        for key in keys {
            let (subject, entry, gone) = match rows.iter().find(|r| same_key(r.key(), key)) {
                Some(row) if row.holds() => {
                    holding.push(row.clone());
                    continue;
                }
                Some(row) => {
                    decided.evaluated.fetch_add(1, Ordering::Relaxed);
                    let entry = Entry::Evaluated {
                        holds: false,
                        facts: facts_of(row),
                        error: row.error().map(str::to_owned),
                    };
                    (key_text(row.key()), entry, false)
                }
                None => {
                    let subject = key_text(key);
                    if read.contains(&subject) {
                        decided.not_readable.fetch_add(1, Ordering::Relaxed);
                        (subject, Entry::NotReadable, true)
                    } else {
                        decided.evaluated.fetch_add(1, Ordering::Relaxed);
                        // Of one not tried, why none was any more.
                        let error = unread.get(&subject).or(stuck.as_ref()).cloned();
                        let entry = Entry::Evaluated {
                            holds: false,
                            facts: BTreeMap::new(),
                            error,
                        };
                        (subject, entry, false)
                    }
                }
            };
            let place = place_of(run, rule, Some(&subject));
            let at = self.now();
            if gone && !recorded {
                // The run's first row not read is recorded with its entry.
                let mut tx = conn.begin().await?;
                log::write(&mut tx, at, place, &entry).await?;
                list(&mut tx, rule, run, at).await?;
                tx.commit().await?;
                recorded = true;
            } else {
                log::write(&mut conn, at, place, &entry).await?;
            }
        }
        drop(conn);
        let outcome = self.decide_rows(&mut course, &holding).await?.outcome;
        match (outcome, why) {
            // What fired does not fire again. One that ended before its last
            // row — its most per run fired, the rule stopped — is over, as
            // it is for the rows it read.
            (RunOutcome::Completed, Some(e)) if again => Err(e),
            (RunOutcome::Completed, _) => Ok(match failed {
                Some(reason) => RunOutcome::Failed { reason },
                None => RunOutcome::Completed,
            }),
            (outcome, _) => Ok(outcome),
        }
    }

    /// Whether the event of `window` was handed to `rule` often and long
    /// enough ([`given_up`]), this run among the times; never a request's,
    /// whose caller is told it failed. Not either when its log, as long as a
    /// busy rule's is, took too long to say: the event is then handed again.
    async fn handed_enough(&self, rule: &Rule, window: &str) -> Result<bool, Error> {
        let Some(event) = window.strip_prefix("event:") else {
            return Ok(false);
        };
        let now = self.now();
        let mut tx = self.pool().begin().await?;
        limit(&mut tx, LONGEST_READ).await?;
        // Further back, for those before it to be found though the last of
        // them waited long.
        let told: Result<(i64, Option<DateTime<Utc>>), sqlx::Error> = sqlx::query_as(
            "SELECT count(*), min(at) FROM magic_automations.log \
             WHERE rule_id = $1 AND at > $2 AND entry ->> 'kind' = 'triggered' \
               AND entry #>> '{by,trigger}' = 'event' AND entry #>> '{by,id}' = $3",
        )
        .bind(rule.id.0)
        .bind(clamped(now - LONGEST_HANDED * 3))
        .bind(event)
        .fetch_one(&mut *tx)
        .await;
        let (times, first) = match told.map_err(Error::from) {
            Ok(told) => told,
            Err(e) if is_slow(&e) => return Ok(false),
            Err(e) => return Err(e),
        };
        tx.rollback().await?;
        Ok(given_up(times, first.map(Into::into), now))
    }

    /// Decides the rows that changed since the rule's last sweep or, when
    /// that is not all there is to read, every one.
    async fn swept(
        &self,
        rule: &Rule,
        run: RunId,
        tick: SystemTime,
        turn: Option<Turn>,
        (stop, decided): (&Stop, &Decided),
    ) -> Result<(RunOutcome, Option<Turn>), Error> {
        self.beat().await?;
        let definition = &rule.definition;
        let lens = self.lens(rule, definition).await?;
        let condition = lens.condition(definition)?;
        let revision = self.0.settings.revision.as_deref();
        let way = plan(&condition, definition, revision);
        let page = lens.page(definition)?;
        // One that does not hold says when to read it again, so the database
        // leaves none out; where data alone changes it, it does.
        let page = match page.timing(&definition.time_zone) {
            Timing::Dated => page.unfiltered().dated(),
            Timing::Still | Timing::Unknown(_) => page,
        };
        let window = format!("sweep:{}", crate::value::rfc3339(tick));
        let mut course = Course {
            rule,
            run,
            sweep: true,
            window: &window,
            days: &lens.days,
            stop,
            decided,
            turn,
            used: false,
            renewed: Instant::now(),
            size: PAGE,
            good: 0,
            tries: HashMap::new(),
            newly: 0,
        };
        if let Way::Noted(_) = way {
            if let Some(ended) = self.absorb(&mut course).await? {
                return Ok((ended, course.turn));
            }
            self.copy_shared(rule, run).await?;
        }
        let watched = match self.watched_by(&mut course, &way).await? {
            Ok(watched) => watched,
            Err(ended) => return Ok((ended, course.turn)),
        };
        let plan = match &way {
            Way::Noted(plan) => Some(plan),
            Way::Walked(_) => None,
        };
        let noted = match plan.filter(|_| watched.noted) {
            None => false,
            Some(plan) => match self.climb(&mut course, &condition, plan).await? {
                Ok(whole) => !whole,
                Err(ended) => return Ok((ended, course.turn)),
            },
        };
        let outcome = if !noted {
            let walk = Walk {
                condition: &condition,
                page: &page,
                sure: watched.sure,
                print: plan.map(|plan| plan.print.as_str()),
            };
            self.walk(&mut course, &walk).await?
        } else {
            match self.claims(&mut course, &page).await? {
                RunOutcome::Completed if !definition.trigger.fires_on_entering() => {
                    self.held_rows(&mut course, &page).await?
                }
                outcome => outcome,
            }
        };
        Ok((outcome, course.turn))
    }

    /// `waits`, renewing `run`'s lease of `rule` meanwhile: why the run
    /// ends, once it no longer holds it. It holds no connection between two
    /// renewals, and one that fails is made again long before the lease runs
    /// out.
    async fn while_held<T>(
        &self,
        rule: &Rule,
        run: RunId,
        waits: impl Future<Output = T> + Send,
    ) -> Result<T, RunOutcome> {
        let lost = async {
            loop {
                tokio::time::sleep(lease::LEASE / 4).await;
                match self.renewed(rule, run).await {
                    Ok(None) => {}
                    Ok(Some(lost)) => return lost,
                    Err(e) => {
                        tracing::warn!(rule = %rule.id, %run, "automations: the lease of a sweep could not be renewed: {e}");
                    }
                }
            }
        };
        tokio::select! {
            biased;
            done = waits => Ok(done),
            lost = lost => Err(lost),
        }
    }

    /// Renews `run`'s lease of `rule`: why the run ends, if it no longer
    /// holds it.
    async fn renewed(&self, rule: &Rule, run: RunId) -> Result<Option<RunOutcome>, sqlx::Error> {
        let mut tx = self.keeping().await?;
        let lost = lease::renew(&mut tx, (rule.id, rule.version), run).await?;
        tx.commit().await?;
        Ok(lost)
    }

    /// Renews the run's lease once a quarter of it passed: why the run ends,
    /// if it no longer holds it.
    pub(crate) async fn renew(
        &self,
        course: &mut Course<'_>,
    ) -> Result<Option<RunOutcome>, sqlx::Error> {
        if !course.sweep || course.renewed.elapsed() <= lease::LEASE / 4 {
            return Ok(None);
        }
        let lost = self.renewed(course.rule, course.run).await?;
        if lost.is_none() {
            course.renewed = Instant::now();
        }
        Ok(lost)
    }

    /// Gives the run's turn to whoever waits for it and, `rest` later, waits
    /// for another, before it reads a page: why the run ends, if it does. A
    /// turn no page was read in is kept.
    pub(crate) async fn turn_over(
        &self,
        course: &mut Course<'_>,
        rest: Duration,
    ) -> Result<Option<RunOutcome>, Error> {
        if !std::mem::take(&mut course.used) {
            return Ok(None);
        }
        course.turn = None;
        if !rest.is_zero() {
            tokio::select! {
                () = course.stop.asked() => {}
                () = tokio::time::sleep(rest) => {}
            }
        }
        if course.stop.requested() {
            return Ok(Some(RunOutcome::Stopped));
        }
        if let Some(lost) = self.take_turn(course).await {
            return Ok(Some(lost));
        }
        Ok(self.renew(course).await?)
    }

    /// Waits for the turn of the run's owner: why the run ends, if its lease
    /// was lost meanwhile.
    async fn take_turn(&self, course: &mut Course<'_>) -> Option<RunOutcome> {
        let waits = self.0.turns.of(self.pool(), &course.rule.owner);
        match self.while_held(course.rule, course.run, waits).await {
            Ok(turn) => {
                course.turn = Some(turn);
                None
            }
            Err(lost) => Some(lost),
        }
    }

    /// Decides `rows`, of which the condition holds, in order: each asked
    /// the AI about, if the rule does, held back by a guard or fired, until
    /// the run ends or fired its most.
    pub(crate) async fn decide_rows(
        &self,
        course: &mut Course<'_>,
        rows: &[Row],
    ) -> Result<Paged, Error> {
        let (rule, run, sweep) = (course.rule, course.run, course.sweep);
        let (window, decided) = (course.window, course.decided);
        let definition = &rule.definition;
        let mut full = false;
        for row in rows {
            if course.stop.requested() {
                return Ok(Paged::ended(RunOutcome::Stopped));
            }
            if let Some(lost) = self.renew(course).await? {
                return Ok(Paged::ended(lost));
            }
            let subject = key_text(row.key());
            decided.evaluated.fetch_add(1, Ordering::Relaxed);
            let evaluated = Entry::Evaluated {
                holds: true,
                facts: facts_of(row),
                error: None,
            };
            let place = place_of(run, rule, Some(&subject));
            log::write(
                &mut *self.pool().acquire().await?,
                self.now(),
                place,
                &evaluated,
            )
            .await?;
            if definition
                .guards
                .max_per_run
                .is_some_and(|most| decided.fired.load(Ordering::Relaxed) >= u64::from(most))
            {
                return Ok(Paged::ended(RunOutcome::LimitReached));
            }
            let firing = Firing {
                rule: rule.id,
                version: rule.version,
                subject: &subject,
                window,
                run,
            };
            let mut bindings = Bindings::of(row.facts(), course.days);
            if let Some(ask) = &definition.ask {
                // What fired already, or a guard holds back, is not worth
                // the AI's time.
                let mut tx = self.keeping().await?;
                let lost = match sweep {
                    true => lease::fence(&mut tx, (rule.id, rule.version), run).await?,
                    false => None,
                };
                if let Some(lost) = lost {
                    return Ok(Paged::ended(lost));
                }
                let at = self.now();
                if let Some(gate) = gate(&mut tx, definition, firing, at, sweep).await? {
                    full |= gate.is_crowded();
                    gate.log(&mut tx, (place, row.until()), at, sweep).await?;
                    tx.commit().await?;
                    continue;
                }
                drop(tx);
                let origin = Origin {
                    rule: rule.id,
                    version: rule.version,
                    owner: rule.owner.clone(),
                    subject: definition.subject.clone(),
                    key: row.key().to_vec(),
                    idempotency_key: format!("{}:{}:{subject}:{window}", rule.id, rule.version),
                    reference: None,
                };
                let asks = self.decision(ask, &definition.time_zone, origin, firing, &bindings);
                let asked = if sweep {
                    // However long it takes to answer, it keeps nobody
                    // waiting for the turn.
                    course.turn = None;
                    let asked = match self.while_held(rule, run, asks).await {
                        Ok(asked) => asked?,
                        Err(lost) => return Ok(Paged::ended(lost)),
                    };
                    if let Some(lost) = self.take_turn(course).await {
                        return Ok(Paged::ended(lost));
                    }
                    asked
                } else {
                    asks.await?
                };
                match asked {
                    Ok((holds, fields)) => {
                        if !holds {
                            if sweep {
                                let mut tx = self.keeping().await?;
                                if let Some(lost) =
                                    lease::fence(&mut tx, (rule.id, rule.version), run).await?
                                {
                                    return Ok(Paged::ended(lost));
                                }
                                hold(&mut tx, rule.id, &subject, row.until()).await?;
                                tx.commit().await?;
                            }
                            continue;
                        }
                        for (name, value) in fields {
                            bindings = bindings.with(format!("ai.{name}"), value);
                        }
                    }
                    Err(failure) => {
                        if failure.is_transient() {
                            decided.fail(failure);
                            full = true;
                        }
                        continue;
                    }
                }
            }
            match self
                .fire(
                    definition,
                    (firing, rule.renames),
                    &bindings,
                    sweep,
                    row.until(),
                )
                .await?
            {
                Fate::Fired => {
                    decided.fired.fetch_add(1, Ordering::Relaxed);
                }
                Fate::Passed => {}
                Fate::Crowded => full = true,
                Fate::Stopped(stopped) => return Ok(Paged::ended(stopped)),
            }
        }
        Ok(Paged {
            outcome: RunOutcome::Completed,
            full,
        })
    }

    /// The AI condition's decision of a row in a window: asked once, and the
    /// same for a run handed the window again. Its fields when it holds; a
    /// failure, logged, when the AI could not be asked.
    async fn decision(
        &self,
        ask: &super::AiCondition,
        time_zone: &str,
        origin: Origin,
        firing: Firing<'_>,
        bindings: &Bindings,
    ) -> Result<Result<(bool, BTreeMap<String, String>), super::Failure>, Error> {
        let place = Place {
            run: firing.run,
            rule: firing.rule,
            version: firing.version,
            subject: Some(firing.subject),
        };
        let known: Option<(bool, sqlx::types::Json<BTreeMap<String, String>>)> = sqlx::query_as(
            "SELECT holds, fields FROM magic_automations.decisions \
             WHERE rule_id = $1 AND version = $2 AND subject = $3 AND window_key = $4",
        )
        .bind(firing.rule.0)
        .bind(firing.version)
        .bind(firing.subject)
        .bind(firing.window)
        .fetch_optional(self.pool())
        .await?;
        if let Some((holds, fields)) = known {
            let mut conn = self.pool().acquire().await?;
            log::write(&mut conn, self.now(), place, &Entry::AskedBefore { holds }).await?;
            return Ok(Ok((holds, fields.0)));
        }
        let asked = self.ask(ask, time_zone, origin, bindings).await;
        let mut conn = self.pool().acquire().await?;
        let (entry, holds, fields) = match asked {
            Ok(answer) => answer,
            Err(failure) => {
                let entry = Entry::AskFailed {
                    reason: failure.reason().to_owned(),
                };
                log::write(&mut conn, self.now(), place, &entry).await?;
                return Ok(Err(failure));
            }
        };
        log::write(&mut conn, self.now(), place, &entry).await?;
        // Two runs of one window at once both ask; the first to store its
        // answer decides for both, and the log says so.
        let (stored, fields): (bool, sqlx::types::Json<BTreeMap<String, String>>) = sqlx::query_as(
            "INSERT INTO magic_automations.decisions \
                 (rule_id, version, subject, window_key, holds, fields, at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT (rule_id, version, subject, window_key) \
             DO UPDATE SET holds = decisions.holds \
             RETURNING holds, fields",
        )
        .bind(firing.rule.0)
        .bind(firing.version)
        .bind(firing.subject)
        .bind(firing.window)
        .bind(holds)
        .bind(sqlx::types::Json(&fields))
        .bind(clamped(self.now()))
        .fetch_one(&mut *conn)
        .await?;
        if stored != holds {
            let decided = Entry::AskedBefore { holds: stored };
            log::write(&mut conn, self.now(), place, &decided).await?;
        }
        Ok(Ok((stored, fields.0)))
    }

    /// Asks the AI condition of a row: the entry that says what it
    /// answered, whether it holds, and the fields of a yes that holds.
    async fn ask(
        &self,
        ask: &super::AiCondition,
        time_zone: &str,
        origin: Origin,
        bindings: &Bindings,
    ) -> Result<(Entry, bool, BTreeMap<String, String>), super::Failure> {
        let ai = self.0.ai.as_ref().ok_or_else(|| {
            super::Failure::permanent("the rule asks the AI, and the engine has no AI")
        })?;
        let writer = template::Writer {
            formatter: &*self.0.formatter,
            pool: self.pool(),
            owner: &origin.owner,
            time_zone,
        };
        let variables = bindings
            .told(&ask.facts)
            .variables_for(&[ask.question.as_str()], &writer)
            .await?;
        let question = Question {
            question: template::fill(&ask.question, &variables)
                .map_err(super::Failure::permanent)?,
            origin,
            facts: bindings.values(&ask.facts),
            fields: ask.fields.clone(),
        };
        let decision = ai.decide(&question).await?;
        let holds = decision.holds && decision.confidence >= ask.threshold;
        let fields = if holds {
            decision.fields.clone()
        } else {
            BTreeMap::new()
        };
        let entry = Entry::Asked {
            holds,
            answer: decision.holds,
            confidence: decision.confidence,
            threshold: ask.threshold,
            fields: decision.fields,
            cost: decision.cost,
        };
        Ok((entry, holds, fields))
    }

    /// Fires `definition` for a row, one firing of a rule at a time, at the
    /// moment it is decided: its actions become jobs — unless the rule
    /// stopped since the run began, the row fired in this window already,
    /// entered the state in another sweep, or a guard holds it back. A row a
    /// sweep fires for is read again at `next`, if at any moment.
    async fn fire(
        &self,
        definition: &Definition,
        (firing, renames): (Firing<'_>, i32),
        bindings: &Bindings,
        sweep: bool,
        next: Option<SystemTime>,
    ) -> Result<Fate, Error> {
        let place = Place {
            run: firing.run,
            rule: firing.rule,
            version: firing.version,
            subject: Some(firing.subject),
        };
        let mut tx = self.keeping().await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1, ($2 % 2147483647)::int)")
            .bind(FIRING_LOCK)
            .bind(firing.rule.0)
            .execute(&mut *tx)
            .await?;
        let now = self.now();
        type State = (bool, bool, i32, bool, Option<i64>, bool, i32);
        let state: Option<State> = sqlx::query_as(
            "SELECT active, halted, version, \
                    (SELECT halted FROM magic_automations.engine WHERE id = 1), sweep_run, \
                    archived_at IS NOT NULL, renames \
             FROM magic_automations.rules WHERE id = $1 FOR SHARE",
        )
        .bind(firing.rule.0)
        .fetch_optional(&mut *tx)
        .await?;
        let stopped = match state {
            None => Some(RunOutcome::Deactivated),
            Some((.., true, _)) => Some(RunOutcome::Archived),
            Some((_, halted, _, all, ..)) if halted || all => Some(RunOutcome::Halted),
            Some((false, ..)) => Some(RunOutcome::Deactivated),
            // A new version, or a shared fact renamed in this one: what the
            // run read is not what the rule says now.
            Some((_, _, version, .., now)) if version != firing.version || now != renames => {
                Some(RunOutcome::Superseded)
            }
            // A sweep fires only while the rule is still its own.
            Some((.., holder, _, _)) if sweep && holder != Some(firing.run.0) => {
                Some(RunOutcome::LeaseLost)
            }
            Some(_) => None,
        };
        if let Some(stopped) = stopped {
            return Ok(Fate::Stopped(stopped));
        }
        if let Some(gate) = gate(&mut tx, definition, firing, now, sweep).await? {
            let fate = match gate.is_crowded() {
                true => Fate::Crowded,
                false => Fate::Passed,
            };
            gate.log(&mut tx, (place, next), now, sweep).await?;
            tx.commit().await?;
            return Ok(fate);
        }
        sqlx::query(
            "INSERT INTO magic_automations.fired (rule_id, version, subject, window_key, run, at) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(firing.rule.0)
        .bind(firing.version)
        .bind(firing.subject)
        .bind(firing.window)
        .bind(firing.run.0)
        .bind(clamped(now))
        .execute(&mut *tx)
        .await?;
        if sweep {
            hold(&mut tx, firing.rule, firing.subject, next).await?;
        }
        let to = jobs::Enqueue {
            definition,
            firing,
            parent: None,
            bindings,
            now,
            cancelled: None,
        };
        let jobs = jobs::enqueue(&mut tx, to, &definition.actions).await?;
        let entry = Entry::Fired {
            window: firing.window.to_owned(),
            jobs,
        };
        log::write(&mut tx, now, place, &entry).await?;
        tx.commit().await?;
        Ok(Fate::Fired)
    }
}

/// What a run takes before it runs.
#[derive(Debug)]
pub(crate) enum Take {
    /// Nothing: an event's run, a request's.
    Nothing,
    /// Its rule's sweep lease: a sweep asked for.
    Rule,
    /// Its rule's sweep lease and its due tick, moved to `next`, in the
    /// owner's turn it has already.
    Tick {
        version: i32,
        next: DateTime<Utc>,
        now: DateTime<Utc>,
        turn: Turn,
    },
}

/// What became of a row the condition held of.
enum Fate {
    /// It fired.
    Fired,
    /// It did not fire, for a reason the log says.
    Passed,
    /// The same, the rule having fired its most per hour.
    Crowded,
    /// The rule stopped since the run began: no more rows fire.
    Stopped(RunOutcome),
}

/// Why a row does not fire, found before it does.
enum Gate {
    /// It fired in this window already.
    Repeated(String),
    /// Another sweep found it entered the state.
    Holding,
    /// A guard holds it back.
    Held(Guard),
}

impl Gate {
    /// Whether it holds back any row, not this one alone.
    fn is_crowded(&self) -> bool {
        matches!(self, Gate::Held(Guard::MaxPerHour { .. }))
    }

    /// Logs it, and records a row a sweep found as holding, read again at
    /// `next`, unless what held it back passes — the most per hour — so that
    /// it enters at the next sweep.
    async fn log(
        self,
        conn: &mut PgConnection,
        (place, next): (Place<'_>, Option<SystemTime>),
        now: SystemTime,
        sweep: bool,
    ) -> Result<(), sqlx::Error> {
        let (entry, keeps) = match self {
            Gate::Repeated(window) => (Entry::Repeated { window }, true),
            Gate::Holding => (Entry::Entered, true),
            Gate::Held(guard) => {
                let keeps = guard.keeps_state();
                (Entry::Held { guard }, keeps)
            }
        };
        if sweep && keeps {
            let subject = place.subject.unwrap_or_default();
            hold(&mut *conn, place.rule, subject, next).await?;
        }
        log::write(conn, now, place, &entry).await
    }
}

/// Whether the firing `f` of `magic_automations.fired` counts toward the
/// cooldown and the most per hour: not when every job it made is dead, for
/// nobody was told — until a job of it is retried by hand.
const TOLD: &str = "(SELECT bool_and(j.state = 'dead') FROM magic_automations.jobs j \
                     WHERE j.rule_id = f.rule_id AND j.version = f.version \
                       AND j.subject = f.subject AND j.window_key = f.window_key) \
                    IS NOT TRUE";

/// Why `firing` does not fire, if it does not: it fired in its window
/// already, another sweep found it entered, a job of an earlier run has not
/// finished yet (a message in quiet hours, a retry, a wait, an approval, the
/// worker's queue), or a guard holds it back — a guard counting the firings
/// that told somebody ([`TOLD`]).
async fn gate(
    conn: &mut PgConnection,
    definition: &Definition,
    firing: Firing<'_>,
    now: SystemTime,
    sweep: bool,
) -> Result<Option<Gate>, sqlx::Error> {
    let guards = &definition.guards;
    let every_run = sweep && !definition.trigger.fires_on_entering();
    let (fired, holding, waiting, last, in_last_hour): (
        bool,
        bool,
        Option<String>,
        Option<DateTime<Utc>>,
        i64,
    ) = sqlx::query_as(&format!(
        "SELECT EXISTS (SELECT 1 FROM magic_automations.fired \
                        WHERE rule_id = $1 AND version = $2 AND subject = $3 \
                          AND window_key = $4), \
                $5 AND EXISTS (SELECT 1 FROM magic_automations.holding \
                               WHERE rule_id = $1 AND subject = $3), \
                CASE WHEN $9 THEN (SELECT window_key FROM magic_automations.jobs \
                                   WHERE rule_id = $1 AND subject = $3 \
                                     AND state IN ('pending', 'running', 'waiting') \
                                   LIMIT 1) END, \
                CASE WHEN $6 THEN (SELECT max(f.at) FROM magic_automations.fired f \
                                   WHERE f.rule_id = $1 AND f.subject = $3 AND {TOLD}) END, \
                (SELECT count(*) FROM (SELECT 1 FROM magic_automations.fired f \
                                       WHERE f.rule_id = $1 AND f.at > $7 AND {TOLD} \
                                       LIMIT $8) n)",
    ))
    .bind(firing.rule.0)
    .bind(firing.version)
    .bind(firing.subject)
    .bind(firing.window)
    .bind(sweep && definition.trigger.fires_on_entering())
    .bind(guards.cooldown.is_some())
    .bind(clamped(now - Duration::from_secs(60 * 60)))
    .bind(guards.max_per_hour.map_or(0, i64::from))
    .bind(every_run)
    .fetch_one(conn)
    .await?;
    if fired {
        return Ok(Some(Gate::Repeated(firing.window.to_owned())));
    }
    if let Some(window) = waiting {
        return Ok(Some(Gate::Repeated(window)));
    }
    if holding {
        return Ok(Some(Gate::Holding));
    }
    Ok(held(guards, last.map(Into::into), in_last_hour, now).map(Gate::Held))
}

/// Whether a read that failed so — a run's, or a follow-up's recheck — may
/// succeed if tried again: not a rule that no longer checks, nor a
/// statement the database refuses for what it says — a key not of its
/// column's type, a grant the role lacks — nor a read refused for a role
/// that bypasses row-level security, which fail the same however often
/// they run.
pub(crate) fn worth_retrying(error: &Error) -> bool {
    let refused = |e: &dyn sqlx::error::DatabaseError| {
        e.code()
            .is_some_and(|code| code.starts_with("22") || code.starts_with("42"))
    };
    match error {
        Error::Invalid(_) | Error::Facts(crate::Error::BypassesRowSecurity { .. }) => false,
        Error::Database(sqlx::Error::Database(e))
        | Error::Facts(crate::Error::Database(sqlx::Error::Database(e))) => !refused(e.as_ref()),
        _ => true,
    }
}

/// Lists `run` among those of `rule` ([`Engine::rule_runs`]) though it
/// fired nothing, once however often: kept beside the firings and pruned
/// with them.
pub(crate) async fn list(
    conn: &mut PgConnection,
    rule: &Rule,
    run: RunId,
    at: SystemTime,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO magic_automations.listed (rule_id, version, run, at) \
         VALUES ($1, $2, $3, $4) ON CONFLICT (rule_id, run) DO NOTHING",
    )
    .bind(rule.id.0)
    .bind(rule.version)
    .bind(run.0)
    .bind(clamped(at))
    .execute(conn)
    .await?;
    Ok(())
}

/// Where an entry of `run` about `subject` goes.
pub(crate) fn place_of<'a>(run: RunId, rule: &Rule, subject: Option<&'a str>) -> Place<'a> {
    Place {
        run,
        rule: rule.id,
        version: rule.version,
        subject,
    }
}

/// What a run decided, as it goes: kept apart from the task that decides,
/// so that a run that panics still says what it did.
#[derive(Default)]
pub(crate) struct Decided {
    pub(crate) evaluated: AtomicU64,
    not_readable: AtomicU64,
    fired: AtomicU64,
    failure: Mutex<Option<Failure>>,
}

impl Decided {
    /// Records the first failure worth handing the run again for.
    fn fail(&self, failure: Failure) {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert(failure);
    }

    /// The failure recorded, if any.
    fn failure(&self) -> Option<Failure> {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The facts a row read, as the log keeps them.
fn facts_of(row: &Row) -> std::collections::BTreeMap<String, serde_json::Value> {
    row.facts()
        .iter()
        .map(|(k, v)| (k.clone(), log::json(v)))
        .collect()
}

/// Records that a sweep rule's condition holds of each of `subjects`.
pub(crate) async fn hold_all(
    conn: &mut PgConnection,
    rule: RuleId,
    subjects: impl Iterator<Item = &String>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO magic_automations.holding (rule_id, subject) \
         SELECT $1, s.subject FROM unnest($2::text[]) AS s (subject) ON CONFLICT DO NOTHING",
    )
    .bind(rule.0)
    .bind(subjects.collect::<Vec<_>>())
    .execute(conn)
    .await
    .map(drop)
}

/// Records that a sweep rule's condition holds of a row, which is read again
/// at `next`, or once something changes of it.
pub(crate) async fn hold(
    conn: &mut PgConnection,
    rule: RuleId,
    subject: &str,
    next: Option<SystemTime>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO magic_automations.holding (rule_id, subject) VALUES ($1, $2) \
         ON CONFLICT DO NOTHING",
    )
    .bind(rule.0)
    .bind(subject)
    .execute(&mut *conn)
    .await?;
    file(conn, rule, &[(subject.to_owned(), next.map(Filed::at))]).await
}

/// A new run's id.
pub(crate) async fn next_run(conn: &mut PgConnection) -> Result<RunId, sqlx::Error> {
    sqlx::query_scalar("SELECT nextval('magic_automations.runs')")
        .fetch_one(conn)
        .await
        .map(RunId)
}

/// Whether `actions` send a message, which quiet hours hold.
pub(crate) fn sends(actions: &[Action]) -> bool {
    actions.iter().any(|a| matches!(a, Action::Send { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Interval;
    use serde_json::json;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    const DAY: u64 = 24 * 60 * 60;

    #[test]
    fn a_row_within_its_cooldown_is_held_back() {
        let guards = Guards::default().cooldown(Interval::days(7));
        let now = at(100 * DAY);
        assert_eq!(
            held(&guards, Some(at(94 * DAY)), 0, now),
            Some(Guard::Cooldown {
                until: at(101 * DAY)
            })
        );
        assert_eq!(held(&guards, Some(at(93 * DAY)), 0, now), None);
        assert_eq!(held(&guards, None, 0, now), None);
    }

    #[test]
    fn a_rule_fires_its_most_per_hour() {
        let guards = Guards::default().max_per_hour(3);
        assert_eq!(held(&guards, None, 2, at(DAY)), None);
        assert_eq!(
            held(&guards, None, 3, at(DAY)),
            Some(Guard::MaxPerHour { most: 3 })
        );
        assert_eq!(
            held(&Guards::default(), Some(at(DAY)), 1_000, at(DAY)),
            None
        );
    }

    #[test]
    fn an_event_is_given_up_once_handed_often_and_for_long() {
        let hour = 60 * 60;
        let now = at(DAY);
        assert!(!given_up(1, None, now));
        assert!(!given_up(10, Some(at(DAY - 300)), now), "a lock may last");
        assert!(!given_up(4, Some(at(DAY - 2 * hour)), now), "seldom handed");
        assert!(!given_up(5, Some(at(DAY - hour + 1)), now));
        assert!(given_up(5, Some(at(DAY - hour)), now));
    }

    #[test]
    fn an_event_names_its_rows_by_its_subject_or_its_body() {
        let by = |key: EventKey| {
            Definition::new(
                "orders",
                Trigger::Event {
                    types: vec!["order.placed.v1".into()],
                    key,
                },
            )
        };
        let event = Event::new(
            "acme",
            "e1",
            "order.placed.v1",
            json!({"id": 7, "ids": ["a", "b", "a"], "x": {}}),
        )
        .subject("42");
        assert_eq!(
            keys_of(&by(EventKey::Subject), &event, None),
            Ok(vec![vec![Value::String("42".into())]])
        );
        assert_eq!(
            keys_of(&by(EventKey::Body("/id".into())), &event, None),
            Ok(vec![vec![Value::Int(7)]])
        );
        assert_eq!(
            keys_of(&by(EventKey::Body("/ids".into())), &event, None),
            Ok(vec![
                vec![Value::String("a".into())],
                vec![Value::String("b".into())]
            ])
        );
        assert!(keys_of(&by(EventKey::Body("/x".into())), &event, None).is_err());
        assert!(keys_of(&by(EventKey::Body("/missing".into())), &event, None).is_err());
        let anonymous = Event::new("acme", "e2", "order.placed.v1", json!({}));
        assert!(keys_of(&by(EventKey::Subject), &anonymous, None).is_err());
    }

    #[test]
    fn a_registered_event_names_its_rows_where_its_type_says() {
        let rule = Definition::new(
            "orders",
            Trigger::Event {
                types: vec!["order.delivered.v1".into()],
                key: EventKey::Subject,
            },
        );
        let event = Event::new("acme", "e1", "order.delivered.v1", json!({"ids": [3, 4]}))
            .subject("ignored");
        let delivered = |subject: &str| {
            EventType::new("order.delivered.v1", Some(subject)).key(EventKey::Body("/ids".into()))
        };
        assert_eq!(
            keys_of(&rule, &event, Some(&delivered("orders"))),
            Ok(vec![vec![Value::Int(3)], vec![Value::Int(4)]])
        );
        // Registered with no key, the rule's is read.
        assert_eq!(
            keys_of(
                &rule,
                &event,
                Some(&EventType::new("order.delivered.v1", Some("orders")))
            ),
            Ok(vec![vec![Value::String("ignored".into())]])
        );
        // Another subject's event names no row of the rule's.
        assert_eq!(
            keys_of(&rule, &event, Some(&delivered("customers"))),
            Err("the event names rows of customers, and the rule is about orders".into())
        );
    }

    #[test]
    fn a_key_named_as_text_is_the_row_of_that_key() {
        assert!(same_key(&[Value::String("42".into())], &[Value::Int(42)]));
        assert!(!same_key(&[Value::String("42".into())], &[Value::Int(41)]));
    }
}
