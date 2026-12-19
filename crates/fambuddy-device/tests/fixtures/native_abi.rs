//! A Rust cdylib implementing only the documented Vosk/Piper test ABI.
//! Tests validate ABI plumbing and resource ownership, not recognition/voice quality.
use std::{
    ffi::{c_char, c_float, c_int, c_void, CStr, CString},
    ptr,
    sync::atomic::{AtomicUsize, Ordering},
};

static MODELS: AtomicUsize = AtomicUsize::new(0);
static SPEAKERS: AtomicUsize = AtomicUsize::new(0);
static RECOGNIZERS: AtomicUsize = AtomicUsize::new(0);
static VOICES: AtomicUsize = AtomicUsize::new(0);
static RESETS: AtomicUsize = AtomicUsize::new(0);
static WORDS: AtomicUsize = AtomicUsize::new(0);
static FREES: AtomicUsize = AtomicUsize::new(0);

#[no_mangle]
pub extern "C" fn fixture_count(which: usize) -> usize {
    [
        &MODELS,
        &SPEAKERS,
        &RECOGNIZERS,
        &VOICES,
        &RESETS,
        &WORDS,
        &FREES,
    ][which]
        .load(Ordering::SeqCst)
}
#[no_mangle]
pub extern "C" fn fixture_reset() {
    for count in [
        &MODELS,
        &SPEAKERS,
        &RECOGNIZERS,
        &VOICES,
        &RESETS,
        &WORDS,
        &FREES,
    ] {
        count.store(0, Ordering::SeqCst);
    }
}
unsafe fn text(pointer: *const c_char) -> String {
    CStr::from_ptr(pointer).to_str().unwrap().to_owned()
}
#[no_mangle]
pub extern "C" fn vosk_set_log_level(level: c_int) {
    assert_eq!(level, -1);
}
#[no_mangle]
pub unsafe extern "C" fn vosk_model_new(path: *const c_char) -> *mut c_void {
    let mode = text(path);
    if mode == "model-fail" {
        return ptr::null_mut();
    }
    MODELS.fetch_add(1, Ordering::SeqCst);
    Box::into_raw(Box::new(mode)).cast()
}
#[no_mangle]
pub unsafe extern "C" fn vosk_spk_model_new(path: *const c_char) -> *mut c_void {
    if text(path) == "speaker-fail" {
        return ptr::null_mut();
    }
    SPEAKERS.fetch_add(1, Ordering::SeqCst);
    Box::into_raw(Box::new(0u8)).cast()
}
struct Recognizer {
    mode: u8,
    json: CString,
}
#[no_mangle]
pub unsafe extern "C" fn vosk_recognizer_new_spk(
    model: *mut c_void,
    rate: c_float,
    speaker: *mut c_void,
) -> *mut c_void {
    assert_eq!(rate, 16000.0);
    assert!(!speaker.is_null());
    if *model.cast::<String>() == "recognizer-fail" {
        return ptr::null_mut();
    }
    RECOGNIZERS.fetch_add(1, Ordering::SeqCst);
    Box::into_raw(Box::new(Recognizer {
        mode: 0,
        json: CString::new(format!(
            r#"{{"text":"hello buddy","spk":[{}],"spk_frames":100}}"#,
            vec!["0.25"; 128].join(",")
        ))
        .unwrap(),
    }))
    .cast()
}
#[no_mangle]
pub unsafe extern "C" fn vosk_model_free(value: *mut c_void) {
    assert_eq!(RECOGNIZERS.load(Ordering::SeqCst), 0);
    assert_eq!(SPEAKERS.load(Ordering::SeqCst), 0);
    drop(Box::from_raw(value.cast::<String>()));
    MODELS.fetch_sub(1, Ordering::SeqCst);
}
#[no_mangle]
pub unsafe extern "C" fn vosk_spk_model_free(value: *mut c_void) {
    assert_eq!(RECOGNIZERS.load(Ordering::SeqCst), 0);
    drop(Box::from_raw(value.cast::<u8>()));
    SPEAKERS.fetch_sub(1, Ordering::SeqCst);
}
#[no_mangle]
pub unsafe extern "C" fn vosk_recognizer_free(value: *mut c_void) {
    drop(Box::from_raw(value.cast::<Recognizer>()));
    RECOGNIZERS.fetch_sub(1, Ordering::SeqCst);
}
#[no_mangle]
pub extern "C" fn vosk_recognizer_set_words(_: *mut c_void, words: c_int) {
    assert_eq!(words, 1);
    WORDS.fetch_add(1, Ordering::SeqCst);
}
#[no_mangle]
pub unsafe extern "C" fn vosk_recognizer_accept_waveform(
    value: *mut c_void,
    pcm: *const c_char,
    length: c_int,
) -> c_int {
    assert!((2..=4096).contains(&length));
    let recognizer = &mut *value.cast::<Recognizer>();
    recognizer.mode = *pcm.cast::<u8>();
    match recognizer.mode {
        0 => 0,
        1..=3 => 1,
        _ => -1,
    }
}
#[no_mangle]
pub unsafe extern "C" fn vosk_recognizer_result(value: *mut c_void) -> *const c_char {
    let recognizer = &mut *value.cast::<Recognizer>();
    match recognizer.mode {
        2 => ptr::null(),
        3 => {
            recognizer.json = CString::new("x".repeat(65_537)).unwrap();
            recognizer.json.as_ptr()
        }
        _ => recognizer.json.as_ptr(),
    }
}
#[cfg_attr(missing_symbols, export_name = "fixture_missing_vosk_recognizer_reset")]
#[cfg_attr(not(missing_symbols), no_mangle)]
pub unsafe extern "C" fn vosk_recognizer_reset(value: *mut c_void) {
    (*value.cast::<Recognizer>()).mode = 0;
    RESETS.fetch_add(1, Ordering::SeqCst);
}

