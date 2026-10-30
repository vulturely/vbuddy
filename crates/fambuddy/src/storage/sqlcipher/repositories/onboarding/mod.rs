//! Bootstrap secrets and durable, device-scoped parent authority live only in SQLCipher.
use super::{
    credentials::{hash, time, uuid},
    devices,
    transaction::SqlCipherTransaction,
};
use crate::{
    application::onboarding_store::{EndpointGrant, Invitation, OnboardingRepository},
    domain::Error,
};
use rusqlite::{params, OptionalExtension};
use uuid::Uuid;

struct StoredInvitation {
    id: String,
    device: String,
    code: String,
    request_hash: Option<String>,
    response: Option<Vec<u8>>,
}

fn invitation_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredInvitation> {
    Ok(StoredInvitation {
        id: row.get(0)?,
        device: row.get(1)?,
        code: row.get(2)?,
        request_hash: row.get(3)?,
        response: row.get(4)?,
    })
}

fn invitation(value: StoredInvitation) -> Result<Invitation, Error> {
    Ok(Invitation {
        id: uuid(value.id)?,
        device: uuid(value.device)?,
        code: value.code,
        request_hash: value.request_hash,
        response: value.response,
    })
}

impl OnboardingRepository for SqlCipherTransaction<'_> {
    fn endpoint_channel(&self, channel: Uuid) -> Result<bool, Error> {
        super::enrollment_lifecycle::endpoint(&self.0, channel)
    }
    fn setup_parent(&self, channel: Uuid) -> Result<Uuid, Error> {
        super::enrollment_lifecycle::setup_parent(&self.0, channel)
    }
    fn remove_channel_invitations(&self, channel: Uuid) -> Result<(), Error> {
        super::enrollment_lifecycle::remove_channel_invitations(&self.0, channel)
    }
    fn prune_setups(&self) -> Result<(), Error> {
        super::enrollment_lifecycle::prune(&self.0)
    }
    fn associate_setup(&self, invite: Uuid, parent: Uuid, channel: Uuid) -> Result<(), Error> {
        super::enrollment_lifecycle::associate(&self.0, invite, parent, channel)
    }
    fn remove_pending_setup(&self, invite: Uuid) -> Result<bool, Error> {
        super::enrollment_lifecycle::remove_pending(&self.0, invite)
    }
    fn remove_invitation(&self, invite: Uuid) -> Result<(), Error> {
        super::enrollment_lifecycle::remove_invitation(&self.0, invite)
    }
    fn invitations(&self) -> Result<Vec<Invitation>, Error> {
        let mut statement = self.0.prepare(
            "SELECT i.id,i.device,i.code,i.request_hash,i.response FROM setup_invitations i
             JOIN devices d ON d.id=i.device WHERE i.expires>?1 AND d.revoked=0 ORDER BY i.id",
        )?;
        let rows = statement.query_map(params![time()], invitation_row)?;
        rows.map(|row| invitation(row?)).collect()
    }

    fn invitation(&self, id: Uuid) -> Result<Invitation, Error> {
        let row = self
            .0
            .query_row(
                "SELECT i.id,i.device,i.code,i.request_hash,i.response FROM setup_invitations i
             JOIN devices d ON d.id=i.device WHERE i.id=?1 AND i.expires>?2 AND d.revoked=0",
                params![id.to_string(), time()],
                invitation_row,
            )
            .optional()?
            .ok_or(Error::Forbidden)?;
        invitation(row)
    }

    fn store_invitation_response(
        &self,
        id: Uuid,
        request_hash: &str,
        response: &[u8],
    ) -> Result<bool, Error> {
        let updated = self.0.execute(
            "UPDATE setup_invitations SET request_hash=?2,response=?3
             WHERE id=?1 AND expires>?4 AND request_hash IS NULL AND response IS NULL
             AND EXISTS(SELECT 1 FROM devices d WHERE d.id=setup_invitations.device AND d.revoked=0)",
            params![id.to_string(), request_hash, response, time()],
        )?;
        Ok(updated == 1)
    }
    fn endpoint_count(&self, device: Uuid) -> Result<i64, Error> {
        Ok(self.0.query_row(
            "SELECT count(*) FROM endpoint_grants WHERE device=?1 AND revoked=0",
            params![device.to_string()],
            |r| r.get(0),
        )?)
    }
    fn store_endpoint_grant(&self, grant: &EndpointGrant) -> Result<(), Error> {
        let device = devices::device(&self.0, grant.device)?;
        let token_hash = hash(&grant.token, "vrp_")?;
        // Existing turn/talk/channel foreign keys reference phones. This inert row
        // preserves those references without granting local-phone authentication.
        self.0.execute(
            "INSERT INTO phones(id,family,token_hash,expires,revoked) VALUES(?1,?2,?3,0,1)",
            params![
                grant.parent.to_string(),
                device.family.to_string(),
                format!("endpoint-ref:{}", grant.parent)
            ],
        )?;
        self.0.execute(
            "INSERT INTO endpoint_grants(id,device,token_hash) VALUES(?1,?2,?3)",
            params![
                grant.parent.to_string(),
                grant.device.to_string(),
                token_hash
            ],
        )?;
        Ok(())
    }
}

#[cfg(all(test, feature = "remote-relay"))]
mod tests;
