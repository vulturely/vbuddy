//! Per-device workflow state and answer eligibility.
use crate::{
    application::{models::Event, ports::credentials::Error},
    domain::{credentials::DeviceCredential, simulator::Simulator},
    proto::v1 as p,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

pub struct DeviceSession {
    pub(in crate::application) credential: DeviceCredential,
    pub(in crate::application) simulator: Simulator,
}

impl DeviceSession {
    pub(in crate::application) fn prepare_answer(
        &mut self,
        answer: String,
        now: DateTime<Utc>,
    ) -> Result<Result<p::AnswerRobotRequest, Event>, Error> {
        let Some(command) = self.simulator.current.clone() else {
            return Ok(Err(Event::NoActivePrompt));
        };
        if DateTime::parse_from_rfc3339(&command.expires_at)? <= now {
            self.simulator.clear();
            return Ok(Err(Event::Expired));
        }
        Ok(Ok(p::AnswerRobotRequest {
            command_id: command.command_id,
            nonce: command.nonce,
            position: command.position,
            answer,
            event_id: Uuid::new_v4().to_string(),
        }))
    }

    pub(in crate::application) fn receive(
        &mut self,
        command: p::FamBudCommand,
    ) -> Result<bool, Error> {
        Ok(self
            .simulator
            .receive(&self.credential.device, command, Utc::now())?)
    }

    pub(in crate::application) fn prompt(&self) -> Event {
        Event::Prompt(self.simulator.display_prompt().unwrap_or_default())
    }

    pub(in crate::application) fn stop(&mut self) -> Option<Event> {
        let event = self.simulator.current.is_some().then_some(Event::Stopped);
        self.simulator.clear();
        event
    }

    pub(in crate::application) fn accept_answer(
        &mut self,
        response: p::AnswerRobotResponse,
        mut emit: impl FnMut(Event),
    ) -> Result<(), Error> {
        emit(Event::Learning {
            event: response.event_id,
            result: response.result,
        });
        if let Some(command) = response.command {
            if self.receive(command)? {
                emit(self.prompt());
            } else if self.simulator.current.is_none() {
                emit(Event::Completed);
            }
        }
        Ok(())
    }
}
