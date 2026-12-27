//! The sound of a recording or video as the 16 kHz mono WAV file the speech engines read.
//!
//! Most files need nothing but this program. Windows plays some more kinds itself, and FFmpeg
//! helps with the rest when it is installed. A phone has Android's own decoders for all of this.
use anyhow::{Context, Result};
use std::path::Path;
use std::process::{Command, Stdio};
use symphonia::core::{
    codecs::audio::{well_known::CODEC_ID_OPUS, AudioDecoderOptions},
    errors::Error,
    formats::{probe::Hint, FormatOptions, TrackType},
    io::MediaSourceStream,
    meta::MetadataOptions,
};

const RATE: f64 = 16_000.0;
/// Fourteen hours.
const MOST_SAMPLES: u64 = 16_000 * 3600 * 14;
/// What the file dialog offers.
pub const AUDIO: &[&str] = &[
    "wav", "mp3", "m4a", "m4b", "aac", "flac", "ogg", "oga", "opus", "wma", "aif", "aiff", "caf",
    "amr", "ac3",
];
pub const VIDEO: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "mpg", "mpeg", "ts", "mts", "m2ts", "3gp",
    "flv", "ogv",
];

const SILENT: &str = "This file has no sound";

/// Writes the sound of any recording or video to `to`. The times stay those of the video.
pub fn to_wav(from: &Path, to: &Path) -> Result<()> {
    // The decoder gives up with a panic on some damaged files.
    let own = std::panic::catch_unwind(|| decode(from, to))
        .unwrap_or_else(|_| anyhow::bail!("This recording cannot be read"));
    let Err(error) = own else { return Ok(()) };
    #[cfg(windows)]
    match windows_media::decode(from, to) {
        Ok(()) => return Ok(()),
        Err(error) => tracing::info!(error = %format!("{error:#}"), "Windows cannot play this"),
    }
    match ffmpeg(from, to) {
        true => Ok(()),
        false if error.to_string() == SILENT => Err(error),
        false => Err(error).context("The sound could not be read. FFmpeg can help when installed"),
    }
}

fn decode(from: &Path, to: &Path) -> Result<()> {
    let source = MediaSourceStream::new(Box::new(std::fs::File::open(from)?), Default::default());
    let mut hint = Hint::new();
    if let Some(end) = from.extension().and_then(|end| end.to_str()) {
        hint.with_extension(end);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            source,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .context("This recording cannot be read")?;
    let track = format.default_track(TrackType::Audio).context(SILENT)?;
    let (id, time_base) = (track.id, track.time_base);
    let kind = track.codec_params.as_ref().and_then(|kind| kind.audio());
    let kind = kind.context(SILENT)?;
    let unknown = "This kind of recording is not supported";
    let opus = kind.codec == CODEC_ID_OPUS;
    let stereo = kind.channels.as_ref().is_none_or(|all| all.count() <= 2);
    anyhow::ensure!(!opus || stereo, unknown);
    // Opus gives any of its rates and mixes the sides itself.
    let mut decoder: Decoder = if opus {
        Decoder::Opus(Box::new(
            opus_rs::OpusDecoder::new(RATE as i32, 1).map_err(anyhow::Error::msg)?,
        ))
    } else {
        let codecs = symphonia::default::get_codecs();
        let options = AudioDecoderOptions::default();
        Decoder::Other(codecs.make_audio_decoder(kind, &options).context(unknown)?)
    };
    let mut sound = Sound::create(to)?;
    sound.late = mp4_delay(from).unwrap_or(0.0);
    let mut samples = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            // The end is missing in a recording that was cut off.
            Err(Error::IoError(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                break
            }
            Err(error) => return Err(error).context("Reading the recording"),
        };
        if packet.track_id != id {
            continue;
        }
        if let Some(time) = time_base.and_then(|base| base.calc_time(packet.pts)) {
            sound.wait_for(time.as_secs_f64())?;
        }
        match &mut decoder {
            Decoder::Opus(decoder) => {
                samples.resize(16 * 120, 0.0);
                // One damaged packet is a moment of silence.
                let count = decoder.decode(&packet.data, 16 * 120, &mut samples);
                sound.add(&samples[..count.unwrap_or(0)], 1, RATE)?;
            }
            Decoder::Other(decoder) => match decoder.decode(&packet) {
                Ok(piece) => {
                    samples.resize(piece.samples_interleaved(), 0.0);
                    piece.copy_to_slice_interleaved(&mut samples);
                    let spec = piece.spec();
                    sound.add(&samples, spec.channels().count(), f64::from(spec.rate()))?;
                }
                Err(Error::DecodeError(_)) => {}
                Err(error) => return Err(error).context("Reading the recording"),
            },
        }
    }
    sound.finish()
}

