use std::fmt;
use std::str::FromStr;
use std::time::Duration;

/// A length of time a rule states: a cooldown, a follow-up's wait, an
/// approval's expiry. Written as a whole number and a unit — `90s`, `15m`,
/// `24h`, `7d` — and stored that way; a day is 24 hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(test, derive(ts_rs::TS), ts(type = "string"))]
pub struct Interval(u32, Unit);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Unit {
    Seconds,
    Minutes,
    Hours,
    Days,
}

/// The longest interval: ten years.
pub(crate) const LONGEST: u64 = 10 * 365 * 24 * 60 * 60;

/// Text that is no [`Interval`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is no interval: write a whole number and s, m, h or d (`90s`, `15m`, `24h`, `7d`), from 1 second to 10 years")]
pub struct IntervalError(String);

impl IntervalError {
    /// What it says after the text it quotes: what tells it from another
    /// error, whatever the text.
    pub(crate) fn tail() -> String {
        Self(String::new()).to_string().split_off(2)
    }
}

impl Interval {
    /// `n` seconds.
    pub const fn seconds(n: u32) -> Self {
        Interval(n, Unit::Seconds)
    }

    /// `n` minutes.
    pub const fn minutes(n: u32) -> Self {
        Interval(n, Unit::Minutes)
    }

    /// `n` hours.
    pub const fn hours(n: u32) -> Self {
        Interval(n, Unit::Hours)
    }

    /// `n` days of 24 hours.
    pub const fn days(n: u32) -> Self {
        Interval(n, Unit::Days)
    }

    /// Its length.
    pub fn duration(&self) -> Duration {
        Duration::from_secs(u64::from(self.0) * self.1.seconds())
    }

    /// Whether it is from 1 second to 10 years: a rule holds no other.
    pub(crate) fn is_valid(&self) -> bool {
        (1..=LONGEST).contains(&self.duration().as_secs())
    }

    fn checked(self, text: &str) -> Result<Self, IntervalError> {
        if self.is_valid() {
            Ok(self)
        } else {
            Err(IntervalError(text.to_owned()))
        }
    }
}

impl Unit {
    fn seconds(self) -> u64 {
        match self {
            Unit::Seconds => 1,
            Unit::Minutes => 60,
            Unit::Hours => 60 * 60,
            Unit::Days => 24 * 60 * 60,
        }
    }
}

impl FromStr for Interval {
    type Err = IntervalError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || IntervalError(text.to_owned());
        let split = text.len().checked_sub(1).ok_or_else(error)?;
        if !text.is_char_boundary(split) {
            return Err(error());
        }
        let (digits, unit) = text.split_at(split);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(error());
        }
        let n: u32 = digits.parse().map_err(|_| error())?;
        let unit = match unit {
            "s" => Unit::Seconds,
            "m" => Unit::Minutes,
            "h" => Unit::Hours,
            "d" => Unit::Days,
            _ => return Err(error()),
        };
        Interval(n, unit).checked(text)
    }
}

impl fmt::Display for Interval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let unit = match self.1 {
            Unit::Seconds => "s",
            Unit::Minutes => "m",
            Unit::Hours => "h",
            Unit::Days => "d",
        };
        write!(f, "{}{unit}", self.0)
    }
}

impl serde::Serialize for Interval {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for Interval {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_interval_is_a_number_and_a_unit() {
        assert_eq!("7d".parse(), Ok(Interval::days(7)));
        assert_eq!("15m".parse(), Ok(Interval::minutes(15)));
        assert_eq!(Interval::hours(24).duration(), Duration::from_secs(86_400));
        assert_eq!(Interval::days(3).to_string(), "3d");
        for refused in [
            "", "d", "7", "0h", "-1d", "1.5h", "7 d", "7w", "3651d", "1é",
        ] {
            assert!(refused.parse::<Interval>().is_err(), "{refused}");
        }
    }

    #[test]
    fn an_interval_is_stored_as_written() {
        let json = serde_json::to_string(&Interval::days(7)).unwrap();
        assert_eq!(json, "\"7d\"");
        assert_eq!(
            serde_json::from_str::<Interval>(&json).unwrap(),
            Interval::days(7)
        );
        assert!(serde_json::from_str::<Interval>("\"0d\"").is_err());
    }
}
