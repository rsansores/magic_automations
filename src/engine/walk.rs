//! Reading every row of a rule's subject, a page of its keys at a time: what
//! a sweep does until what changes is all there is to read, and whenever
//! that is in doubt. And reading the rows of given keys, whichever sweep
//! asks: a read that fails for what some row has is made again of fewer,
//! until the row is found, and the rest go on without it.

use super::log::{self, key_of, key_text, Entry};
use super::notes::{by_index, file, limit, Filed, LONGEST_READ};
use super::run::{hold_all, place_of, Course};
use super::{lease, Engine, Error, Rule, RunId, RunOutcome};
use crate::value::clamped;
use crate::{Query, Row, Value};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Postgres, Transaction};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

/// How many keys a page is of, at most.
pub(crate) const PAGE: u32 = 500;

/// How many rows a run may find it cannot read, that none found before,
/// until it ends: a table that fails whole costs each tick so much.
pub(crate) const MOST_STUCK: usize = 20;

/// How many pages a walk reads before it rests between them.
const AT_ONCE: u32 = 4;

/// How many times what a page took it then rests, and how long at most.
const RESTS: u32 = 3;
const LONGEST_REST: Duration = Duration::from_secs(15);

/// How long a read takes that is rested after at once, the first too.
const LONG: Duration = Duration::from_secs(1);

/// How long a row that could not be read waits to be read again, at most.
const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);

/// A row's key, and as it is stored.
pub(crate) type Key = (Vec<Value>, String);

/// A page of a subject's keys, in the order it is walked in, and whether it
/// is the last.
pub(crate) struct Keys {
    pub(crate) keys: Vec<Vec<Value>>,
    pub(crate) last: bool,
}

/// What a walk reads by.
pub(crate) struct Walk<'w> {
    /// The rule's condition alone, which lists the keys.
    pub(crate) condition: &'w Query<'w>,
    /// It and the facts the rule's texts read.
    pub(crate) page: &'w Query<'w>,
    /// Whether its changes are noted since before it begins.
    pub(crate) sure: bool,
    /// The plan they are noted by.
    pub(crate) print: Option<&'w str>,
}

impl Walk<'_> {
    /// What tells apart two walks one may not go on with the other's: all
    /// that decides which rows are found.
    fn of(&self, rule: &Rule) -> String {
        let definition = &rule.definition;
        let mut of = DefaultHasher::new();
        self.print.hash(&mut of);
        definition.subject.hash(&mut of);
        definition.condition.hash(&mut of);
        definition.time_zone.hash(&mut of);
        // What its facts are, for one with no plan.
        format!("{:?}", self.condition.sources()).hash(&mut of);
        format!("{:016x}", of.finish())
    }
}

/// Where a walk is, as the rule keeps it: what a run that ended before its
/// last page leaves the next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Mark {
    /// The last key of the pages done with, as stored.
    after: Option<String>,
    /// Whether the changes of its rule were noted before it began.
    sure: bool,
    /// What it walks by ([`Walk::of`]).
    of: String,
}

impl Mark {
    /// Whether a walk by `of`, `sure` of the changes or not, goes on from
    /// here; `whole` when every row was asked to be read since it began.
    fn goes_on(&self, of: &str, sure: bool, whole: bool) -> bool {
        self.of == of && self.sure == sure && !whole
    }
}

/// What reading some keys came to.
#[derive(Default)]
pub(crate) struct Look {
    /// The rows found.
    pub(crate) rows: Vec<Row>,
    /// Every key read, as stored, whether its row was found or not.
    pub(crate) read: Vec<String>,
    /// Those that could not be, and why.
    pub(crate) unread: Vec<(String, Error)>,
    /// Why the rest were not read, [`MOST_STUCK`] of them having failed.
    pub(crate) stuck: Option<String>,
}