enum Decoder {
    Opus(Box<opus_rs::OpusDecoder>),
    Other(Box<dyn symphonia::core::codecs::audio::AudioDecoder>),
}

/// The seconds a video in an MP4 file plays before its sound begins, which the reader of these
/// files leaves out: the length of an empty first entry in the edit list of the sound.
fn mp4_delay(from: &Path) -> Option<f64> {
    use std::io::{Read, Seek, SeekFrom};
    /// The content of the boxes with this name, one after the other.
    fn boxes<'a>(mut all: &'a [u8], name: &'a [u8; 4]) -> impl Iterator<Item = &'a [u8]> {
        std::iter::from_fn(move || loop {
            let size = u32::from_be_bytes(*all.first_chunk()?) as usize;
            let (this, rest) = all.split_at_checked(size.max(8))?;
            all = rest;
            if &this[4..8] == name {
                return Some(&this[8..]);
            }
        })
    }
    let number = |all: &[u8], at: usize| Some(u32::from_be_bytes(*all.get(at..)?.first_chunk()?));
    let mut file = std::fs::File::open(from).ok()?;
    let mut moov = Vec::new();
    loop {
        let mut head = [0; 16];
        file.read_exact(&mut head[..8]).ok()?;
        let (mut size, mut read) = (u64::from(number(&head, 0)?), 8);
        if size == 1 {
            file.read_exact(&mut head[8..]).ok()?;
            (size, read) = (u64::from_be_bytes(*head.last_chunk()?), 16);
        }
        let size = size.checked_sub(read)?;
        if &head[4..8] == b"moov" {
            file.take(size.min(64 * 1024 * 1024))
                .read_to_end(&mut moov)
                .ok()?;
            break;
        }
        // The first box names the kind of file.
        if file.stream_position().ok()? <= 16 && &head[4..8] != b"ftyp" {
            return None;
        }
        file.seek(SeekFrom::Current(size.try_into().ok()?)).ok()?;
    }
    // Version 1 of a box has times of eight bytes.
    let head = boxes(&moov, b"mvhd").next()?;
    let scale = number(head, if head.first()? == &1 { 20 } else { 12 })?;
    let track = boxes(&moov, b"trak").find(|track| {
        let media = boxes(track, b"mdia").next().unwrap_or_default();
        boxes(media, b"hdlr").any(|kind| kind.get(8..12) == Some(b"soun"))
    })?;
    let edits = boxes(boxes(track, b"edts").next()?, b"elst").next()?;
    let (length, begins) = match edits.first()? {
        1 => (number(edits, 12)?, number(edits, 16)?),
        _ => (number(edits, 8)?, number(edits, 12)?),
    };
    (begins == u32::MAX && scale > 0).then(|| f64::from(length) / f64::from(scale))
}

/// The file that is written.
struct Sound {
    out: hound::WavWriter<std::io::BufWriter<std::fs::File>>,
    mixer: Mixer,
    written: u64,
    /// Seconds before the sound begins that its own times leave out.
    late: f64,
}
impl Sound {
    fn create(to: &Path) -> Result<Self> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: RATE as u32,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        Ok(Self {
            out: hound::WavWriter::create(to, spec)?,
            mixer: Mixer::default(),
            written: 0,
            late: 0.0,
        })
    }

    /// The sound of a video can begin late or have holes. Silence there keeps the times right.
    fn wait_for(&mut self, seconds: f64) -> Result<()> {
        let missing = (seconds + self.late) * RATE - self.written as f64;
        // Damaged files name any time.
        if (RATE / 10.0..RATE * 3600.0).contains(&missing) {
            for _ in 0..missing as u64 {
                self.out.write_sample(0_i16)?;
            }
            self.written += missing as u64;
        }
        Ok(())
    }

    fn add(&mut self, samples: &[f32], channels: usize, rate: f64) -> Result<()> {
        anyhow::ensure!(self.written < MOST_SAMPLES, "This recording is too long");
        // A damaged file can say that one sample lasts a second.
        anyhow::ensure!(
            (2_000.0..=768_000.0).contains(&rate),
            "This recording cannot be read"
        );
        let channels = channels.max(1);
        for frame in samples.chunks_exact(channels) {
            let mono = frame.iter().sum::<f32>() / channels as f32;
            let (out, written) = (&mut self.out, &mut self.written);
            self.mixer.push(mono, rate, |sample| {
                *written += 1;
                out.write_sample((sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16)
            })?;
        }
        Ok(())
    }

    fn finish(self) -> Result<()> {
        anyhow::ensure!(self.written > 0, SILENT);
        Ok(self.out.finalize()?)
    }
}

