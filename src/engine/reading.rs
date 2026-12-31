//! The connection a rule's rows are read on. A read somebody may stop
//! waiting for bears its run's name in the database, and is cancelled there
//! when it is dropped before its end: the database would go on with it, and
//! hold the pool's connection for as long.

use super::RunId;
use sqlx::pool::PoolConnection;
use sqlx::{Connection, PgConnection, PgPool, Postgres};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::time::timeout;

/// How long cancelling a read may take, the database being away.
const CANCELS: Duration = Duration::from_secs(5);

/// A connection to read on, until the read ended.
pub(crate) struct Reading {
    pub(crate) conn: PoolConnection<Postgres>,
    /// The run that reads, until it did.
    run: Option<RunId>,
    pool: PgPool,
}

impl Reading {
    pub(crate) async fn by(run: RunId, pool: &PgPool) -> Result<Self, sqlx::Error> {
        Ok(Reading {
            conn: pool.acquire().await?,
            run: Some(run),
            pool: pool.clone(),
        })
    }

    /// It ended, well or not: its connection is the pool's again.
    pub(crate) fn ended(&mut self) {
        self.run = None;
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        let Some(run) = self.run else { return };
        // No longer the pool's, so that what cancels its statement never
        // finds another's.
        self.conn.close_on_drop();
        if let Ok(runtime) = Handle::try_current() {
            let pool = self.pool.clone();
            runtime.spawn(async move { cancel(&pool, run).await });
        }
    }
}

/// The `application_name` of the transaction `run` reads in.
pub(crate) fn name(run: RunId) -> String {
    format!("magic_automations run {run}")
}

/// Cancels the statement `run` reads by, if it still does.
pub(crate) async fn cancel(pool: &PgPool, run: RunId) {
    let cancelled = async {
        // Not one of the pool's, which such reads may hold them all.
        let mut conn = PgConnection::connect_with(&pool.connect_options()).await?;
        sqlx::query(
            "SELECT pg_cancel_backend(pid) FROM pg_stat_activity \
             WHERE datname = current_database() AND application_name = $1",
        )
        .bind(name(run))
        .execute(&mut conn)
        .await?;
        conn.close().await
    };
    let failed = match timeout(CANCELS, cancelled).await {
        Ok(Ok(())) => return,
        Ok(Err(e)) => e.to_string(),
        Err(late) => late.to_string(),
    };
    tracing::warn!(%run, "automations: a read was cut short, and the database may still go on with it: {failed}");
}