impl Look {
    fn found(&mut self, keys: &[Key], rows: Vec<Row>) {
        self.rows.extend(rows);
        self.read.extend(keys.iter().map(|(_, text)| text.clone()));
    }
}

/// What a page read left to do.
pub(crate) struct Settled {
    /// The rows to decide: those that entered the state or, of a rule that
    /// fires at every run, those in it.
    pub(crate) enter: Vec<Row>,
}

/// The SQLSTATE the database refused something with.
pub(crate) fn code_of(error: &Error) -> Option<String> {
    match error {
        Error::Database(sqlx::Error::Database(e))
        | Error::Facts(crate::Error::Database(sqlx::Error::Database(e))) => {
            e.code().map(|code| code.into_owned())
        }
        _ => None,
    }
}

/// Whether a read that failed so may go well of fewer rows: it took too
/// long, or some value of theirs cannot be computed with.
pub(crate) fn splits(error: &Error) -> bool {
    is_slow(error) || code_of(error).is_some_and(|code| code.starts_with("22"))
}

/// Whether a read failed for taking too long.
pub(crate) fn is_slow(error: &Error) -> bool {
    code_of(error).as_deref() == Some("57014")
}

/// When a row is read again that was read at `now`, and until when what was
/// found of it stands: `enters` if it is to fire.
fn next_of(row: &Row, enters: bool, now: SystemTime) -> Option<Filed> {
    if enters {
        // It has no date of its own: it is read again at its turn.
        return Some(Filed {
            at: now,
            owed: true,
            tries: 0,
        });
    }
    row.until().map(Filed::at)
}

/// How long a walk rests after `pages` pages, the last of which took `took`.
fn rest_after(pages: u32, took: Duration) -> Duration {
    if pages < AT_ONCE && took < LONG {
        return Duration::ZERO;
    }
    (took * RESTS).min(LONGEST_REST)
}

