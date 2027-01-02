//! From what changed to the rows a sweep reads: the notes the application's
//! tables leave of their changes (`pending`) are moved to the rules that
//! read them (`spread`), climbed to the rows of each rule's subject (`due`),
//! and those claimed a page at a time. Nothing is taken away but after what
//! it says was read, or in the transaction that hands it on.

use super::log::key_of;
use super::plan::{places, Plan};
use super::run::Course;
use super::walk::{code_of, splits, Key};
use super::{lease, Engine, Error, Rule, RuleId, RunId, RunOutcome};
use crate::value::clamped;
use crate::Query;
use chrono::{DateTime, Utc};
use sqlx::{PgConnection, Postgres, Row as _, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// How many changed rows may wait for one rule, or one of them lead to: past
/// it, the rule is read whole.
pub(crate) const MOST_SPREAD: u32 = 50_000;

/// How many rows one statement that tells the rules of notes aims to write.
const MOST_TOLD: i64 = 20_000;

/// How many notes it takes at a time, at most.
const MOST_TAKEN: i64 = 2_000;

/// How many links a rule copies of the notes of every owner.
const MOST_COPIED: i64 = 5_000;

/// How many links a climb takes at a time.
const LINKS: u32 = 500;

/// How many rows one statement writes, or takes away.
const BATCH: usize = 10_000;

/// How long one statement of a rule's read may take.
pub(crate) const LONGEST_READ: Duration = Duration::from_secs(5);

/// How long one statement of the engine's own bookkeeping may, the locks it
/// waits for among it.
pub(crate) const LONGEST_KEPT: Duration = Duration::from_secs(30);

/// How often the rules with too much waiting are looked for.
const CAPS: Duration = Duration::from_secs(60);

/// How often what is watched for no rule any more is given up.
const SHRINKS: Duration = Duration::from_secs(10 * 60);

/// How many rules one statement counts what waits for.
const COUNTED: i64 = 100;

/// How often a step two processes deadlocked over is tried.
const TRIES: u32 = 3;

/// When the engine last did what it does now and then, in this process.
#[derive(Debug, Default)]
pub(crate) struct Beats {
    /// Said that it runs.
    pub(crate) beaten: Last,
    capped: Last,
    shrunk: Last,
}

/// When something was last done.
#[derive(Debug, Default)]
pub(crate) struct Last(Mutex<Option<Instant>>);

impl Last {
    /// Whether `every` passed since.
    pub(crate) fn passed(&self, every: Duration) -> bool {
        let last = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
        last.is_none_or(|last| last.elapsed() >= every)
    }

    /// It is done.
    pub(crate) fn mark(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    }
}

/// Has every statement after this one, in the transaction `conn` is in, take
/// `longest` at most, unless they are held to less already; and none of them
/// more than one of the database's processors.
pub(crate) async fn limit(conn: &mut PgConnection, longest: Duration) -> Result<(), sqlx::Error> {
    let millis = i64::try_from(longest.as_millis()).unwrap_or(i64::MAX);
    sqlx::query(
        "SELECT set_config('max_parallel_workers_per_gather', '0', true), \
                CASE WHEN setting::bigint = 0 OR setting::bigint > $2 \
                     THEN set_config('statement_timeout', $1, true) END \
         FROM pg_settings WHERE name = 'statement_timeout'",
    )
    .bind(format!("{millis}ms"))
    .bind(millis)
    .execute(conn)
    .await
    .map(drop)
}

/// Has every read after this one, in the transaction `conn` is in, reach its
/// rows by an index where there is one, planned for the keys it is given.
/// Of a small table the database may read every row, and ask a policy or a
/// condition of each before whether its key is one of those: the one row
/// that cannot be read would then fail the read of any other. Only once a
/// read failed so: whole tables are often the faster read.
pub(crate) async fn by_index(conn: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query(
        "SELECT set_config('enable_seqscan', 'off', true), \
         set_config('plan_cache_mode', 'force_custom_plan', true)",
    )
    .execute(conn)
    .await
    .map(drop)
}

/// When a row is read again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Filed {
    /// From when on. Of a row owed, since when it is: one owed already
    /// keeps what it said.
    pub(crate) at: SystemTime,
    /// The condition holds of it, and it is still to fire.
    pub(crate) owed: bool,
    /// How often it could not be read.
    pub(crate) tries: i32,
}

impl Filed {
    /// At `at`, for what is known of it to change then.
    pub(crate) fn at(at: SystemTime) -> Self {
        Filed {
            at,
            owed: false,
            tries: 0,
        }
    }
}

