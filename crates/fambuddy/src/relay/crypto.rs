//! Reuse Vulture's MLS implementation; never implement cryptographic primitives here.
use super::models::*;
use crate::domain::Error;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use uuid::Uuid;
use vulture_chat_crypto::execute_state;

const MAX_CLEAR: usize = 100_000;
const MAX_WIRE: usize = 131_072;
fn text(value: &Value, key: &str) -> Result<String, Error> {
    value[key].as_str().map(str::to_owned).ok_or(Error::Invalid)
}
fn now_seconds(now: i64) -> Result<u64, Error> {
    u64::try_from(now / 1000).map_err(|_| Error::Invalid)
}
pub fn initialize(binding: Binding, peer: Peer, now: i64) -> Result<Enrollment, Error> {
    if binding.channel.is_nil()
        || binding.family.is_nil()
        || binding.device.is_nil()
        || peer.account_id.is_empty()
        || peer.account_id.len() > 256
        || peer.device_id.len() > 128
        || peer.fingerprint.len() != 64
        || peer.key_package.len() > 16_384
    {
        return Err(Error::Invalid);
    }
    let account = format!("fambuddy-device:{}:{}", binding.device, binding.channel);
    if peer.account_id == account {
        return Err(Error::Invalid);
    }
    let identity = execute_state(
        &account,
        json!({"action":"identity"}),
        None,
        now_seconds(now)?,
    )
    .map_err(|_| Error::Invalid)?;
    let own = Peer {
        account_id: account.clone(),
        device_id: text(&identity.output, "deviceId")?,
        fingerprint: text(&identity.output, "fingerprint")?,
        key_package: identity.output["keyPackages"][0]
            .as_str()
            .ok_or(Error::Invalid)?
            .into(),
    };
    let created = execute_state(
        &account,
        json!({
            "action":"create", "roomId": binding.channel, "generation": 1,
            "roster": [&own, &peer],
        }),
        identity.state.as_deref(),
        now_seconds(now)?,
    )
    .map_err(|_| Error::Invalid)?;
    let welcome = created.output["welcomes"]
        .as_array()
        .ok_or(Error::Invalid)?
        .iter()
        .find(|value| value["deviceId"] == peer.device_id)
        .and_then(|value| value["ciphertext"].as_str())
        .ok_or(Error::Invalid)?
        .to_owned();
    Ok(Enrollment {
        session: Session {
            binding,
            own,
            peer,
            engine: created.state.ok_or(Error::Storage)?,
            received: vec![],
        },
        welcome,
    })
}

/// Caller must commit the returned state before forwarding ciphertext.
pub fn send(session: &mut Session, payload: Value, now: i64) -> Result<Vec<u8>, Error> {
    let envelope = Envelope {
        version: 1,
        binding: session.binding.clone(),
        id: Uuid::new_v4(),
        expires_at: now.checked_add(30_000).ok_or(Error::Invalid)?,
        payload,
    };
    let clear = serde_json::to_string(&envelope).map_err(|_| Error::Invalid)?;
    if clear.len() > MAX_CLEAR {
        return Err(Error::Invalid);
    }
    let transition = execute_state(&session.own.account_id, json!({
        "action":"encrypt", "roomId": session.binding.channel, "generation":1, "plaintext": clear,
    }), Some(&session.engine), now_seconds(now)?).map_err(|_| Error::Invalid)?;
    let ciphertext = STANDARD
        .decode(text(&transition.output, "ciphertext")?)
        .map_err(|_| Error::Invalid)?;
    if ciphertext.len() > MAX_WIRE {
        return Err(Error::Invalid);
    }
    session.engine = transition.state.ok_or(Error::Storage)?;
    Ok(ciphertext)
}

/// Persist ratchet and replay state before executing any decrypted command.
pub fn receive(session: &mut Session, ciphertext: &[u8], now: i64) -> Result<Envelope, Error> {
    if ciphertext.is_empty() || ciphertext.len() > MAX_WIRE {
        return Err(Error::Invalid);
    }
    let transition = execute_state(
        &session.own.account_id,
        json!({
            "action":"decrypt", "roomId": session.binding.channel, "generation":1,
            "ciphertext": STANDARD.encode(ciphertext),
        }),
        Some(&session.engine),
        now_seconds(now)?,
    )
    .map_err(|_| Error::Invalid)?;
    if transition.output["senderId"] != session.peer.account_id
        || transition.output["deviceId"] != session.peer.device_id
    {
        return Err(Error::Forbidden);
    }
    let clear = text(&transition.output, "plaintext")?;
    if clear.len() > MAX_CLEAR {
        return Err(Error::Invalid);
    }
    let envelope: Envelope = serde_json::from_str(&clear).map_err(|_| Error::Invalid)?;
    if envelope.version != 1
        || envelope.binding != session.binding
        || envelope.id.is_nil()
        || envelope.expires_at <= now
        || envelope.expires_at > now.checked_add(35_000).ok_or(Error::Invalid)?
    {
        return Err(Error::Invalid);
    }
    session.received.retain(|(_, expiry)| *expiry > now);
    if session.received.len() >= 128 || session.received.iter().any(|(id, _)| *id == envelope.id) {
        return Err(Error::Invalid);
    }
    session.received.push((envelope.id, envelope.expires_at));
    session.engine = transition.state.ok_or(Error::Storage)?;
    Ok(envelope)
}
