use crate::proto::v1 as p;
use tonic::Code;

pub enum ParentCommand {
    Token {
        profile: String,
    },
    List {
        profile: String,
    },
    Issue {
        target: String,
        practice: String,
        version: i32,
    },
    Cancel {
        command: String,
    },
    Revoke {
        device: String,
    },
}

pub enum ParentResult {
    Token { token: String, expires_at: String },
    Devices(Vec<p::FamBudDevice>),
    Issued { command: String, expires_at: String },
    Done,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Prompt(String),
    Stopped,
    GatewayUnavailable(Code),
    AcknowledgementUnavailable(Code),
    NoActivePrompt,
    Expired,
    Learning { event: String, result: String },
    Completed,
    AnswerUnavailable(Code),
}
