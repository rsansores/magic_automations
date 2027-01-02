//! Rules and their versions, as data: saving a rule checks it, editing one
//! saves a version, and the switches that start and stop it.

use super::baseline::UNTRIED;
use super::check::{self, LONGEST_NAME};
use super::jobs::{self, Cancel};
use super::template::Bindings;
use super::uses::rename_jobs;
use super::{
    baseline, time, Action, CancelCause, Definition, Engine, Error, Existing, Invalid, InvalidCode,
    OwnerFact, Renamed, Rule, RuleId, RuleStatus, SharedFact, Trigger, Version,
};
use crate::value::clamped;
use chrono::{DateTime, Utc};
use sqlx::types::Json;
use sqlx::PgConnection;
use std::collections::BTreeMap;

/// A rule's row and its current version's definition.
type RuleRow = (
    i64,
    String,
    String,
    i32,
    bool,
    bool,
    DateTime<Utc>,
    Json<Definition>,
    Option<DateTime<Utc>>,
    Option<String>,
    i32,
    Option<i32>,
    bool,
);

const RULE: &str = "SELECT r.id, r.owner, r.name, r.version, r.active, r.halted, r.created_at, \
     v.definition, r.archived_at, r.archived_by, r.renames, r.holding_of, \
     r.baseline_at IS NOT NULL \
     FROM magic_automations.rules r \
     JOIN magic_automations.versions v ON v.rule_id = r.id AND v.version = r.version";

/// The rule a row says.
fn rule_of(row: RuleRow) -> Rule {
    let (id, owner, name, version, active, halted, created_at, definition, archived, by, ..) = row;
    let (.., renames, holding_of, baseline) = row;
    Rule {
        id: RuleId(id),
        owner,
        name,
        version,
        definition: definition.0,
        active,
        halted,
        created_at: created_at.into(),
        archived_at: archived.map(Into::into),
        archived_by: by,
        renames,
        holding_of,
        baseline,
    }
}

/// Locks the rules of `which` (`r.id = $1`, `r.owner = $1`) for the
/// transaction `conn` is in, then reads them as they are once locked: a
/// lock taken by a join would read the version a concurrent edit replaced,
/// and drop the rule.
async fn locked<B>(conn: &mut PgConnection, which: &str, bind: B) -> Result<Vec<Rule>, sqlx::Error>
where
    B: for<'q> sqlx::Encode<'q, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Clone + Send,
{
    sqlx::query(&format!(
        "SELECT r.id FROM magic_automations.rules r WHERE {which} ORDER BY r.id FOR UPDATE"
    ))
    .bind(bind.clone())
    .execute(&mut *conn)
    .await?;
    let rows: Vec<RuleRow> = sqlx::query_as(&format!("{RULE} WHERE {which} ORDER BY r.id"))
        .bind(bind)
        .fetch_all(&mut *conn)
        .await?;
    Ok(rows.into_iter().map(rule_of).collect())
}

/// What a version's row says of its trigger, for the engine to find it.
fn trigger_columns(definition: &Definition) -> (&'static str, Vec<String>) {
    match &definition.trigger {
        Trigger::Event { types, .. } => ("event", types.clone()),
        Trigger::Sweep { .. } => ("sweep", Vec::new()),
        Trigger::Manual => ("manual", Vec::new()),
    }
}

