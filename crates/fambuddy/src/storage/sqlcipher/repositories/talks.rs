use super::credentials::*;
use crate::domain::Error;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;
pub(crate) fn current_talk(
    db: &Connection,
    device: Uuid,
) -> Result<Option<crate::application::models::ActiveTalk>, Error> {
    let row: Option<(String, String, bool)> = db
        .query_row(
            "SELECT id,owner,video FROM talks WHERE device=?1 AND expires>?2",
            params![device.to_string(), time()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    row.map(|(id, owner, video)| {
        Ok(crate::application::models::ActiveTalk {
            session: uuid(id)?,
            owner,
            video,
        })
    })
    .transpose()
}

use super::talks;
use super::transaction::SqlCipherTransaction;
use crate::application::{models::TalkLease, repository::TalkRepository};

impl TalkRepository for SqlCipherTransaction<'_> {
    fn current_talk(
        &self,
        device: Uuid,
    ) -> Result<Option<crate::application::models::ActiveTalk>, Error> {
        talks::current_talk(&self.0, device)
    }
    fn insert_talk(&self, lease: &TalkLease, expires: i64) -> Result<(), Error> {
        self.0
            .execute(
                "INSERT INTO talks(device,id,owner,expires,video) VALUES(?1,?2,?3,?4,?5)",
                params![
                    lease.device.to_string(),
                    lease.session.to_string(),
                    lease.owner.to_string(),
                    expires,
                    lease.video
                ],
            )
            .map_err(|_| Error::Invalid)?;
        Ok(())
    }
    fn extend_talk(&self, lease: &TalkLease, expires: i64, now: i64) -> Result<(), Error> {
        let count = self.0.execute(
            "UPDATE talks SET expires=?4 WHERE device=?1 AND id=?2 AND owner=?3 AND expires>?5",
            params![
                lease.device.to_string(),
                lease.session.to_string(),
                lease.owner.to_string(),
                expires,
                now
            ],
        )?;
        if count != 1 {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
    fn stop_talk(&self, lease: &TalkLease) -> Result<(), Error> {
        let count = self.0.execute(
            "DELETE FROM talks WHERE device=?1 AND id=?2 AND owner=?3",
            params![
                lease.device.to_string(),
                lease.session.to_string(),
                lease.owner.to_string()
            ],
        )?;
        if count != 1 {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
}
