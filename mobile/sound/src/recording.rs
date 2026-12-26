//! What would be heard, in a WAV file: 16 bit, two channels.
use std::{
    fs::File,
    io::{BufWriter, Result, Seek, SeekFrom, Write},
    path::Path,
};

pub struct Recording {
    file: BufWriter<File>,
    samples: u32,
}

impl Recording {
    pub const RATE: u32 = 48_000;

    pub fn create(path: &Path) -> Result<Self> {
        let mut recording = Self { file: BufWriter::new(File::create(path)?), samples: 0 };
        recording.head()?;
        Ok(recording)
    }

    fn head(&mut self) -> Result<()> {
        let size = self.samples.saturating_mul(2);
        let file = &mut self.file;
        file.write_all(b"RIFF")?;
        file.write_all(&size.saturating_add(36).to_le_bytes())?;
        file.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x02\0")?;
        file.write_all(&Self::RATE.to_le_bytes())?;
        file.write_all(&(Self::RATE * 4).to_le_bytes())?;
        file.write_all(b"\x04\0\x10\0data")?;
        file.write_all(&size.to_le_bytes())
    }

    /// Left and right in turn, from -1 to 1.
    pub fn write(&mut self, samples: &[f32]) -> Result<()> {
        for sample in samples {
            self.file.write_all(&((sample * 32767.0) as i16).to_le_bytes())?;
        }
        self.samples = self.samples.saturating_add(samples.len() as u32);
        Ok(())
    }

    /// Say in the file how long it became. Dropping does it too.
    pub fn finish(&mut self) -> Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        self.head()?;
        self.file.seek(SeekFrom::End(0))?;
        self.file.flush()
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}
