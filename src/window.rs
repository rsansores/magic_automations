use std::fmt;
use std::str::FromStr;

/// How far back an aggregation looks from the moment it is read
/// ([`At`](crate::At)), over a time field of the rows it aggregates. Rows
/// after that moment are never in it, so a read of the past sees what was
/// known then.
///
/// Written `24h`, `30d` and `4sw` ([`FromStr`], [`Display`](fmt::Display)),
/// and stored so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(type = "string", rename = "TimeWindow"))]
#[serde(try_from = "String", into = "String")]
#[non_exhaustive]
pub enum Window {
    /// The last `n` hours, to the moment: `24h`.
    Hours(u32),
    /// The last `n` calendar days and today so far, in the read's time
    /// zone: `30d` begins at midnight thirty days before today, `0d` at
    /// midnight today.
    Days(u32),
    /// The same weekday as today in each of the last `n` weeks, each whole
    /// day in the read's time zone, today not among them: `4sw`.
    SameWeekday(u32),
}

/// A window that cannot be read: not `<n>h`, `<n>d` or `<n>sw`, with `n`
/// from 1 (from 0 for days) and at most a hundred years: 876 000 hours,
/// 36 500 days, 5 200 weeks.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is no window: write <n>h (hours, up to 876000), <n>d (days, 0 for today, up to 36500) or <n>sw (the same weekday of n weeks, up to 5200), n from 1")]
pub struct WindowError(String);

impl WindowError {
    /// What it says after the text it quotes: what tells it from another
    /// error, whatever the text.
    pub(crate) fn tail() -> String {
        Self(String::new()).to_string().split_off(2)
    }
}

impl Window {
    /// The most hours, days and weeks of a window: a hundred years.
    pub(crate) const MOST_HOURS: u32 = 876_000;
    pub(crate) const MOST_DAYS: u32 = 36_500;
    pub(crate) const MOST_WEEKS: u32 = 5_200;

    /// How many hours, days or weeks.
    pub fn count(self) -> u32 {
        match self {
            Window::Hours(n) | Window::Days(n) | Window::SameWeekday(n) => n,
        }
    }

    /// Refuses a window of no hours or weeks, or longer than a hundred
    /// years.
    pub(crate) fn check(self) -> Result<Self, WindowError> {
        let (least, most) = match self {
            Window::Hours(_) => (1, Self::MOST_HOURS),
            Window::Days(_) => (0, Self::MOST_DAYS),
            Window::SameWeekday(_) => (1, Self::MOST_WEEKS),
        };
        if (least..=most).contains(&self.count()) {
            Ok(self)
        } else {
            Err(WindowError(self.to_string()))
        }
    }
}

impl FromStr for Window {
    type Err = WindowError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let error = || WindowError(s.to_owned());
        let split = s.find(|c: char| !c.is_ascii_digit()).ok_or_else(error)?;
        let (digits, unit) = s.split_at(split);
        if digits.is_empty() || (digits.starts_with('0') && digits != "0") {
            return Err(error());
        }
        let n: u32 = digits.parse().map_err(|_| error())?;
        match unit {
            "h" => Window::Hours(n),
            "d" => Window::Days(n),
            "sw" => Window::SameWeekday(n),
            _ => return Err(error()),
        }
        .check()
        .map_err(|_| error())
    }
}

impl fmt::Display for Window {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Window::Hours(n) => write!(f, "{n}h"),
            Window::Days(n) => write!(f, "{n}d"),
            Window::SameWeekday(n) => write!(f, "{n}sw"),
        }
    }
}

impl TryFrom<String> for Window {
    type Error = WindowError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl From<Window> for String {
    fn from(value: Window) -> Self {
        value.to_string()
    }
}

/// What a window's time field is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Time {
    /// A `timestamptz`.
    Zoned,
    /// A `timestamp` without time zone: a time of day in the read's zone.
    Naive,
    /// A `date`.
    Date,
}

/// The SQL that holds of a row whose time, the column `t`, is not after
/// the moment `now`.
pub(crate) fn until(t: &str, time: Time, now: &str, zone: &str) -> String {
    match time {
        Time::Zoned => format!("{t} <= {now}"),
        Time::Naive => format!("{t} <= ({now} AT TIME ZONE {zone})"),
        Time::Date => format!("{t} <= ({now} AT TIME ZONE {zone})::date"),
    }
}

