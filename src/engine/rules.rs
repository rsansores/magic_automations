//! Rules and their versions, as data: saving a rule checks it, editing one
//! saves a version, and the switches that start and stop it.

use super::check;
use super::jobs::{self, Cancel};
use super::{
    time, Definition, Engine, Error, Invalid, OwnerFact, Rule, RuleId, SharedFact, Trigger, Version,
};
use crate::value::clamped;
use chrono::{DateTime, Utc};
use sqlx::types::Json;
use sqlx::PgConnection;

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
);

const RULE: &str = "SELECT r.id, r.owner, r.name, r.version, r.active, r.halted, r.created_at, \
     v.definition FROM magic_automations.rules r JOIN magic_automations.versions v \
     ON v.rule_id = r.id AND v.version = r.version";

impl From<RuleRow> for Rule {
    fn from((id, owner, name, version, active, halted, created_at, definition): RuleRow) -> Self {
        Rule {
            id: RuleId(id),
            owner,
            name,
            version,
            definition: definition.0,
            active,
            halted,
            created_at: created_at.into(),
        }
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
    Ok(rows.into_iter().map(Rule::from).collect())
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
        check::check(
            definition,
            &self.facts_for(owned),
            shared,
            check::Mode::Save(previous),
            self.0.executor.as_deref(),
        )?;
        let (zone, offset) = crate::query::time_zone(&definition.time_zone)
            .map_err(|e| Invalid::new("time_zone", e.to_string()))?;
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
    /// [`Error::Invalid`] for a rule that does not check, [`Error::NameTaken`]
    /// for a name the owner has, [`Error::Failure`] when the shared facts
    /// or the owner's cannot be read.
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
    /// [`Error::Invalid`] for a rule that does not check, [`Error::NameTaken`]
    /// for a name the owner has, [`Error::Failure`] when the owner's facts
    /// cannot be read.
    pub async fn create_in(
        &self,
        conn: &mut PgConnection,
        owner: &str,
        name: &str,
        definition: Definition,
        shared: &[SharedFact],
        by: Option<&str>,
    ) -> Result<RuleId, Error> {
        if name.trim().is_empty() {
            return Err(Invalid::new("name", "a rule has a name").into());
        }
        let now = clamped(self.now());
        self.lock_owner(&mut *conn, owner).await?;
        let owned = self.owner_facts(&mut *conn, owner).await?;
        self.checked(&mut *conn, (shared, &owned), &definition, None)
            .await?;
        let id: Option<i64> = sqlx::query_scalar(
            "INSERT INTO magic_automations.rules (owner, name, version, created_at) \
             VALUES ($1, $2, 1, $3) ON CONFLICT (owner, name) DO NOTHING RETURNING id",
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
    /// # Errors
    ///
    /// [`Error::Invalid`] for a rule that does not check,
    /// [`Error::UnknownRule`], [`Error::Failure`] when the shared facts
    /// cannot be read.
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
    /// [`Error::UnknownRule`], [`Error::Failure`] when the owner's facts
    /// cannot be read.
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
        self.edit_with(conn, rule, definition, (shared, &owned), by)
            .await
    }

    /// [`Engine::edit_in`], the owner held and its facts read.
    async fn edit_with(
        &self,
        conn: &mut PgConnection,
        rule: RuleId,
        definition: Definition,
        owner: (&[SharedFact], &[OwnerFact]),
        by: Option<&str>,
    ) -> Result<(), Error> {
        let now = clamped(self.now());
        let previous = locked(&mut *conn, "r.id = $1", rule.0)
            .await?
            .pop()
            .ok_or(Error::UnknownRule(rule))?;
        self.checked(&mut *conn, owner, &definition, Some(&previous.definition))
            .await?;
        let version = previous.version + 1;
        insert_version(&mut *conn, rule.0, version, &definition, by, now).await?;
        let next = first_tick(&mut *conn, &definition, self.now()).await?;
        sqlx::query(
            "UPDATE magic_automations.rules \
             SET version = $2, next_tick = CASE WHEN active THEN $3 END WHERE id = $1",
        )
        .bind(rule.0)
        .bind(version)
        .bind(next)
        .execute(&mut *conn)
        .await?;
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
            "a new version of the rule",
            self.now(),
        )
        .await?;
        Ok(())
    }

    /// Holds `owner` for the transaction `conn` is in, until it ends: every
    /// save of the owner's rules ([`Engine::create_in`],
    /// [`Engine::edit_in`], [`Engine::rename_shared_in`], and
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

    /// Renames `owner`'s shared fact `from` to `to`, in every rule of the
    /// owner that names it, each a new version
    /// ([`Definition::rename_shared`]), in the transaction `conn` is in —
    /// the application's, which renames the shared fact where it keeps it,
    /// so that the fact and its rules are renamed together or not at all.
    /// `shared` are the owner's shared facts before the rename, read once
    /// the transaction holds the owner ([`Engine::lock_owner`]); while it
    /// does, no other save of the owner's comes between, so no rule is left
    /// out of the rename or saved after it naming the old name. Says the
    /// rules renamed. Nothing is committed here.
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
    /// [`Error::Renaming`] when a rule that names it would not check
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
        let at = shared
            .iter()
            .position(|s| s.name == from)
            .ok_or_else(|| Invalid::new("name", format!("no shared fact is named `{from}`")))?;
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
        let rules = locked(&mut *conn, "r.owner = $1", owner).await?;
        let mut renamed = Vec::new();
        for rule in rules {
            let definition = &rule.definition;
            if !definition
                .shared_uses(&facts, shared)
                .iter()
                .any(|n| n == from)
            {
                continue;
            }
            let blocked = |invalid| Error::Renaming {
                rule: rule.id,
                invalid,
            };
            if let Some(i) = (fact.subject == definition.subject)
                .then(|| definition.facts.iter().position(|f| f.name == to))
                .flatten()
            {
                return Err(blocked(Invalid::new(
                    format!("facts[{i}].name"),
                    format!("a fact of the rule's own is named `{to}`"),
                )));
            }
            let next = definition.rename_shared(&facts, shared, from, to);
            match self
                .edit_with(&mut *conn, rule.id, next, (&after, &owned), by)
                .await
            {
                Err(Error::Invalid(invalid)) => return Err(blocked(invalid)),
                other => other?,
            }
            renamed.push(rule.id);
        }
        Ok(renamed)
    }

