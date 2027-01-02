//! Until when what a condition says of a row stands, if no data changes:
//! the moment the row is read again at. It may be early, which costs a
//! read; it is never late.

use crate::expr::{Conjunct, Kind, Node, Op, Ty};
use crate::query::reads;
use crate::value::clamped;
use crate::Value;

/// The moment of what no moment changes, in microseconds from the Unix
/// epoch.
pub(crate) const NEVER: i64 = i64::MAX;

/// How a condition depends on time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Timing {
    /// Only data changes it.
    Still,
    /// Each row says when to read it again ([`Row::until`](crate::Row::until)).
    Dated,
    /// A part of it changes at moments nobody can tell: which, and why.
    Unknown(String),
}

/// Whether the moments the condition changes at are known: `now` is read
/// only in comparisons of moments, or of the time between two, that are
/// linear in it, and those joined by `&&`, `||` and `!`. Anything not
/// recognised is not known.
pub(crate) fn known(conjunct: &Conjunct) -> bool {
    is_known(&conjunct.node)
}

fn is_known(node: &Node) -> bool {
    if !node.now {
        return true;
    }
    let Kind::Op(op, args) = &node.kind else {
        return false;
    };
    match part(*op) {
        Part::Logic => args.iter().all(is_known),
        Part::Comparison => args.iter().all(is_linear),
        Part::Linear | Part::Other => false,
    }
}

/// What an operation is in a condition known: each is said, so that a new
/// one is not taken for known.
enum Part {
    /// It joins conditions.
    Logic,
    /// It compares two values, which orders them.
    Comparison,
    /// It adds and subtracts moments and durations.
    Linear,
    /// Any other.
    Other,
}

fn part(op: Op) -> Part {
    match op {
        Op::And | Op::Or | Op::Not => Part::Logic,
        Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => Part::Comparison,
        Op::Add | Op::Sub | Op::Neg => Part::Linear,
        Op::Mul
        | Op::Div
        | Op::Mod
        | Op::In
        | Op::Cond
        | Op::Size
        | Op::StartsWith
        | Op::EndsWith
        | Op::Contains
        | Op::Convert => Part::Other,
    }
}

/// Whether the node is a moment or a duration that moves with `now` as a
/// line does, or stands.
fn is_linear(node: &Node) -> bool {
    match &node.kind {
        Kind::Now => true,
        Kind::Fact(_) => node.ty == Ty::Timestamp,
        Kind::Const(value) => {
            matches!(value, cel::Value::Timestamp(_) | cel::Value::Duration(_))
        }
        Kind::List(_) => false,
        Kind::Op(op, args) => matches!(part(*op), Part::Linear) && args.iter().all(is_linear),
    }
}

/// Until when the condition has, of the row whose facts are `values`, the
/// value it has at `now`, each fact standing until `facts` says: the
/// moment, in microseconds from the Unix epoch, of the first change there
/// may be, [`NEVER`] for none.
pub(crate) fn until(conjunct: &Conjunct, values: &[Value], facts: &[i64], now: i64) -> i64 {
    reads(&conjunct.node)
        .into_iter()
        .map(|i| facts[i])
        .fold(moves(&conjunct.node, values, now), i64::min)
}

/// The same, the facts standing for ever: the least over the comparisons.
fn moves(node: &Node, values: &[Value], now: i64) -> i64 {
    if !node.now {
        return NEVER;
    }
    // What is not known may change at once.
    let at_once = now.saturating_add(1);
    let Kind::Op(op, args) = &node.kind else {
        return at_once;
    };
    match part(*op) {
        Part::Logic => args
            .iter()
            .map(|n| moves(n, values, now))
            .fold(NEVER, i64::min),
        Part::Comparison if args.len() == 2 && args.iter().all(is_linear) => {
            let mut first = NEVER;
            let left = line(&args[0], values, now, &mut first);
            let right = line(&args[1], values, now, &mut first);
            match (left, right) {
                (Some(left), Some(right)) => first.min(left.less(right).turns(now)),
                // A null has an error, or is no moment: for ever.
                _ => first,
            }
        }
        Part::Comparison | Part::Linear | Part::Other => at_once,
    }
}

/// A moment, in nanoseconds from the Unix epoch, or a duration, in
/// nanoseconds, at the moment `t` in microseconds: `slope * 1000 * t +
/// base`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Line {
    slope: i128,
    base: i128,
}

const NANOS: i128 = 1_000_000_000;