#[repr(C)]
pub struct AudioChunk {
    samples: *const f32,
    num_samples: usize,
    sample_rate: c_int,
    is_last: bool,
    phonemes: *const u32,
    num_phonemes: usize,
    phoneme_ids: *const c_int,
    num_phoneme_ids: usize,
    alignments: *const c_int,
    num_alignments: usize,
}
struct Voice {
    mode: String,
    step: usize,
    samples: Vec<f32>,
}
#[no_mangle]
pub unsafe extern "C" fn piper_create(
    model: *const c_char,
    config: *const c_char,
    data: *const c_char,
) -> *mut c_void {
    assert!(config.is_null());
    assert_eq!(text(data), "test-data");
    if text(model) == "create-fail" {
        return ptr::null_mut();
    }
    VOICES.fetch_add(1, Ordering::SeqCst);
    Box::into_raw(Box::new(Voice {
        mode: String::new(),
        step: 0,
        samples: vec![-2.0, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0],
    }))
    .cast()
}
#[no_mangle]
pub unsafe extern "C" fn piper_free(value: *mut c_void) {
    drop(Box::from_raw(value.cast::<Voice>()));
    VOICES.fetch_sub(1, Ordering::SeqCst);
    FREES.fetch_add(1, Ordering::SeqCst);
}
#[no_mangle]
pub unsafe extern "C" fn piper_synthesize_start(
    value: *mut c_void,
    input: *const c_char,
    options: *const c_void,
) -> c_int {
    assert!(options.is_null());
    let voice = &mut *value.cast::<Voice>();
    voice.mode = text(input);
    if voice.mode == "start-fail" {
        1
    } else {
        0
    }
}
#[cfg_attr(missing_symbols, export_name = "fixture_missing_piper_synthesize_next")]
#[cfg_attr(not(missing_symbols), no_mangle)]
pub unsafe extern "C" fn piper_synthesize_next(
    value: *mut c_void,
    chunk: *mut AudioChunk,
) -> c_int {
    let voice = &mut *value.cast::<Voice>();
    if voice.mode == "next-fail" {
        return -1;
    }
    if voice.mode == "empty" || voice.step > 0 && voice.mode != "limit" {
        return 1;
    }
    if voice.mode == "nan" {
        voice.samples = vec![f32::NAN];
    }
    if voice.mode == "infinite" {
        voice.samples = vec![f32::INFINITY];
    }
    if voice.mode == "limit" {
        voice.samples = vec![0.0; 330_750];
    }
    *chunk = AudioChunk {
        samples: if voice.mode == "null" {
            ptr::null()
        } else {
            voice.samples.as_ptr()
        },
        num_samples: if voice.mode == "oversized" {
            661_501
        } else {
            voice.samples.len()
        },
        sample_rate: if voice.mode == "wrong-rate" {
            16000
        } else {
            22050
        },
        is_last: voice.mode == "last" || voice.mode == "done",
        phonemes: ptr::null(),
        num_phonemes: 0,
        phoneme_ids: ptr::null(),
        num_phoneme_ids: 0,
        alignments: ptr::null(),
        num_alignments: 0,
    };
    voice.step += 1;
    // Real libpiper: the final chunk comes with PIPER_DONE rather than before it.
    if voice.mode == "done" {
        1
    } else {
        0
    }
}