/// Writes when each row of `dates`, by its key as stored and each once, is
/// read again, and takes away what was said of those with none. What is said
/// already is not written again.
pub(crate) async fn file(
    conn: &mut PgConnection,
    rule: RuleId,
    dates: &[(String, Option<Filed>)],
) -> Result<(), sqlx::Error> {
    let none = dates.iter().filter(|(_, filed)| filed.is_none());
    let none: Vec<&str> = none.map(|(subject, _)| subject.as_str()).collect();
    if !none.is_empty() {
        sqlx::query("DELETE FROM magic_automations.due WHERE rule_id = $1 AND subject = ANY ($2)")
            .bind(rule.0)
            .bind(none)
            .execute(&mut *conn)
            .await?;
    }
    let (mut subjects, mut ats, mut owed, mut tries) = (vec![], vec![], vec![], vec![]);
    for (subject, filed) in dates {
        if let Some(filed) = filed {
            subjects.push(subject.as_str());
            ats.push(clamped(filed.at));
            owed.push(filed.owed);
            tries.push(filed.tries);
        }
    }
    if subjects.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO magic_automations.due AS d (rule_id, subject, at, owed, tries) \
         SELECT $1::bigint, u.subject, u.at, u.owed, u.tries \
           FROM unnest($2::text[], $3::timestamptz[], $4::bool[], $5::int[]) \
                AS u (subject, at, owed, tries) \
         ON CONFLICT (rule_id, subject) DO UPDATE \
         SET at = CASE WHEN d.owed AND excluded.owed THEN d.at ELSE excluded.at END, \
             owed = excluded.owed, tries = excluded.tries \
         WHERE (CASE WHEN d.owed AND excluded.owed THEN excluded.at ELSE d.at END, \
                d.owed, d.tries) \
               IS DISTINCT FROM (excluded.at, excluded.owed, excluded.tries)",
    )
    .bind(rule.0)
    .bind(subjects)
    .bind(ats)
    .bind(owed)
    .bind(tries)
    .execute(conn)
    .await
    .map(drop)
}

/// The columns of `links`, of `width` values each, for a statement to take
/// as so many arrays.
fn columns<'l>(links: impl Iterator<Item = &'l Vec<String>>, width: usize) -> Vec<Vec<&'l str>> {
    let mut columns = vec![Vec::new(); width];
    for link in links {
        for (column, value) in columns.iter_mut().zip(link) {
            column.push(value.as_str());
        }
    }
    columns
}

/// The columns `c1`, `c2`… of a link of `width` values, and as many arrays
/// bound from the parameter `first` on.
fn unnested(width: usize, first: usize) -> (String, String) {
    let names: Vec<String> = (1..=width).map(|i| format!("c{i}")).collect();
    let arrays: Vec<String> = (first..first + width)
        .map(|i| format!("${i}::text[]"))
        .collect();
    (names.join(", "), arrays.join(", "))
}

/// Notes that the rows `links`, of `width` values each, lead to are to be
/// looked at from `place` of `rule`.
fn spreading(width: usize) -> String {
    let (names, arrays) = unnested(width, 3);
    format!(
        "INSERT INTO magic_automations.spread AS s (rule_id, place, link) \
         SELECT DISTINCT $1::bigint, $2::bigint, ARRAY[{names}]::text[] \
           FROM unnest({arrays}) AS u ({names}) ORDER BY 3 \
         ON CONFLICT (rule_id, place, link) DO UPDATE SET times = s.times + 1"
    )
}

/// Takes away the links read of a place of a rule, of `width` values each,
/// but those noted again since.
fn taking(width: usize) -> String {
    let (names, arrays) = unnested(width, 4);
    format!(
        "DELETE FROM magic_automations.spread s \
          USING unnest($3::bigint[], {arrays}) AS u (times, {names}) \
          WHERE s.rule_id = $1 AND s.place = $2 AND s.link = ARRAY[{names}]::text[] \
            AND s.times = u.times"
    )
}

/// How many notes a statement takes, when a link is read at `readers` places
/// at most.
fn batch(readers: i64) -> i64 {
    (MOST_TOLD / readers.max(1)).clamp(1, MOST_TAKEN)
}

/// How an owner's notes are moved to the rules that read them.
struct Moves<'o> {
    /// The statement that moves a batch.
    sql: String,
    owner: &'o str,
    /// The last of them: what came after is for the next time.
    last: i64,
    /// How many a batch is.
    most: i64,
    /// How many were moved since the owner's rules with too much waiting were
    /// last looked for.
    told: i64,
}

/// What a page of links leads to.
enum Led {
    /// The links of the parent, at its place.
    Links(i64, Vec<Vec<String>>),
    /// Rows of the subject, by their keys.
    Rows(Vec<String>),
}

/// Whether two processes waited for each other, and this one gave way.
fn deadlocked(error: &Error) -> bool {
    code_of(error).as_deref() == Some("40P01")
}

