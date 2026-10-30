use super::transaction::SqlCipherTransaction;
use crate::application::remote_store::RemoteRepository;
#[cfg(feature = "remote-relay")]
use crate::{application::remote_store::RemoteChannel, domain::Error, relay::Session};
#[cfg(feature = "remote-relay")]
use rusqlite::params;
#[cfg(feature = "remote-relay")]
use uuid::Uuid;

impl RemoteRepository for SqlCipherTransaction<'_> {
    #[cfg(feature = "remote-relay")]
    fn remote_count(&self) -> Result<i64, Error> {
        Ok(self
            .0
            .query_row("SELECT count(*) FROM remote_channels", [], |r| r.get(0))?)
    }
    #[cfg(feature = "remote-relay")]
    fn remote_channels(&self) -> Result<Vec<RemoteChannel>, Error> {
        let mut statement = self.0.prepare(
            "SELECT parent,origin,credential,state FROM remote_channels ORDER BY id LIMIT 8",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        rows.map(|row| {
            let (parent, origin, credential, state) = row?;
            Ok(RemoteChannel {
                parent: Uuid::parse_str(&parent).map_err(|_| Error::Storage)?,
                origin,
                credential,
                session: serde_json::from_str(&state).map_err(|_| Error::Storage)?,
            })
        })
        .collect()
    }
    #[cfg(feature = "remote-relay")]
    fn store_remote(&self, channel: &RemoteChannel) -> Result<(), Error> {
        self.0.execute(
            "INSERT INTO remote_channels(id,parent,origin,credential,state,device) VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                channel.session.binding.channel.to_string(),
                channel.parent.to_string(),
                channel.origin,
                channel.credential,
                serde_json::to_string(&channel.session).map_err(|_| Error::Storage)?,
                channel.session.binding.device.to_string()
            ],
        )?;
        Ok(())
    }
    #[cfg(feature = "remote-relay")]
    fn store_remote_state(&self, channel: Uuid, session: &Session) -> Result<bool, Error> {
        let updated = self.0.execute(
            "UPDATE remote_channels SET state=?2 WHERE id=?1",
            params![
                channel.to_string(),
                serde_json::to_string(session).map_err(|_| Error::Storage)?
            ],
        )?;
        Ok(updated == 1)
    }
    #[cfg(feature = "remote-relay")]
    fn remove_remote(&self, channel: Uuid, parent: Uuid) -> Result<(), Error> {
        let removed = self.0.execute(
            "DELETE FROM remote_channels WHERE id=?1 AND parent=?2",
            params![channel.to_string(), parent.to_string()],
        )?;
        if removed != 1 {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
}
