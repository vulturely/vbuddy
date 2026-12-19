use super::credentials::*;
use crate::{
    application::models::{Parent, PhoneSummary},
    domain::Error,
};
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
            expires: None,
        });
    }
    let (id, family, expires): (String, String, i64) = db
        .query_row(
            "SELECT id,family,expires FROM phones WHERE token_hash=?1 AND revoked=0 AND expires>?2",
            params![hash(token, "vps_")?, time()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or(Error::Forbidden)?;
    Ok(Parent {
        id: uuid(id)?,
        family: uuid(family)?,
        device: None,
        expires: Some(expires),
    })
}

/// Only a live session moves: a revoked or already lapsed one must stay put, so
/// that a token cannot be renewed back into validity.
pub(crate) fn renew_parent(db: &Connection, parent: Uuid, expires: i64) -> Result<(), Error> {
    let now = time();
    db.execute(
        "UPDATE phones SET expires=?2,seen=?4 WHERE id=?1 AND revoked=0 AND expires>?3",
        params![parent.to_string(), expires, now, now],
    )?;
    Ok(())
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
    fn renew_parent(&self, parent: Uuid, expires: i64) -> Result<(), Error> {
        identity::renew_parent(&self.0, parent, expires)
    }
    fn logout(&self, parent: Uuid) -> Result<(), Error> {
        logout(&self.0, parent)
    }

    fn parent_alive(&self, actor: &str, family: Uuid) -> Result<bool, Error> {
        identity::parent_alive(&self.0, actor, family)
    }
    fn phones(&self, family: Uuid) -> Result<Vec<PhoneSummary>, Error> {
        identity::phones(&self.0, Some(family))
    }
    fn revoke_phone(&self, family: Uuid, phone: Uuid) -> Result<(), Error> {
        identity::revoke_phone(&self.0, Some(family), phone)
    }
}

/// The family's live phone sessions, most recently used first.
///
/// An endpoint grant keeps an inert `phones` row for foreign key integrity, never a
/// session a parent can use or lose, so those rows are left out; `family` is `None` for
/// the hub's own command line, which administers the device rather than a family.
pub(crate) fn phones(db: &Connection, family: Option<Uuid>) -> Result<Vec<PhoneSummary>, Error> {
    let mut statement = db.prepare(
        "SELECT id,paired,seen,expires FROM phones
         WHERE revoked=0 AND expires>?1 AND (?2 IS NULL OR family=?2)
         AND NOT EXISTS(SELECT 1 FROM endpoint_grants g WHERE g.id=phones.id)
         ORDER BY seen DESC,paired DESC,id",
    )?;
    let rows = statement
        .query_map(params![time(), family.map(|id| id.to_string())], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(id, paired, seen, expires)| {
            Ok(PhoneSummary {
                id: uuid(id)?,
                paired: (paired > 0).then_some(paired),
                seen: (seen > 0).then_some(seen),
                expires,
            })
        })
        .collect()
}

/// Ends one phone's session and takes away what it held: its talk and its relay
/// channels, as a logout does.
///
/// Refuses anything that is not a live session of this family, so that a guessed
/// identifier cannot reach another household, and an endpoint grant's inert row cannot be
/// revoked here, where a parent would be given no sign that away-from-home access had
/// gone with it.
pub(crate) fn revoke_phone(
    db: &Connection,
    family: Option<Uuid>,
    phone: Uuid,
) -> Result<(), Error> {
    let phone = phone.to_string();
    let revoked = db.execute(
        "UPDATE phones SET revoked=1
         WHERE id=?1 AND revoked=0 AND expires>?2 AND (?3 IS NULL OR family=?3)
         AND NOT EXISTS(SELECT 1 FROM endpoint_grants g WHERE g.id=?1)",
        params![phone, time(), family.map(|id| id.to_string())],
    )?;
    if revoked == 0 {
        return Err(Error::Invalid);
    }
    db.execute("DELETE FROM talks WHERE owner=?1", params![phone])?;
    db.execute(
        "DELETE FROM remote_channels WHERE parent=?1",
        params![phone],
    )?;
    Ok(())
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
    // A signed-out parent device leaves no conversation behind.
    db.execute(
        "DELETE FROM conversation_exchanges WHERE speaker=?1",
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
