//! Hardware-free display/answer agent. Prompts remain inert data. No shell,
//! camera, motion, speech synthesis, AI parser, or hardware provider is linked.
use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid robot command.")]
    Invalid,
    #[error("Command replay or invalid transition.")]
    Conflict,
}
use crate::proto::v1 as p;
use std::collections::HashSet;

pub const FIRMWARE: &str = "fambud-simulator/1";
pub fn capabilities() -> Vec<i32> {
    vec![
        p::RobotCapabilityValue::StartQuiz as i32,
        p::RobotCapabilityValue::StopQuiz as i32,
    ]
}
#[derive(Default)]
pub struct Simulator {
    pub current: Option<p::FamBudCommand>,
    finished: HashSet<String>,
}
impl Simulator {
    /// Accept only a typed, live command for this device. Repeated delivery of an
    /// active command resumes it; a finished command cannot execute again.
    pub fn receive(
        &mut self,
        target: &str,
        c: p::FamBudCommand,
        now: DateTime<Utc>,
    ) -> Result<bool, Error> {
        let expiry = DateTime::parse_from_rfc3339(&c.expires_at).map_err(|_| Error::Invalid)?;
        if c.target != target
            || c.protocol_version != 1
            || expiry <= now
            || expiry > now + Duration::minutes(5)
            || c.position < 1
            || c.prompt.len() > 2000
            || Uuid::parse_str(&c.command_id).is_err()
            || Uuid::parse_str(&c.nonce).is_err()
            || Uuid::parse_str(&c.session_id).is_err()
        {
            return Err(Error::Invalid);
        }
        if self.finished.contains(&c.command_id) {
            return Err(Error::Conflict);
        }
        if c.state == "succeeded" {
            self.finished.insert(c.command_id);
            self.current = None;
            return Ok(false);
        }
        if !["queued", "accepted", "running"].contains(&c.state.as_str())
            || c.prompt.trim().is_empty()
        {
            return Err(Error::Invalid);
        }
        let mut changed = true;
        if let Some(old) = &self.current {
            if old.command_id == c.command_id {
                if old.nonce != c.nonce
                    || old.session_id != c.session_id
                    || old.expires_at != c.expires_at
                    || c.position < old.position
                    || (c.position == old.position && old.prompt != c.prompt)
                {
                    return Err(Error::Conflict);
                }
                changed = old.position != c.position;
            } else {
                self.finished.insert(old.command_id.clone());
            }
        }
        self.current = Some(c);
        Ok(changed)
    }
    pub fn clear(&mut self) {
        self.current = None;
    }
    pub fn display_prompt(&self) -> Option<String> {
        self.current
            .as_ref()
            .map(|c| c.prompt.chars().filter(|c| !c.is_control()).collect())
    }
}
#[cfg(test)]
mod tests;