impl Engine {
    /// Lists the page of `most` keys after `after` of the subject
    /// `condition` is about, and leaves `conn` in the transaction `rule`
    /// reads in, to read it: one of `run` bears its name. In one transaction
    /// when the session lists no keys apart
    /// ([`Session::begin_keys`](super::Session::begin_keys)), in two
    /// otherwise. A page of fewer than [`PAGE`] is one a read failed before:
    /// it is read by the index of its keys ([`by_index`]).
    pub(crate) async fn page<'c>(
        &self,
        conn: &'c mut PgConnection,
        rule: &Rule,
        run: Option<RunId>,
        condition: &Query<'_>,
        after: Option<&[Value]>,
        most: u32,
    ) -> Result<(Transaction<'c, Postgres>, Keys), Error> {
        let watch = condition.root().watch.as_ref();
        let mut listed = None;
        // Only there does the statement itself hold the keys to the owner's.
        if watch.is_some_and(|watch| watch.owner.is_some()) {
            let mut tx = self.begun(&mut *conn, run).await?;
            if self.0.session.begin_keys(&mut tx, rule).await? {
                limit(&mut tx, LONGEST_READ).await?;
                if most < PAGE {
                    by_index(&mut tx).await?;
                }
                let owner = Some(rule.owner.as_str());
                listed = Some(list_keys(&mut tx, condition, owner, after, most).await?);
            }
            tx.rollback().await?;
        }
        let mut tx = self.opened(conn, rule, run).await?;
        if most < PAGE {
            by_index(&mut tx).await?;
        }
        let keys = match listed {
            Some(keys) => keys,
            None => list_keys(&mut tx, condition, None, after, most).await?,
        };
        Ok((tx, keys))
    }

    /// Reads the rows of `keys` by `query`, as they are at `now`, as many at
    /// a time as the run may, in as many transactions of its rule's session:
    /// a sweep's each in a turn of its own, for one may take as long as a
    /// statement may. Why the run ends, if it does before the last.
    pub(crate) async fn look(
        &self,
        course: &mut Course<'_>,
        query: &Query<'_>,
        keys: Vec<Key>,
        now: SystemTime,
    ) -> Result<Result<Look, RunOutcome>, Error> {
        let mut look = Look::default();
        let mut left = keys.as_slice();
        let mut rest = Duration::ZERO;
        while !left.is_empty() {
            // The first is read in the turn there is.
            if let Some(ended) = self.turn_over(course, rest).await? {
                return Ok(Err(ended));
            }
            let some = &left[..left.len().min(course.size as usize)];
            let started = Instant::now();
            let rows = self.looked(course, query, some, now).await;
            rest = rest_after(0, started.elapsed());
            course.used = course.sweep;
            match rows {
                Ok(rows) => {
                    course.went_well();
                    look.found(some, rows);
                    left = &left[some.len()..];
                }
                Err(e) if !splits(&e) => return Err(e),
                // One alone too, once: it may be another that failed it.
                Err(_) if some.len() > 1 || course.size == PAGE => course.halve(count_of(some)),
                Err(e) => {
                    course.halve(1);
                    let (_, subject) = &some[0];
                    if !course.tries.contains_key(subject) {
                        course.newly += 1;
                    }
                    if course.newly >= MOST_STUCK {
                        look.stuck = Some(format!(
                            "{} of its rows could not be read, the last for: {e}",
                            course.newly
                        ));
                    }
                    look.unread.push((subject.clone(), e));
                    if look.stuck.is_some() {
                        break;
                    }
                    left = &left[1..];
                }
            }
        }
        Ok(Ok(look))
    }

    /// The rows of `keys`, in one transaction of its rule's session: by
    /// their index once a read of `course` failed.
    async fn looked(
        &self,
        course: &Course<'_>,
        query: &Query<'_>,
        keys: &[Key],
        now: SystemTime,
    ) -> Result<Vec<Row>, Error> {
        let values = values_of(query, keys);
        if values.is_empty() {
            return Ok(Vec::new());
        }
        let rule = course.rule;
        // A sweep has its own.
        let _turn = match course.sweep {
            true => None,
            false => Some(self.0.named.of(self.pool(), &rule.owner).await),
        };
        let mut conn = self.pool().acquire().await?;
        let mut tx = self.opened(&mut conn, rule, None).await?;
        if course.size < PAGE {
            by_index(&mut tx).await?;
        }
        let rows = self
            .rows_of(&mut tx, query, &rule.definition, values, now)
            .await?;
        tx.rollback().await?;
        Ok(rows)
    }

    /// Writes what `look`, as of `now`, says of its rows, while the run
    /// still holds its rule: those that left the state are no longer held;
    /// each is read again when what was found of it may no longer stand; and
    /// one to fire is owed until it does. In the same transaction, where the
    /// walk is, if it is one's page. The rows to decide, or why the run ends.
    pub(crate) async fn settle(
        &self,
        course: &mut Course<'_>,
        look: Look,
        now: SystemTime,
        mark: Option<&Mark>,
    ) -> Result<Result<Settled, RunOutcome>, Error> {
        let (rule, run) = (course.rule, course.run);
        let entering = rule.definition.trigger.fires_on_entering();
        let mut tx = self.keeping().await?;
        let lost = match mark {
            Some(mark) => marked(&mut tx, rule, run, mark).await?,
            None => lease::fence(&mut tx, (rule.id, rule.version), run).await?,
        };
        if let Some(lost) = lost {
            return Ok(Err(lost));
        }
        let held: Vec<String> = sqlx::query_scalar(
            "SELECT subject FROM magic_automations.holding \
             WHERE rule_id = $1 AND subject = ANY ($2)",
        )
        .bind(rule.id.0)
        .bind(&look.read)
        .fetch_all(&mut *tx)
        .await?;
        let held: BTreeSet<String> = held.into_iter().collect();

        let read = look.read.into_iter();
        let mut dates: BTreeMap<String, Option<Filed>> =
            read.map(|subject| (subject, None)).collect();
        let mut holds = BTreeSet::new();
        let mut enter = Vec::new();
        for row in look.rows {
            let subject = key_text(row.key());
            let enters = row.holds() && entering && !held.contains(&subject);
            dates.insert(subject.clone(), next_of(&row, enters, now));
            if row.holds() {
                holds.insert(subject);
                if enters || !entering {
                    enter.push(row);
                }
            }
        }
        let left: Vec<&String> = held.difference(&holds).collect();
        if !left.is_empty() {
            sqlx::query(
                "DELETE FROM magic_automations.holding WHERE rule_id = $1 AND subject = ANY ($2)",
            )
            .bind(rule.id.0)
            .bind(left)
            .execute(&mut *tx)
            .await?;
        }
        if !entering {
            // Whichever of them its limits let fire, so that an edit to
            // firing on entering finds which rows are in the state.
            hold_all(&mut tx, rule.id, holds.difference(&held)).await?;
        }
        let slow = look.unread.iter().filter(|(_, e)| is_slow(e));
        let slow: Vec<String> = slow.map(|(subject, _)| subject.clone()).collect();
        let unsaid = unseen(&mut tx, rule, slow).await?;
        for (subject, error) in look.unread {
            let entry = Entry::Evaluated {
                holds: false,
                facts: BTreeMap::new(),
                error: Some(error.to_string()),
            };
            let said = (!unsaid.contains(&subject)).then_some(subject.as_str());
            if said.is_none() {
                tracing::warn!(rule = %rule.id, %run, %subject, "automations: a row took too long to read, and is read again later: {error}");
            }
            log::write(&mut tx, now, place_of(run, rule, said), &entry).await?;
            course.decided.evaluated.fetch_add(1, Ordering::Relaxed);
            let tries = course
                .tries
                .get(&subject)
                .map_or(1, |t| t.saturating_add(1));
            let again = Filed {
                at: now + self.backoff(tries).min(LONGEST_WAIT),
                owed: false,
                tries,
            };
            dates.insert(subject, Some(again));
        }
        let dates: Vec<(String, Option<Filed>)> = dates.into_iter().collect();
        file(&mut tx, rule.id, &dates).await?;
        tx.commit().await?;
        Ok(Ok(Settled { enter }))
    }

    /// Reads every row of the run's rule, by `walk`, a page at a time — and
    /// every row held of it, for one gone is in no page — and decides those
    /// that entered the state, or are in it. Once its last page is done, and
    /// its changes were noted before it began, they are all there is to read.
    pub(crate) async fn walk(
        &self,
        course: &mut Course<'_>,
        walk: &Walk<'_>,
    ) -> Result<RunOutcome, Error> {
        let (rule, run) = (course.rule, course.run);
        let began = self.now();
        let mut mark = match self.walk_from(rule, run, walk).await? {
            Ok(mark) => mark,
            Err(lost) => return Ok(lost),
        };
        let mut after = mark.after.as_deref().map(key_of);
        let mut done = self.stuck_before(course, began).await?;
        let mut outcome = RunOutcome::Completed;
        // None once there are no more.
        let (mut listing, mut holding) = (true, Some(String::new()));
        let (mut pages, mut rest) = (0, Duration::ZERO);
        let (mut any, mut failed) = (false, None);
        while listing || holding.is_some() {
            if let Some(ended) = self.turn_over(course, rest).await? {
                return Ok(ended);
            }
            let started = Instant::now();
            let size = course.size;
            let held = match &holding {
                Some(after) => self.held_after(rule, after, size).await?,
                None => Vec::new(),
            };
            let now = self.now();
            let mut conn = self.pool().acquire().await?;
            let (mut tx, listed) = if listing {
                let of = walk.condition;
                match self
                    .page(&mut conn, rule, None, of, after.as_deref(), size)
                    .await
                {
                    Ok((tx, listed)) => (tx, listed),
                    Err(e) if size > 1 && splits(&e) => {
                        course.halve(size);
                        course.used = true;
                        continue;
                    }
                    Err(e) => return Err(e),
                }
            } else {
                let none = Keys {
                    keys: Vec::new(),
                    last: true,
                };
                (self.opened(&mut conn, rule, None).await?, none)
            };
            // Where the next page begins; what is kept until it is settled
            // is where this one did, for a run that ends half way through.
            let next = listed.keys.last().cloned();
            let (ends, held_last) = (listed.last, held.last().cloned());
            let held_ends = held.len() < size as usize;
            let mut keys: Vec<Key> = Vec::new();
            let mut here = HashSet::new();
            let listed = listed.keys.into_iter().map(|key| {
                let text = key_text(&key);
                (key, text)
            });
            let held = held.into_iter().map(|text| (key_of(&text), text));
            for (key, text) in listed.chain(held) {
                if !done.contains(&text) && here.insert(text.clone()) {
                    keys.push((key, text));
                }
            }
            // A page of a small table is listed and read in one transaction.
            let values = values_of(walk.page, &keys);
            let fits = size == PAGE || keys.len() <= size as usize;
            let read = match fits && !values.is_empty() {
                true => {
                    let definition = &rule.definition;
                    self.rows_of(&mut tx, walk.page, definition, values, now)
                        .await
                        .map(Some)
                }
                false => Ok(None),
            };
            // One that failed is rolled back with its connection.
            match &read {
                Ok(_) => tx.rollback().await?,
                Err(_) => drop(tx),
            }
            drop(conn);
            let look = match read {
                Ok(Some(rows)) => {
                    course.went_well();
                    let mut look = Look::default();
                    look.found(&keys, rows);
                    Ok(look)
                }
                Ok(None) => self.look(course, walk.page, keys, now).await?,
                Err(e) if splits(&e) => {
                    course.halve(count_of(&keys));
                    course.used = true;
                    self.look(course, walk.page, keys, now).await?
                }
                Err(e) => return Err(e),
            };
            let look = match look {
                Ok(look) => look,
                Err(ended) => return Ok(ended),
            };
            any |= !look.read.is_empty();
            let holds = look.rows.iter().filter(|row| row.holds());
            done.extend(holds.map(|row| key_text(row.key())));
            for (subject, why) in &look.unread {
                done.insert(subject.clone());
                failed = Some(why.to_string());
            }
            let stuck = look.stuck.clone();
            let settled = match self.settle(course, look, now, Some(&mark)).await? {
                Ok(settled) => settled,
                Err(lost) => return Ok(lost),
            };
            course.used = true;
            pages += 1;
            rest = rest_after(pages, started.elapsed());
            // Past its most per run, the rest are only settled. Past its
            // most per hour each is still looked at: the log says of every
            // row what held it back.
            if outcome != RunOutcome::LimitReached {
                match self.decide_rows(course, &settled.enter).await?.outcome {
                    RunOutcome::Completed => {}
                    RunOutcome::LimitReached => outcome = RunOutcome::LimitReached,
                    ended => return Ok(ended),
                }
            }
            if let Some(reason) = stuck {
                return Ok(RunOutcome::Failed { reason });
            }
            listing = listing && !ends;
            if let Some(next) = next {
                mark.after = Some(key_text(&next));
                after = Some(next);
            }
            holding = held_last.filter(|_| !held_ends);
        }
        let walked = self.walked(rule, run, walk, (&mark, began)).await?;
        if let Some(lost) = walked {
            return Ok(lost);
        }
        // Each is read again at its date; and none was.
        match failed {
            Some(reason) if !any => Ok(RunOutcome::Failed { reason }),
            _ => Ok(outcome),
        }
    }

    /// Where the walk of `rule` begins: where another by the same left off,
    /// or at the first key. Why the run ends, if its lease was lost.
    async fn walk_from(
        &self,
        rule: &Rule,
        run: RunId,
        walk: &Walk<'_>,
    ) -> Result<Result<Mark, RunOutcome>, Error> {
        let (left, whole): (Option<serde_json::Value>, bool) = sqlx::query_as(
            "SELECT walk, EXISTS (SELECT 1 FROM magic_automations.spread s \
                                   WHERE s.rule_id = r.id AND s.place = 0) \
             FROM magic_automations.rules r WHERE id = $1",
        )
        .bind(rule.id.0)
        .fetch_one(self.pool())
        .await?;
        let of = walk.of(rule);
        let left = left.and_then(|left| serde_json::from_value::<Mark>(left).ok());
        if let Some(mark) = left.filter(|mark| mark.goes_on(&of, walk.sure, whole)) {
            return Ok(Ok(mark));
        }
        // First of all: what is taken away next is what the walk reads.
        let mut tx = self.keeping().await?;
        let begins = sqlx::query(
            "UPDATE magic_automations.rules SET noted = false, walk = NULL \
             WHERE id = $1 AND sweep_run = $2 AND active AND archived_at IS NULL",
        )
        .bind(rule.id.0)
        .bind(run.0)
        .execute(&mut *tx)
        .await?;
        if begins.rows_affected() == 0 {
            return Ok(Err(why_lost(&mut tx, rule, run).await?));
        }
        tx.commit().await?;
        // Noted before the first read, it is seen by it; what comes from
        // here on stays for the sweeps after.
        if walk.sure {
            if let Some(lost) = self.clear_spread(rule, run).await? {
                return Ok(Err(lost));
            }
        }
        let mark = Mark {
            after: None,
            sure: walk.sure,
            of,
        };
        let mut tx = self.keeping().await?;
        if let Some(lost) = marked(&mut tx, rule, run, &mark).await? {
            return Ok(Err(lost));
        }
        tx.commit().await?;
        Ok(Ok(mark))
    }

    /// The rows of the run's rule that could not be read and wait for their
    /// date, which a walk at `now` passes over; those whose date came are
    /// told the run with how often they could not.
    ///
    /// None waits longer than [`LONGEST_WAIT`], so those dated later, near as
    /// many as the table's rows may be, are not read to find these.
    async fn stuck_before(
        &self,
        course: &mut Course<'_>,
        now: SystemTime,
    ) -> Result<HashSet<String>, sqlx::Error> {
        let mut tx = self.keeping().await?;
        let stuck: Vec<(String, i32, DateTime<Utc>)> = sqlx::query_as(
            "SELECT subject, tries, at FROM magic_automations.due \
             WHERE rule_id = $1 AND NOT owed AND at <= $2 AND tries > 0",
        )
        .bind(course.rule.id.0)
        .bind(clamped(now + LONGEST_WAIT))
        .fetch_all(&mut *tx)
        .await?;
        tx.rollback().await?;
        let now = clamped(now);
        let mut waiting = HashSet::new();
        for (subject, tries, at) in stuck {
            if at > now {
                waiting.insert(subject);
            } else {
                course.tries.insert(subject, tries);
            }
        }
        Ok(waiting)
    }

    /// The `most` rows held of `rule` after `after`, by their keys as stored.
    async fn held_after(
        &self,
        rule: &Rule,
        after: &str,
        most: u32,
    ) -> Result<Vec<String>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT subject FROM magic_automations.holding \
             WHERE rule_id = $1 AND subject > $2 ORDER BY subject LIMIT $3",
        )
        .bind(rule.id.0)
        .bind(after)
        .bind(i64::from(most))
        .fetch_all(self.pool())
        .await
    }

    /// The walk of `rule` begun at `began` read its last page: what changes
    /// is all there is to read from here on, if it was noted since before it
    /// began and still is, by the same plan. Why the run ends, if its lease
    /// was lost.
    async fn walked(
        &self,
        rule: &Rule,
        run: RunId,
        walk: &Walk<'_>,
        (mark, began): (&Mark, SystemTime),
    ) -> Result<Option<RunOutcome>, Error> {
        let every = !rule.definition.trigger.fires_on_entering();
        let mut tx = self.keeping().await?;
        // `holding_of` is of the version there is now, though a text of it
        // was edited since it was read: an edit of its condition takes the
        // lease.
        let walked = sqlx::query(
            "UPDATE magic_automations.rules \
             SET walked_at = $3, walk = NULL, \
                 noted = $4 AND watch_on AND COALESCE(plan = $5, false), \
                 holding_of = CASE WHEN $6 THEN NULL ELSE holding_of END \
             WHERE id = $1 AND sweep_run = $2 AND active AND archived_at IS NULL",
        )
        .bind(rule.id.0)
        .bind(run.0)
        .bind(clamped(began))
        .bind(mark.sure)
        .bind(walk.print)
        .bind(every)
        .execute(&mut *tx)
        .await?;
        if walked.rows_affected() == 0 {
            return Ok(Some(why_lost(&mut tx, rule, run).await?));
        }
        tx.commit().await?;
        Ok(None)
    }
}

