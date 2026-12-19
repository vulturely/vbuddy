use super::credentials::*;
use crate::application::models::Device;
use crate::domain::{AiConfig, Error};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;
pub(crate) fn provider(
    db: &Connection,
    device: &Device,
    revision: Option<Uuid>,
) -> Result<(Uuid, AiConfig, String), Error> {
    let (id, json, destination): (String, String, String) = db
        .query_row(
            "SELECT id,config,destination FROM device_providers
             WHERE device=?1 AND (?3 IS NULL OR id=?3)
             UNION ALL
             SELECT id,config,destination FROM providers
             WHERE family=?2 AND (?3 IS NULL OR id=?3)
             AND NOT EXISTS(SELECT 1 FROM device_providers WHERE device=?1)",
            params![
                device.id.to_string(),
                device.family.to_string(),
                revision.map(|v| v.to_string())
            ],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or(Error::Provider)?;
    Ok((
        uuid(id)?,
        serde_json::from_str(&json).map_err(|_| Error::Storage)?,
        destination,
    ))
}

use super::providers;
use super::transaction::SqlCipherTransaction;
use crate::application::{models::ProviderConfig, repository::ProviderRepository};

impl ProviderRepository for SqlCipherTransaction<'_> {
    fn provider(&self, device: &Device, revision: Option<Uuid>) -> Result<ProviderConfig, Error> {
        let (revision, config, destination) = providers::provider(&self.0, device, revision)?;
        Ok(ProviderConfig {
            revision,
            config,
            destination,
        })
    }
    fn device_provider(&self, device: Uuid) -> Result<Option<AiConfig>, Error> {
        let value: Option<String> = self
            .0
            .query_row(
                "SELECT config FROM device_providers WHERE device=?1",
                params![device.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        value
            .map(|s| serde_json::from_str(&s).map_err(|_| Error::Storage))
            .transpose()
    }
    fn store_provider(&self, device: &Device, provider: &ProviderConfig) -> Result<(), Error> {
        self.0.execute(
            "INSERT INTO device_providers(id,device,config,destination) VALUES(?1,?2,?3,?4)
             ON CONFLICT(device) DO UPDATE SET id=excluded.id,
             config=excluded.config,destination=excluded.destination",
            params![
                provider.revision.to_string(),
                device.id.to_string(),
                serde_json::to_string(&provider.config).map_err(|_| Error::Storage)?,
                provider.destination
            ],
        )?;
        Ok(())
    }
    fn cancel_provider_turns(&self, device: Uuid) -> Result<(), Error> {
        self.0.execute(
            "UPDATE turns SET completed=1,body=NULL,stage='Cancelled'
             WHERE device=?1
             AND stage IN ('QuestionPending','QuestionApproved','AwaitingAnswer','NeedsParent')",
            params![device.to_string()],
        )?;
        // A new provider never receives what was asked of the previous one.
        self.0.execute(
            "DELETE FROM conversation_exchanges WHERE device=?1",
            params![device.to_string()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
