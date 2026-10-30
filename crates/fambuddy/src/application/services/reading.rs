//! A request about a page held up to the FamBuddy's camera (docs/local-ai.md, "Reading
//! with the camera"). The device took one photo, read it on its own and deleted it; only
//! the cleaned text arrives here. Reading is part of on-device AI: it needs the device's
//! camera on and a license with On-device AI. "Read this" becomes an answer that is the
//! text itself; "help me with this" becomes a question routed like any other, so a
//! child's goes only to the on-device AI.
use super::{models::Device, Hub};
use crate::domain::{
    actions::reading::{self, ReadingTask},
    license::Feature,
    Error,
};

/// What parents see as the destination of a page read out.
pub(super) const READ_DESTINATION: &str = "Read from the camera";

/// What a request asked aloud becomes.
pub(super) enum Request {
    /// A question, routed like any other (also a request for help with a page).
    Question(String),
    /// "Read this": the request and the text to say, as an answer waiting for approval.
    ReadOut { request: String, page: String },
}

impl Hub {
    /// Checks a reading request from the device and what it becomes. Refused without the
    /// camera on (`Forbidden`), without On-device AI in the license (`Unlicensed`), and
    /// when the request is not a reading phrase for this task or the text is not the
    /// cleaned, readable text the device must send (`Invalid`).
    pub(super) fn reading(
        &self,
        device: &Device,
        request: String,
        task: ReadingTask,
        page: String,
    ) -> Result<Request, Error> {
        self.require(device, Feature::OnDeviceAi)?;
        // `Hub::licensed_device` already turned the camera off without Live camera.
        if !device.camera_enabled {
            return Err(Error::Forbidden);
        }
        if reading::task(&request) != Some(task)
            || reading::clean(&page) != page
            || !reading::readable(&page)
        {
            return Err(Error::Invalid);
        }
        Ok(match task {
            ReadingTask::ReadOut => Request::ReadOut { request, page },
            ReadingTask::Help => Request::Question(reading::help_question(&request, &page)),
        })
    }
}