/// The SQL that holds of a row whose time, the column `t`, is after the
/// moment `now`: one that [`until`] leaves out, and time alone brings in.
fn ahead(t: &str, time: Time, now: &str, zone: &str) -> String {
    match time {
        Time::Zoned => format!("{t} > {now}"),
        Time::Naive => format!("{t} > ({now} AT TIME ZONE {zone})"),
        Time::Date => format!("{t} > ({now} AT TIME ZONE {zone})::date"),
    }
}

/// The SQL that holds of a row whose time is the column `t` and that is
/// within `window` now or will be if no data changes: no window lets in a
/// row it left behind, and none at all only has those ahead come in. The
/// parameters are [`condition`]'s.
pub(crate) fn since(
    window: Option<Window>,
    t: &str,
    time: Time,
    now: &str,
    zone: &str,
    n: &str,
) -> String {
    let today = format!("({now} AT TIME ZONE {zone})::date");
    let from = match (window, time) {
        (None, _) => return ahead(t, time, now, zone),
        (Some(Window::Hours(_)), _) => {
            let from = format!("{now} - make_interval(hours => {n})");
            return match time {
                Time::Zoned => format!("{t} >= {from}"),
                Time::Naive => format!("{t} >= (({from}) AT TIME ZONE {zone})"),
                Time::Date => format!("{t} >= (({from}) AT TIME ZONE {zone})::date"),
            };
        }
        (Some(Window::Days(_)), _) => format!("{today} - {n}"),
        (Some(Window::SameWeekday(_)), _) => format!("{today} - 7 * {n}"),
    };
    match time {
        Time::Zoned => format!("{t} >= {}", midnight(&from, zone)),
        Time::Naive => format!("{t} >= ({from})::timestamp"),
        Time::Date => format!("{t} >= {from}"),
    }
}

/// The aggregate, over the rows [`since`] holds of, that is the first
/// moment after `now` one of them may leave `window` or come into it, if no
/// data changes: a null for none, and never late. The parameters are
/// [`condition`]'s.
///
/// A `timestamp` without time zone is dated only where the local clock
/// never goes back: with an offset for a zone.
pub(crate) fn turns(
    window: Option<Window>,
    t: &str,
    time: Time,
    now: &str,
    zone: &str,
    n: &str,
) -> String {
    // The moment a time of the column is.
    let instant = |t: &str| match time {
        Time::Zoned => t.to_owned(),
        Time::Naive => margin(&format!("({t} AT TIME ZONE {zone})"), zone),
        Time::Date => margin(&midnight(t, zone), zone),
    };
    let first = format!("min({t}) FILTER (WHERE {})", until(t, time, now, zone));
    let next = format!("min({t}) FILTER (WHERE {})", ahead(t, time, now, zone));
    let leaves = match (window, time) {
        (None, _) => return instant(&format!("min({t})")),
        // Any midnight may bring a row in, or leave one out.
        (Some(Window::SameWeekday(_)), _) => {
            return margin(
                &midnight(&format!("({now} AT TIME ZONE {zone})::date + 1"), zone),
                zone,
            )
        }
        // The window's end is in it: a row leaves just after.
        (Some(Window::Hours(_)), Time::Zoned | Time::Naive) => format!(
            "{} + make_interval(hours => {n}) + interval '1 microsecond'",
            instant(&first)
        ),
        (Some(Window::Hours(_)), Time::Date) => format!(
            "{} + make_interval(hours => {n})",
            instant(&format!("{first} + 1"))
        ),
        // The window begins at a midnight: a row leaves with the first day
        // that began after it, which is its own where the clock, set back,
        // repeated that day's midnight and the row is of the first time.
        (Some(Window::Days(_)), Time::Zoned) => {
            let day = format!("({first} AT TIME ZONE {zone})::date");
            let own = format!(
                "CASE WHEN {} > {first} THEN 0 ELSE 1 END",
                midnight(&day, zone)
            );
            margin(&midnight(&format!("{day} + {n} + {own}"), zone), zone)
        }
        (Some(Window::Days(_)), Time::Naive | Time::Date) => {
            margin(&midnight(&format!("({first})::date + {n} + 1"), zone), zone)
        }
    };
    format!("LEAST({leaves}, {})", instant(&next))
}

/// The moment the day `day` begins in `zone`.
fn midnight(day: &str, zone: &str) -> String {
    format!("(({day})::timestamp AT TIME ZONE {zone})")
}

