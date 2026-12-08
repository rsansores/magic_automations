//! What becomes of the messages the engine's jobs send: each message
//! carries its job's reference, its provider tells how far it got, and the
//! application hands that back to be recorded in the run log.

use super::log::{self, Place};
use super::{Engine, Entry, Error, Job, JobId, RunId};
use magic_channels::{DeliveryStatus, DeliveryUpdate};
use serde::{Deserialize, Serialize};

/// What a job's reference starts with: the rest is its id.
const PREFIX: &str = "automations:job:";

impl JobId {
    /// The reference of the messages the job sends: `automations:job:` and
    /// its id (`automations:job:42`). A message an action sends through
    /// [`Channels`](super::Channels) carries it as its
    /// [`Message::reference`](magic_channels::Message::reference), and a
    /// [`Notifier`](super::Notifier) or an
    /// [`ActionExecutor`](super::ActionExecutor) that sends one of its own
    /// is given it ([`Origin::reference`](super::Origin::reference)): the
    /// provider hands it back in each status it posts of the message, and
    /// [`JobId::from_reference`] reads the job from it. The same however
    /// often the job runs, one job's alone, and at most 35 characters, well
    /// within what any provider keeps (Zoho keeps 100).
    #[must_use]
    pub fn reference(self) -> String {
        format!("{PREFIX}{}", self.0)
    }

    /// The job whose [`JobId::reference`] `reference` is; `None` for any
    /// other text — a reference the application gave a message of its own,
    /// say.
    #[must_use]
    pub fn from_reference(reference: &str) -> Option<JobId> {
        let digits = reference.strip_prefix(PREFIX)?;
        let id: i64 = digits.parse().ok()?;
        // Only the text `reference` writes: no sign, no leading zero.
        (id > 0 && id.to_string() == digits).then_some(JobId(id))
    }
}

/// How far the message a job sent has got, as its provider tells it
/// ([`Engine::record_delivery`]). The statuses are in the order a message
/// goes through them, and a job's never goes back: one recorded is replaced
/// only by one after it — a read that arrives before the delivery keeps
/// the message read. A failure comes after the provider took it and before
/// it reached anyone: a message delivered or read that the provider then
/// says failed stays delivered or read, and one that failed and is then
/// delivered is delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Delivery {
    /// The provider handed it on; it has not reached the recipient yet.
    Sent,
    /// It could not be sent or delivered.
    Failed,
    /// It reached the recipient's device or mail server.
    Delivered,
    /// The recipient opened it.
    Read,
}

impl Delivery {
    const ALL: [Delivery; 4] = [
        Delivery::Sent,
        Delivery::Failed,
        Delivery::Delivered,
        Delivery::Read,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Delivery::Sent => "sent",
            Delivery::Failed => "failed",
            Delivery::Delivered => "delivered",
            Delivery::Read => "read",
        }
    }

    pub(crate) fn of(text: &str) -> Option<Delivery> {
        Delivery::ALL.into_iter().find(|d| d.as_str() == text)
    }

    /// The status a provider's says; `None` for one a later
    /// `magic_channels` adds that this build does not know.
    fn told(status: DeliveryStatus) -> Option<Delivery> {
        match status {
            DeliveryStatus::Sent => Some(Delivery::Sent),
            DeliveryStatus::Failed => Some(Delivery::Failed),
            DeliveryStatus::Delivered => Some(Delivery::Delivered),
            DeliveryStatus::Read => Some(Delivery::Read),
            _ => None,
        }
    }

    /// The statuses it replaces: those before it.
    fn replaces(self) -> Vec<&'static str> {
        Delivery::ALL
            .into_iter()
            .filter(|d| *d < self)
            .map(Delivery::as_str)
            .collect()
    }
}

impl Engine {
    /// The job `job` of `owner`'s rules — its run, rule, version, row and
    /// step, and how far the message it sent has got — read from
    /// [`JobId::from_reference`] of a status's reference, say. `None` when
    /// it is no job of the owner's, or one [`Engine::prune`] deleted.
    ///
    /// # Errors
    ///
    /// [`Error::Database`]; [`Error::Schema`] for a job in a state no build
    /// knows.
    pub async fn job(&self, owner: &str, job: JobId) -> Result<Option<Job>, Error> {
        let row = sqlx::query_as(&format!(
            "SELECT {} FROM magic_automations.jobs j \
             JOIN magic_automations.rules r ON r.id = j.rule_id \
             WHERE j.id = $1 AND r.owner = $2",
            super::jobs::JOB
        ))
        .bind(job.0)
        .bind(owner)
        .fetch_optional(self.pool())
        .await?;
        row.map(super::jobs::job_of).transpose()
    }

