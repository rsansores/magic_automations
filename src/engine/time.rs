//! A rule's moments in its time zone: the ticks of its schedule and the
//! end of its quiet hours. The database knows the zones, as it does for the
//! days a query's windows count.

use super::{QuietHours, Schedule};
use crate::value::{clamped, from_micros, micros};
use chrono::{DateTime, Utc};
use sqlx::PgConnection;
use std::time::SystemTime;

/// `zone` as the parameter `$n` of a statement: an ISO offset is an
/// interval, which PostgreSQL would read as a POSIX zone as text.
pub(crate) fn zone(n: usize, time_zone: &str) -> (String, String) {
    let (zone, offset) =
        crate::query::time_zone(time_zone).unwrap_or_else(|_| ("UTC".to_owned(), false));
    let parameter = if offset {
        format!("${n}::interval")
    } else {
        format!("${n}")
    };
    (parameter, zone)
}

/// The step of an `every` schedule, in microseconds.
fn step(schedule: &Schedule) -> Option<i64> {
    match schedule {
        Schedule::Every(interval) => Some(
            i64::try_from(interval.duration().as_micros())
                .unwrap_or(i64::MAX)
                .max(1),
        ),
        Schedule::Daily { .. } => None,
    }
}

/// A daily schedule's times of day, as PostgreSQL's `time` reads them, and
/// its days, as its `isodow` numbers them.
fn times(schedule: &Schedule) -> (Vec<String>, Vec<i32>) {
    match schedule {
        Schedule::Daily { days, times } => (times.iter().map(|t| t.sql()).collect(), days.iso()),
        Schedule::Every(_) => (Vec::new(), Vec::new()),
    }
}

/// The latest tick of `schedule` at `now` or before, in `time_zone`.
pub(crate) async fn latest_tick(
    conn: &mut PgConnection,
    schedule: &Schedule,
    time_zone: &str,
    now: SystemTime,
) -> Result<Option<SystemTime>, sqlx::Error> {
    if let Some(step) = step(schedule) {
        return Ok(Some(from_micros(micros(now).div_euclid(step) * step)));
    }
    let (z, zone) = zone(3, time_zone);
    let (times, days) = times(schedule);
    // A week back holds a tick of any day the schedule runs on.
    let latest: Option<DateTime<Utc>> = sqlx::query_scalar(&format!(
        "SELECT max(t) FROM ( \
             SELECT ((d + a) AT TIME ZONE {z}) AS t \
             FROM unnest($2::text[]::time[]) a, \
                  (SELECT (($1::timestamptz AT TIME ZONE {z})::date - k) AS d \
                   FROM generate_series(0, 7) k) days \
             WHERE extract(isodow FROM d)::int = ANY ($4)) s \
         WHERE t <= $1"
    ))
    .bind(clamped(now))
    .bind(times)
    .bind(zone)
    .bind(days)
    .fetch_one(conn)
    .await?;
    Ok(latest.map(Into::into))
}

/// The first tick of `schedule` after `after`, in `time_zone`.
pub(crate) async fn next_tick(
    conn: &mut PgConnection,
    schedule: &Schedule,
    time_zone: &str,
    after: SystemTime,
) -> Result<SystemTime, sqlx::Error> {
    if let Some(step) = step(schedule) {
        return Ok(from_micros(
            micros(after)
                .div_euclid(step)
                .saturating_add(1)
                .saturating_mul(step),
        ));
    }
    let (z, zone) = zone(3, time_zone);
    let (times, days) = times(schedule);
    // A week ahead holds a tick of any day the schedule runs on.
    let next: DateTime<Utc> = sqlx::query_scalar(&format!(
        "SELECT min(t) FROM ( \
             SELECT ((d + a) AT TIME ZONE {z}) AS t \
             FROM unnest($2::text[]::time[]) a, \
                  (SELECT (($1::timestamptz AT TIME ZONE {z})::date + k) AS d \
                   FROM generate_series(0, 8) k) days \
             WHERE extract(isodow FROM d)::int = ANY ($4)) s \
         WHERE t > $1"
    ))
    .bind(clamped(after))
    .bind(times)
    .bind(zone)
    .bind(days)
    .fetch_one(conn)
    .await?;
    Ok(next.into())
}

/// The ticks of `schedule` after `from`, up to `to`, in `time_zone`, in
/// order: `most` of them at most.
pub(crate) async fn ticks(
    conn: &mut PgConnection,
    schedule: &Schedule,
    time_zone: &str,
    from: SystemTime,
    to: SystemTime,
    most: usize,
) -> Result<Vec<SystemTime>, sqlx::Error> {
    if let Some(step) = step(schedule) {
        let (from, to) = (micros(from), micros(to));
        let mut tick = from.div_euclid(step) * step + step;
        let mut out = Vec::new();
        while tick <= to && out.len() < most {
            out.push(from_micros(tick));
            tick = tick.saturating_add(step);
        }
        return Ok(out);
    }
    let (z, zone) = zone(4, time_zone);
    let (times, days) = times(schedule);
    let ticks: Vec<DateTime<Utc>> = sqlx::query_scalar(&format!(
        "SELECT t FROM ( \
             SELECT ((d::date + a) AT TIME ZONE {z}) AS t \
             FROM generate_series(($1::timestamptz AT TIME ZONE {z})::date, \
                                  ($2::timestamptz AT TIME ZONE {z})::date, interval '1 day') d, \
                  unnest($3::text[]::time[]) a \
             WHERE extract(isodow FROM d::date)::int = ANY ($6)) s \
         WHERE t > $1 AND t <= $2 ORDER BY t LIMIT $5"
    ))
    .bind(clamped(from))
    .bind(clamped(to))
    .bind(times)
    .bind(zone)
    .bind(i64::try_from(most).unwrap_or(i64::MAX))
    .bind(days)
    .fetch_all(conn)
    .await?;
    Ok(ticks.into_iter().map(Into::into).collect())
}

/// When the quiet hours `now` is within end, in `time_zone`; none when it
/// is not within them.
pub(crate) async fn quiet_until(
    conn: &mut PgConnection,
    quiet: &QuietHours,
    time_zone: &str,
    now: SystemTime,
) -> Result<Option<SystemTime>, sqlx::Error> {
    let (z, zone) = zone(4, time_zone);
    let (minute, end): (i32, DateTime<Utc>) = sqlx::query_as(&format!(
        "SELECT minute, ((d + CASE WHEN $2 > $3 AND minute >= $2 THEN 1 ELSE 0 END) \
                         + make_interval(mins => $3)) AT TIME ZONE {z} \
         FROM (SELECT l::date AS d, (extract(hour FROM l) * 60 + extract(minute FROM l))::int AS minute \
               FROM (SELECT $1::timestamptz AT TIME ZONE {z} AS l) x) y"
    ))
    .bind(clamped(now))
    .bind(i32::from(quiet.from.minutes()))
    .bind(i32::from(quiet.to.minutes()))
    .bind(zone)
    .fetch_one(conn)
    .await?;
    let minute = u16::try_from(minute).unwrap_or(0);
    Ok(quiet.contains(minute).then(|| end.into()))
}