/// Those of `slow`, whose reads took too long, that the rule was never seen
/// to read: a read may be slow whatever the row, and the key of one the rule
/// may not see, listed apart or noted, is not for its log. One it fired for
/// was read; one held may be held for a baseline that could not read it.
async fn unseen(
    conn: &mut PgConnection,
    rule: &Rule,
    slow: Vec<String>,
) -> Result<HashSet<String>, sqlx::Error> {
    if slow.is_empty() {
        return Ok(HashSet::new());
    }
    let unseen: Vec<String> = sqlx::query_scalar(
        "SELECT s.subject FROM unnest($2::text[]) AS s (subject) \
         WHERE NOT EXISTS (SELECT 1 FROM magic_automations.fired f \
                            WHERE f.rule_id = $1 AND f.subject = s.subject \
                              AND f.version = $3)",
    )
    .bind(rule.id.0)
    .bind(slow)
    .bind(rule.version)
    .fetch_all(conn)
    .await?;
    Ok(unseen.into_iter().collect())
}

/// How many `keys` are.
fn count_of(keys: &[Key]) -> u32 {
    u32::try_from(keys.len()).unwrap_or(u32::MAX)
}

/// The values of `keys` for `query` to read, but of those that are no key of
/// its subject: of another it was about, whose rows are not found.
fn values_of(query: &Query<'_>, keys: &[Key]) -> Vec<Vec<Value>> {
    let width = query.key_types().len();
    let keys = keys.iter().filter(|(key, _)| key.len() == width);
    keys.map(|(key, _)| key.clone()).collect()
}

