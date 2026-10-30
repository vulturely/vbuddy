use super::*;
use crate::application::ports::{
    runtime::Notice,
    voice::{Pcm, PcmPieces},
};
use std::cell::RefCell;

struct Server(Option<Vec<crate::Result<Pcm>>>);
impl ServerVoice for Server {
    fn open<'a>(&'a self, _: Spoken<'_>, until: Instant) -> Option<(Pcm, PcmPieces<'a>)> {
        assert!(until <= Instant::now() + FIRST_AUDIO);
        let mut pieces = self.0.as_ref()?.iter().map(|piece| match piece {
            Ok(pcm) => Ok(pcm.clone()),
            Err(error) => Err(error.to_string().into()),
        });
        let first = pieces.next()?.ok()?;
        Some((first, Box::new(pieces.collect::<Vec<_>>().into_iter())))
    }
}
#[derive(Default)]
struct Heard(RefCell<Vec<String>>);
impl PcmOutput for Heard {
    fn play(&self, first: Pcm, rest: PcmPieces<'_>, _: &Gate<'_>) -> crate::Result<bool> {
        let mut heard = self.0.borrow_mut();
        heard.push(format!("server:{}", first.samples.len()));
        for piece in rest {
            let Ok(piece) = piece else {
                return Ok(false);
            };
            heard.push(format!("server:{}", piece.samples.len()));
        }
        Ok(true)
    }
}
impl LocalVoice for Heard {
    fn speak(&self, text: &str, _: &Gate<'_>) -> crate::Result<bool> {
        self.0.borrow_mut().push(format!("local:{text}"));
        Ok(true)
    }
}
fn pcm(len: usize) -> Pcm {
    Pcm {
        samples: vec![0; len],
        sample_rate: 22_050,
    }
}
fn run(server: &Server, spoken: Spoken<'_>, allowed: bool) -> (crate::Result<bool>, Vec<String>) {
    let heard = Heard::default();
    let gate = Gate {
        deadline: Instant::now() + Duration::from_secs(30),
        authorized: &|| allowed,
        started: &|| {},
    };
    let voices = Voices {
        server,
        output: &heard,
        local: &heard,
    };
    let result = speak(&voices, spoken, &gate);
    (result, heard.0.into_inner())
}

#[test]
fn the_family_voice_speaks_when_it_starts_in_time() {
    let (result, heard) = run(
        &Server(Some(vec![Ok(pcm(4)), Ok(pcm(2))])),
        Spoken::Answer {
            turn: "t",
            text: "Sunlight.",
        },
        true,
    );
    assert!(result.unwrap());
    assert_eq!(heard, ["server:4", "server:2"]);
}

#[test]
fn the_device_voice_speaks_when_the_server_has_nothing() {
    let (result, heard) = run(&Server(None), Spoken::Notice(Notice::Paired), true);
    assert!(result.unwrap());
    assert_eq!(heard, ["local:I am paired"]);
    let (_, heard) = run(
        &Server(Some(vec![Err("down".into())])),
        Spoken::Notice(Notice::Listening),
        true,
    );
    assert_eq!(heard, ["local:I am listening now"]);
}

#[test]
fn a_server_voice_that_fails_midway_is_not_repeated_by_the_device() {
    let (result, heard) = run(
        &Server(Some(vec![Ok(pcm(4)), Err("dropped".into()), Ok(pcm(2))])),
        Spoken::Answer {
            turn: "t",
            text: "Sunlight.",
        },
        true,
    );
    assert!(!result.unwrap());
    assert_eq!(heard, ["server:4"]);
}

#[test]
fn nothing_is_spoken_when_not_authorized() {
    let (result, heard) = run(
        &Server(Some(vec![Ok(pcm(4))])),
        Spoken::Notice(Notice::Paired),
        false,
    );
    assert!(!result.unwrap());
    assert!(heard.is_empty());
    assert_eq!(Spoken::Notice(Notice::Paired).text(), "I am paired");
}

#[test]
fn a_basic_action_s_reply_is_only_spoken_by_the_device() {
    // Even when the family voice would answer, the reply stays on the device.
    let (result, heard) = run(
        &Server(Some(vec![Ok(pcm(4))])),
        Spoken::Action("The answer is 1776."),
        true,
    );
    assert!(result.unwrap());
    assert_eq!(heard, ["local:The answer is 1776."]);
    assert_eq!(Spoken::Action("Volume 50.").text(), "Volume 50.");
}
