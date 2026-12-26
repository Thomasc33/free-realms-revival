//! Reads an MP3, Ogg Vorbis or WAV file out of the packs while it plays. The formats are
//! Symphonia's work; nothing here holds more of a file than a few packets.
use fr_assets::{Error, Packs, Result};
use std::{
    io::{Read, Seek, SeekFrom},
    sync::Arc,
};
use symphonia::core::{
    codecs::audio::{AudioDecoder, AudioDecoderOptions},
    errors::Error as DecodeError,
    formats::{FormatOptions, FormatReader, TrackType, probe::Hint},
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
};

struct PackFile {
    packs: Arc<Packs>,
    name: String,
    at: u32,
    size: u32,
}

impl Read for PackFile {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let read = self.packs.read_part(&self.name, self.at, into).map_err(std::io::Error::other)?;
        self.at += read as u32;
        Ok(read)
    }
}

impl Seek for PackFile {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let to = match to {
            SeekFrom::Start(at) => i64::try_from(at).unwrap_or(i64::MAX),
            SeekFrom::End(by) => i64::from(self.size).saturating_add(by),
            SeekFrom::Current(by) => i64::from(self.at).saturating_add(by),
        };
        if to < 0 {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        self.at = to.min(self.size.into()) as u32;
        Ok(self.at.into())
    }
}

impl MediaSource for PackFile {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.size.into())
    }
}

/// An open sound file.
pub struct Decoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    pub rate: u32,
    samples: Vec<f32>,
    frames: Vec<[f32; 2]>,
    /// Packets in a row that could not be read.
    damaged: u32,
}

impl Decoder {
    pub fn open(packs: &Arc<Packs>, name: &str) -> Result<Self> {
        let size = packs.size(name).ok_or_else(|| Error::Missing(name.into()))?;
        // What the app has not downloaded is a hole, which reads as zeros. Some whole files begin with a
        // few hundred of them.
        let mut start = [0; 4096];
        let read = packs.read_part(name, 0, &mut start)?;
        if start[..read].iter().all(|byte| *byte == 0) {
            return Err(Error::Missing(name.into()));
        }
        let unreadable = |_| Error::Invalid("sound");
        let file = PackFile { packs: packs.clone(), name: name.into(), at: 0, size };
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some((_, extension)) = name.rsplit_once('.') {
            hint.with_extension(extension);
        }
        let format = symphonia::default::get_probe()
            .probe(&hint, stream, FormatOptions::default(), MetadataOptions::default())
            .map_err(unreadable)?;
        let track = format.default_track(TrackType::Audio).ok_or(Error::Invalid("sound"))?;
        let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or(Error::Invalid("sound"))?;
        let rate = params.sample_rate.unwrap_or(0);
        if !(4_000..=192_000).contains(&rate) {
            return Err(Error::Invalid("sound"));
        }
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(unreadable)?;
        let track = track.id;
        Ok(Self { format, decoder, track, rate, samples: Vec::new(), frames: Vec::new(), damaged: 0 })
    }

    /// The next piece, left and right; `None` at the end. Damage is skipped, and ends it if it goes on.
    pub fn next(&mut self) -> Option<&[[f32; 2]]> {
        const ENOUGH_DAMAGE: u32 = 50;
        while self.damaged < ENOUGH_DAMAGE {
            let packet = match self.format.next_packet() {
                Ok(packet) => packet?,
                Err(DecodeError::DecodeError(_)) => {
                    self.damaged += 1;
                    continue;
                }
                Err(_) => return None,
            };
            if packet.track_id != self.track {
                self.damaged += 1;
                continue;
            }
            let Ok(sound) = self.decoder.decode(&packet) else {
                self.damaged += 1;
                continue;
            };
            let channels = sound.spec().channels().count();
            if sound.frames() == 0 || channels == 0 {
                self.damaged += 1;
                continue;
            }
            self.samples.resize(sound.samples_interleaved(), 0.0);
            sound.copy_to_slice_interleaved(&mut self.samples);
            self.damaged = 0;
            self.frames.clear();
            let clean = |s: f32| if s.is_finite() { s.clamp(-1.5, 1.5) } else { 0.0 };
            self.frames.extend(self.samples.chunks_exact(channels).map(|frame| {
                [clean(frame[0]), clean(*frame.get(1).unwrap_or(&frame[0]))]
            }));
            return Some(&self.frames);
        }
        None
    }
}