/// The page of `most` keys after `after` of `condition`'s subject, of
/// `owner`'s if one is said, in the transaction `conn` is in.
async fn list_keys(
    conn: &mut PgConnection,
    condition: &Query<'_>,
    owner: Option<&str>,
    after: Option<&[Value]>,
    most: u32,
) -> Result<Keys, Error> {
    // One more, which says there is another page.
    let statement = condition.keys_after(owner, after, most.saturating_add(1))?;
    let mut rows = sqlx::query_with(statement.sql(), statement.arguments()?)
        .fetch_all(conn)
        .await?;
    let last = rows.len() <= most as usize;
    rows.truncate(most as usize);
    Ok(Keys {
        keys: condition.keys(&rows)?,
        last,
    })
}

/// Writes where the walk of `rule` is, and holds the rule's row against
/// another run until the transaction ends: why `run` ends, if it no longer
/// holds it.
async fn marked(
    conn: &mut PgConnection,
    rule: &Rule,
    run: RunId,
    mark: &Mark,
) -> Result<Option<RunOutcome>, sqlx::Error> {
    let marked = sqlx::query(
        "UPDATE magic_automations.rules SET walk = $3 \
         WHERE id = $1 AND sweep_run = $2 AND active AND archived_at IS NULL",
    )
    .bind(rule.id.0)
    .bind(run.0)
    .bind(sqlx::types::Json(mark))
    .execute(&mut *conn)
    .await?;
    if marked.rows_affected() == 0 {
        return why_lost(conn, rule, run).await.map(Some);
    }
    Ok(None)
}

