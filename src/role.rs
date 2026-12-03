use crate::error::{Error, RlsBypass};
use sqlx::PgConnection;

/// Refuses `role` — `current_user` when `None`, the role row-level
/// security applies to — when it is a superuser or has `BYPASSRLS`, and
/// says it is unknown when no role has that name.
pub(crate) async fn holds_row_security(
    conn: &mut PgConnection,
    role: Option<&str>,
) -> Result<(), Error> {
    let found: Option<(String, bool, bool)> = sqlx::query_as(
        "SELECT rolname::text, rolsuper, rolbypassrls FROM pg_roles
          WHERE rolname = COALESCE($1, current_user)",
    )
    .bind(role)
    .fetch_optional(conn)
    .await?;
    let Some((role, superuser, bypassrls)) = found else {
        return Err(Error::UnknownRole(role.unwrap_or_default().to_owned()));
    };
    let reason = if superuser {
        RlsBypass::Superuser
    } else if bypassrls {
        RlsBypass::BypassRls
    } else {
        return Ok(());
    };
    Err(Error::BypassesRowSecurity { role, reason })
}