impl Engine {
    /// Checks `definition`, saved after `previous` if it is an edit,
    /// against the facts and its owner's `shared` facts and `owned` facts,
    /// and against the database, which must know its time zone.
    async fn checked(
        &self,
        conn: &mut PgConnection,
        (shared, owned): (&[SharedFact], &[OwnerFact]),
        definition: &Definition,
        previous: Option<&Definition>,
    ) -> Result<(), Error> {
        self.check_with(definition, shared, owned, previous)?;
        let (zone, offset) = crate::query::time_zone(&definition.time_zone)
            .map_err(|e| Invalid::new(InvalidCode::TimeZone, "time_zone", e.to_string()))?;
        if !offset {
            let known: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_timezone_names WHERE name = $1) \
                     OR EXISTS (SELECT 1 FROM pg_timezone_abbrevs WHERE abbrev = $1)",
            )
            .bind(&zone)
            .fetch_one(conn)
            .await?;
            if !known {
                return Err(Invalid::new(
                    InvalidCode::TimeZone,
                    "time_zone",
                    format!("the database knows no time zone `{zone}`"),
                )
                .into());
            }
        }
        Ok(())
    }

    /// Saves a new rule of `owner` named `name`, inactive, as its version 1,
    /// once checked, with the owner's shared facts
    /// ([`SharedFacts`](super::SharedFacts)) and the facts it declares
    /// ([`OwnerFacts`](super::OwnerFacts)); `by` is who saved it, as the
    /// application names them.
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] for a rule that does not check or a name that is
    /// empty or longer than [`LONGEST_NAME`], [`Error::NameTaken`]
    /// for a name a live rule of the owner has, [`Error::Failure`] when the
    /// shared facts or the owner's cannot be read.
    pub async fn create(
        &self,
        owner: &str,
        name: &str,
        definition: Definition,
        by: Option<&str>,
    ) -> Result<Rule, Error> {
        let mut tx = self.pool().begin().await?;
        self.lock_owner(&mut tx, owner).await?;
        let shared = self.shared_of(&mut tx, owner).await?;
        let id = self
            .create_in(&mut tx, owner, name, definition, &shared, by)
            .await?;
        tx.commit().await?;
        self.rule(id).await
    }

    /// [`Engine::create`], in the transaction `conn` is in — one of the
    /// application's, on the database that holds the engine's tables — and
    /// checked against `shared`, the owner's shared facts as they are once
    /// that transaction commits ([`Engine::check_saving`] answers them),
    /// rather than as [`SharedFacts`](super::SharedFacts) says now, and
    /// with the facts the owner declares, read through `conn`
    /// ([`OwnerFacts`](super::OwnerFacts)). The
    /// application stores the shared facts a [`Saving`](super::Saving)
    /// makes or changes in the same transaction: a refusal stores neither.
    /// It reads the owner's shared facts once the transaction holds the
    /// owner ([`Engine::lock_owner`]), so that no rename or other save of
    /// the owner's comes between that read and this save. Nothing is
    /// committed here.
    ///
    /// ```no_run
    /// # use magic_automations::engine::{Engine, Error, RuleId, Saving, SharedFact};
    /// # async fn stored(tx: &mut sqlx::PgConnection) -> Vec<SharedFact> { Vec::new() }
    /// # async fn save(engine: &Engine, pool: &sqlx::PgPool, saving: Saving) -> Result<RuleId, Error> {
    /// let mut tx = pool.begin().await?;
    /// engine.lock_owner(&mut tx, "acme").await?;
    /// // The application's own: the owner's shared facts, read in `tx`.
    /// let shared = stored(&mut tx).await;
    /// let owned = engine.owner_facts(&mut tx, "acme").await?;
    /// let after = engine.check_saving(&saving, &shared, &owned, None)?;
    /// // The application's own: `saving.create` and `saving.update` stored in `tx`.
    /// let id = engine.create_in(&mut tx, "acme", "Big spenders", saving.definition, &after, None).await?;
    /// tx.commit().await?;
    /// # Ok(id)
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] for a rule that does not check or a name that is
    /// empty or longer than [`LONGEST_NAME`], [`Error::NameTaken`]
    /// for a name a live rule of the owner has, [`Error::Failure`] when the
    /// owner's facts cannot be read.
    pub async fn create_in(
        &self,
        conn: &mut PgConnection,
        owner: &str,
        name: &str,
        definition: Definition,
        shared: &[SharedFact],
        by: Option<&str>,
    ) -> Result<RuleId, Error> {
        named(name)?;
        let now = clamped(self.now());
        self.lock_owner(&mut *conn, owner).await?;
        let owned = self.owner_facts(&mut *conn, owner).await?;
        self.checked(&mut *conn, (shared, &owned), &definition, None)
            .await?;
        let id: Option<i64> = sqlx::query_scalar(
            "INSERT INTO magic_automations.rules (owner, name, version, created_at) \
             VALUES ($1, $2, 1, $3) \
             ON CONFLICT (owner, name) WHERE archived_at IS NULL DO NOTHING RETURNING id",
        )
        .bind(owner)
        .bind(name)
        .bind(now)
        .fetch_optional(&mut *conn)
        .await?;
        let id = id.ok_or_else(|| Error::NameTaken {
            owner: owner.to_owned(),
            name: name.to_owned(),
        })?;
        insert_version(conn, id, 1, &definition, by, now).await?;
        Ok(RuleId(id))
    }

    /// Saves `definition` as the rule's next version, once checked, with
    /// its owner's shared facts — a fact of its own keeps a shared fact's
    /// name it had before that one came: what fires from now on is it, and
    /// every run says which version ran.
    /// Its follow-ups and approvals that wait, of the versions before, are
    /// cancelled, each logged; its other jobs run as their version said.
    ///
    /// An active sweep that fires on entering whose condition changed fires
    /// nothing for the rows only the new one holds of now: the engine
    /// records them before it sweeps the rule again, as it does those of a
    /// rule activated ([`Engine::activate_in`]). Those the condition before
    /// held of already, and that waited for the next sweep, fire at it. The
    /// condition is its text, its time zone and the facts of the rule's own
    /// it names: an edit of anything else — its texts, its actions, its
    /// schedule, its guards — records nothing. Edited twice before the
    /// engine recorded, the last is compared with the first.
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] for a rule that does not check,
    /// [`Error::UnknownRule`], [`Error::Archived`] for an archived rule,
    /// [`Error::Failure`] when the shared facts cannot be read.
    pub async fn edit(
        &self,
        rule: RuleId,
        definition: Definition,
        by: Option<&str>,
    ) -> Result<Rule, Error> {
        let owner = self.rule(rule).await?.owner;
        let mut tx = self.pool().begin().await?;
        self.lock_owner(&mut tx, &owner).await?;
        let shared = self.shared_of(&mut tx, &owner).await?;
        self.edit_in(&mut tx, rule, definition, &shared, by).await?;
        tx.commit().await?;
        self.rule(rule).await
    }

    /// [`Engine::edit`], in the transaction `conn` is in and checked
    /// against `shared`, read once the transaction holds the owner, and the
    /// facts the owner declares, as [`Engine::create_in`] is: what an
    /// application saves with the shared facts it stores. Nothing is
    /// committed here.
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] for a rule that does not check,
    /// [`Error::UnknownRule`], [`Error::Archived`] for an archived rule,
    /// [`Error::Failure`] when the owner's facts cannot be read.
    pub async fn edit_in(
        &self,
        conn: &mut PgConnection,
        rule: RuleId,
        definition: Definition,
        shared: &[SharedFact],
        by: Option<&str>,
    ) -> Result<(), Error> {
        let owner: Option<String> =
            sqlx::query_scalar("SELECT owner FROM magic_automations.rules WHERE id = $1")
                .bind(rule.0)
                .fetch_optional(&mut *conn)
                .await?;
        let owner = owner.ok_or(Error::UnknownRule(rule))?;
        self.lock_owner(&mut *conn, &owner).await?;
        let owned = self.owner_facts(&mut *conn, &owner).await?;
        let previous = locked(&mut *conn, "r.id = $1", rule.0)
            .await?
            .pop()
            .ok_or(Error::UnknownRule(rule))?;
        if previous.is_archived() {
            return Err(Error::Archived(rule));
        }
        self.edit_with(conn, &previous, definition, Some((shared, &owned)), by)
            .await
    }

    /// Saves `definition` as the next version of `previous`, locked and
    /// its owner held: checked against its owner's facts when they are
    /// given. An archived rule renamed with a shared fact it names is not
    /// checked, as what it names may be archived with it: what it names
    /// is checked when it runs, as every rule's is.
    async fn edit_with(
        &self,
        conn: &mut PgConnection,
        previous: &Rule,
        definition: Definition,
        owner: Option<(&[SharedFact], &[OwnerFact])>,
        by: Option<&str>,
    ) -> Result<(), Error> {
        let now = clamped(self.now());
        let rule = previous.id;
        if let Some(owner) = owner {
            self.checked(&mut *conn, owner, &definition, Some(&previous.definition))
                .await?;
        }
        let version = previous.version + 1;
        insert_version(&mut *conn, rule.0, version, &definition, by, now).await?;
        let next = first_tick(&mut *conn, &definition, self.now()).await?;
        let holding_of = baseline::after_edit(&mut *conn, previous, &definition).await?;
        let baseline = (holding_of.is_some() && definition.trigger.fires_on_entering())
            .then(|| clamped(self.now()));
        // The lease is taken from a sweep of another condition, or that fires
        // otherwise, whose rows are not to be held, nor waited for by the
        // baseline; and from the baseline of the version before, for the
        // sweeps not to wait for it.
        let entering = |of: &Definition| of.trigger.fires_on_entering();
        let taken = baseline.is_some()
            || previous.awaits_baseline()
            || entering(&previous.definition) != entering(&definition)
            || !baseline::same_condition(&previous.definition, &definition);
        // A tick that came due as the rule waited for its baseline still
        // runs once it is recorded.
        let ticks_alike = match (&previous.definition.trigger, &definition.trigger) {
            (Trigger::Sweep { schedule: a, .. }, Trigger::Sweep { schedule: b, .. }) => {
                a == b && previous.definition.time_zone == definition.time_zone
            }
            _ => false,
        };
        let tick_waits = ticks_alike && previous.awaits_baseline();
        sqlx::query(&format!(
            "UPDATE magic_automations.rules \
             SET version = $2, \
                 next_tick = CASE WHEN NOT active THEN NULL \
                                  WHEN $7 THEN LEAST(next_tick, $3) ELSE $3 END, \
                 holding_of = $4, baseline_at = $5, {UNTRIED}, \
                 sweep_run = CASE WHEN NOT $6 THEN sweep_run END, \
                 sweep_until = CASE WHEN NOT $6 THEN sweep_until END \
             WHERE id = $1"
        ))
        .bind(rule.0)
        .bind(version)
        .bind(next)
        .bind(holding_of)
        .bind(baseline)
        .bind(taken)
        .bind(tick_waits)
        .execute(&mut *conn)
        .await?;
        // Nothing is noted for a rule that no longer sweeps. One that still
        // does is watched anew by its next sweep, if it reads anything else.
        if previous.definition.trigger.sweeps() && !definition.trigger.sweeps() {
            sqlx::query(
                "UPDATE magic_automations.rules \
                 SET plan = NULL, watch_since = NULL, watch_on = false, noted = false, \
                     walked_at = NULL, walk = NULL \
                 WHERE id = $1",
            )
            .bind(rule.0)
            .execute(&mut *conn)
            .await?;
            sqlx::query("DELETE FROM magic_automations.watching WHERE rule_id = $1")
                .bind(rule.0)
                .execute(&mut *conn)
                .await?;
        }
        // What a sweep found held of another subject holds of no row of this one.
        if previous.definition.subject != definition.subject {
            sqlx::query("DELETE FROM magic_automations.holding WHERE rule_id = $1")
                .bind(rule.0)
                .execute(&mut *conn)
                .await?;
        }
        jobs::cancel(
            conn,
            rule,
            Cancel::Waiting,
            CancelCause::NewVersion,
            self.now(),
        )
        .await?;
        Ok(())
    }

    /// Holds `owner` for the transaction `conn` is in, until it ends: every
    /// save of the owner's rules ([`Engine::create_in`],
    /// [`Engine::edit_in`], [`Engine::rename_shared_in`],
    /// [`Engine::archive_in`], [`Engine::restore_in`],
    /// [`Engine::rename_in`], and
    /// [`Engine::create`] and [`Engine::edit`] in theirs) holds it first,
    /// so one waits for another. An application takes it before it reads
    /// its owner's shared facts to save a rule, and before it changes or
    /// removes one — an archive counts the rules that use the fact once it
    /// holds it — so that what it read is what is there when it writes.
    /// Taken again in the same transaction, it is held already.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn lock_owner(&self, conn: &mut PgConnection, owner: &str) -> Result<(), Error> {
        sqlx::query(
            "SELECT pg_advisory_xact_lock(hashtext('magic_automations.owner'), hashtext($1))",
        )
        .bind(owner)
        .execute(conn)
        .await?;
        Ok(())
    }

    /// Renames `owner`'s shared fact `from` to `to` in every rule of the
    /// owner that names it ([`Definition::rename_shared`]), in the
    /// transaction `conn` is in — the application's, which renames the
    /// shared fact where it keeps it, so that the fact and its rules are
    /// renamed together or not at all. A rename changes nothing that runs:
    /// each version of each rule is renamed where it is, and keeps its
    /// number, its jobs — the follow-ups and approvals that wait, those
    /// whose text names the fact renamed with it — and all the application
    /// tied to it; each says so ([`Version::renamed`], `by` who renamed it,
    /// as the application names them). A run that read a rule before the
    /// rename fires nothing more, as one does when a version is saved
    /// ([`RunOutcome::Superseded`](super::RunOutcome::Superseded)).
    /// `shared` are the owner's shared facts before the rename, read once
    /// the transaction holds the owner ([`Engine::lock_owner`]); while it
    /// does, no other save of the owner's comes between, so no rule is left
    /// out of the rename or saved after it naming the old name. An archived
    /// rule is renamed too, unchecked — what it names may be archived with
    /// it — unless a fact of its own has the new name: then it keeps the old
    /// one, as does any earlier version of a rule that had a fact of that
    /// name of its own. Says the rules renamed. Nothing is committed here.
    ///
    /// ```no_run
    /// # use magic_automations::engine::{Engine, Error, SharedFact};
    /// # async fn stored(tx: &mut sqlx::PgConnection) -> Vec<SharedFact> { Vec::new() }
    /// # async fn rename(engine: &Engine, pool: &sqlx::PgPool) -> Result<(), Error> {
    /// let mut tx = pool.begin().await?;
    /// engine.lock_owner(&mut tx, "acme").await?;
    /// let shared = stored(&mut tx).await;
    /// // The application's own: its shared fact `spent_30d` named `spent_month`, in `tx`.
    /// engine.rename_shared_in(&mut tx, "acme", &shared, "spent_30d", "spent_month", None).await?;
    /// tx.commit().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] when no shared fact is named `from`, or the fact
    /// renamed does not check ([`Engine::check_shared`]: `name`);
    /// [`Error::Renaming`] when a live rule that names it would not check
    /// renamed: a fact of its own is named `to`, or something else of it
    /// no longer checks.
    pub async fn rename_shared_in(
        &self,
        conn: &mut PgConnection,
        owner: &str,
        shared: &[SharedFact],
        from: &str,
        to: &str,
        by: Option<&str>,
    ) -> Result<Vec<RuleId>, Error> {
        self.lock_owner(&mut *conn, owner).await?;
        let at = shared.iter().position(|s| s.name == from).ok_or_else(|| {
            Invalid::new(
                InvalidCode::UnknownSharedFact,
                "name",
                format!("no shared fact is named `{from}`"),
            )
        })?;
        let mut after = shared.to_vec();
        let mut fact = after.remove(at);
        fact.name = to.to_owned();
        let owned = self.owner_facts(&mut *conn, owner).await?;
        let facts = self.facts_for(&owned);
        // Renamed to its own name, it keeps the place it had.
        check::shared_fact(&facts, &fact, &after, from == to)?;
        after.push(fact.clone());
        if from == to {
            return Ok(Vec::new());
        }
        let renaming = Renamed {
            subject: fact.subject.clone(),
            from: from.to_owned(),
            to: to.to_owned(),
            by: by.map(str::to_owned),
            at: clamped(self.now()).into(),
        };
        // A fact of a version's own named `to`, which the rename would
        // make what names the shared fact name.
        let own = |definition: &Definition| {
            (fact.subject == definition.subject)
                .then(|| definition.facts.iter().position(|f| f.name == to))
                .flatten()
        };
        let rules = locked(&mut *conn, "r.owner = $1", owner).await?;
        let mut versions: BTreeMap<i64, Vec<(i32, Definition)>> = BTreeMap::new();
        // Only the versions whose text says the old name somewhere: the
        // others name nothing of it.
        let rows: Vec<(i64, i32, Json<Definition>)> = sqlx::query_as(
            "SELECT v.rule_id, v.version, v.definition FROM magic_automations.versions v \
             JOIN magic_automations.rules r ON r.id = v.rule_id \
             WHERE r.owner = $1 AND strpos(v.definition::text, $2) > 0 \
             ORDER BY v.rule_id, v.version",
        )
        .bind(owner)
        .bind(from)
        .fetch_all(&mut *conn)
        .await?;
        for (rule, version, Json(definition)) in rows {
            versions
                .entry(rule)
                .or_default()
                .push((version, definition));
        }
        // Each version renamed: its rule, its number, what it said, and
        // what it says.
        let mut changed = Vec::new();
        for rule in rules {
            let current = &rule.definition;
            let uses = current
                .shared_uses(&facts, shared)
                .iter()
                .any(|n| n == from);
            let blocked = |invalid| Error::Renaming {
                rule: rule.id,
                invalid,
            };
            match own(current) {
                // An archived rule whose own fact has the new name keeps the
                // old one, and does not check once restored, rather than
                // keeping a live rule's rename from happening.
                Some(_) if uses && rule.is_archived() => continue,
                Some(i) if uses => {
                    return Err(blocked(Invalid::new(
                        InvalidCode::FactNameTaken,
                        format!("facts[{i}].name"),
                        format!("a fact of the rule's own is named `{to}`"),
                    )))
                }
                _ => {}
            }
            if uses && !rule.is_archived() {
                let next = current.rename_shared(&facts, shared, from, to);
                let check = (after.as_slice(), owned.as_slice());
                match self.checked(&mut *conn, check, &next, Some(current)).await {
                    Err(Error::Invalid(invalid)) => return Err(blocked(invalid)),
                    other => other?,
                }
            }
            // Every version of it — but one with a fact of its own of the
            // new name, which keeps the old one.
            for (version, definition) in versions.remove(&rule.id.0).unwrap_or_default() {
                if own(&definition).is_some() {
                    continue;
                }
                let next = definition.rename_shared(&facts, shared, from, to);
                if next != definition {
                    changed.push((rule.id, version, definition, next));
                }
            }
        }
        for (rule, version, _, next) in &changed {
            sqlx::query(
                "UPDATE magic_automations.versions \
                 SET definition = $3, renamed = renamed || jsonb_build_array($4::jsonb) \
                 WHERE rule_id = $1 AND version = $2",
            )
            .bind(rule.0)
            .bind(version)
            .bind(Json(next))
            .bind(Json(&renaming))
            .execute(&mut *conn)
            .await?;
        }
        self.rename_jobs(conn, &changed, (shared, &facts), (from, to))
            .await?;
        let mut renamed: Vec<RuleId> = changed.iter().map(|(rule, ..)| *rule).collect();
        renamed.dedup();
        // On the rule's row, which a firing holds: one that waited for
        // this rename reads it once it commits.
        let ids: Vec<i64> = renamed.iter().map(|r| r.0).collect();
        sqlx::query("UPDATE magic_automations.rules SET renames = renames + 1 WHERE id = ANY($1)")
            .bind(&ids)
            .execute(&mut *conn)
            .await?;
        Ok(renamed)
    }

    /// Renames the shared fact `from` to `to` in each job that has not run
    /// of the versions `changed` renamed — each as its version said before —
    /// in what it says and in what it was filled with. Those running too:
    /// one that fails is retried by hand as it reads now.
    async fn rename_jobs(
        &self,
        conn: &mut PgConnection,
        changed: &[(RuleId, i32, Definition, Definition)],
        (shared, facts): (&[SharedFact], &crate::Facts),
        names: (&str, &str),
    ) -> Result<(), Error> {
        let (rules, numbers): (Vec<i64>, Vec<i32>) = changed
            .iter()
            .map(|(rule, version, ..)| (rule.0, *version))
            .unzip();
        /// A job's id, rule, version, action and what it was filled with.
        type JobRow = (i64, i64, i32, Json<Action>, Json<Bindings>);
        let jobs: Vec<JobRow> = sqlx::query_as(
            "SELECT j.id, j.rule_id, j.version, j.action, j.variables \
             FROM magic_automations.jobs j \
             JOIN unnest($1::bigint[], $2::int[]) AS v (rule_id, version) \
               ON j.rule_id = v.rule_id AND j.version = v.version \
             WHERE j.state IN ('pending', 'running', 'waiting', 'dead') \
             ORDER BY j.id",
        )
        .bind(&rules)
        .bind(&numbers)
        .fetch_all(&mut *conn)
        .await?;
        /// A job's id, action and what it was filled with.
        type Job = (i64, Action, Bindings);
        let mut of: BTreeMap<(i64, i32), Vec<Job>> = BTreeMap::new();
        for (id, rule, version, Json(action), Json(bindings)) in jobs {
            of.entry((rule, version))
                .or_default()
                .push((id, action, bindings));
        }
        // Each version's facts made once, for all of its jobs.
        let renamed = changed.iter().flat_map(|(rule, version, definition, _)| {
            let jobs = of.remove(&(rule.0, *version)).unwrap_or_default();
            rename_jobs(definition, facts, shared, names, jobs)
        });
        for (id, action, bindings) in renamed.collect::<Vec<_>>() {
            sqlx::query(
                "UPDATE magic_automations.jobs SET action = $2, variables = $3 WHERE id = $1",
            )
            .bind(id)
            .bind(Json(&action))
            .bind(Json(&bindings))
            .execute(&mut *conn)
            .await?;
        }
        Ok(())
    }

    /// Starts the rule: its triggers run it, a sweep from its next tick,
    /// `existing` saying what a sweep that fires on entering does with the
    /// rows its condition holds of already. [`Engine::activate_in`], in a
    /// transaction of its own.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`], [`Error::Archived`].
    pub async fn activate(&self, rule: RuleId, existing: Existing) -> Result<(), Error> {
        let mut tx = self.pool().begin().await?;
        self.activate_in(&mut tx, rule, existing).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Starts the rule in the transaction `conn` is in — the application's,
    /// which records that it did in the same one. An active rule stays as
    /// it is, whatever `existing` says. Nothing is committed here.
    ///
    /// `existing` is what a sweep that fires on entering
    /// ([`SweepFires::Entering`](super::SweepFires::Entering)) does with the
    /// rows its condition holds of already. [`Existing::Skip`], the default,
    /// fires nothing for them until they leave the state and enter it
    /// again: the engine reads them once this commits — nothing of the
    /// facts is read in `conn` — in its next pass, whatever the schedule
    /// ([`Engine::take_baselines`]), and no sweep of the rule runs before.
    /// A row that enters the state between that and the first tick fires at
    /// it; one that enters it between this commit and the moment that pass
    /// reads it, a page of rows at a time, is taken for one that was in it
    /// already. [`Existing::Include`]
    /// fires for every row in the state at the first tick, those an earlier
    /// activation of the rule fired for included, within its cooldown and
    /// its other limits. A rule of another trigger, or a sweep that fires
    /// at every run, does the same either way.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`]; [`Error::Archived`] for an archived rule,
    /// which is restored first.
    pub async fn activate_in(
        &self,
        conn: &mut PgConnection,
        rule: RuleId,
        existing: Existing,
    ) -> Result<(), Error> {
        let now = self.now();
        let current = locked(&mut *conn, "r.id = $1", rule.0)
            .await?
            .pop()
            .ok_or(Error::UnknownRule(rule))?;
        if current.is_archived() {
            return Err(Error::Archived(rule));
        }
        if current.active {
            return Ok(());
        }
        let trigger = &current.definition.trigger;
        let entering = trigger.fires_on_entering();
        let (holding_of, baseline) = match existing {
            Existing::Include if entering => {
                sqlx::query("DELETE FROM magic_automations.holding WHERE rule_id = $1")
                    .bind(rule.0)
                    .execute(&mut *conn)
                    .await?;
                (None, None)
            }
            _ if trigger.sweeps() => {
                let due = entering.then(|| clamped(now));
                (Some(baseline::NONE), due)
            }
            _ => (None, None),
        };
        let next = first_tick(&mut *conn, &current.definition, now).await?;
        // The sweep lease is taken from a sweep that began before the rule
        // was deactivated: it fires nothing of what it read then.
        sqlx::query(&format!(
            "UPDATE magic_automations.rules \
             SET active = true, activated_at = $2, next_tick = $3, holding_of = $4, \
                 baseline_at = $5, {UNTRIED}, sweep_run = NULL, sweep_until = NULL \
             WHERE id = $1"
        ))
        .bind(rule.0)
        .bind(clamped(now))
        .bind(next)
        .bind(holding_of)
        .bind(baseline)
        .execute(&mut *conn)
        .await?;
        Ok(())
    }

    /// Stops the rule: no trigger runs it, and every job of it that has not
    /// run is cancelled, each logged. [`Engine::deactivate_in`], in a
    /// transaction of its own.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`].
    pub async fn deactivate(&self, rule: RuleId) -> Result<(), Error> {
        let mut tx = self.pool().begin().await?;
        self.deactivate_in(&mut tx, rule).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Stops the rule in the transaction `conn` is in: no trigger runs it,
    /// and every job of it that has not run — a follow-up, an approval
    /// that waits, a retry — is cancelled, each logged
    /// ([`CancelCause::Deactivated`]); a job running as it commits leaves
    /// nothing to run after it. An inactive rule stays as it is. Nothing is
    /// committed here.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`].
    pub async fn deactivate_in(&self, conn: &mut PgConnection, rule: RuleId) -> Result<(), Error> {
        let found = sqlx::query(&format!(
            "UPDATE magic_automations.rules SET active = false, activated_at = NULL, \
                 next_tick = NULL, holding_of = NULL, baseline_at = NULL, {UNTRIED} \
             WHERE id = $1"
        ))
        .bind(rule.0)
        .execute(&mut *conn)
        .await?;
        if found.rows_affected() == 0 {
            return Err(Error::UnknownRule(rule));
        }
        jobs::cancel(
            conn,
            rule,
            Cancel::All,
            CancelCause::Deactivated,
            self.now(),
        )
        .await?;
        Ok(())
    }

    /// Archives the rule in the transaction `conn` is in — the
    /// application's, which records that it did in the same one: it is
    /// inactive; every job of it that has not run — a follow-up, an
    /// approval that waits, a retry — is cancelled, each logged
    /// ([`CancelCause::Archived`]); a sweep of it under way fires no more
    /// once this commits; nothing runs it — no event, sweep, request or
    /// follow-up — until it is restored ([`Engine::restore_in`]) and
    /// activated; and its name is free for another rule of its owner. It is
    /// read apart ([`RuleStatus::Archived`]). `by` is who archived it, as
    /// the application names them. Holds the owner
    /// ([`Engine::lock_owner`]). Answers the rule, archived. Nothing is
    /// committed here.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`]; [`Error::Archived`] for a rule archived
    /// already.
    pub async fn archive_in(
        &self,
        conn: &mut PgConnection,
        rule: RuleId,
        by: Option<&str>,
    ) -> Result<Rule, Error> {
        let current = self.held(&mut *conn, rule).await?;
        if current.is_archived() {
            return Err(Error::Archived(rule));
        }
        let now = self.now();
        // The sweep lease is taken from whatever sweep holds it: its fence
        // fails from now on, and it applies and fires nothing more.
        sqlx::query(&format!(
            "UPDATE magic_automations.rules SET active = false, activated_at = NULL, \
                 next_tick = NULL, sweep_run = NULL, sweep_until = NULL, \
                 holding_of = NULL, baseline_at = NULL, {UNTRIED}, \
                 archived_at = $2, archived_by = $3 \
             WHERE id = $1"
        ))
        .bind(rule.0)
        .bind(clamped(now))
        .bind(by)
        .execute(&mut *conn)
        .await?;
        jobs::cancel(&mut *conn, rule, Cancel::All, CancelCause::Archived, now).await?;
        self.rule_in(conn, rule).await
    }

    /// Restores the archived rule in the transaction `conn` is in — the
    /// application's, which records that it did, and restores what of its
    /// own the rule needs, in the same one: it is live again, and
    /// inactive, until activated. Holds the owner ([`Engine::lock_owner`]).
    /// Answers the rule, restored: the shared facts it names, among the
    /// owner's archived ones, are [`Definition::shared_uses`] of its
    /// definition. Nothing is committed here.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`]; [`Error::NotArchived`] for a rule that is
    /// not archived; [`Error::NameTaken`] when a live rule of the owner has
    /// its name — found by the unique index, as when the transaction's
    /// snapshot predates the other rule (REPEATABLE READ), it leaves the
    /// transaction aborted, to be rolled back.
    pub async fn restore_in(&self, conn: &mut PgConnection, rule: RuleId) -> Result<Rule, Error> {
        let current = self.held(&mut *conn, rule).await?;
        if !current.is_archived() {
            return Err(Error::NotArchived(rule));
        }
        claim(
            &mut *conn,
            &current.owner,
            &current.name,
            sqlx::query(
                "UPDATE magic_automations.rules SET archived_at = NULL, archived_by = NULL \
                 WHERE id = $1",
            )
            .bind(rule.0),
        )
        .await?;
        self.rule_in(conn, rule).await
    }

    /// Renames the rule `name` in the transaction `conn` is in — the
    /// application's, which records that it did in the same one. The name
    /// is checked as [`Engine::create_in`] checks one. Its version, its
    /// switches and its jobs are as they were: a rename saves no version and
    /// cancels nothing. Holds the owner ([`Engine::lock_owner`]). Answers
    /// the rule, renamed. Nothing is committed here.
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] for an empty name, or one longer than
    /// [`LONGEST_NAME`]; [`Error::UnknownRule`];
    /// [`Error::Archived`] for an archived rule, which is restored first;
    /// [`Error::NameTaken`] when another live rule of the owner has the
    /// name — found by the unique index, as when the transaction's snapshot
    /// predates the other rule (REPEATABLE READ), it leaves the transaction
    /// aborted, to be rolled back.
    pub async fn rename_in(
        &self,
        conn: &mut PgConnection,
        rule: RuleId,
        name: &str,
    ) -> Result<Rule, Error> {
        named(name)?;
        let current = self.held(&mut *conn, rule).await?;
        if current.is_archived() {
            return Err(Error::Archived(rule));
        }
        if current.name == name {
            return Ok(current);
        }
        claim(
            &mut *conn,
            &current.owner,
            name,
            sqlx::query("UPDATE magic_automations.rules SET name = $2 WHERE id = $1")
                .bind(rule.0)
                .bind(name),
        )
        .await?;
        self.rule_in(conn, rule).await
    }

    /// The rule, its owner held and then the rule, in the transaction
    /// `conn` is in.
    async fn held(&self, conn: &mut PgConnection, rule: RuleId) -> Result<Rule, Error> {
        let owner: Option<String> =
            sqlx::query_scalar("SELECT owner FROM magic_automations.rules WHERE id = $1")
                .bind(rule.0)
                .fetch_optional(&mut *conn)
                .await?;
        self.lock_owner(&mut *conn, &owner.ok_or(Error::UnknownRule(rule))?)
            .await?;
        locked(conn, "r.id = $1", rule.0)
            .await?
            .pop()
            .ok_or(Error::UnknownRule(rule))
    }

    /// The rule as the transaction `conn` is in reads it: what an
    /// application that keeps a row of its own beside the rule reads in
    /// the transaction that locks that row.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`] for no rule; [`Error::Database`] when the
    /// database fails.
    pub async fn rule_in(&self, conn: &mut PgConnection, rule: RuleId) -> Result<Rule, Error> {
        let row: Option<RuleRow> = sqlx::query_as(&format!("{RULE} WHERE r.id = $1"))
            .bind(rule.0)
            .fetch_optional(conn)
            .await?;
        row.map(rule_of).ok_or(Error::UnknownRule(rule))
    }

    /// Each of `rules` as the transaction `conn` is in reads it, in the
    /// order asked; one that is none is left out. One statement, whatever
    /// the number of rules: what an application that lists rows of its own
    /// beside the rules reads a page's rules with.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn rules_in(
        &self,
        conn: &mut PgConnection,
        rules: &[RuleId],
    ) -> Result<Vec<Rule>, Error> {
        let ids: Vec<i64> = rules.iter().map(|r| r.0).collect();
        let rows: Vec<RuleRow> = sqlx::query_as(&format!("{RULE} WHERE r.id = ANY($1)"))
            .bind(&ids)
            .fetch_all(conn)
            .await?;
        let mut read: std::collections::HashMap<RuleId, Rule> = rows
            .into_iter()
            .map(rule_of)
            .map(|rule| (rule.id, rule))
            .collect();
        Ok(rules.iter().filter_map(|id| read.remove(id)).collect())
    }

    /// Turns the rule's kill switch on: nothing fires, and none of its jobs
    /// runs — they wait, cancelled by nothing — until [`Engine::resume`].
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`].
    pub async fn halt(&self, rule: RuleId) -> Result<(), Error> {
        self.switch(rule, true).await
    }

    /// Turns the rule's kill switch off.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`].
    pub async fn resume(&self, rule: RuleId) -> Result<(), Error> {
        self.switch(rule, false).await
    }

    async fn switch(&self, rule: RuleId, halted: bool) -> Result<(), Error> {
        let found = sqlx::query("UPDATE magic_automations.rules SET halted = $2 WHERE id = $1")
            .bind(rule.0)
            .bind(halted)
            .execute(self.pool())
            .await?;
        if found.rows_affected() == 0 {
            return Err(Error::UnknownRule(rule));
        }
        Ok(())
    }

    /// Turns the kill switch of every rule on, or off: while it is on,
    /// nothing fires and no job runs.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn halt_all(&self, halted: bool) -> Result<(), Error> {
        sqlx::query("UPDATE magic_automations.engine SET halted = $1 WHERE id = 1")
            .bind(halted)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// Whether the kill switch of every rule is on.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn is_halted(&self) -> Result<bool, Error> {
        Ok(
            sqlx::query_scalar("SELECT halted FROM magic_automations.engine WHERE id = 1")
                .fetch_one(self.pool())
                .await?,
        )
    }

    /// The rule, as it is now, archived or not.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`].
    pub async fn rule(&self, rule: RuleId) -> Result<Rule, Error> {
        self.rule_in(&mut *self.pool().acquire().await?, rule).await
    }

    /// The rules of `owner` that are `status` — the live ones, or the
    /// archived — by name: the archived of one name, the latest archived
    /// first.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn rules(&self, owner: &str, status: RuleStatus) -> Result<Vec<Rule>, Error> {
        let which = match status {
            RuleStatus::Live => "r.archived_at IS NULL ORDER BY r.name",
            RuleStatus::Archived => {
                "r.archived_at IS NOT NULL ORDER BY r.name, r.archived_at DESC, r.id DESC"
            }
        };
        let rows: Vec<RuleRow> = sqlx::query_as(&format!("{RULE} WHERE r.owner = $1 AND {which}"))
            .bind(owner)
            .fetch_all(self.pool())
            .await?;
        Ok(rows.into_iter().map(rule_of).collect())
    }

    /// Every version of the rule, the first first.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`].
    pub async fn versions(&self, rule: RuleId) -> Result<Vec<Version>, Error> {
        type VersionRow = (
            i32,
            Json<Definition>,
            Option<String>,
            DateTime<Utc>,
            Json<Vec<Renamed>>,
        );
        let rows: Vec<VersionRow> = sqlx::query_as(
            "SELECT version, definition, created_by, created_at, renamed \
             FROM magic_automations.versions WHERE rule_id = $1 ORDER BY version",
        )
        .bind(rule.0)
        .fetch_all(self.pool())
        .await?;
        if rows.is_empty() {
            return Err(Error::UnknownRule(rule));
        }
        Ok(rows
            .into_iter()
            .map(
                |(version, definition, created_by, created_at, renamed)| Version {
                    rule,
                    version,
                    definition: definition.0,
                    created_by,
                    created_at: created_at.into(),
                    renamed: renamed.0,
                },
            )
            .collect())
    }

    /// The active rules of `owner` that listen to events of type `ty`,
    /// unless their kill switch, or every rule's, is on.
    pub(crate) async fn listening(&self, owner: &str, ty: &str) -> Result<Vec<Rule>, Error> {
        let rows: Vec<RuleRow> = sqlx::query_as(&format!(
            "{RULE} WHERE r.owner = $1 AND r.active AND NOT r.halted AND r.archived_at IS NULL \
               AND NOT (SELECT halted FROM magic_automations.engine WHERE id = 1) \
               AND v.trigger = 'event' AND v.event_types @> ARRAY[$2::text] \
             ORDER BY r.id"
        ))
        .bind(owner)
        .bind(ty)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().map(rule_of).collect())
    }
}