impl Engine {
    /// A transaction of the engine's own bookkeeping.
    pub(crate) async fn keeping(&self) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
        let mut tx = self.pool().begin().await?;
        limit(&mut tx, LONGEST_KEPT).await?;
        Ok(tx)
    }

    /// Reads every row of `owner`'s sweeps again, a page at a time, at their
    /// next ticks: what its rules may see changed — a permission, who a rule
    /// reads as — in a way no row they read says. In the transaction of
    /// `conn`, with what changed it.
    ///
    /// A table that decides it can say so by itself: a trigger of
    /// `magic_automations.note_recheck`.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn recheck_in(&self, conn: &mut PgConnection, owner: &str) -> Result<(), Error> {
        sqlx::query("INSERT INTO magic_automations.pending (owner, source) VALUES ($1, '')")
            .bind(owner)
            .execute(conn)
            .await?;
        Ok(())
    }

    /// How many changes wait to be told to the rules, counted up to
    /// 100 000: near none while an engine runs.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn backlog(&self) -> Result<u64, Error> {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM (SELECT 1 FROM magic_automations.pending LIMIT 100000) p",
        )
        .fetch_one(self.pool())
        .await?;
        Ok(waiting.unsigned_abs())
    }

    /// Moves the notes of the owner of the run's rule to the rules that read
    /// what they name, before the run counts on them, giving its turn back
    /// between two batches: why the run ends, if it does. A few notes are one
    /// batch, in the turn there is.
    pub(crate) async fn absorb(
        &self,
        course: &mut Course<'_>,
    ) -> Result<Option<RunOutcome>, Error> {
        let rule = course.rule;
        let Some(mut moves) = self.moves(&rule.owner).await? else {
            return Ok(None);
        };
        // Waited for, not passed by: a sweep does not go on while another
        // process moves what it is about.
        while self.moved(&mut moves, true).await? {
            course.used = true;
            if let Some(ended) = self.turn_over(course, Duration::ZERO).await? {
                return Ok(Some(ended));
            }
        }
        Ok(None)
    }

    /// Moves the notes of every owner, and those of any, a slot a batch.
    pub(crate) async fn absorb_all(&self) -> Result<(), Error> {
        self.beat().await?;
        let mut failed = None;
        for owner in self.noted_owners().await? {
            if let Err(e) = self.absorb_apart(&owner).await {
                failed.get_or_insert(e);
            }
        }
        if let Err(e) = self.cap_at_times().await {
            failed.get_or_insert(e);
        }
        failed.map_or(Ok(()), Err)
    }

    /// The owners with notes to move, each found by the key of the one
    /// before.
    async fn noted_owners(&self) -> Result<Vec<String>, sqlx::Error> {
        sqlx::query_scalar(
            "WITH RECURSIVE o AS ( \
                 (SELECT owner FROM magic_automations.pending ORDER BY owner LIMIT 1) \
                 UNION ALL \
                 SELECT (SELECT p.owner FROM magic_automations.pending p \
                          WHERE p.owner > o.owner ORDER BY p.owner LIMIT 1) \
                   FROM o WHERE o.owner IS NOT NULL) \
             SELECT owner FROM o WHERE owner IS NOT NULL",
        )
        .fetch_all(self.pool())
        .await
    }

    /// Moves the notes of `owner` ('' for those of any) for no run, a slot a
    /// batch, unless somebody else is at it: then they are theirs to move,
    /// and the next owner does not wait for them.
    async fn absorb_apart(&self, owner: &str) -> Result<(), Error> {
        let Some(mut moves) = self.moves(owner).await? else {
            return Ok(());
        };
        loop {
            let _slot = self.0.turns.slot(self.pool()).await;
            if !self.moved(&mut moves, false).await? {
                return Ok(());
            }
        }
    }

    /// How the notes `owner` has now are moved; none when it has none.
    async fn moves<'o>(&self, owner: &'o str) -> Result<Option<Moves<'o>>, Error> {
        // Those of any owner are for every rule that reads the table.
        let of = if owner.is_empty() {
            ""
        } else {
            " AND w.owner = $1"
        };
        // What came after is for the next time, so that this one ends.
        let (last, readers): (Option<i64>, Option<i64>) = sqlx::query_as(&format!(
            "SELECT (SELECT max(id) FROM magic_automations.pending WHERE owner = $1), \
                    (SELECT max(n) FROM (SELECT count(*) AS n FROM magic_automations.watching w \
                                          WHERE true{of} GROUP BY w.link_id) c)"
        ))
        .bind(owner)
        .fetch_one(self.pool())
        .await?;
        let Some(last) = last else { return Ok(None) };
        let most = batch(readers.unwrap_or(1));
        let sql = format!(
            "WITH taken AS ( \
                 DELETE FROM magic_automations.pending p \
                  USING (SELECT id FROM magic_automations.pending \
                          WHERE owner = $1 AND id <= $2 ORDER BY id LIMIT $3) t \
                  WHERE p.owner = $1 AND p.id = t.id \
                 RETURNING p.source, p.link_id, p.link, p.seen \
             ), reached AS ( \
                 SELECT w.rule_id, w.id AS place, t.link \
                   FROM taken t \
                   JOIN magic_automations.watching w ON w.link_id = t.link_id{of} \
                  WHERE NOT EXISTS (SELECT 1 FROM magic_automations.spread z \
                                     WHERE z.rule_id = w.rule_id AND z.place = 0) \
                 UNION \
                 SELECT r.id, 0::bigint, ARRAY[]::text[] \
                   FROM taken t \
                   JOIN magic_automations.links k ON t.source IN (k.source, '') \
                   JOIN magic_automations.watching w ON w.link_id = k.id{of} \
                   JOIN magic_automations.rules r ON r.id = w.rule_id \
                  WHERE t.link_id IS NULL \
                    AND (t.seen IS NULL OR r.watch_since IS NULL OR r.watch_since > t.seen) \
             ), put AS ( \
                 INSERT INTO magic_automations.spread AS s (rule_id, place, link) \
                 SELECT rule_id, place, link FROM reached ORDER BY rule_id, place, link \
                 ON CONFLICT (rule_id, place, link) DO UPDATE SET times = s.times + 1 \
             ) \
             SELECT count(*) FROM taken"
        );
        Ok(Some(Moves {
            sql,
            owner,
            last,
            most,
            told: 0,
        }))
    }

    /// Moves a batch by `moves`: whether there may be more to. While somebody
    /// else moves the owner's it `waits` for them or, if not, leaves the rest
    /// to them.
    ///
    /// However many there are, no rule is left with many more than
    /// [`MOST_SPREAD`] waiting: they are counted each time as many were moved.
    async fn moved(&self, moves: &mut Moves<'_>, waits: bool) -> Result<bool, Error> {
        let mut tries = 1;
        let taken = loop {
            match self.moved_once(moves, waits).await {
                Err(e) if tries < TRIES && deadlocked(&e) => tries += 1,
                moved => break moved?,
            }
        };
        moves.told += taken;
        if moves.told >= i64::from(MOST_SPREAD) {
            moves.told = 0;
            self.cap(Some(moves.owner).filter(|owner| !owner.is_empty()))
                .await?;
        }
        Ok(taken >= moves.most)
    }

    /// How many it moved: none while somebody else is at it, unless it
    /// `waits`.
    async fn moved_once(&self, moves: &Moves<'_>, waits: bool) -> Result<i64, Error> {
        let mut tx = self.keeping().await?;
        if waits {
            sqlx::query(
                "SELECT pg_advisory_xact_lock(hashtext('magic_automations.notes'), hashtext($1))",
            )
            .bind(moves.owner)
            .execute(&mut *tx)
            .await?;
        } else {
            let free: bool = sqlx::query_scalar(
                "SELECT pg_try_advisory_xact_lock( \
                     hashtext('magic_automations.notes'), hashtext($1))",
            )
            .bind(moves.owner)
            .fetch_one(&mut *tx)
            .await?;
            if !free {
                return Ok(0);
            }
        }
        let taken: i64 = sqlx::query_scalar(&moves.sql)
            .bind(moves.owner)
            .bind(moves.last)
            .bind(moves.most)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(taken)
    }

    /// Adds to `rule`'s what the notes of any owner not moved yet say of it,
    /// leaving them where they are: moved later too, they are read twice. It
    /// waits for nobody, as one change of a table every owner reads may be
    /// for the rules of them all.
    pub(crate) async fn copy_shared(&self, rule: &Rule, run: RunId) -> Result<(), Error> {
        let any: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM magic_automations.pending WHERE owner = '')",
        )
        .fetch_one(self.pool())
        .await?;
        if !any {
            return Ok(());
        }
        let mut tries = 1;
        loop {
            match self.copied(rule, run).await {
                Err(e) if code_of(&e).as_deref() == Some("57014") => {
                    return self.ask_whole(rule.id).await;
                }
                Err(e) if tries < TRIES && deadlocked(&e) => tries += 1,
                copied => return copied,
            }
        }
    }

    async fn copied(&self, rule: &Rule, run: RunId) -> Result<(), Error> {
        let mut tx = self.keeping().await?;
        if lease::fence(&mut tx, (rule.id, rule.version), run)
            .await?
            .is_some()
        {
            // What the run does next finds why.
            return Ok(());
        }
        sqlx::query(
            "WITH told AS ( \
                 SELECT DISTINCT w.id AS place, p.link \
                   FROM magic_automations.pending p \
                   JOIN magic_automations.watching w \
                     ON w.link_id = p.link_id AND w.rule_id = $1 \
                  WHERE p.owner = '' LIMIT $2 + 1 \
             ), whole AS ( \
                 SELECT (SELECT count(*) FROM told) > $2 OR EXISTS ( \
                     SELECT 1 FROM magic_automations.pending p \
                       JOIN magic_automations.links k ON p.source IN (k.source, '') \
                       JOIN magic_automations.watching w \
                         ON w.link_id = k.id AND w.rule_id = $1 \
                       JOIN magic_automations.rules r ON r.id = w.rule_id \
                      WHERE p.owner = '' AND p.link_id IS NULL \
                        AND (p.seen IS NULL OR r.watch_since IS NULL \
                             OR r.watch_since > p.seen)) AS yes \
             ) \
             INSERT INTO magic_automations.spread AS s (rule_id, place, link) \
             SELECT $1, x.place, x.link \
               FROM (SELECT place, link FROM told WHERE NOT (SELECT yes FROM whole) \
                     UNION ALL \
                     SELECT 0::bigint, ARRAY[]::text[] FROM whole WHERE yes) x \
              ORDER BY x.place, x.link \
             ON CONFLICT (rule_id, place, link) DO UPDATE SET times = s.times + 1",
        )
        .bind(rule.id.0)
        .bind(MOST_COPIED)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Has every row of `rule`'s subject read at its next sweep, or at the
    /// one under way.
    async fn ask_whole(&self, rule: RuleId) -> Result<(), Error> {
        sqlx::query(
            "INSERT INTO magic_automations.spread AS s (rule_id, place, link) \
             VALUES ($1, 0, ARRAY[]::text[]) \
             ON CONFLICT (rule_id, place, link) DO UPDATE SET times = s.times + 1",
        )
        .bind(rule.0)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// What the engine does of the notes at every poll: it moves them, so
    /// that they do not pile up for a rule swept once a day, one halted or
    /// one of an owner held back; has a rule with too much waiting read
    /// whole instead; and gives up what is watched for no rule any more.
    pub(crate) async fn tend(&self, stop: &super::run::Stop) -> Result<(), Error> {
        self.beat().await?;
        for owner in self.noted_owners().await? {
            if stop.requested() {
                return Ok(());
            }
            if let Err(e) = self.absorb_apart(&owner).await {
                tracing::warn!(%owner, "automations: the changes noted for an owner's rules could not be told them, and are again: {e}");
            }
        }
        self.cap_at_times().await?;
        if self.0.beats.shrunk.passed(SHRINKS) {
            self.0.beats.shrunk.mark();
            self.shrink().await?;
        }
        Ok(())
    }

    /// Has the rules of every owner with too much waiting read whole, if that
    /// was not done of late: what few changes at a time add up to.
    async fn cap_at_times(&self) -> Result<(), Error> {
        if !self.0.beats.capped.passed(CAPS) {
            return Ok(());
        }
        self.0.beats.capped.mark();
        let _slot = self.0.turns.slot(self.pool()).await;
        self.cap(None).await
    }

    /// Has each rule, of `owner` if one is said, with more than
    /// [`MOST_SPREAD`] changes waiting read whole at its next sweep: no more
    /// are kept for it until then. In the slot of who calls it.
    async fn cap(&self, owner: Option<&str>) -> Result<(), Error> {
        let mut after = Some(i64::MIN);
        while let Some(from) = after {
            let mut tx = self.keeping().await?;
            after = sqlx::query_scalar(
                "WITH few AS ( \
                     SELECT r.id FROM magic_automations.rules r \
                      WHERE r.id > $2 AND r.plan IS NOT NULL \
                        AND ($3::text IS NULL OR r.owner = $3) \
                      ORDER BY r.id LIMIT $4 \
                 ), put AS ( \
                     INSERT INTO magic_automations.spread (rule_id, place, link) \
                     SELECT f.id, 0, ARRAY[]::text[] FROM few f \
                      WHERE NOT EXISTS (SELECT 1 FROM magic_automations.spread z \
                                         WHERE z.rule_id = f.id AND z.place = 0) \
                        AND (SELECT count(*) FROM ( \
                                 SELECT 1 FROM magic_automations.spread s \
                                  WHERE s.rule_id = f.id LIMIT $1 + 1) n) > $1 \
                      ORDER BY f.id \
                     ON CONFLICT DO NOTHING \
                 ) \
                 SELECT max(id) FROM few",
            )
            .bind(i64::from(MOST_SPREAD))
            .bind(from)
            .bind(owner)
            .bind(COUNTED)
            .fetch_one(&mut *tx)
            .await?;
            tx.commit().await?;
        }
        Ok(())
    }

    /// Has each link note the changes of the columns some rule minds, and
    /// no others: a rule's go with it.
    async fn shrink(&self) -> Result<(), Error> {
        const MINDED: &str = "ARRAY(SELECT DISTINCT c FROM magic_automations.watching w, \
                                           unnest(w.compared) c \
                                     WHERE w.link_id = k.id ORDER BY 1)";
        const WATCHED: &str = "EXISTS (SELECT 1 FROM magic_automations.watching w \
                                        WHERE w.link_id = k.id)";
        let _slot = self.0.turns.slot(self.pool()).await;
        let wide: Vec<i32> = sqlx::query_scalar(&format!(
            "SELECT k.id FROM magic_automations.links k \
             WHERE {WATCHED} AND k.compared IS DISTINCT FROM {MINDED} ORDER BY k.id"
        ))
        .fetch_all(self.pool())
        .await?;
        for link in wide {
            let mut tx = self.keeping().await?;
            // A watch being published holds the row until it is there to be
            // seen, by the next statement.
            sqlx::query("SELECT id FROM magic_automations.links WHERE id = $1 FOR UPDATE")
                .bind(link)
                .execute(&mut *tx)
                .await?;
            sqlx::query(&format!(
                "UPDATE magic_automations.links k SET compared = {MINDED} \
                 WHERE k.id = $1 AND {WATCHED}"
            ))
            .bind(link)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        }
        Ok(())
    }

    /// Takes away all that waits for `rule`, whose lease `run` holds: what a
    /// read of every row begins with once its changes are noted for certain,
    /// for what was noted is read by it. Why it ends, if the lease was lost.
    pub(crate) async fn clear_spread(
        &self,
        rule: &Rule,
        run: RunId,
    ) -> Result<Option<RunOutcome>, Error> {
        self.take_away(rule, run, None).await
    }

    /// Takes away what waits for `rule` — but at place 0 and the places
    /// `but`, if those are said — a batch a transaction.
    async fn take_away(
        &self,
        rule: &Rule,
        run: RunId,
        but: Option<Vec<i64>>,
    ) -> Result<Option<RunOutcome>, Error> {
        loop {
            let mut tries = 1;
            let gone = loop {
                match self.taken_away(rule, run, but.as_deref()).await {
                    Err(e) if tries < TRIES && deadlocked(&e) => tries += 1,
                    gone => break gone?,
                }
            };
            match gone {
                Err(lost) => return Ok(Some(lost)),
                Ok(gone) if gone < BATCH as u64 => return Ok(None),
                Ok(_) => {}
            }
        }
    }

    /// Takes away a batch of it: how many, or why the run ends. Whole or
    /// nothing: notes being moved may be at the same rows.
    async fn taken_away(
        &self,
        rule: &Rule,
        run: RunId,
        but: Option<&[i64]>,
    ) -> Result<Result<u64, RunOutcome>, Error> {
        let mut tx = self.keeping().await?;
        if let Some(lost) = lease::fence(&mut tx, (rule.id, rule.version), run).await? {
            return Ok(Err(lost));
        }
        let gone = sqlx::query(
            "DELETE FROM magic_automations.spread WHERE ctid = ANY (ARRAY( \
                 SELECT ctid FROM magic_automations.spread \
                  WHERE rule_id = $1 \
                    AND ($2::bigint[] IS NULL OR (place <> 0 AND place <> ALL ($2))) \
                  LIMIT $3))",
        )
        .bind(rule.id.0)
        .bind(but)
        .bind(i64::try_from(BATCH).unwrap_or(i64::MAX))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Ok(gone.rows_affected()))
    }

    /// How much waits for `rule`, at `place` if one is said, counted up to
    /// one past [`MOST_SPREAD`].
    async fn to_climb(&self, rule: RuleId, place: Option<i64>) -> Result<u32, sqlx::Error> {
        let at = match place {
            Some(_) => "place = $2",
            None => "$2::bigint IS NULL",
        };
        let waiting: i64 = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM (SELECT 1 FROM magic_automations.spread \
                                    WHERE rule_id = $1 AND {at} LIMIT $3) s"
        ))
        .bind(rule.0)
        .bind(place)
        .bind(i64::from(MOST_SPREAD) + 1)
        .fetch_one(self.pool())
        .await?;
        Ok(u32::try_from(waiting).unwrap_or(u32::MAX))
    }

    /// Finds the rows of the run's rule from what waits for it, `plan` being
    /// its plan and `query` its condition, farthest first: whether the rule
    /// must be read whole instead, or why the run ends.
    ///
    /// One pass a place: what is noted meanwhile is the next run's, so that a
    /// table written faster than it is climbed from ends no run.
    pub(crate) async fn climb(
        &self,
        course: &mut Course<'_>,
        query: &Query<'_>,
        plan: &Plan,
    ) -> Result<Result<bool, RunOutcome>, Error> {
        let (rule, run) = (course.rule, course.run);
        let all = self.to_climb(rule.id, None).await?;
        if all == 0 {
            return Ok(Ok(false));
        }
        if all > MOST_SPREAD {
            self.ask_whole(rule.id).await?;
            return Ok(Ok(true));
        }
        let places = places(&mut *self.pool().acquire().await?, rule.id).await?;
        // What a batch under way left at the places of a plan before.
        let known = Some(places.keys().copied().collect());
        if let Some(lost) = self.take_away(rule, run, known).await? {
            return Ok(Err(lost));
        }
        let places = places.into_iter().map(|(id, node)| (node, id));
        let places: BTreeMap<usize, i64> = places.collect();
        // How much waits at each place its links were led to, at most: what
        // waits of the whole rule, until it is counted.
        let mut told: BTreeMap<i64, u32> = BTreeMap::new();
        for (node, source) in plan.sources.nodes.iter().enumerate().rev() {
            let parent = match source.parent {
                None => Some(0),
                Some(parent) => places.get(&parent).copied(),
            };
            let (Some(&place), Some(parent)) = (places.get(&node), parent) else {
                // Another plan, or none: what comes next finds which.
                self.ask_whole(rule.id).await?;
                return Ok(Ok(true));
            };
            let waiting = self.to_climb(rule.id, Some(place)).await?;
            if waiting > MOST_SPREAD {
                self.ask_whole(rule.id).await?;
                return Ok(Ok(true));
            }
            let mut after: Vec<String> = Vec::new();
            for _ in 0..waiting.div_ceil(LINKS) {
                if let Some(ended) = self.turn_over(course, Duration::ZERO).await? {
                    return Ok(Err(ended));
                }
                let read: Vec<(Vec<String>, i64)> = sqlx::query_as(
                    "SELECT link, times FROM magic_automations.spread \
                     WHERE rule_id = $1 AND place = $2 AND link > $3 ORDER BY link LIMIT $4",
                )
                .bind(rule.id.0)
                .bind(place)
                .bind(&after)
                .bind(i64::from(LINKS))
                .fetch_all(self.pool())
                .await?;
                let Some((last, _)) = read.last() else { break };
                after.clone_from(last);
                // Read there first, and followed after: a change that comes
                // between is noted anew.
                let led = match self.led(rule, query, plan, (node, parent), &read).await {
                    Ok(Some(led)) => led,
                    Ok(None) => {
                        self.ask_whole(rule.id).await?;
                        return Ok(Ok(true));
                    }
                    Err(e) if splits(&e) => {
                        tracing::warn!(rule = %rule.id, "automations: the rows a change leads to could not be found, and all are read: {e}");
                        self.ask_whole(rule.id).await?;
                        return Ok(Ok(true));
                    }
                    Err(e) => return Err(e),
                };
                let mut tries = 1;
                let lost = loop {
                    match self.climbed(rule, run, &led, (place, &read)).await {
                        Err(e) if tries < TRIES && deadlocked(&e) => tries += 1,
                        climbed => break climbed?,
                    }
                };
                if let Some(lost) = lost {
                    return Ok(Err(lost));
                }
                course.used = true;
                // Here, not when the place is reached: each page may lead to
                // as many as all of them may.
                let Led::Links(parent, links) = &led else {
                    continue;
                };
                let led_to = u32::try_from(links.len()).unwrap_or(u32::MAX);
                let waits = told.entry(*parent).or_insert(all);
                *waits = waits.saturating_add(led_to);
                if *waits > MOST_SPREAD {
                    // Two pages may lead to the same.
                    *waits = self.to_climb(rule.id, Some(*parent)).await?;
                    if *waits > MOST_SPREAD {
                        self.ask_whole(rule.id).await?;
                        return Ok(Ok(true));
                    }
                }
            }
        }
        Ok(Ok(false))
    }

    /// What the links `read` of `node` lead to: links of its parent, whose
    /// place is `parent`, found as the rule's session finds them; or rows of
    /// the subject. None when they lead to too many.
    async fn led(
        &self,
        rule: &Rule,
        query: &Query<'_>,
        plan: &Plan,
        (node, parent): (usize, i64),
        read: &[(Vec<String>, i64)],
    ) -> Result<Option<Led>, Error> {
        let links: Vec<Vec<String>> = read.iter().map(|(link, _)| link.clone()).collect();
        let mut conn = self.pool().acquire().await?;
        if node == 0 {
            let statement = query.keys_of_links(&links)?;
            let rows = sqlx::query_with(statement.sql(), statement.arguments()?)
                .fetch_all(&mut *conn)
                .await?;
            // Two links may write one key in two ways.
            let keys: BTreeSet<String> = query
                .keys(&rows)?
                .iter()
                .map(|key| super::log::key_text(key))
                .collect();
            return Ok(Some(Led::Rows(keys.into_iter().collect())));
        }
        let statement = query.lift(&plan.sources, node, &links, MOST_SPREAD)?;
        let mut tx = self.opened(&mut conn, rule, None).await?;
        let rows = sqlx::query_with(statement.sql(), statement.arguments()?)
            .fetch_all(&mut *tx)
            .await?;
        tx.rollback().await?;
        let width = statement.columns.len() - 1;
        if let Some(row) = rows.first() {
            if row.try_get::<bool, _>(width)? {
                return Ok(None);
            }
        }
        let links = rows
            .iter()
            .map(|row| (0..width).map(|i| row.try_get(i)).collect())
            .collect::<Result<_, sqlx::Error>>()?;
        Ok(Some(Led::Links(parent, links)))
    }

    /// Hands on what the links `read` at `place` led to, and takes them
    /// away, but those noted again since: whole or nothing. Why the run
    /// ends, if its lease was lost.
    async fn climbed(
        &self,
        rule: &Rule,
        run: RunId,
        led: &Led,
        (place, read): (i64, &[(Vec<String>, i64)]),
    ) -> Result<Option<RunOutcome>, Error> {
        let mut tx = self.keeping().await?;
        if let Some(lost) = lease::fence(&mut tx, (rule.id, rule.version), run).await? {
            return Ok(Some(lost));
        }
        match led {
            Led::Links(parent, links) => {
                let width = links.first().map_or(0, Vec::len);
                for links in links.chunks(BATCH) {
                    let sql = spreading(width);
                    let mut put = sqlx::query(&sql).bind(rule.id.0).bind(parent);
                    for column in columns(links.iter(), width) {
                        put = put.bind(column);
                    }
                    put.execute(&mut *tx).await?;
                }
            }
            Led::Rows(subjects) => {
                sqlx::query(
                    "INSERT INTO magic_automations.due (rule_id, subject, at) \
                     SELECT $1::bigint, s.subject, '-infinity'::timestamptz \
                       FROM unnest($2::text[]) AS s (subject) \
                     ON CONFLICT (rule_id, subject) DO UPDATE \
                     SET at = excluded.at, owed = false, tries = 0",
                )
                .bind(rule.id.0)
                .bind(subjects)
                .execute(&mut *tx)
                .await?;
            }
        }
        let width = read.first().map_or(0, |(link, _)| link.len());
        let sql = taking(width);
        let times: Vec<i64> = read.iter().map(|(_, times)| *times).collect();
        let mut taken = sqlx::query(&sql).bind(rule.id.0).bind(place).bind(times);
        for column in columns(read.iter().map(|(link, _)| link), width) {
            taken = taken.bind(column);
        }
        taken.execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(None)
    }

    /// Reads the rows of the run's rule that are due, by `query`, a page at
    /// a time — those owed first, the longest first, then every one changed
    /// or come due — and decides those that entered the state.
    pub(crate) async fn claims(
        &self,
        course: &mut Course<'_>,
        query: &Query<'_>,
    ) -> Result<RunOutcome, Error> {
        // Two statements, so that each reads `due_next` from its first row to
        // its last: in one, the rows whose date is ahead, as many as the
        // table's, would all be read to find that none is due. By `d.at`:
        // `at` alone would be the text selected, in no index's order.
        const OWED: &str = "SELECT d.at::text, d.subject, d.tries \
                            FROM magic_automations.due d \
                            WHERE d.rule_id = $1 AND d.owed \
                              AND (d.at, d.subject) > ($2::timestamptz, $3) \
                            ORDER BY d.at, d.subject LIMIT $4";
        const COME: &str = "SELECT d.at::text, d.subject, d.tries \
                            FROM magic_automations.due d \
                            WHERE d.rule_id = $1 AND NOT d.owed AND d.at <= $5 \
                              AND (d.at, d.subject) > ($2::timestamptz, $3) \
                            ORDER BY d.at, d.subject LIMIT $4";
        let entering = course.rule.definition.trigger.fires_on_entering();
        // One moment for the run, so that it ends.
        let by = clamped(self.now());
        let mut outcome = RunOutcome::Completed;
        let mut full = false;
        for owed in [true, false] {
            // As text, for no moment of ours is before every other.
            let mut after = ("-infinity".to_owned(), String::new());
            while !(owed && full) {
                if let Some(ended) = self.turn_over(course, Duration::ZERO).await? {
                    return Ok(ended);
                }
                // Few at a time once some cannot be read.
                let most = course.size;
                let page = if owed { OWED } else { COME };
                let page = sqlx::query_as::<Postgres, (String, String, i32)>(page)
                    .bind(course.rule.id.0)
                    .bind(&after.0)
                    .bind(&after.1)
                    .bind(i64::from(most));
                let page = if owed { page } else { page.bind(by) };
                let due = page.fetch_all(self.pool()).await?;
                let last = due.len() < most as usize;
                let Some((at, subject, _)) = due.last() else {
                    break;
                };
                after = (at.clone(), subject.clone());
                let mut keys: Vec<Key> = Vec::with_capacity(due.len());
                for (_, subject, tries) in due {
                    if tries > 0 {
                        course.tries.insert(subject.clone(), tries);
                    }
                    keys.push((key_of(&subject), subject));
                }
                let now = self.now();
                let look = match self.look(course, query, keys, now).await? {
                    Ok(look) => look,
                    Err(ended) => return Ok(ended),
                };
                let stuck = look.stuck.clone();
                let settled = match self.settle(course, look, now, None).await? {
                    Ok(settled) => settled,
                    Err(lost) => return Ok(lost),
                };
                course.used = true;
                // Those of a rule that fires at every run are decided by
                // what is held, with the rest.
                if entering && !full {
                    let paged = self.decide_rows(course, &settled.enter).await?;
                    full = paged.full;
                    match paged.outcome {
                        RunOutcome::Completed => {}
                        RunOutcome::LimitReached => outcome = RunOutcome::LimitReached,
                        ended => return Ok(ended),
                    }
                }
                if let Some(reason) = stuck {
                    return Ok(RunOutcome::Failed { reason });
                }
                if last {
                    break;
                }
            }
        }
        Ok(outcome)
    }

    /// Reads the rows held of the run's rule, by `query`, a page at a time,
    /// and decides each that is still in the state: what a rule that fires
    /// at every run fires for.
    pub(crate) async fn held_rows(
        &self,
        course: &mut Course<'_>,
        query: &Query<'_>,
    ) -> Result<RunOutcome, Error> {
        let mut after = String::new();
        loop {
            if let Some(ended) = self.turn_over(course, Duration::ZERO).await? {
                return Ok(ended);
            }
            let (now, most) = (self.now(), course.size);
            let held: Vec<(String, i32, Option<DateTime<Utc>>)> = sqlx::query_as(
                "SELECT h.subject, COALESCE(d.tries, 0), d.at \
                 FROM magic_automations.holding h \
                 LEFT JOIN magic_automations.due d \
                   ON d.rule_id = h.rule_id AND d.subject = h.subject AND d.tries > 0 \
                 WHERE h.rule_id = $1 AND h.subject > $2 ORDER BY h.subject LIMIT $3",
            )
            .bind(course.rule.id.0)
            .bind(&after)
            .bind(i64::from(most))
            .fetch_all(self.pool())
            .await?;
            let last = held.len() < most as usize;
            let Some((subject, ..)) = held.last() else {
                return Ok(RunOutcome::Completed);
            };
            after.clone_from(subject);
            let mut keys: Vec<Key> = Vec::with_capacity(held.len());
            for (subject, tries, at) in held {
                // One that could not be read waits for its date.
                if at.is_some_and(|at| at > clamped(now)) {
                    continue;
                }
                if tries > 0 {
                    course.tries.insert(subject.clone(), tries);
                }
                keys.push((key_of(&subject), subject));
            }
            let look = match self.look(course, query, keys, now).await? {
                Ok(look) => look,
                Err(ended) => return Ok(ended),
            };
            let stuck = look.stuck.clone();
            let settled = match self.settle(course, look, now, None).await? {
                Ok(settled) => settled,
                Err(lost) => return Ok(lost),
            };
            course.used = true;
            let paged = self.decide_rows(course, &settled.enter).await?;
            // The rest are read again at the next tick.
            if paged.full || !matches!(paged.outcome, RunOutcome::Completed) {
                return Ok(paged.outcome);
            }
            if let Some(reason) = stuck {
                return Ok(RunOutcome::Failed { reason });
            }
            if last {
                return Ok(RunOutcome::Completed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_many_rules_read_is_told_with_few_others() {
        assert_eq!(batch(0), 2_000, "nobody reads it");
        assert_eq!(batch(1), 2_000);
        assert_eq!(batch(20), 1_000);
        assert_eq!(batch(1_000_000), 1);
    }

    #[test]
    fn links_travel_as_an_array_a_column() {
        let links = [["1", "a"], ["2", "b"]].map(|l| l.map(str::to_owned).to_vec());
        assert_eq!(columns(links.iter(), 2), [["1", "2"], ["a", "b"]]);
        assert_eq!(columns([].iter(), 1), [[""; 0]]);
        assert_eq!(
            spreading(2),
            "INSERT INTO magic_automations.spread AS s (rule_id, place, link) \
             SELECT DISTINCT $1::bigint, $2::bigint, ARRAY[c1, c2]::text[] \
             FROM unnest($3::text[], $4::text[]) AS u (c1, c2) ORDER BY 3 \
             ON CONFLICT (rule_id, place, link) DO UPDATE SET times = s.times + 1"
        );
        assert_eq!(
            taking(1),
            "DELETE FROM magic_automations.spread s \
             USING unnest($3::bigint[], $4::text[]) AS u (times, c1) \
             WHERE s.rule_id = $1 AND s.place = $2 AND s.link = ARRAY[c1]::text[] \
             AND s.times = u.times"
        );
    }

    #[test]
    fn what_is_done_now_and_then_is_due_until_it_is() {
        let last = Last::default();
        assert!(last.passed(Duration::from_secs(60)), "never done");
        last.mark();
        assert!(!last.passed(Duration::from_secs(60)));
        assert!(last.passed(Duration::ZERO));
    }
}
