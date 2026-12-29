//! Sound files of plain 16-bit samples with one channel.

pub const HEADER_BYTES: usize = 44;

/// What stands before `data_bytes` bytes of samples.
pub fn header(rate: u32, data_bytes: u32) -> [u8; HEADER_BYTES] {
    let mut header = [0; HEADER_BYTES];
    let mut at = 0;
    let mut put = |bytes: &[u8]| {
        header[at..at + bytes.len()].copy_from_slice(bytes);
        at += bytes.len();
    };
    put(b"RIFF");
    put(&(data_bytes + 36).to_le_bytes());
    put(b"WAVEfmt ");
    put(&16_u32.to_le_bytes());
    // Plain samples, one channel.
    put(&1_u16.to_le_bytes());
    put(&1_u16.to_le_bytes());
    put(&rate.to_le_bytes());
    put(&(rate * 2).to_le_bytes());
    put(&2_u16.to_le_bytes());
    put(&16_u16.to_le_bytes());
    put(b"data");
    put(&data_bytes.to_le_bytes());
    header
}

/// Rounded to the nearest step; cutting the rest off would add noise.
pub fn sample(value: f32) -> i16 {
    (value.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16
}

#[cfg(test)]
mod tests {
    #[test]
    fn another_program_can_read_it() {
        let samples = [0_i16, 1200, -1200];
        let mut file = super::header(16_000, 6).to_vec();
        file.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
        let mut wav = hound::WavReader::new(file.as_slice()).unwrap();
        assert_eq!((wav.spec().sample_rate, wav.spec().channels), (16_000, 1));
        let read: Vec<i16> = wav.samples().map(Result::unwrap).collect();
        assert_eq!(read, samples);
    }
}
