use fambuddy_device::{
    application::{
        ports::runtime::{CaptureHost, MicrophoneInput, RecognizerInput},
        services::{capture::runtime, enrollment},
    },
    domain::configuration::Configuration,
    Result,
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};
struct Mic {
    active: Rc<Cell<usize>>,
    clock: Rc<Cell<Instant>>,
    advance: Duration,
    fail: bool,
    idle: bool,
}
impl MicrophoneInput for Mic {
    fn read(&mut self) -> Result<Option<Vec<u8>>> {
        self.clock.set(self.clock.get() + self.advance);
        if self.idle {
            return Ok(None);
        }
        if self.fail {
            Err("Microphone disconnected".into())
        } else {
            Ok(Some(vec![0; 640]))
        }
    }
}
impl Drop for Mic {
    fn drop(&mut self) {
        self.active.set(self.active.get() - 1);
    }
}
struct Recognizer {
    fail: bool,
    results: VecDeque<Option<Vec<u8>>>,
    calls: Rc<Cell<usize>>,
    resets: Rc<Cell<usize>>,
}
impl RecognizerInput for Recognizer {
    fn accept(&mut self, _: &[u8]) -> Result<Option<Vec<u8>>> {
        self.calls.set(self.calls.get() + 1);
        if self.fail {
            return Err("Recognizer failure".into());
        }
        Ok(self.results.pop_front().flatten())
    }
    fn reset(&mut self) {
        self.resets.set(self.resets.get() + 1);
    }
}
struct Host {
    clock: Rc<Cell<Instant>>,
    active: Rc<Cell<usize>>,
    states: VecDeque<Value>,
    state: Value,
    speaker: String,
    requests: Rc<RefCell<Vec<Value>>>,
    steps: usize,
    opens: usize,
    busy: bool,
    fail_read: bool,
    idle: bool,
    fail_open: bool,
    fail_settings: bool,
    advance: Duration,
    cue: bool,
    fail_action: Option<String>,
}
impl Host {
    fn new() -> Self {
        Self {
            clock: Rc::new(Cell::new(Instant::now())),
            active: Rc::new(Cell::new(0)),
            states: VecDeque::new(),
            state: state(false),
            speaker: uuid::Uuid::new_v4().to_string(),
            requests: Rc::new(RefCell::new(vec![])),
            steps: 4,
            opens: 0,
            busy: false,
            fail_read: false,
            idle: false,
            fail_open: false,
            fail_settings: false,
            advance: Duration::from_millis(20),
            cue: true,
            fail_action: None,
        }
    }
    fn recognizer(&self, texts: &[Option<&str>]) -> Recognizer {
        Recognizer {
            fail: false,
            results: texts
                .iter()
                .map(|text| text.map(|text| serde_json::to_vec(&utterance(text)).unwrap()))
                .collect(),
            calls: Rc::new(Cell::new(0)),
            resets: Rc::new(Cell::new(0)),
        }
    }
    fn submitted(&self) -> Vec<Value> {
        self.requests
            .borrow()
            .iter()
            .filter(|v| v["action"] == "submit")
            .cloned()
            .collect()
    }
}
impl CaptureHost for Host {
    type Microphone = Mic;
    fn request(&mut self, value: &Value) -> Result<Value> {
        self.requests.borrow_mut().push(value.clone());
        if self.fail_action.as_deref() == value["action"].as_str() {
            self.fail_action = None;
            return Err("Ambiguous capture transport failure".into());
        }
        match value["action"].as_str().unwrap() {
            "settings" => {
                if self.fail_settings {
                    self.fail_settings = false;
                    return Err("Lost IPC".into());
                }
                if let Some(state) = self.states.pop_front() {
                    self.state = state;
                }
                Ok(self.state.clone())
            }
            "voices" => Ok(json!({"voices":[{"id":self.speaker,"samples":[vec![1.0;128]]}]})),
            "wake" => {
                assert_eq!(
                    self.active.get(),
                    0,
                    "Microphone must be reaped before the fixed cue"
                );
                Ok(json!({"announced":self.cue}))
            }
            _ => Ok(json!({"ok":true})),
        }
    }
    fn open_microphone(&mut self) -> Result<Option<Mic>> {
        self.opens += 1;
        if self.fail_open {
            return Err("Audio lease unavailable".into());
        }
        if self.busy {
            return Ok(None);
        }
        self.active.set(self.active.get() + 1);
        Ok(Some(Mic {
            active: Rc::clone(&self.active),
            clock: Rc::clone(&self.clock),
            advance: self.advance,
            fail: self.fail_read,
            idle: self.idle,
        }))
    }
    fn now(&self) -> Instant {
        self.clock.get()
    }
    fn wait(&mut self, duration: Duration) {
        self.clock.set(self.clock.get() + duration);
    }
    fn running(&mut self) -> bool {
        if self.steps == 0 {
            return false;
        }
        self.steps -= 1;
        true
    }
}
fn state(muted: bool) -> Value {
    json!({"authenticated":true,"muted":muted,"paused":false,"wake_word":"hey buddy","voice_feedback":true,"display_enabled":false,"talk":null})
}
fn utterance(text: &str) -> Value {
    json!({"text":text,"result":text.split_whitespace().map(|word|json!({"word":word,"conf":0.9})).collect::<Vec<_>>(),"spk_frames":100,"spk":vec![1.0;128]})
}
#[test]
fn wake_question_survives_cue_and_microphone_is_closed_before_playback() {
    let mut host = Host::new();
    host.steps = 1;
    let mut asr = host.recognizer(&[Some("hey buddy what time")]);
    runtime::run(&Configuration::default(), &mut asr, &mut host).unwrap();
    assert_eq!(host.submitted()[0]["text"], "what time");
    assert_eq!(host.active.get(), 0);
    assert!(asr.resets.get() >= 3);
}
#[test]
fn wake_only_rearms_same_speaker_after_cue_and_consumes_one_followup() {
    let mut host = Host::new();
    host.steps = 3;
    let mut asr = host.recognizer(&[
        Some("hey buddy"),
        Some("what time"),
        Some("another question"),
    ]);
    runtime::run(&Configuration::default(), &mut asr, &mut host).unwrap();
    assert_eq!(host.submitted().len(), 1);
    assert_eq!(host.submitted()[0]["text"], "what time");
    assert_eq!(
        host.requests
            .borrow()
            .iter()
            .filter(|r| r["action"] == "wake")
            .count(),
        1
    );
    assert_eq!(host.active.get(), 0);
}
#[test]
fn opt_out_keeps_question_path_without_cue() {
    let mut host = Host::new();
    host.state["voice_feedback"] = json!(false);
    host.steps = 1;
    let mut asr = host.recognizer(&[Some("hey buddy question")]);
    runtime::run(&Configuration::default(), &mut asr, &mut host).unwrap();
    assert_eq!(host.submitted().len(), 1);
    assert!(!host.requests.borrow().iter().any(|r| r["action"] == "wake"));
}
#[test]
fn mute_auth_loss_and_temporary_pause_never_open_microphone() {
    for case in 0..3 {
        let mut host = Host::new();
        match case {
            0 => host.state["muted"] = json!(true),
            1 => host.state["authenticated"] = json!(false),
            _ => host.state["paused"] = json!(true),
        }
        let mut asr = host.recognizer(&[]);
        runtime::run(&Configuration::default(), &mut asr, &mut host).unwrap();
        assert_eq!(host.opens, 0);
        assert!(host.submitted().is_empty());
    }
}
#[test]
fn cue_cancellation_and_post_cue_mute_drop_question_and_followup() {
    for case in 0..3 {
        let mut host = Host::new();
        host.steps = 2;
        match case {
            0 => host.cue = false,
            1 => {
                host.states.push_back(state(false));
                host.states.push_back(state(true));
            }
            _ => {
                let mut changed = state(false);
                changed["wake_word"] = json!("different phrase");
                host.states.push_back(state(false));
                host.states.push_back(changed);
            }
        }
        let mut asr = host.recognizer(&[Some("hey buddy question"), Some("question")]);
        runtime::run(&Configuration::default(), &mut asr, &mut host).unwrap();
        assert!(host.submitted().is_empty());
        assert_eq!(host.active.get(), 0);
    }
}
#[test]
fn microphone_failures_busy_lease_and_stale_ipc_cleanup() {
    let mut host = Host::new();
    host.busy = true;
    let mut asr = host.recognizer(&[]);
    runtime::run(&Configuration::default(), &mut asr, &mut host).unwrap();
    assert_eq!(asr.calls.get(), 0);
    let mut host = Host::new();
    host.fail_read = true;
    let mut asr = host.recognizer(&[]);
    assert!(runtime::run(&Configuration::default(), &mut asr, &mut host).is_ok());
    assert_eq!(host.active.get(), 0);
    let mut host = Host::new();
    host.fail_settings = true;
    host.steps = 1;
    let mut asr = host.recognizer(&[]);
    runtime::run(&Configuration::default(), &mut asr, &mut host).unwrap();
    assert_eq!(host.opens, 0);
}
#[test]
fn live_audio_is_session_bound_and_never_recognized_as_question() {
    let mut host = Host::new();
    host.steps = 1;
    host.state["talk"] = json!("live");
    let mut asr = host.recognizer(&[Some("hey buddy question")]);
    runtime::run(&Configuration::default(), &mut asr, &mut host).unwrap();
    assert_eq!(asr.calls.get(), 0);
    let requests = host.requests.borrow();
    let talk = requests.iter().find(|r| r["action"] == "talk").unwrap();
    assert_eq!(talk["session"], "live");
    assert!(host.submitted().is_empty());
}
#[test]
fn utterance_timeout_and_unfinalized_asr_reset_without_submit() {
    let mut host = Host::new();
    host.advance = Duration::from_secs(16);
    host.steps = 1;
    let mut asr = host.recognizer(&[Some("hey buddy question")]);
    runtime::run(&Configuration::default(), &mut asr, &mut host).unwrap();
    assert_eq!(asr.calls.get(), 0);
    assert!(host.submitted().is_empty());
    let mut host = Host::new();
    host.steps = 1;
    let mut asr = host.recognizer(&[None]);
    runtime::run(&Configuration::default(), &mut asr, &mut host).unwrap();
    assert!(host.submitted().is_empty());
}
#[test]
fn enrollment_requires_real_mute_before_loading_models_and_returns_three_vectors() {
    let mut host = Host::new();
    let loaded = Cell::new(false);
    assert!(enrollment::enroll(
        &mut host,
        Box::new(|| {
            loaded.set(true);
            Err::<Recognizer, _>("Should not load".into())
        })
    )
    .is_err());
    assert!(!loaded.get());
    let mut host = Host::new();
    host.state = state(true);
    let asr = host.recognizer(&[Some("one"), Some("two"), Some("three")]);
    let samples = enrollment::enroll(&mut host, Box::new(|| Ok(asr))).unwrap();
    assert_eq!(samples.len(), 3);
    assert_eq!(samples[0].len(), 128);
    assert_eq!(host.active.get(), 0);
}
#[test]
fn enrollment_busy_timeout_and_invalid_vectors_fail_closed() {
    for case in 0..3 {
        let mut host = Host::new();
        host.state = state(true);
        host.steps = 2;
        if case == 0 {
            host.busy = true;
        }
        if case == 1 {
            host.advance = Duration::from_secs(61);
        }
        let mut asr = host.recognizer(&[None, None]);
        if case == 2 {
            asr.results.push_front(Some(
                serde_json::to_vec(&json!({"spk_frames":1,"spk":[]})).unwrap(),
            ));
        }
        assert!(enrollment::enroll(&mut host, Box::new(|| Ok(asr))).is_err());
        assert_eq!(host.active.get(), 0);
    }
}