/// Averages down to the target rate, which also removes the highest tones, and interpolates up.
#[derive(Default)]
struct Mixer {
    sum: f64,
    weight: f64,
    last: f32,
    ahead: f64,
}
impl Mixer {
    fn push<E>(
        &mut self,
        sample: f32,
        rate: f64,
        mut write: impl FnMut(f32) -> Result<(), E>,
    ) -> Result<(), E> {
        if rate <= RATE {
            let step = rate / RATE;
            while self.ahead < 1.0 {
                write(self.last + (sample - self.last) * self.ahead as f32)?;
                self.ahead += step;
            }
            self.ahead -= 1.0;
            self.last = sample;
            return Ok(());
        }
        let span = rate / RATE;
        let mut left = 1.0;
        while self.weight + left >= span {
            let part = span - self.weight;
            write(((self.sum + f64::from(sample) * part) / span) as f32)?;
            left -= part;
            (self.sum, self.weight) = (0.0, 0.0);
        }
        self.sum += f64::from(sample) * left;
        self.weight += left;
        Ok(())
    }
}

/// What Windows itself can play, such as WMA, AVI and Dolby sound.
#[cfg(windows)]
mod windows_media {
    use super::Sound;
    use anyhow::{Context, Result};
    use std::path::Path;
    use windows::core::HSTRING;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    pub fn decode(from: &Path, to: &Path) -> Result<()> {
        // A thread of its own, because the caller's may belong to a window.
        std::thread::scope(|scope| {
            let work = scope.spawn(|| unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
                let result = MFStartup(MF_VERSION, MFSTARTUP_LITE)
                    .map_err(anyhow::Error::from)
                    .and_then(|()| {
                        let result = read(from, to);
                        let _ = MFShutdown();
                        result
                    });
                CoUninitialize();
                result
            });
            work.join()
                .map_err(|_| anyhow::anyhow!("reading stopped"))?
        })
    }

    unsafe fn read(from: &Path, to: &Path) -> Result<()> {
        const SOUND: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        let from = std::path::absolute(from)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(from.as_path()), None)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(SOUND, true)?;
        let wanted = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
        reader.SetCurrentMediaType(SOUND, None, &wanted)?;
        let mut sound = Sound::create(to)?;
        let mut samples = Vec::new();
        let mut first = None;
        loop {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            reader.ReadSample(
                SOUND,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
            let Some(sample) = sample else { continue };
            // It can change in the middle, so every piece is asked.
            let kind = reader.GetCurrentMediaType(SOUND)?;
            let channels = kind.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?;
            let rate = kind.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
            // Streams recorded from television count from any moment.
            let first = *first.get_or_insert(time);
            sound.wait_for((time - first) as f64 / 1e7)?;
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut data, mut bytes) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut data, None, Some(&mut bytes))?;
            let raw = std::slice::from_raw_parts(data, bytes as usize);
            samples.clear();
            samples.extend(
                raw.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&four| f32::from_le_bytes(four)),
            );
            buffer.Unlock()?;
            sound.add(&samples, channels as usize, f64::from(rate))?;
        }
        sound.finish().context("Windows found no sound")
    }
}

