//! Portable camera privacy and framing policy: no device or encoder required.
use fambuddy_device::{
    application::{
        ports::camera::{CameraHost, FrameSource, Shot},
        services::capture::{
            camera::{self, validate_jpeg, Frames},
            still::{self, Photo, Stills, INTERVAL, OPEN_LIMIT, SETTLE},
        },
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};
fn jpeg(width: u16) -> Vec<u8> {
    let [a, b] = width.to_be_bytes();
    vec![255, 216, 255, 192, 0, 8, 8, 0, 16, a, b, 1, 255, 217]
}
fn settings(session: &str) -> Value {
    json!({"authenticated":true,"muted":false,"paused":false,"camera_enabled":true,"camera_session":session,"talk":session})
}
enum Read {
    Bytes(Vec<u8>),
    Idle(Duration),
    Failure,
}
struct Source {
    clock: Rc<Cell<Instant>>,
    events: Rc<RefCell<Vec<String>>>,
    reads: VecDeque<Read>,
}
impl FrameSource for Source {
    fn read(&mut self) -> Result<Option<Vec<u8>>> {
        match self.reads.pop_front().unwrap_or(Read::Failure) {
            Read::Bytes(bytes) => Ok(Some(bytes)),
            Read::Idle(time) => {
                self.clock.set(self.clock.get() + time);
                Ok(None)
            }
            Read::Failure => Err("camera read failed".into()),
        }
    }
    fn authorize(&mut self) {
        self.events.borrow_mut().push("authorize".into());
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        self.events.borrow_mut().push("drop".into());
    }
}
struct Host {
    clock: Rc<Cell<Instant>>,
    events: Rc<RefCell<Vec<String>>>,
    states: VecDeque<Option<Value>>,
    last: Value,
    reads: VecDeque<VecDeque<Read>>,
    steps: usize,
    fail_open: bool,
    fail_publish: bool,
    delay: Duration,
    /// What the fake text reader finds; `None` fails.
    text: Option<String>,
}
impl Host {
    fn new(states: Vec<Option<Value>>, reads: Vec<Vec<Read>>) -> Self {
        Self {
            clock: Rc::new(Cell::new(Instant::now())),
            events: Rc::new(RefCell::new(vec![])),
            states: states.into(),
            last: Value::Null,
            reads: reads.into_iter().map(VecDeque::from).collect(),
            steps: 20,
            fail_open: false,
            fail_publish: false,
            delay: Duration::ZERO,
            text: Some("The cat\nsat. |".into()),
        }
    }
    fn opened(&self) -> usize {
        self.events
            .borrow()
            .iter()
            .filter(|v| v.starts_with("open"))
            .count()
    }
}
impl CameraHost for Host {
    type Source = Source;
    fn settings(&mut self) -> Result<Value> {
        self.clock.set(self.clock.get() + self.delay);
        if let Some(state) = self.states.pop_front() {
            self.last = state.ok_or("settings unavailable")?;
        }
        Ok(self.last.clone())
    }
    fn open(&mut self, device: &str, shot: Shot) -> Result<Source> {
        let kind = match shot {
            Shot::Live => "open",
            Shot::Still => "open-still",
        };
        self.events.borrow_mut().push(format!("{kind}:{device}"));
        if self.fail_open {
            return Err("camera open failed".into());
        }
        Ok(Source {
            clock: self.clock.clone(),
            events: self.events.clone(),
            reads: self.reads.pop_front().unwrap_or_default(),
        })
    }
    fn publish(&mut self, session: &str, frame: Vec<u8>) -> Result<()> {
        assert!(validate_jpeg(&frame).is_ok());
        self.events.borrow_mut().push(format!("publish:{session}"));
        if self.fail_publish {
            Err("publish failed".into())
        } else {
            Ok(())
        }
    }
    fn read_text(&mut self, photo: &[u8]) -> Result<String> {
        assert!(validate_jpeg(photo).is_ok());
        self.events
            .borrow_mut()
            .push(format!("read:{}", photo.len()));
        self.text.clone().ok_or_else(|| "reader failed".into())
    }
    fn deliver(&mut self, request: &str, text: &str) -> Result<()> {
        self.events
            .borrow_mut()
            .push(format!("deliver:{request}:{text}"));
        Ok(())
    }
    fn now(&self) -> Instant {
        self.clock.get()
    }
    fn wait(&mut self, time: Duration) {
        self.clock.set(self.clock.get() + time);
    }
    fn running(&mut self) -> bool {
        if self.steps == 0 {
            return false;
        }
        self.steps -= 1;
        true
    }
}
#[test]
fn camera_opens_only_for_current_authenticated_unmuted_video_talk() {
    let mut host = Host::new(vec![], vec![]);
    camera::run(&mut host, None).unwrap();
    assert_eq!(host.opened(), 0);
    for device in ["/dev/video", "/dev/video0/../mem", "/dev/mem"] {
        assert!(camera::run(&mut host, Some(device)).is_err());
    }
    for case in 0..9 {
        let mut value = settings("first");
        match case {
            0 => value["authenticated"] = false.into(),
            1 => value["muted"] = true.into(),
            2 => value["paused"] = true.into(),
            3 => value["camera_enabled"] = false.into(),
            4 => value["camera_session"] = Value::Null,
            5 => value["camera_session"] = "".into(),
            6 => value["camera_session"] = "x".repeat(129).into(),
            7 => value["talk"] = "other".into(),
            _ => value["talk"] = Value::Null,
        };
        let mut host = Host::new(vec![None, Some(value)], vec![]);
        camera::run(&mut host, Some("/dev/video0")).unwrap();
        assert_eq!(host.opened(), 0, "case {case}");
    }
    let mut host = Host::new(vec![Some(settings("first"))], vec![]);
    host.fail_open = true;
    assert!(camera::run(&mut host, Some("/dev/video0")).is_err());
}
#[test]
fn camera_reaps_before_permission_session_changes_and_never_retries_failed_session() {
    let mut muted = settings("first");
    muted["muted"] = true.into();
    let mut host = Host::new(
        vec![
            Some(settings("first")),
            Some(settings("first")),
            Some(muted),
            Some(settings("second")),
            Some(settings("second")),
        ],
        vec![
            vec![
                Read::Bytes(jpeg(16)),
                Read::Idle(Duration::from_millis(200)),
            ],
            vec![Read::Bytes(jpeg(20)), Read::Failure],
        ],
    );
    camera::run(&mut host, Some("/dev/video0")).unwrap();
    let events = host.events.borrow();
    assert_eq!(host.opened(), 2);
    let second = events.iter().rposition(|v| v.starts_with("open")).unwrap();
    assert!(events[..second].iter().any(|v| v == "drop"));
    assert!(events.contains(&"publish:first".into()));
    assert!(events.contains(&"publish:second".into()));
    assert_eq!(events.iter().filter(|v| *v == "drop").count(), 2);
}
#[test]
fn camera_drops_on_stale_authority_bad_frames_timeout_and_backpressure() {
    for case in 0..6 {
        let states = match case {
            0 => vec![Some(settings("first")), None],
            1 => vec![Some(settings("first")), Some(settings("other"))],
            _ => vec![Some(settings("first"))],
        };
        let reads = match case {
            2 => vec![Read::Bytes(vec![255, 216, 0, 0, 255, 217])],
            3 => vec![Read::Idle(Duration::from_secs(2))],
            4 => vec![Read::Bytes(jpeg(16))],
            5 => vec![Read::Idle(Duration::from_millis(200)), Read::Failure],
            _ => vec![Read::Bytes(jpeg(16))],
        };
        let mut host = Host::new(states, vec![reads]);
        host.fail_publish = case == 4;
        if case == 1 {
            host.steps = 4;
        }
        camera::run(&mut host, Some("/dev/video0")).unwrap();
        assert!(host.events.borrow().contains(&"drop".into()));
        if case == 0 || case == 2 || case == 3 {
            assert!(!host
                .events
                .borrow()
                .iter()
                .any(|v| v.starts_with("publish")));
        }
    }
    let mut host = Host::new(
        vec![Some(settings("first"))],
        vec![vec![Read::Bytes(jpeg(16)), Read::Failure]],
    );
    host.delay = Duration::from_millis(300);
    camera::run(&mut host, Some("/dev/video0")).unwrap();
    assert!(!host
        .events
        .borrow()
        .iter()
        .any(|v| v.starts_with("publish")));
}
#[test]
fn mjpeg_parser_keeps_two_latest_complete_frames_and_bounds_partial_payloads() {
    // Buffer capacity and expiry are separate invariants. Instrumentation must
    // not advance this test's simulated capture clock while filling the buffer.
    let now = Instant::now();
    let mut frames = Frames::default();
    let image = jpeg(16);
    assert!(frames.accept(&image[..7], now).unwrap().is_empty());
    assert_eq!(frames.accept(&image[7..], now).unwrap(), vec![image]);
    let mut payload = vec![0, 1, 2];
    for width in [20, 30, 40] {
        payload.extend(jpeg(width));
    }
    assert_eq!(
        frames.accept(&payload, now).unwrap(),
        vec![jpeg(30), jpeg(40)]
    );
    assert!(frames.accept(&vec![0; 16385], now).is_err());
    let mut frames = Frames::default();
    for _ in 0..32 {
        assert!(frames.accept(&vec![0; 16384], now).unwrap().is_empty());
    }
    assert!(frames.accept(&[0], now).is_err());
    let mut frames = Frames::default();
    let image = jpeg(16);
    assert!(frames.accept(&image[..7], now).unwrap().is_empty());
    assert!(frames
        .accept(&image[7..], now + Duration::from_millis(251))
        .unwrap()
        .is_empty());
    assert_eq!(
        frames
            .accept(&image, now + Duration::from_millis(252))
            .unwrap(),
        vec![image]
    );
}
#[test]
fn jpeg_validation_rejects_unsupported_dimensions_markers_and_segments() {
    assert!(validate_jpeg(&jpeg(1280)).is_ok());
    let base = jpeg(16);
    let mut cases = vec![
        vec![],
        vec![0; 262145],
        vec![0; 4],
        vec![255, 216, 255, 217],
        vec![255, 216, 255, 218, 0, 0, 255, 217],
        vec![255, 216, 255, 217, 0, 0, 255, 217],
        vec![255, 216, 0, 0, 255, 217],
    ];
    for (index, value) in [
        (0, 0),
        (13, 0),
        (5, 1),
        (5, 30),
        (6, 16),
        (5, 7),
        (7, 3),
        (9, 255),
    ] {
        let mut bytes = base.clone();
        bytes[index] = value;
        cases.push(bytes);
    }
    let mut zero = base.clone();
    zero[7] = 0;
    zero[8] = 0;
    cases.push(zero);
    cases.push(jpeg(0));
    for bytes in cases {
        assert!(validate_jpeg(&bytes).is_err(), "{bytes:?}");
    }
    for marker in [1, 208] {
        let mut bytes = vec![255, 216, 255, marker];
        bytes.extend_from_slice(&base[2..]);
        assert!(validate_jpeg(&bytes).is_ok());
    }
    let mut bytes = vec![255, 216, 255, 224, 0, 2];
    bytes.extend_from_slice(&base[2..]);
    assert!(validate_jpeg(&bytes).is_ok());
}

const REQUEST: &str = "6f1c1d0e-7c43-4f43-9a55-0d2b8e8f3a10";
const OTHER: &str = "0b3f5a52-2f0e-4f8e-8f43-3c7f0a4e2d11";
/// Capture settings offering one photo for a reading.
fn still_settings(request: &str) -> Value {
    json!({"authenticated":true,"muted":false,"paused":false,"camera_enabled":true,"camera_session":null,"talk":null,"still":request})
}
fn events(host: &Host) -> Vec<String> {
    host.events.borrow().clone()
}

#[test]
fn a_reading_takes_one_photo_reads_it_and_returns_only_the_text_once() {
    let mut host = Host::new(
        vec![Some(still_settings(REQUEST))],
        vec![vec![
            // Too early: the exposure is still settling.
            Read::Bytes(jpeg(16)),
            Read::Idle(SETTLE),
            Read::Bytes(jpeg(20)),
        ]],
    );
    camera::run(&mut host, Some("/dev/video0")).unwrap();
    let events = events(&host);
    // One photo: the camera was opened for it alone and closed before it was read.
    assert_eq!(
        events
            .iter()
            .filter(|event| event.starts_with("open"))
            .collect::<Vec<_>>(),
        ["open-still:/dev/video0"]
    );
    let closed = events.iter().position(|event| event == "drop").unwrap();
    let read = events.iter().position(|event| event == "read:14").unwrap();
    assert!(closed < read);
    assert_eq!(events.iter().filter(|e| e.starts_with("read")).count(), 1);
    // Only the cleaned text goes back, once; the photo is never published.
    assert_eq!(
        events
            .iter()
            .filter(|event| event.starts_with("deliver"))
            .collect::<Vec<_>>(),
        [&format!("deliver:{REQUEST}:The cat sat.")]
    );
    assert!(!events.iter().any(|event| event.starts_with("publish")));
}

#[test]
fn photos_come_at_most_once_an_interval_and_only_when_allowed() {
    // A second request right after the first gets no photo, only an empty answer.
    let mut host = Host::new(
        vec![
            Some(still_settings(REQUEST)),
            Some(still_settings(REQUEST)),
            Some(still_settings(OTHER)),
        ],
        vec![vec![
            Read::Bytes(jpeg(16)),
            Read::Idle(SETTLE),
            Read::Bytes(jpeg(16)),
        ]],
    );
    let mut stills = Stills::default();
    let state = host.settings().unwrap();
    assert!(stills.answer(&mut host, "/dev/video0", &state));
    // The same request is answered once.
    assert!(!stills.answer(&mut host, "/dev/video0", &state));
    let state = host.settings().unwrap();
    assert!(stills.answer(&mut host, "/dev/video0", &state));
    let delivered: Vec<_> = events(&host)
        .into_iter()
        .filter(|event| event.starts_with("deliver"))
        .collect();
    assert_eq!(
        delivered,
        [
            format!("deliver:{REQUEST}:The cat sat."),
            format!("deliver:{OTHER}:")
        ]
    );
    assert_eq!(host.opened(), 1);
    // After the interval, another photo may be taken.
    host.wait(INTERVAL);
    host.reads
        .push_back(VecDeque::from([Read::Bytes(jpeg(16))]));
    host.states.push_back(Some(still_settings(REQUEST)));
    let state = host.settings().unwrap();
    assert!(stills.answer(&mut host, "/dev/video0", &state));
    assert_eq!(host.opened(), 2);

    // Nothing is taken without an authenticated, unmuted, idle camera and a request id.
    for case in 0..8 {
        let mut value = still_settings(REQUEST);
        match case {
            0 => value["authenticated"] = false.into(),
            1 => value["muted"] = true.into(),
            2 => value["paused"] = true.into(),
            3 => value["camera_enabled"] = false.into(),
            4 => value["talk"] = "session".into(),
            5 => value["still"] = "not-an-id".into(),
            6 => value["still"] = uuid::Uuid::nil().to_string().into(),
            _ => value["still"] = Value::Null,
        }
        assert_eq!(still::request(&value), None, "case {case}");
        let mut host = Host::new(vec![Some(value)], vec![]);
        camera::run(&mut host, Some("/dev/video0")).unwrap();
        assert!(events(&host).is_empty(), "case {case}");
    }
}

#[test]
fn a_reading_without_a_photo_or_text_answers_with_nothing() {
    let mut withdrawn = still_settings(REQUEST);
    withdrawn["still"] = Value::Null;
    let cases = [
        // The camera cannot open.
        (vec![Some(still_settings(REQUEST))], vec![], true, Some("x")),
        // Withdrawn while the camera is open (a mute, the camera turned off).
        (
            vec![Some(still_settings(REQUEST)), Some(withdrawn)],
            vec![vec![Read::Idle(Duration::from_millis(300))]],
            false,
            Some("x"),
        ),
        // No whole frame before the camera's time is up.
        (
            vec![Some(still_settings(REQUEST))],
            vec![vec![Read::Idle(OPEN_LIMIT), Read::Bytes(jpeg(16))]],
            false,
            Some("x"),
        ),
        // A camera failure.
        (
            vec![Some(still_settings(REQUEST))],
            vec![vec![Read::Failure]],
            false,
            Some("x"),
        ),
        // A frame, but the reader fails or finds nothing worth saying.
        (
            vec![Some(still_settings(REQUEST))],
            vec![vec![Read::Bytes(jpeg(16))]],
            false,
            None,
        ),
        (
            vec![Some(still_settings(REQUEST))],
            vec![vec![Read::Bytes(jpeg(16))]],
            false,
            Some(" | ~~ "),
        ),
    ];
    for (index, (states, reads, fail_open, text)) in cases.into_iter().enumerate() {
        let mut host = Host::new(states, reads);
        host.fail_open = fail_open;
        host.text = text.map(str::to_owned);
        let state = host.settings().unwrap();
        assert!(Stills::default().answer(&mut host, "/dev/video0", &state));
        let events = events(&host);
        assert!(
            events.contains(&format!("deliver:{REQUEST}:")),
            "case {index}: {events:?}"
        );
        assert!(!events.iter().any(|e| e.starts_with("publish")));
    }
}

#[test]
fn a_photo_and_partial_frames_are_overwritten_when_dropped() {
    let mut bytes = Vec::with_capacity(64);
    bytes.extend_from_slice(&jpeg(16));
    still::wipe(&mut bytes);
    assert_eq!(bytes.len(), bytes.capacity());
    assert!(bytes.iter().all(|byte| *byte == 0));
    let photo = Photo::new(jpeg(16));
    assert_eq!(photo.bytes(), jpeg(16));
    drop(photo);
    // A partial frame left in the framer is dropped with it.
    let mut frames = Frames::default();
    assert!(frames
        .accept(&jpeg(16)[..7], Instant::now())
        .unwrap()
        .is_empty());
    drop(frames);
}
