use crate::store::{map_err, SqliteStore};
use notra_core::Result;
use rusqlite::{params, OptionalExtension};

pub struct WebhookDelivery {
    pub id: i64,
    pub webhook_id: String,
    pub url: String,
    pub event_id: String,
    pub payload: String,
    pub attempts: u32,
}

pub struct DueReminder {
    pub id: String,
    pub title: String,
    pub due_at: i64,
    pub repeat_minutes: Option<u32>,
    generation: String,
}

impl SqliteStore {
    pub fn claim_webhook(&self, now: i64) -> Result<Option<WebhookDelivery>> {
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(map_err)?;
        let delivery=transaction.query_row(
            "SELECT d.id,d.webhook_id,w.url,d.event_id,d.payload_json,d.attempts
             FROM webhook_deliveries d JOIN webhooks w ON w.id=d.webhook_id
             WHERE w.enabled=1 AND d.delivered_at IS NULL AND d.next_attempt_at<=?1 ORDER BY d.id LIMIT 1",
            [now],|r|Ok(WebhookDelivery{id:r.get(0)?,webhook_id:r.get(1)?,url:r.get(2)?,event_id:r.get(3)?,payload:r.get(4)?,attempts:r.get(5)?})
        ).optional().map_err(map_err)?;
        if let Some(delivery) = &delivery {
            transaction
                .execute(
                    "UPDATE webhook_deliveries SET next_attempt_at=?2 WHERE id=?1",
                    params![delivery.id, now + 120],
                )
                .map_err(map_err)?;
        }
        transaction.commit().map_err(map_err)?;
        Ok(delivery)
    }

    pub fn finish_webhook(
        &self,
        delivery: &WebhookDelivery,
        now: i64,
        failure: Option<&str>,
    ) -> Result<()> {
        let wait = 5_i64
            .saturating_mul(2_i64.saturating_pow(delivery.attempts.min(12)))
            .min(3600);
        self.lock()?
            .execute(
                "UPDATE webhook_deliveries SET attempts=attempts+1,next_attempt_at=?2,
            delivered_at=?3,last_error=?4 WHERE id=?1 AND event_id=?5 AND webhook_id=?6",
                params![
                    delivery.id,
                    now + wait,
                    if failure.is_none() { Some(now) } else { None },
                    failure,
                    delivery.event_id,
                    delivery.webhook_id
                ],
            )
            .map_err(map_err)?;
        Ok(())
    }

    pub fn claim_reminder(&self, now: i64) -> Result<Option<DueReminder>> {
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(map_err)?;
        let reminder = transaction
            .query_row(
                "SELECT id,title,due_at,repeat_minutes,generation FROM reminders
            WHERE delivered_at IS NULL AND due_at<=?1 AND lease_until<=?1 ORDER BY due_at LIMIT 1",
                [now],
                |r| {
                    Ok(DueReminder {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        due_at: r.get(2)?,
                        repeat_minutes: r.get(3)?,
                        generation: r.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(map_err)?;
        if let Some(reminder) = &reminder {
            transaction
                .execute(
                    "UPDATE reminders SET lease_until=?2 WHERE id=?1",
                    params![reminder.id, now + 120],
                )
                .map_err(map_err)?;
        }
        transaction.commit().map_err(map_err)?;
        Ok(reminder)
    }

    pub fn finish_reminder(
        &self,
        reminder: &DueReminder,
        now: i64,
        failure: Option<&str>,
    ) -> Result<()> {
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(map_err)?;
        if let Some(failure) = failure {
            transaction.execute("UPDATE reminders SET last_error=?2,lease_until=?3 WHERE id=?1 AND due_at=?4 AND generation=?5",
                params![reminder.id,failure,now+60,reminder.due_at,reminder.generation]).map_err(map_err)?;
        } else {
            let exists:bool=transaction.query_row("SELECT EXISTS(SELECT 1 FROM reminders WHERE id=?1 AND due_at=?2 AND generation=?3)",
                params![reminder.id,reminder.due_at,reminder.generation],|r|r.get(0)).map_err(map_err)?;
            if exists {
                transaction.execute("INSERT INTO reminder_log(reminder_id,due_at,sent_at,missed) VALUES (?1,?2,?3,?4)",
                    params![reminder.id,reminder.due_at,now,now-reminder.due_at>60]).map_err(map_err)?;
                if let Some(minutes) = reminder.repeat_minutes {
                    let interval = i64::from(minutes) * 60;
                    let next =
                        reminder.due_at + ((now - reminder.due_at) / interval + 1) * interval;
                    transaction.execute("UPDATE reminders SET due_at=?2,lease_until=0,last_error=NULL WHERE id=?1",
                        params![reminder.id,next]).map_err(map_err)?;
                } else {
                    transaction.execute("UPDATE reminders SET delivered_at=?2,lease_until=0,last_error=NULL WHERE id=?1",
                        params![reminder.id,now]).map_err(map_err)?;
                }
            }
        }
        transaction.commit().map_err(map_err)?;
        Ok(())
    }
}
