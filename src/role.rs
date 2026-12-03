use crate::error::{Error, RlsBypass};
use sqlx::PgConnection;

/// Refuses `role` — `current_user` when `None`, the role row-level
/// security applies to — when it is a superuser or has `BYPASSRLS`, and
/// says it is unknown when no role has that name.
pub(crate) async fn holds_row_security(
    conn: &mut PgConnection,
    role: Option<&str>,
) -> Result<(), Error> {
    let (name, exists, superuser, bypassrls): (String, bool, bool, bool) = sqlx::query_as(
        "SELECT q.name, r.oid IS NOT NULL,
                COALESCE(r.rolsuper, false), COALESCE(r.rolbypassrls, false)
           FROM (SELECT COALESCE($1, current_user::text) AS name) q
           LEFT JOIN pg_roles r ON r.rolname = q.name",
    )
    .bind(role)
    .fetch_one(conn)
    .await?;
    if !exists {
        return Err(Error::UnknownRole(name));
    }
    let reason = if superuser {
        RlsBypass::Superuser
    } else if bypassrls {
        RlsBypass::BypassRls
    } else {
        return Ok(());
    };
    Err(Error::BypassesRowSecurity { role: name, reason })
}
