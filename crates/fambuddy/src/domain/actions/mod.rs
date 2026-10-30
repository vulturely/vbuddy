//! Basic actions the FamBuddy does by voice without any AI (docs/local-ai.md, "Basic
//! actions"): the time and date, timers, volume and listening, and an exact calculator.
//! Requests are matched by fixed English phrases; anything else is a question. Also: a
//! story request, which the on-device AI answers with its story instructions, the check
//! of the on-device AI's arithmetic, and reading a page held up to the camera. No
//! platform I/O here.
mod calculator;
mod check;
mod intent;
mod rational;
pub mod reading;
mod words;

pub use calculator::{reply as calculation_reply, Failure, Value};
pub use check::Expected;
pub use intent::{intent, is_story, Cancel, Intent, MAX_REQUEST_BYTES};
pub use rational::Rational;
pub use reading::ReadingTask;

#[cfg(test)]
mod tests;
