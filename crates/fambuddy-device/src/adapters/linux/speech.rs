//! Native libpiper C ABI; synthesis runs in a bounded child process, never an interpreter.
//! ABI: https://github.com/OHF-Voice/piper1-gpl/blob/main/libpiper/include/piper.h
use crate::Result;
use libloading::Library;
use std::{
    ffi::{c_char, c_int, c_void, CString},
    io::Write,
    path::Path,
    ptr,
};

#[repr(C)]
struct AudioChunk {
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

type Free = unsafe extern "C" fn(*mut c_void);
struct Synthesizer {
    pointer: *mut c_void,
    free: Free,
}
impl Drop for Synthesizer {
    fn drop(&mut self) {
        // SAFETY: pointer is a non-null owned Piper synthesizer, freed exactly once.
        unsafe { (self.free)(self.pointer) }
    }
}

pub fn synthesize(model: &Path, text: &str, output: &mut impl Write) -> Result<()> {
    synthesize_with_data(
        model,
        text,
        Path::new("/opt/fambuddy/share/espeak-ng-data"),
        output,
    )
}

pub fn synthesize_with_data(
    model: &Path,
    text: &str,
    data: &Path,
    output: &mut impl Write,
) -> Result<()> {
    synthesize_library(Path::new("libpiper.so"), model, text, data, output)
}

/// Load an explicit native Piper ABI with a configured phonemizer data directory.
pub fn synthesize_library(
    library: &Path,
    model: &Path,
    text: &str,
    data: &Path,
    output: &mut impl Write,
) -> Result<()> {
    if text.trim().is_empty() || text.len() > 8000 {
        return Err("Invalid authorized speech".into());
    }
    let model = CString::new(model.as_os_str().as_encoded_bytes())?;
    let text = CString::new(text)?;
    let data = CString::new(data.as_os_str().as_encoded_bytes())?;
    // SAFETY: signatures and struct layout match libpiper's C API. Library stays
    // alive until Synthesizer is dropped; chunk samples are copied immediately.
    unsafe {
        let library = Library::new(library)?;
        let create = library.get::<unsafe extern "C" fn(
            *const c_char,
            *const c_char,
            *const c_char,
        ) -> *mut c_void>(b"piper_create\0")?;
        let free = *library.get::<Free>(b"piper_free\0")?;
        let start =
            library
                .get::<unsafe extern "C" fn(*mut c_void, *const c_char, *const c_void) -> c_int>(
                    b"piper_synthesize_start\0",
                )?;
        let next = library.get::<unsafe extern "C" fn(*mut c_void, *mut AudioChunk) -> c_int>(
            b"piper_synthesize_next\0",
        )?;
        let pointer = create(model.as_ptr(), ptr::null(), data.as_ptr());
        if pointer.is_null() {
            return Err("Offline voice unavailable".into());
        }
        let voice = Synthesizer { pointer, free };
        if start(voice.pointer, text.as_ptr(), ptr::null()) != 0 {
            return Err("Offline synthesis failed".into());
        }
        let mut emitted = 0usize;
        loop {
            let mut chunk: AudioChunk = std::mem::zeroed();
            // libpiper returns PIPER_DONE (1) with the final chunk still in it, so a
            // one-sentence phrase arrives entirely in the "done" call.
            let done = match next(voice.pointer, &mut chunk) {
                1 => true,
                0 => false,
                _ => return Err("Offline synthesis failed".into()),
            };
            if done && chunk.num_samples == 0 {
                return Ok(());
            }
            if chunk.sample_rate != 22050
                || chunk.num_samples > 22050 * 30
                || chunk.samples.is_null()
            {
                return Err("Invalid offline audio".into());
            }
            emitted = emitted
                .checked_add(chunk.num_samples)
                .ok_or("Offline audio overflow")?;
            if emitted > 22050 * 30 {
                return Err("Offline audio exceeds deadline".into());
            }
            let samples = std::slice::from_raw_parts(chunk.samples, chunk.num_samples);
            for sample in samples {
                if !sample.is_finite() {
                    return Err("Invalid offline sample".into());
                }
                output.write_all(
                    &((sample.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes(),
                )?;
            }
            output.flush()?;
            if done || chunk.is_last {
                return Ok(());
            }
        }
    }
}
