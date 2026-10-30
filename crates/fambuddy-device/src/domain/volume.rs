//! Software speaker volume for signed 16-bit little-endian PCM. The level is 0 to 100;
//! loudness follows its square so the slider feels even.
use std::io::Write;

pub const FULL: u8 = 100;

fn gain(level: u8) -> i32 {
    let level = i32::from(level.min(FULL));
    level * level
}

/// Scales whole samples in place; a trailing odd byte is left as it is.
pub fn scale(pcm: &mut [u8], level: u8) {
    if level >= FULL {
        return;
    }
    let gain = gain(level);
    for sample in pcm.as_chunks_mut::<2>().0 {
        let value = i32::from(i16::from_le_bytes(*sample));
        *sample = ((value * gain / 10_000) as i16).to_le_bytes();
    }
}

/// Scales PCM written through it, keeping a sample split across writes whole.
pub struct ScaledWriter<W: Write> {
    inner: W,
    level: u8,
    carry: Option<u8>,
}
impl<W: Write> ScaledWriter<W> {
    pub fn new(inner: W, level: u8) -> Self {
        Self {
            inner,
            level: level.min(FULL),
            carry: None,
        }
    }
}
impl<W: Write> Write for ScaledWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.level >= FULL {
            return self.inner.write(bytes);
        }
        if bytes.is_empty() {
            return Ok(0);
        }
        let mut pcm = Vec::with_capacity(bytes.len() + 1);
        pcm.extend(self.carry.take());
        pcm.extend_from_slice(bytes);
        if pcm.len() % 2 == 1 {
            self.carry = pcm.pop();
        }
        scale(&mut pcm, self.level);
        self.inner.write_all(&pcm)?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::{scale, ScaledWriter};
    use std::io::Write;

    fn pcm(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    #[test]
    fn scales_by_the_square_of_the_level() {
        let mut loud = pcm(&[10_000, -10_000, i16::MAX, i16::MIN]);
        let original = loud.clone();
        scale(&mut loud, 100);
        assert_eq!(loud, original);
        scale(&mut loud, 50);
        assert_eq!(loud, pcm(&[2_500, -2_500, 8_191, -8_192]));
        let mut silent = pcm(&[12_345]);
        scale(&mut silent, 0);
        assert_eq!(silent, pcm(&[0]));
        let mut odd = vec![0x10, 0x27, 0x7f];
        scale(&mut odd, 50);
        assert_eq!(odd, vec![0xc4, 0x09, 0x7f]);
    }

    #[test]
    fn keeps_samples_whole_across_writes() {
        let mut out = Vec::new();
        {
            let mut writer = ScaledWriter::new(&mut out, 50);
            let bytes = pcm(&[10_000, 20_000]);
            assert_eq!(writer.write(&bytes[..1]).unwrap(), 1);
            assert_eq!(writer.write(&bytes[1..3]).unwrap(), 2);
            assert_eq!(writer.write(&[]).unwrap(), 0);
            writer.write_all(&bytes[3..]).unwrap();
            writer.flush().unwrap();
        }
        assert_eq!(out, pcm(&[2_500, 5_000]));
        let mut loud = Vec::new();
        ScaledWriter::new(&mut loud, 200)
            .write_all(&pcm(&[7]))
            .unwrap();
        assert_eq!(loud, pcm(&[7]));
    }
}
