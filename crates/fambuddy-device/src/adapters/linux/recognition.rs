//! Native Vosk C ABI. This module is included only by the Linux feature/OS gate.
//! ABI: https://github.com/alphacep/vosk-api/blob/master/src/vosk_api.h
use crate::Result;
use libloading::Library;
use std::{
    ffi::{c_char, c_float, c_int, c_void, CStr, CString},
    path::Path,
};

type Free = unsafe extern "C" fn(*mut c_void);
type Accept = unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_int;
type Json = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type Reset = unsafe extern "C" fn(*mut c_void);

pub struct VoskRecognizer {
    recognizer: *mut c_void,
    model: *mut c_void,
    speaker: *mut c_void,
    free_recognizer: Free,
    free_model: Free,
    free_speaker: Free,
    accept: Accept,
    result: Json,
    reset: Reset,
    // Must outlive every function pointer and native object.
    _library: Library,
}

impl VoskRecognizer {
    pub fn open(model: &Path, speaker_model: &Path) -> Result<Self> {
        Self::open_library(Path::new("libvosk.so"), model, speaker_model)
    }

    /// Load an explicitly installed Vosk ABI library, retaining its lifetime.
    pub fn open_library(library: &Path, model: &Path, speaker_model: &Path) -> Result<Self> {
        let model_path = CString::new(model.as_os_str().as_encoded_bytes())?;
        let speaker_path = CString::new(speaker_model.as_os_str().as_encoded_bytes())?;
        // SAFETY: only the installed native ABI is loaded; all symbol signatures
        // match vosk_api.h and the Library stays owned until after native frees.
        unsafe {
            let library = Library::new(library)?;
            let log = library.get::<unsafe extern "C" fn(c_int)>(b"vosk_set_log_level\0")?;
            log(-1);
            let new_model = library
                .get::<unsafe extern "C" fn(*const c_char) -> *mut c_void>(b"vosk_model_new\0")?;
            let new_speaker = library.get::<unsafe extern "C" fn(*const c_char) -> *mut c_void>(
                b"vosk_spk_model_new\0",
            )?;
            let new_recognizer =
                library
                    .get::<unsafe extern "C" fn(*mut c_void, c_float, *mut c_void) -> *mut c_void>(
                        b"vosk_recognizer_new_spk\0",
                    )?;
            let words = library
                .get::<unsafe extern "C" fn(*mut c_void, c_int)>(b"vosk_recognizer_set_words\0")?;
            let free_model = *library.get::<Free>(b"vosk_model_free\0")?;
            let free_speaker = *library.get::<Free>(b"vosk_spk_model_free\0")?;
            let free_recognizer = *library.get::<Free>(b"vosk_recognizer_free\0")?;
            let accept = *library.get::<Accept>(b"vosk_recognizer_accept_waveform\0")?;
            let result = *library.get::<Json>(b"vosk_recognizer_result\0")?;
            let reset = *library.get::<Reset>(b"vosk_recognizer_reset\0")?;
            let model = new_model(model_path.as_ptr());
            if model.is_null() {
                return Err("Recognition model unavailable".into());
            }
            let speaker = new_speaker(speaker_path.as_ptr());
            if speaker.is_null() {
                free_model(model);
                return Err("Speaker model unavailable".into());
            }
            let recognizer = new_recognizer(model, 16000.0, speaker);
            if recognizer.is_null() {
                free_speaker(speaker);
                free_model(model);
                return Err("Recognizer unavailable".into());
            }
            words(recognizer, 1);
            Ok(Self {
                recognizer,
                model,
                speaker,
                free_recognizer,
                free_model,
                free_speaker,
                accept,
                result,
                reset,
                _library: library,
            })
        }
    }

    pub fn accept(&mut self, pcm: &[u8]) -> Result<Option<Vec<u8>>> {
        if pcm.is_empty() || pcm.len() > 4096 || !pcm.len().is_multiple_of(2) {
            return Err("Invalid capture frame".into());
        }
        // SAFETY: recognizer remains valid, PCM is contiguous and bounded, and
        // returned JSON is copied before the recognizer can mutate its storage.
        unsafe {
            match (self.accept)(self.recognizer, pcm.as_ptr().cast(), pcm.len() as c_int) {
                0 => Ok(None),
                1 => {
                    let result = (self.result)(self.recognizer);
                    if result.is_null() {
                        return Err("Recognition result unavailable".into());
                    }
                    let bytes = CStr::from_ptr(result).to_bytes();
                    if bytes.len() > 65_536 {
                        return Err("Recognition result exceeds limit".into());
                    }
                    Ok(Some(bytes.to_vec()))
                }
                _ => Err("Recognition failed".into()),
            }
        }
    }

    pub fn reset(&mut self) {
        // SAFETY: owned recognizer is valid until Drop and never concurrently used.
        unsafe { (self.reset)(self.recognizer) }
    }
}

impl Drop for VoskRecognizer {
    fn drop(&mut self) {
        // SAFETY: each object was constructed by this library and is freed once,
        // in dependency order, before the library itself is unloaded.
        unsafe {
            (self.free_recognizer)(self.recognizer);
            (self.free_speaker)(self.speaker);
            (self.free_model)(self.model);
        }
    }
}
