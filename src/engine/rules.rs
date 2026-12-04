//! Rules and their versions, as data: saving a rule checks it, editing one
//! saves a version, and the switches that start and stop it.

use super::check;
use super::jobs::{self, Cancel};
use super::{time, Definition, Engine, Error, Invalid, Rule, RuleId, SharedFact, Trigger, Version};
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
    /// against the facts and its owner's `shared` facts, and against the
    /// database, which must know its time zone.
    async fn checked(
        &self,
        conn: &mut PgConnection,
        shared: &[SharedFact],
        definition: &Definition,
        previous: Option<&Definition>,
    ) -> Result<(), Error> {
        check::check(
            definition,
            &self.facts(),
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
    /// ([`SharedFacts`](super::SharedFacts)); `by` is who saved it, as the
    /// application names them.
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] for a rule that does not check, [`Error::NameTaken`]
    /// for a name the owner has, [`Error::Failure`] when the shared facts
    /// cannot be read.
    pub async fn create(
        &self,
        owner: &str,
        name: &str,
        definition: Definition,
        by: Option<&str>,
    ) -> Result<Rule, Error> {
        if name.trim().is_empty() {
            return Err(Invalid::new("name", "a rule has a name").into());
        }
        let now = clamped(self.now());
        let shared = self.shared_of(owner).await?;
        let mut tx = self.pool().begin().await?;
        self.checked(&mut tx, &shared, &definition, None).await?;
        let id: Option<i64> = sqlx::query_scalar(
            "INSERT INTO magic_automations.rules (owner, name, version, created_at) \
             VALUES ($1, $2, 1, $3) ON CONFLICT (owner, name) DO NOTHING RETURNING id",
        )
        .bind(owner)
        .bind(name)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
        let id = id.ok_or_else(|| Error::NameTaken {
            owner: owner.to_owned(),
            name: name.to_owned(),
        })?;
        insert_version(&mut tx, id, 1, &definition, by, now).await?;
        tx.commit().await?;
        self.rule(RuleId(id)).await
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
        let now = clamped(self.now());
        let shared = self.shared_of(&self.rule(rule).await?.owner).await?;
        let mut tx = self.pool().begin().await?;
        let previous: Option<(i32, Json<Definition>)> = sqlx::query_as(
            "SELECT r.version, v.definition FROM magic_automations.rules r \
             JOIN magic_automations.versions v ON v.rule_id = r.id AND v.version = r.version \
             WHERE r.id = $1 FOR UPDATE OF r",
        )
        .bind(rule.0)
        .fetch_optional(&mut *tx)
        .await?;
        let (version, previous) = previous.ok_or(Error::UnknownRule(rule))?;
        self.checked(&mut tx, &shared, &definition, Some(&previous.0))
            .await?;
        let version = version + 1;
        insert_version(&mut tx, rule.0, version, &definition, by, now).await?;
        let next = first_tick(&mut tx, &definition, self.now()).await?;
        sqlx::query(
            "UPDATE magic_automations.rules \
             SET version = $2, next_tick = CASE WHEN active THEN $3 END WHERE id = $1",
        )
        .bind(rule.0)
        .bind(version)
        .bind(next)
        .execute(&mut *tx)
        .await?;
        // What a sweep found held of another subject holds of no row of this one.
        if previous.0.subject != definition.subject {
            sqlx::query("DELETE FROM magic_automations.holding WHERE rule_id = $1")
                .bind(rule.0)
                .execute(&mut *tx)
                .await?;
        }
        jobs::cancel(
            &mut tx,
            rule,
            Cancel::Waiting,
            "a new version of the rule",
            self.now(),
        )
        .await?;
        tx.commit().await?;
        self.rule(rule).await
    }

    /// Starts the rule: its triggers run it, a sweep from its next tick.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`].
    pub async fn activate(&self, rule: RuleId) -> Result<(), Error> {
        let now = self.now();
        let mut tx = self.pool().begin().await?;
        let row: Option<RuleRow> =
            sqlx::query_as(&format!("{RULE} WHERE r.id = $1 FOR UPDATE OF r"))
                .bind(rule.0)
                .fetch_optional(&mut *tx)
                .await?;
        let current = row.map(Rule::from).ok_or(Error::UnknownRule(rule))?;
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