/// The moment `at`, made of a local time of `zone`, three hours early where
/// the zone's clock changes near it: of a local time a day has twice, or
/// has not, PostgreSQL takes one reading, which may be the later.
fn margin(at: &str, zone: &str) -> String {
    format!(
        "CASE WHEN (({at} - interval '3 hours') AT TIME ZONE {zone}) + interval '6 hours' \
         IS DISTINCT FROM (({at} + interval '3 hours') AT TIME ZONE {zone}) \
         THEN {at} - interval '3 hours' ELSE {at} END"
    )
}

/// The SQL that holds of a row whose time is the column `t` within
/// `window`: `now` and `zone` are the bound moment and time zone, `n` the
/// bound count. The column is compared bare, so an index on it serves.
pub(crate) fn condition(
    window: Window,
    t: &str,
    time: Time,
    now: &str,
    zone: &str,
    n: &str,
) -> String {
    let today = format!("({now} AT TIME ZONE {zone})::date");
    if time == Time::Date {
        return match window {
            Window::Hours(_) => format!(
                "{t} >= (({now} - make_interval(hours => {n})) AT TIME ZONE {zone})::date AND {t} <= {today}"
            ),
            Window::Days(_) => format!("{t} >= {today} - {n} AND {t} <= {today}"),
            Window::SameWeekday(_) => format!(
                "{t} >= {today} - 7 * {n} AND {t} < {today} AND extract(isodow FROM {t}) = extract(isodow FROM {today})"
            ),
        };
    }
    type Sql = fn(&str, &str) -> String;
    let (moment, midnight, weekday): (Sql, Sql, String) = match time {
        Time::Naive => (
            |m: &str, zone: &str| format!("({m} AT TIME ZONE {zone})"),
            |day: &str, _: &str| format!("({day})::timestamp"),
            format!("extract(isodow FROM {t})"),
        ),
        _ => (
            |m: &str, _: &str| m.to_owned(),
            |day: &str, zone: &str| format!("(({day})::timestamp AT TIME ZONE {zone})"),
            format!("extract(isodow FROM {t} AT TIME ZONE {zone})"),
        ),
    };
    let to_now = format!("{t} <= {}", moment(now, zone));
    match window {
        // `AT TIME ZONE` binds tighter than the subtraction.
        Window::Hours(_) if time == Time::Naive => format!(
            "{t} >= (({now} - make_interval(hours => {n})) AT TIME ZONE {zone}) AND {to_now}"
        ),
        Window::Hours(_) => format!("{t} >= {now} - make_interval(hours => {n}) AND {to_now}"),
        Window::Days(_) => format!(
            "{t} >= {} AND {to_now}",
            midnight(&format!("{today} - {n}"), zone)
        ),
        Window::SameWeekday(_) => format!(
            "{t} >= {} AND {t} < {} AND {weekday} = extract(isodow FROM {today})",
            midnight(&format!("{today} - 7 * {n}"), zone),
            midnight(&today, zone),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_written_hours_days_or_same_weekdays() {
        assert_eq!("24h".parse(), Ok(Window::Hours(24)));
        assert_eq!("30d".parse(), Ok(Window::Days(30)));
        assert_eq!("4sw".parse(), Ok(Window::SameWeekday(4)));
        for w in [Window::Hours(24), Window::Days(30), Window::SameWeekday(4)] {
            assert_eq!(w.to_string().parse(), Ok(w));
        }
        assert_eq!(Window::Days(30).count(), 30);
    }

    #[test]
    fn anything_else_is_no_window() {
        for s in [
            "",
            "h",
            "0h",
            "024h",
            "24",
            "24 h",
            "24H",
            "-1d",
            "1w",
            "1.5d",
            "876001d",
            "99999999999h",
        ] {
            let err = s.parse::<Window>().unwrap_err();
            assert!(err.to_string().starts_with(&format!("`{s}` is no window")));
        }
        assert_eq!("36500d".parse(), Ok(Window::Days(36_500)));
        assert_eq!("5200sw".parse(), Ok(Window::SameWeekday(5_200)));
        assert_eq!("0d".parse(), Ok(Window::Days(0)));
        assert!(Window::Hours(0).check().is_err());
        assert!(Window::Days(36_501).check().is_err());
    }

    #[test]
    fn hours_roll_and_days_begin_at_midnight_in_the_time_zone() {
        let sql = |w, date: bool| {
            let time = if date { Time::Date } else { Time::Zoned };
            condition(w, "t", time, "$1", "$2", "$3")
        };
        assert_eq!(
            sql(Window::Hours(24), false),
            "t >= $1 - make_interval(hours => $3) AND t <= $1"
        );
        assert_eq!(
            sql(Window::Days(30), false),
            "t >= ((($1 AT TIME ZONE $2)::date - $3)::timestamp AT TIME ZONE $2) AND t <= $1"
        );
        assert_eq!(
            sql(Window::Days(30), true),
            "t >= ($1 AT TIME ZONE $2)::date - $3 AND t <= ($1 AT TIME ZONE $2)::date"
        );
    }

    #[test]
    fn the_same_weekday_is_whole_days_of_past_weeks_today_left_out() {
        let sql = condition(Window::SameWeekday(4), "t", Time::Zoned, "$1", "$2", "$3");
        assert_eq!(
            sql,
            "t >= ((($1 AT TIME ZONE $2)::date - 7 * $3)::timestamp AT TIME ZONE $2) \
             AND t < ((($1 AT TIME ZONE $2)::date)::timestamp AT TIME ZONE $2) \
             AND extract(isodow FROM t AT TIME ZONE $2) = extract(isodow FROM ($1 AT TIME ZONE $2)::date)"
        );
        let sql = condition(Window::SameWeekday(4), "d", Time::Date, "$1", "$2", "$3");
        assert!(sql.contains("d < ($1 AT TIME ZONE $2)::date"));
        let sql = condition(Window::Days(1), "n", Time::Naive, "$1", "$2", "$3");
        assert_eq!(
            sql,
            "n >= (($1 AT TIME ZONE $2)::date - $3)::timestamp AND n <= ($1 AT TIME ZONE $2)"
        );
    }

    #[test]
    fn the_hours_before_the_moment_are_counted_before_they_are_local() {
        assert_eq!(
            condition(Window::Hours(2), "n", Time::Naive, "$1", "$2", "$3"),
            "n >= (($1 - make_interval(hours => $3)) AT TIME ZONE $2) \
             AND n <= ($1 AT TIME ZONE $2)"
        );
    }

    #[test]
    fn what_a_window_may_hold_later_begins_where_it_does() {
        for window in [Window::Hours(24), Window::Days(30), Window::SameWeekday(4)] {
            for time in [Time::Zoned, Time::Naive, Time::Date] {
                let since = since(Some(window), "t", time, "$1", "$2", "$3");
                let condition = condition(window, "t", time, "$1", "$2", "$3");
                // Its lower bound alone, so a row ahead is not left out.
                assert!(
                    condition.starts_with(&format!("{since} AND ")),
                    "{since} / {condition}"
                );
            }
        }
        let none = |time| since(None, "t", time, "$1", "$2", "");
        assert_eq!(none(Time::Zoned), "t > $1");
        assert_eq!(none(Time::Date), "t > ($1 AT TIME ZONE $2)::date");
    }

    #[test]
    fn a_row_leaves_a_window_after_its_end_and_one_ahead_comes_in_at_its_time() {
        let turns = |window, time| turns(window, "t", time, "$1", "$2", "$3");
        assert_eq!(turns(None, Time::Zoned), "min(t)");
        assert_eq!(
            turns(Some(Window::Hours(24)), Time::Zoned),
            "LEAST(min(t) FILTER (WHERE t <= $1) + make_interval(hours => $3) \
             + interval '1 microsecond', min(t) FILTER (WHERE t > $1))"
        );
        let days = turns(Some(Window::Days(30)), Time::Date);
        let midnight = "(((min(t) FILTER (WHERE t <= ($1 AT TIME ZONE $2)::date))::date + $3 + 1)\
                        ::timestamp AT TIME ZONE $2)";
        assert!(
            days.starts_with(&format!(
                "LEAST(CASE WHEN (({midnight} - interval '3 hours') AT TIME ZONE $2) \
                 + interval '6 hours' IS DISTINCT FROM (({midnight} + interval '3 hours') \
                 AT TIME ZONE $2) THEN {midnight} - interval '3 hours' ELSE {midnight} END, "
            )),
            "{days}"
        );
        // Of no row's time: the next midnight, whoever is in the group.
        let weekdays = turns(Some(Window::SameWeekday(4)), Time::Zoned);
        assert!(!weekdays.contains("min("), "{weekdays}");
        assert!(
            weekdays.ends_with(
                "ELSE ((($1 AT TIME ZONE $2)::date + 1)::timestamp AT TIME ZONE $2) END"
            ),
            "{weekdays}"
        );
    }
}
