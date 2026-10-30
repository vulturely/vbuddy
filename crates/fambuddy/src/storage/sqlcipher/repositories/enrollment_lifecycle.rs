//! Interrupted setup must not retain durable authority or consume endpoint capacity.
use super::credentials::time;
use crate::domain::Error;
use rusqlite::{params, Transaction};
use uuid::Uuid;

pub(super) fn prune(tx: &Transaction<'_>) -> Result<(), Error> {
    let now = time();
    // Consumed invitations may already be confirmed remotely. Retain them until
    // the authenticated channel-status RPC resolves ambiguous completion.
    tx.execute(
        "DELETE FROM setup_invitations WHERE expires<=?1 AND request_hash IS NULL",
        params![now],
    )?;
    Ok(())
}

pub(super) fn associate(
    tx: &Transaction<'_>,
    invite: Uuid,
    parent: Uuid,
    channel: Uuid,
) -> Result<(), Error> {
    tx.execute(
        "INSERT INTO pending_enrollments(invite,parent,channel) VALUES(?1,?2,?3)",
        params![invite.to_string(), parent.to_string(), channel.to_string()],
    )?;
    Ok(())
}

pub(super) fn remove_pending(tx: &Transaction<'_>, invite: Uuid) -> Result<bool, Error> {
    Ok(tx.execute("DELETE FROM pending_enrollments WHERE invite=?1 AND EXISTS(SELECT 1 FROM setup_invitations i JOIN devices d ON d.id=i.device WHERE i.id=?1 AND d.revoked=0)",params![invite.to_string()])?==1)
}
pub(super) fn remove_invitation(tx: &Transaction<'_>, invite: Uuid) -> Result<(), Error> {
    tx.execute(
        "DELETE FROM setup_invitations WHERE id=?1",
        params![invite.to_string()],
    )?;
    Ok(())
}

pub(super) fn endpoint(tx: &Transaction<'_>, channel: Uuid) -> Result<bool, Error> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM remote_channels r JOIN endpoint_grants g ON g.id=r.parent WHERE r.id=?1)",
        params![channel.to_string()], |row|row.get(0),
    )?)
}

pub(super) fn setup_parent(tx: &Transaction<'_>, channel: Uuid) -> Result<Uuid, Error> {
    let parent: String = tx.query_row(
        "SELECT parent FROM remote_channels WHERE id=?1",
        params![channel.to_string()],
        |r| r.get(0),
    )?;
    Uuid::parse_str(&parent).map_err(|_| Error::Storage)
}
pub(super) fn remove_channel_invitations(tx: &Transaction<'_>, channel: Uuid) -> Result<(), Error> {
    tx.execute("DELETE FROM setup_invitations WHERE id IN (SELECT invite FROM pending_enrollments WHERE channel=?1)",params![channel.to_string()])?;
    Ok(())
}
