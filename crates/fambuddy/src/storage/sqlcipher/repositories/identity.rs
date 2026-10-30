use super::credentials::*;
use crate::{application::models::Parent, domain::Error};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;
pub(crate) fn parent(db: &Connection, token: &str) -> Result<Parent, Error> {
    if token.starts_with("vrp_") {
        let (id,family,device):(String,String,String)=db.query_row(
            "SELECT p.id,d.family,p.device FROM endpoint_grants p JOIN devices d ON d.id=p.device WHERE p.token_hash=?1 AND p.revoked=0 AND d.revoked=0",
            params![hash(token,"vrp_")?],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
        ).optional()?.ok_or(Error::Forbidden)?;
        return Ok(Parent {
            id: uuid(id)?,
            family: uuid(family)?,
            device: Some(uuid(device)?),
        });
    }
    let (id, family): (String, String) = db
        .query_row(
            "SELECT id,family FROM phones WHERE token_hash=?1 AND revoked=0 AND expires>?2",
            params![hash(token, "vps_")?, time()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(Error::Forbidden)?;
    Ok(Parent {
        id: uuid(id)?,
        family: uuid(family)?,
        device: None,
    })
}
pub(crate) fn parent_alive(db: &Connection, id: &str, family: Uuid) -> Result<bool, Error> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM phones
         WHERE id=?1 AND family=?2 AND revoked=0 AND expires>?3
         UNION ALL SELECT p.id FROM endpoint_grants p JOIN devices d ON d.id=p.device WHERE p.id=?1 AND d.family=?2 AND p.revoked=0 AND d.revoked=0)",
        params![id, family.to_string(), time()],
        |row| row.get(0),
    )?)
}

use super::identity;
use super::transaction::SqlCipherTransaction;
use crate::application::repository::IdentityRepository;

impl IdentityRepository for SqlCipherTransaction<'_> {
    fn parent(&self, token: &str) -> Result<Parent, Error> {
        identity::parent(&self.0, token)
    }
    fn logout(&self, parent: Uuid) -> Result<(), Error> {
        logout(&self.0, parent)
    }

    fn parent_alive(&self, actor: &str, family: Uuid) -> Result<bool, Error> {
        identity::parent_alive(&self.0, actor, family)
    }
}

pub(crate) fn logout(db: &Connection, parent: Uuid) -> Result<(), Error> {
    db.execute(
        "UPDATE phones SET revoked=1 WHERE id=?1",
        params![parent.to_string()],
    )?;
    db.execute(
        "UPDATE endpoint_grants SET revoked=1 WHERE id=?1",
        params![parent.to_string()],
    )?;
    db.execute(
        "DELETE FROM talks WHERE owner=?1",
        params![parent.to_string()],
    )?;
    db.execute(
        "DELETE FROM remote_channels WHERE parent=?1",
        params![parent.to_string()],
    )?;
    Ok(())
}