    /// Starts the rule: its triggers run it, a sweep from its next tick.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`].
    pub async fn activate(&self, rule: RuleId) -> Result<(), Error> {
        let now = self.now();
        let mut tx = self.pool().begin().await?;
        let current = locked(&mut tx, "r.id = $1", rule.0)
            .await?
            .pop()
            .ok_or(Error::UnknownRule(rule))?;
        if current.active {
            return Ok(());
        }
        let next = first_tick(&mut tx, &current.definition, now).await?;
        sqlx::query(
            "UPDATE magic_automations.rules SET active = true, activated_at = $2, next_tick = $3 \
             WHERE id = $1",
        )
        .bind(rule.0)
        .bind(clamped(now))
        .bind(next)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Stops the rule: no trigger runs it, and every job of it that has not
    /// run is cancelled, each logged.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`].
    pub async fn deactivate(&self, rule: RuleId) -> Result<(), Error> {
        let mut tx = self.pool().begin().await?;
        let found = sqlx::query(
            "UPDATE magic_automations.rules SET active = false, activated_at = NULL, \
                 next_tick = NULL \
             WHERE id = $1",
        )
        .bind(rule.0)
        .execute(&mut *tx)
        .await?;
        if found.rows_affected() == 0 {
            return Err(Error::UnknownRule(rule));
        }
        jobs::cancel(
            &mut tx,
            rule,
            Cancel::All,
            "the rule was deactivated",
            self.now(),
        )
        .await?;
        tx.commit().await?;
        Ok(())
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

    /// The rule, as it is now.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`].
    pub async fn rule(&self, rule: RuleId) -> Result<Rule, Error> {
        let row: Option<RuleRow> = sqlx::query_as(&format!("{RULE} WHERE r.id = $1"))
            .bind(rule.0)
            .fetch_optional(self.pool())
            .await?;
        row.map(Rule::from).ok_or(Error::UnknownRule(rule))
    }

    /// The rules of `owner`, by name.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn rules(&self, owner: &str) -> Result<Vec<Rule>, Error> {
        let rows: Vec<RuleRow> =
            sqlx::query_as(&format!("{RULE} WHERE r.owner = $1 ORDER BY r.name"))
                .bind(owner)
                .fetch_all(self.pool())
                .await?;
        Ok(rows.into_iter().map(Rule::from).collect())
    }

    /// Every version of the rule, the first first.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`].
    pub async fn versions(&self, rule: RuleId) -> Result<Vec<Version>, Error> {
        type VersionRow = (i32, Json<Definition>, Option<String>, DateTime<Utc>);
        let rows: Vec<VersionRow> = sqlx::query_as(
            "SELECT version, definition, created_by, created_at FROM magic_automations.versions \
             WHERE rule_id = $1 ORDER BY version",
        )
        .bind(rule.0)
        .fetch_all(self.pool())
        .await?;
        if rows.is_empty() {
            return Err(Error::UnknownRule(rule));
        }
        Ok(rows
            .into_iter()
            .map(|(version, definition, created_by, created_at)| Version {
                rule,
                version,
                definition: definition.0,
                created_by,
                created_at: created_at.into(),
            })
            .collect())
    }

    /// The active rules that listen to events of type `ty`, unless their
    /// kill switch, or every rule's, is on.
    pub(crate) async fn listening(&self, ty: &str) -> Result<Vec<Rule>, Error> {
        let rows: Vec<RuleRow> = sqlx::query_as(&format!(
            "{RULE} WHERE r.active AND NOT r.halted \
               AND NOT (SELECT halted FROM magic_automations.engine WHERE id = 1) \
               AND v.trigger = 'event' AND v.event_types @> ARRAY[$1::text] \
             ORDER BY r.id"
        ))
        .bind(ty)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().map(Rule::from).collect())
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
        Trigger::Sweep { schedule } => {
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