/// Whether FFmpeg is installed and could read it.
fn ffmpeg(from: &Path, to: &Path) -> bool {
    let mut command = Command::new("ffmpeg");
    command
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-y",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
        ])
        .arg(from)
        // Silence where the sound begins late or has holes, as above.
        .args([
            "-vn",
            "-af",
            "aresample=16000:async=1:first_pts=0",
            "-ac",
            "1",
        ])
        .args(["-t", "50400", "-c:a", "pcm_s16le", "-f", "wav"])
        .arg(to)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.status().is_ok_and(|status| status.success())
        && hound::WavReader::open(to).is_ok_and(|wav| wav.duration() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_rate_becomes_sixteen_thousand_samples_a_second() {
        for rate in [8_000, 16_000, 22_050, 44_100, 48_000] {
            let mut mixer = Mixer::default();
            let mut count = 0;
            for i in 0..rate {
                let tone = (i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.5;
                mixer
                    .push(tone, f64::from(rate), |sample| {
                        assert!(sample.abs() < 0.51);
                        count += 1;
                        Ok::<_, ()>(())
                    })
                    .unwrap();
            }
            assert!((15_998..=16_002).contains(&count), "{rate}: {count}");
        }
    }
    /// Half downloaded, renamed or damaged recordings give text or an error, and never a crash.
    #[test]
    fn damaged_recordings_do_not_crash() {
        let folder = std::env::temp_dir().join(format!("smalltalkai-bad-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let good = folder.join("good.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut wav = hound::WavWriter::create(&good, spec).unwrap();
        (0..4000).for_each(|i| wav.write_sample((i % 300) as i16 * 90).unwrap());
        wav.finalize().unwrap();
        let good = std::fs::read(good).unwrap();
        let mut seed = 7u64;
        let mut random = |below: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % below
        };
        let (damaged, out) = (folder.join("in"), folder.join("out.wav"));
        for round in 0..600 {
            let mut bytes = good.clone();
            match round % 4 {
                0 => bytes.truncate(random(good.len())),
                // The beginning says what the rest means.
                1 => (0..3).for_each(|_| bytes[random(44)] = random(256) as u8),
                2 => {
                    let at = random(11) * 4;
                    bytes[at..at + 4].copy_from_slice(&[[0; 4], [255; 4]][random(2)]);
                }
                _ => bytes = (0..random(3000)).map(|_| random(256) as u8).collect(),
            }
            let from = damaged.with_extension(AUDIO[round / 4 % AUDIO.len()]);
            std::fs::write(&from, bytes).unwrap();
            let _ = std::panic::catch_unwind(|| decode(&from, &out));
            let size = out.metadata().map_or(0, |file| file.len());
            assert!(size < 4_000_000, "round {round} made {size} bytes");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn sound_that_begins_late_in_an_mp4_is_noticed() {
        let make = |name: &[u8; 4], inside: &[u8]| {
            [&(inside.len() as u32 + 8).to_be_bytes()[..], name, inside].concat()
        };
        let numbers = |all: &[u32]| all.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<_>>();
        let track = |kind: &[u8; 4], edits: &[u32]| {
            let kind = make(b"hdlr", &[&[0; 8][..], kind, &[0; 12]].concat());
            let edits = make(b"edts", &make(b"elst", &numbers(edits)));
            make(b"trak", &[edits, make(b"mdia", &kind)].concat())
        };
        let video = track(b"vide", &[0, 1, 9000, u32::MAX, 0]);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.mp4");
        for (edits, late) in [
            (
                &[0, 2, 2500, u32::MAX, 0x10000, 5000, 0, 0x10000][..],
                Some(2.5),
            ),
            (&[0, 1, 5000, 1024, 0x10000], None),
            (
                &[1 << 24, 1, 0, 1500, u32::MAX, u32::MAX, 0x10000],
                Some(1.5),
            ),
        ] {
            let head = make(b"mvhd", &numbers(&[0, 0, 0, 1000, 9000]));
            let moov = make(
                b"moov",
                &[head, video.clone(), track(b"soun", edits)].concat(),
            );
            let file = [make(b"ftyp", b"isom"), make(b"mdat", &[7; 99]), moov].concat();
            std::fs::write(&path, &file).unwrap();
            assert_eq!(mp4_delay(&path), late);
            for end in 0..file.len() {
                std::fs::write(&path, &file[..end]).unwrap();
                let _ = mp4_delay(&path);
            }
        }
    }
    #[test]
    fn a_wav_file_is_converted() {
        let folder = tempfile::tempdir().unwrap();
        let (from, to) = (folder.path().join("in.wav"), folder.path().join("out.wav"));
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut out = hound::WavWriter::create(&from, spec).unwrap();
        for _ in 0..48_000 {
            out.write_sample(8_000i16).unwrap();
            out.write_sample(8_000i16).unwrap();
        }
        out.finalize().unwrap();
        decode(&from, &to).unwrap();
        let wav = hound::WavReader::open(&to).unwrap();
        assert_eq!((wav.spec().sample_rate, wav.spec().channels), (16_000, 1));
        assert!((15_990..=16_010).contains(&wav.duration()));
    }
}