#[test]
fn enrollment_propagates_authenticated_transport_model_microphone_and_recognizer_errors() {
    for case in 0..6 {
        let mut host = Host::new();
        host.state = state(true);
        match case {
            0 => host.fail_settings = true,
            1 => {}
            2 => host.fail_open = true,
            3 => host.fail_read = true,
            4 => {}
            _ => host.idle = true,
        }
        let mut recognizer = host.recognizer(&[Some("one")]);
        if case == 4 {
            recognizer.fail = true;
        }
        assert!(enrollment::enroll(
            &mut host,
            Box::new(|| {
                if case == 1 {
                    Err("Native model missing".into())
                } else {
                    Ok(recognizer)
                }
            })
        )
        .is_err());
        assert_eq!(host.active.get(), 0);
    }
    for field in ["authenticated", "paused"] {
        let mut host = Host::new();
        host.state = state(true);
        host.state[field] = json!(field == "paused");
        let loaded = Cell::new(false);
        assert!(enrollment::enroll(
            &mut host,
            Box::new(|| {
                loaded.set(true);
                Err::<Recognizer, _>("Must not load".into())
            })
        )
        .is_err());
        assert!(!loaded.get());
    }
    for paused in [Value::Null, json!("false"), json!(0)] {
        let mut host = Host::new();
        host.state = state(true);
        host.state["paused"] = paused;
        assert!(enrollment::enroll(
            &mut host,
            Box::new(|| Err::<Recognizer, _>("must not load".into()))
        )
        .is_err());
        assert_eq!(host.active.get(), 0);
    }
}

#[test]
fn transient_capture_transport_failures_recover_after_fresh_authority_without_replay() {
    for action in ["voices", "wake", "submit", "talk"] {
        let mut host = Host::new();
        host.steps = 3;
        host.fail_action = Some(action.into());
        if action == "talk" {
            host.state["talk"] = json!("session");
        }
        let mut asr = host.recognizer(&[
            Some("hey buddy first question"),
            Some("ordinary followup must be discarded"),
            Some("hey buddy new question"),
        ]);
        runtime::run(&Configuration::default(), &mut asr, &mut host).unwrap();
        assert_eq!(host.active.get(), 0);
        let requests = host.requests.borrow();
        let failed = requests.iter().position(|v| v["action"] == action).unwrap();
        assert_eq!(
            requests[failed + 1]["action"],
            "settings",
            "must refresh authenticated authority before reopening after {action}"
        );
        assert!(host.opens >= 2, "must recover in place for {action}");
        if action == "submit" {
            let submitted = host.submitted();
            assert_eq!(submitted.len(), 2);
            assert_ne!(submitted[0]["turn"], submitted[1]["turn"]);
            assert_ne!(submitted[0]["text"], submitted[1]["text"]);
        }
        assert!(asr.resets.get() > 0);
    }
}