/// Refuses a rule's name that is empty, or longer than the longest.
fn named(name: &str) -> Result<(), Invalid> {
    if name.trim().is_empty() {
        return Err(Invalid::new(
            InvalidCode::Empty,
            "name",
            "a rule has a name",
        ));
    }
    if name.chars().count() > LONGEST_NAME {
        return Err(Invalid::new(
            InvalidCode::TooLong,
            "name",
            format!("a rule's name is {LONGEST_NAME} characters at most"),
        ));
    }
    Ok(())
}

/// Gives `owner`'s live rule that `update` changes the name `name`: refused
/// when another live rule of the owner has it — by the unique index too,
/// when the transaction's snapshot predates that rule, as under REPEATABLE
/// READ, which leaves the transaction aborted.
async fn claim(
    conn: &mut PgConnection,
    owner: &str,
    name: &str,
    update: sqlx::query::Query<'_, sqlx::Postgres, sqlx::postgres::PgArguments>,
) -> Result<(), Error> {
    let taken = || Error::NameTaken {
        owner: owner.to_owned(),
        name: name.to_owned(),
    };
    let other: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM magic_automations.rules \
             WHERE owner = $1 AND name = $2 AND archived_at IS NULL)",
    )
    .bind(owner)
    .bind(name)
    .fetch_one(&mut *conn)
    .await?;
    if other {
        return Err(taken());
    }
    match update.execute(conn).await {
        Err(sqlx::Error::Database(e)) if e.constraint() == Some("rules_live_name") => Err(taken()),
        other => other.map(drop).map_err(Into::into),
    }
}

/// A sweep rule's first tick after `after`; none for a rule of another
/// trigger.
async fn first_tick(
    conn: &mut PgConnection,
    definition: &Definition,
    after: std::time::SystemTime,
) -> Result<Option<DateTime<Utc>>, sqlx::Error> {
    match &definition.trigger {
        Trigger::Sweep { schedule, .. } => {
            let next = time::next_tick(conn, schedule, &definition.time_zone, after).await?;
            Ok(Some(clamped(next)))
        }
        _ => Ok(None),
    }
}

async fn insert_version(
    conn: &mut PgConnection,
    rule: i64,
    version: i32,
    definition: &Definition,
    by: Option<&str>,
    now: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    let (trigger, types) = trigger_columns(definition);
    sqlx::query(
        "INSERT INTO magic_automations.versions \
             (rule_id, version, definition, trigger, event_types, created_by, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(rule)
    .bind(version)
    .bind(Json(definition))
    .bind(trigger)
    .bind(types)
    .bind(by)
    .bind(now)
    .execute(conn)
    .await
    .map(drop)
}