    /// Records what `update`, a status a provider posted of a message, says
    /// of the message of `owner`'s job its reference names
    /// ([`JobId::reference`]): the job's [`Job::delivery`] becomes its
    /// status, and the run log says so, an [`Entry::Delivery`] of the job's
    /// run, with the provider's id of the message and why it failed when
    /// it did. Whether it was recorded: not for a reference that is no
    /// job's, or none; a job of another owner's, or one
    /// [`Engine::prune`] deleted; a status this build does not know; nor
    /// for one that is not after the job's ([`Delivery`]) — told again, or
    /// arriving after a later one — so a provider that posts a status twice
    /// or out of order is logged once, in order.
    ///
    /// A reference names one message: statuses of several messages given
    /// one job's reference are taken as one message's, the furthest kept,
    /// so a failure of one is hidden by another's delivery. An email's
    /// bounce after its server took it (`delivered`) is not recorded
    /// either: delivered is after failed.
    ///
    /// An application's webhook reads its provider's statuses
    /// ([`magic_channels::DeliveryWebhook`]) and hands each to this; those
    /// whose reference [`JobId::from_reference`] does not read are of
    /// messages of its own.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn record_delivery(
        &self,
        owner: &str,
        update: &DeliveryUpdate,
    ) -> Result<bool, Error> {
        let Some(job) = update.reference.as_deref().and_then(JobId::from_reference) else {
            return Ok(false);
        };
        let Some(status) = Delivery::told(update.status) else {
            return Ok(false);
        };
        let now = self.now();
        let mut tx = self.pool().begin().await?;
        let recorded: Option<(i64, i32, i64, String, String)> = sqlx::query_as(
            "UPDATE magic_automations.jobs j SET delivery = $3 \
             FROM magic_automations.rules r \
             WHERE j.id = $1 AND r.id = j.rule_id AND r.owner = $2 \
               AND (j.delivery IS NULL OR j.delivery = ANY ($4)) \
             RETURNING j.rule_id, j.version, j.run, j.subject, j.step",
        )
        .bind(job.0)
        .bind(owner)
        .bind(status.as_str())
        .bind(status.replaces())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((rule, version, run, subject, step)) = recorded else {
            return Ok(false);
        };
        let place = Place {
            run: RunId(run),
            rule: super::RuleId(rule),
            version,
            subject: Some(&subject),
        };
        let entry = Entry::Delivery {
            job,
            step,
            status,
            message_id: update.message_id.clone(),
            at: update.at,
            reason: update.reason.clone(),
        };
        log::write(&mut tx, now, place, &entry).await?;
        tx.commit().await?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_reads_back_as_its_job_and_nothing_else_does() {
        assert_eq!(JobId(42).reference(), "automations:job:42");
        assert_eq!(JobId::from_reference("automations:job:42"), Some(JobId(42)));
        let longest = JobId(i64::MAX).reference();
        assert_eq!(longest.chars().count(), 35);
        assert_eq!(JobId::from_reference(&longest), Some(JobId(i64::MAX)));
        for other in [
            "",
            "42",
            "automations:job:",
            "automations:job:+42",
            "automations:job:042",
            "automations:job:-42",
            "automations:job:0",
            "automations:job:42 ",
            "automations:job:4x2",
            "automations:job:99999999999999999999",
            "order-42",
            "AUTOMATIONS:job:42",
        ] {
            assert_eq!(JobId::from_reference(other), None, "{other:?}");
        }
    }

    #[test]
    fn a_status_replaces_only_those_before_it() {
        assert!(Delivery::Sent.replaces().is_empty());
        assert_eq!(Delivery::Failed.replaces(), ["sent"]);
        assert_eq!(Delivery::Delivered.replaces(), ["sent", "failed"]);
        assert_eq!(Delivery::Read.replaces(), ["sent", "failed", "delivered"]);
        for d in Delivery::ALL {
            assert_eq!(Delivery::of(d.as_str()), Some(d));
            assert_eq!(
                serde_json::to_value(d).unwrap(),
                serde_json::Value::String(d.as_str().to_owned())
            );
        }
        assert_eq!(Delivery::of("bounced"), None);
    }

    #[test]
    fn a_providers_status_is_the_engines() {
        assert_eq!(Delivery::told(DeliveryStatus::Sent), Some(Delivery::Sent));
        assert_eq!(
            Delivery::told(DeliveryStatus::Delivered),
            Some(Delivery::Delivered)
        );
        assert_eq!(Delivery::told(DeliveryStatus::Read), Some(Delivery::Read));
        assert_eq!(
            Delivery::told(DeliveryStatus::Failed),
            Some(Delivery::Failed)
        );
    }
}
