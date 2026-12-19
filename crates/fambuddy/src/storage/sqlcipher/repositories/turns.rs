use super::credentials::*;
use crate::domain::policy::Turn;
use crate::{
    application::models::Device,
    domain::{conversation::Exchange, policy, Error},
};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;
pub(crate) fn load(db: &Connection, device: &Device, id: Uuid) -> Result<policy::Turn, Error> {
    let body: String = db
        .query_row(
            "SELECT body FROM turns WHERE id=?1 AND device=?2 AND expires>?3
         AND completed=0 AND body IS NOT NULL",
            params![id.to_string(), device.id.to_string(), time()],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(Error::Invalid)?;
    let turn: policy::Turn = serde_json::from_str(&body).map_err(|_| Error::Storage)?;
    Ok(turn)
}
pub(crate) fn save(db: &Connection, turn: &policy::Turn, actor: Option<Uuid>) -> Result<(), Error> {
    db.execute(
        "UPDATE turns SET stage=?2,body=?3,actor=coalesce(?4,actor),expires=?5 WHERE id=?1",
        params![
            turn.scope().turn.to_string(),
            format!("{:?}", turn.stage()),
            serde_json::to_string(turn).map_err(|_| Error::Storage)?,
            actor.map(|v| v.to_string()),
            turn.expires_at().timestamp_millis()
        ],
    )?;
    Ok(())
}
pub(crate) fn insert(
    db: &Connection,
    turn: &policy::Turn,
    destination: &str,
    actor: Option<Uuid>,
) -> Result<(), Error> {
    db.execute(
        "INSERT INTO turns(id,device,expires,stage,body,actor,destination)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![
            turn.scope().turn.to_string(),
            turn.scope().device.to_string(),
            turn.expires_at().timestamp_millis(),
            format!("{:?}", turn.stage()),
            serde_json::to_string(turn).map_err(|_| Error::Storage)?,
            actor.map(|value| value.to_string()),
            destination
        ],
    )
    .map_err(|_| Error::Invalid)?;
    Ok(())
}
pub(crate) fn prune(db: &Connection) -> Result<(), Error> {
    db.execute("DELETE FROM remote_channels WHERE parent IN (SELECT p.id FROM phones p WHERE (p.revoked=1 OR p.expires<=?1) AND NOT EXISTS (SELECT 1 FROM endpoint_grants e WHERE e.id=p.id AND e.revoked=0)) OR device IN (SELECT id FROM devices WHERE revoked=1)", params![time()])?;
    db.execute(
        "UPDATE turns SET body=NULL WHERE body IS NOT NULL AND (completed=1 OR expires<=?1)",
        params![time()],
    )?;
    db.execute("DELETE FROM talks WHERE expires<=?1", params![time()])?;
    db.execute(
        "DELETE FROM conversation_exchanges WHERE at<=?1
         OR speaker IN (SELECT id FROM phones WHERE revoked=1 OR expires<=?2)",
        params![
            time() - crate::domain::conversation::WINDOW_MINUTES * 60_000,
            time()
        ],
    )?;
    db.execute(
        "DELETE FROM setup_invitations WHERE expires<=?1",
        params![time()],
    )?;
    db.execute("DELETE FROM pairings WHERE expires<=?1", params![time()])?;
    Ok(())
}
pub(crate) fn entries(db: &Connection, device: &Device) -> Result<Vec<(Uuid, String)>, Error> {
    let mut statement=db.prepare("SELECT id,destination FROM turns WHERE device=?1 AND expires>?2 AND completed=0 AND body IS NOT NULL ORDER BY expires,id LIMIT 8")?;
    let rows = statement.query_map(params![device.id.to_string(), time()], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    rows.map(|row| {
        let (id, destination) = row?;
        Ok((uuid(id)?, destination))
    })
    .collect()
}

use super::transaction::SqlCipherTransaction;
use super::turns;
use crate::application::{
    models::{ExchangeQuery, NewExchange, NewTurn, PlaybackClaim},
    repository::TurnRepository,
};

impl TurnRepository for SqlCipherTransaction<'_> {
    fn load_record(&self, device: &Device, turn: Uuid) -> Result<Turn, Error> {
        turns::load(&self.0, device, turn)
    }
    fn save(&self, turn: &Turn, actor: Option<Uuid>) -> Result<(), Error> {
        turns::save(&self.0, turn, actor)
    }
    fn pending_turn_count(&self, device: Uuid) -> Result<i64, Error> {
        Ok(self.0.query_row(
            "SELECT count(*) FROM turns WHERE device=?1 AND expires>?2 AND completed=0",
            params![device.to_string(), time()],
            |r| r.get(0),
        )?)
    }
    fn store_turn(&self, record: NewTurn<'_>) -> Result<(), Error> {
        turns::insert(&self.0, record.turn, record.destination, record.actor)
    }
    fn cancel(&self, turn: Uuid) -> Result<(), Error> {
        self.0.execute(
            "UPDATE turns SET completed=1,body=NULL WHERE id=?1",
            params![turn.to_string()],
        )?;
        // Stopped before or while it was spoken: it is no part of the conversation.
        self.0.execute(
            "DELETE FROM conversation_exchanges WHERE turn=?1",
            params![turn.to_string()],
        )?;
        Ok(())
    }
    fn turn_entries(&self, device: &Device) -> Result<Vec<(Uuid, String)>, Error> {
        turns::entries(&self.0, device)
    }
    fn approved_playback(&self, device: Uuid) -> Result<Option<PlaybackClaim>, Error> {
        let row: Option<(String, String)> = self
            .0
            .query_row(
                "SELECT id,actor FROM turns
             WHERE device=?1 AND stage='AnswerApproved' AND completed=0 AND expires>?2
             ORDER BY expires,id LIMIT 1",
                params![device.to_string(), time()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        row.map(|(id, actor)| {
            Ok(PlaybackClaim {
                turn: uuid(id)?,
                actor,
            })
        })
        .transpose()
    }
    fn active_playback(&self, device: Uuid) -> Result<Option<PlaybackClaim>, Error> {
        let row: Option<(String, String)> = self
            .0
            .query_row(
                "SELECT id,actor FROM turns
             WHERE device=?1 AND stage='PlaybackClaimed' AND completed=0 AND expires>?2
             ORDER BY expires,id LIMIT 1",
                params![device.to_string(), time()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        row.map(|(id, actor)| {
            Ok(PlaybackClaim {
                turn: uuid(id)?,
                actor,
            })
        })
        .transpose()
    }
    fn playback_actor(&self, device: Uuid, turn: Uuid) -> Result<Option<String>, Error> {
        Ok(self
            .0
            .query_row(
                "SELECT actor FROM turns WHERE id=?1 AND device=?2
             AND stage='PlaybackClaimed' AND completed=0 AND expires>?3",
                params![turn.to_string(), device.to_string(), time()],
                |row| row.get(0),
            )
            .optional()?)
    }
    fn turn_actor(&self, device: Uuid, turn: Uuid) -> Result<Option<String>, Error> {
        Ok(self
            .0
            .query_row(
                "SELECT actor FROM turns WHERE id=?1 AND device=?2 AND completed=0 AND expires>?3",
                params![turn.to_string(), device.to_string(), time()],
                |row| row.get(0),
            )
            .optional()?
            .flatten())
    }
    fn complete(&self, device: Uuid, turn: Uuid) -> Result<(), Error> {
        let count = self.0.execute(
            "UPDATE turns SET completed=1,body=NULL WHERE id=?1 AND device=?2
             AND stage='PlaybackClaimed' AND completed=0",
            params![turn.to_string(), device.to_string()],
        )?;
        if count != 1 {
            return Err(Error::Invalid);
        }
        Ok(())
    }
    fn store_exchange(&self, record: NewExchange<'_>) -> Result<(), Error> {
        self.0.execute(
            "INSERT OR REPLACE INTO conversation_exchanges(turn,device,speaker,at,body,revision,away)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                record.scope.turn.to_string(),
                record.scope.device.to_string(),
                record.scope.speaker.to_string(),
                record.at,
                serde_json::to_string(record.exchange).map_err(|_| Error::Storage)?,
                record.scope.destination_revision.to_string(),
                record.away
            ],
        )?;
        Ok(())
    }
    fn exchanges(&self, query: &ExchangeQuery) -> Result<Vec<Exchange>, Error> {
        let mut statement = self.0.prepare(
            "SELECT body FROM conversation_exchanges
             WHERE device=?1 AND speaker=?2 AND revision=?3 AND (away=1 OR ?4=0) AND at>=?5
             ORDER BY at DESC,turn LIMIT ?6",
        )?;
        let rows = statement.query_map(
            params![
                query.device.to_string(),
                query.speaker.to_string(),
                query.revision.to_string(),
                query.away_only,
                query.since,
                i64::try_from(query.limit).map_err(|_| Error::Invalid)?
            ],
            |row| row.get::<_, String>(0),
        )?;
        rows.map(|row| serde_json::from_str(&row?).map_err(|_| Error::Storage))
            .collect()
    }
}