/// Why `run` ends, `rule` being no longer its own.
async fn why_lost(
    conn: &mut PgConnection,
    rule: &Rule,
    run: RunId,
) -> Result<RunOutcome, sqlx::Error> {
    let lost = lease::fence(conn, (rule.id, rule.version), run).await?;
    Ok(lost.unwrap_or(RunOutcome::LeaseLost))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::error::{DatabaseError, ErrorKind};
    use std::borrow::Cow;
    use std::error::Error as StdError;
    use std::fmt;

    /// The database refusing with this SQLSTATE.
    #[derive(Debug)]
    struct Refused(&'static str);

    impl fmt::Display for Refused {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.0)
        }
    }

    impl StdError for Refused {}

    impl DatabaseError for Refused {
        fn message(&self) -> &str {
            self.0
        }

        fn code(&self) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self.0))
        }

        fn as_error(&self) -> &(dyn StdError + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn StdError + Send + Sync + 'static> {
            self
        }

        fn kind(&self) -> ErrorKind {
            ErrorKind::Other
        }
    }

    fn refused(code: &'static str) -> sqlx::Error {
        sqlx::Error::Database(Box::new(Refused(code)))
    }

    #[test]
    fn a_read_is_split_for_what_its_rows_have_and_for_taking_long() {
        for code in ["57014", "22012", "22003"] {
            assert!(splits(&refused(code).into()), "{code}");
            let of_facts = Error::Facts(refused(code).into());
            assert!(splits(&of_facts), "{code}, of the facts");
        }
        for code in ["42501", "40P01", "53300"] {
            assert!(!splits(&refused(code).into()), "{code}");
        }
        assert!(!splits(&sqlx::Error::PoolTimedOut.into()));
        assert!(is_slow(&refused("57014").into()));
        assert!(!is_slow(&refused("22012").into()));
    }

    #[test]
    fn a_walk_rests_once_it_read_a_few_pages() {
        let took = Duration::from_millis(100);
        assert_eq!(rest_after(1, took), Duration::ZERO);
        assert_eq!(rest_after(3, took), Duration::ZERO);
        assert_eq!(rest_after(4, took), Duration::from_millis(300));
        assert_eq!(
            rest_after(0, Duration::from_secs(1)),
            Duration::from_secs(3)
        );
        assert_eq!(rest_after(9, Duration::from_secs(50)), LONGEST_REST);
    }

    #[test]
    fn a_walk_goes_on_only_with_its_own() {
        let mark = Mark {
            after: Some("[7]".into()),
            sure: true,
            of: "a".into(),
        };
        assert!(mark.goes_on("a", true, false));
        assert!(!mark.goes_on("b", true, false), "another condition");
        assert!(!mark.goes_on("a", true, true), "every row was asked for");
        // Unsure, it may have missed what this one must not; and the watch
        // it was sure of is no more.
        assert!(!mark.goes_on("a", false, false));
        let unsure = Mark {
            sure: false,
            ..mark.clone()
        };
        assert!(!unsure.goes_on("a", true, false));
        assert!(unsure.goes_on("a", false, false));

        let kept = serde_json::to_value(&mark).unwrap();
        assert_eq!(
            kept,
            serde_json::json!({"after": "[7]", "sure": true, "of": "a"})
        );
        assert_eq!(serde_json::from_value::<Mark>(kept).unwrap(), mark);
    }
}