/// The moments CEL holds, in nanoseconds: an addition past them, years 1 to
/// 9999, is an error.
const LEAST: i128 = -62_135_596_800 * NANOS;
const MOST: i128 = 253_402_300_800 * NANOS - 1;

impl Line {
    fn constant(base: i128) -> Self {
        Line { slope: 0, base }
    }

    fn less(self, other: Line) -> Line {
        Line {
            slope: self.slope - other.slope,
            base: self.base - other.base,
        }
    }

    /// The first moment after `now` at which its sign may not be the one it
    /// has at `now`, with two microseconds to spare each side.
    fn turns(self, now: i64) -> i64 {
        let (slope, base) = match self.slope {
            0 => return NEVER,
            s if s > 0 => (s, self.base),
            s => (-s, -self.base),
        };
        let root = (-base).div_euclid(slope * 1000);
        if i128::from(now) < root - 2 {
            // One past any moment there is never comes.
            i64::try_from(root - 2).unwrap_or(NEVER)
        } else if i128::from(now) <= root + 2 {
            now.saturating_add(1)
        } else {
            NEVER
        }
    }
}

/// The line of a linear node; none when it reads a null, and so has no
/// value. `first` is brought to the first moment after `now` a sum of its
/// own may pass the moments CEL holds, or come back among them.
fn line(node: &Node, values: &[Value], now: i64, first: &mut i64) -> Option<Line> {
    match &node.kind {
        Kind::Now => Some(Line { slope: 1, base: 0 }),
        Kind::Fact(i) => match &values[*i] {
            Value::Timestamp(t) => Some(Line::constant(
                i128::from(clamped(*t).timestamp_micros()) * 1000,
            )),
            _ => None,
        },
        Kind::Const(cel::Value::Timestamp(t)) => Some(Line::constant(
            i128::from(t.timestamp()) * NANOS + i128::from(t.timestamp_subsec_nanos()),
        )),
        Kind::Const(cel::Value::Duration(d)) => Some(Line::constant(
            i128::from(d.num_seconds()) * NANOS + i128::from(d.subsec_nanos()),
        )),
        Kind::Const(_) | Kind::List(_) => None,
        Kind::Op(op, args) => {
            let lines: Vec<Line> = args
                .iter()
                .map(|n| line(n, values, now, first))
                .collect::<Option<_>>()?;
            let sum = match (op, lines.as_slice()) {
                (Op::Neg, [a]) => Line::constant(0).less(*a),
                (Op::Sub, [a, b]) => a.less(*b),
                (Op::Add, [a, b]) => a.less(Line::constant(0).less(*b)),
                _ => return None,
            };
            if node.ty == Ty::Timestamp {
                for end in [LEAST, MOST] {
                    *first = (*first).min(sum.less(Line::constant(end)).turns(now));
                }
            }
            Some(sum)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::tests::sample;
    use crate::expr::{check, Scope};
    use crate::value::from_micros;
    use crate::Facts;

    /// 2026-12-02T12:00:00Z.
    const NOW: i64 = 1_796_212_800_000_000;
    const HOUR: i64 = 3_600_000_000;

    /// The one conjunct of a condition over an order, whose facts it reads
    /// in the order they are written.
    fn conjunct(source: &str) -> Conjunct {
        let facts = Facts::new(sample());
        let root = facts.catalog().subject("orders").unwrap();
        let mut checked = check(&facts, root, Scope::Condition, source).unwrap();
        assert_eq!(checked.conjuncts.len(), 1, "{source}");
        checked.conjuncts.remove(0)
    }

    fn at(micros: i64) -> Value {
        Value::Timestamp(from_micros(micros))
    }

    #[test]
    fn a_condition_linear_in_the_moment_is_known_and_no_other() {
        for source in [
            "status == 'paid'",
            "int(total) % 2 == 0 || total in [1.0]",
            "placed_at < now - duration('24h')",
            "now - placed_at >= duration('24h')",
            "-(placed_at - now) != duration('1h')",
            "duration('1h') + now == placed_at",
            "!(placed_at > now) || status == 'open'",
            "timestamp('2030-01-01T00:00:00Z') <= now",
        ] {
            assert!(known(&conjunct(source)), "{source}");
        }
        for source in [
            "int(now) > 3",
            "string(now) == 'x'",
            "now in [placed_at]",
            "placed_at in [now]",
            "now == null",
            "(now > placed_at ? total : 1.0) > 2.0",
            "(now > placed_at) == customer.vip",
            "int(now) % 2 == 0 || status == 'paid'",
            "!(size(string(now)) > 3)",
            "timestamp(string(customer.birthday)) > now",
        ] {
            assert!(!known(&conjunct(source)), "{source}");
        }
    }

    #[test]
    fn a_comparison_turns_where_its_sides_meet_and_never_again() {
        let late = conjunct("placed_at < now - duration('24h')");
        let until = |placed: Value| until(&late, &[placed], &[NEVER], NOW);
        // Two microseconds early.
        assert_eq!(until(at(NOW - 23 * HOUR)), NOW + HOUR - 2);
        // Where it turns, at each moment.
        assert_eq!(until(at(NOW - 24 * HOUR)), NOW + 1);
        // Late already, or no moment, for as long as CEL holds the other
        // side: the year 9999.
        for placed in [at(NOW - 25 * HOUR), Value::Null] {
            assert!(until(placed) > NOW + 7_000 * 365 * 24 * HOUR);
        }
        // The same from the other side.
        let same = conjunct("duration('24h') < now - placed_at");
        assert_eq!(
            super::until(&same, &[at(NOW - 23 * HOUR)], &[NEVER], NOW),
            NOW + HOUR - 2
        );
    }

    #[test]
    fn a_fact_that_turns_first_says_when() {
        let either = conjunct("customer.birthday > now || placed_at > now");
        let values = [at(NOW + 2 * HOUR), at(NOW + 3 * HOUR)];
        assert_eq!(
            until(&either, &values, &[NEVER, NEVER], NOW),
            NOW + 2 * HOUR - 2
        );
        assert_eq!(until(&either, &values, &[NEVER, NOW + 7], NOW), NOW + 7);
        let still = conjunct("status == 'paid'");
        assert_eq!(until(&still, &[Value::Null], &[NEVER], NOW), NEVER);
    }

    #[test]
    fn a_moment_that_cancels_out_moves_nothing() {
        let none = conjunct("now - now < placed_at - placed_at");
        assert_eq!(until(&none, &[at(NOW)], &[NEVER], NOW), NEVER);
        let twice = conjunct("(now - placed_at) + (now - placed_at) > duration('2h')");
        assert!(known(&twice));
        assert_eq!(until(&twice, &[at(NOW)], &[NEVER], NOW), NOW + HOUR - 2);
    }

    #[test]
    fn a_sum_past_the_moments_cel_holds_turns_when_it_comes_back() {
        // Year 1 is less than that behind: an error until ten hours from now.
        let far = conjunct("placed_at > now - duration('17758846h')");
        let until = until(&far, &[at(NOW)], &[NEVER], NOW);
        assert_eq!(until, NOW + 10 * HOUR - 2);
    }

    #[test]
    fn the_verdict_stands_until_the_moment_said_and_turns_by_it() {
        let conditions = [
            "placed_at < now - duration('24h')",
            "placed_at <= now - duration('24h')",
            "now - placed_at == duration('90m')",
            "placed_at != now + duration('1us')",
            "placed_at > now || placed_at < now - duration('1h')",
            "!(placed_at > now + duration('300ns')) || placed_at == now - duration('1h')",
            "(now - placed_at) + (now - placed_at) >= duration('3h1us')",
        ];
        for source in conditions {
            let conjunct = conjunct(source);
            let holds = |placed: i64, now: i64| {
                let mut context = cel::Context::default();
                let moment = |m| at(m).to_cel();
                context.add_variable_from_value("now", moment(now));
                context.add_variable_from_value("placed_at", moment(placed));
                crate::expr::evaluate(&conjunct.expr, &context).unwrap() == cel::Value::Bool(true)
            };
            for off in [-30, -24, -5, -2, -1, 0, 1, 2] {
                for fine in [-3, -1, 0, 1, 3] {
                    let placed = NOW + off * HOUR + fine;
                    let (mut now, mut steps) = (NOW, 0);
                    // Every turn from `NOW` on, one date after another.
                    while now < NOW + 40 * HOUR {
                        let next = until(&conjunct, &[at(placed)], &[NEVER], now);
                        assert!(next > now);
                        let verdict = holds(placed, now);
                        let end = next.min(NOW + 40 * HOUR);
                        for moment in [now + 1, now + (end - now) / 2, end - 1] {
                            if moment < end {
                                assert_eq!(holds(placed, moment), verdict, "{source} {moment}");
                            }
                        }
                        now = next;
                        steps += 1;
                        assert!(steps < 50, "{source}");
                    }
                }
            }
        }
    }
}
