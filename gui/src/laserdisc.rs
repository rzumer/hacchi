//! Read one prepared CAV side. Media is local to the GUI and never part of a saved state.
use crate::audio::Samples;
use egui::{ColorImage, TextureHandle, TextureOptions, Ui};
use hacchi::laserdisc::{Playback, Side};
use hacchi::pc8001::CPU_FREQUENCY;
use jpeg_decoder::{Decoder, PixelFormat};
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub struct Disc {
    directory: PathBuf,
    pub side: Side,
    audio: Option<File>,
    pcm: Vec<u8>,
    picture: Option<(u32, TextureHandle)>,
}

impl Disc {
    pub fn open(path: &Path) -> io::Result<Self> {
        let directory =
            path.parent().ok_or_else(|| io::Error::other("Missing side directory"))?.to_owned();
        let mut header = String::new();
        File::open(path)?.take(64).read_to_string(&mut header)?;
        let mut fields = header.split_whitespace();
        let invalid = || io::Error::other("Invalid LaserDisc side. Choose side.ld from prepare.py");
        if fields.next() != Some("HACCHI-LD1") {
            return Err(invalid());
        }
        let frames = fields
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|n| (1..=99999).contains(n))
            .ok_or_else(invalid)?;
        let checksum =
            fields.next().and_then(|s| u32::from_str_radix(s, 16).ok()).ok_or_else(invalid)?;
        if fields.next().is_some() || header.len() == 64 {
            return Err(invalid());
        }
        let side = Side { frames, checksum };
        let audio = match File::open(directory.join("audio.pcm")) {
            Ok(file) => {
                let pairs = (u64::from(frames) * 48000 * 1001 + 15000) / 30000;
                if file.metadata()?.len() != pairs * 4 {
                    return Err(io::Error::other("The PCM length does not match the side"));
                }
                Some(file)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let disc = Self { directory, side, audio, pcm: Vec::new(), picture: None };
        disc.decode(1)?;
        Ok(disc)
    }

    fn decode(&self, frame: u32) -> io::Result<ColorImage> {
        let path = self.directory.join(format!("{frame:05}.jpg"));
        let mut decoder = Decoder::new(BufReader::new(File::open(path)?).take(4 << 20));
        decoder.set_max_decoding_buffer_size(720 * 480 * 3);
        decoder.read_info().map_err(io::Error::other)?;
        let info = decoder.info().ok_or_else(|| io::Error::other("Missing JPEG header"))?;
        if info.width > 720 || info.height > 480 || info.pixel_format != PixelFormat::RGB24 {
            return Err(io::Error::other("Expected an RGB JPEG up to 720 by 480"));
        }
        let rgb = decoder.decode().map_err(io::Error::other)?;
        Ok(ColorImage::from_rgb([info.width.into(), info.height.into()], &rgb))
    }

    pub fn show(&mut self, ui: &mut Ui, frame: Option<u32>) {
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 0.0, egui::Color32::BLACK);
        let Some(frame) = frame else { return };
        if self.picture.as_ref().is_none_or(|(index, _)| *index != frame) {
            let image = match self.decode(frame) {
                Ok(image) => image,
                Err(error) => {
                    ui.colored_label(egui::Color32::WHITE, format!("Frame {frame}: {error}"));
                    return;
                }
            };
            if let Some((index, texture)) = &mut self.picture {
                texture.set(image, TextureOptions::LINEAR);
                *index = frame;
            } else {
                self.picture =
                    Some((frame, ui.ctx().load_texture("LD-7000", image, TextureOptions::LINEAR)));
            }
        }
        let (_, texture) = self.picture.as_ref().unwrap();
        let size = texture.resolution_vec2();
        let scale = (rect.width() / size.x).min(rect.height() / size.y);
        ui.put(
            egui::Rect::from_center_size(rect.center(), size * scale),
            egui::Image::new(texture).fit_to_exact_size(size * scale),
        );
    }

    /// The transport clock sets the position on every update, including after a
    /// seek, a change of host sample rate or a period of muted playback.
    pub fn mix(
        &mut self,
        run: Playback,
        now: u64,
        rate: u32,
        output: &mut Samples,
    ) -> io::Result<()> {
        let Some(audio) = &mut self.audio else { return Ok(()) };
        let len = match output {
            Samples::Mono(m) => m.len(),
            Samples::Stereo(s) => s.len(),
        };
        // At the end of the buffer, work backwards to the first and last
        // samples the disc played. A seek or a pause can split a buffer.
        let rate = u64::from(rate);
        let before =
            |time| (now.saturating_sub(time) * rate / CPU_FREQUENCY).min(len as u64) as usize;
        let first = len - before(run.since);
        let end = len - before(run.until);
        if first >= end {
            return Ok(());
        }
        let source = |index: usize| {
            let elapsed = (now - run.since) * rate - (len - index) as u64 * CPU_FREQUENCY;
            (run.first_frame - 1) as f64 * 1001.0 * 48000.0 / 30000.0
                + elapsed as f64 * 48000.0 / (rate * CPU_FREQUENCY) as f64
        };
        let start = source(first) as u64;
        let limit = (u64::from(self.side.frames) * 48000 * 1001 + 15000) / 30000;
        let stop = (source(end - 1) as u64 + 2).min(limit);
        if start >= stop {
            return Ok(());
        }
        self.pcm.resize((stop - start) as usize * 4, 0);
        audio.seek(SeekFrom::Start(start * 4))?;
        audio.read_exact(&mut self.pcm)?;
        if let Samples::Mono(mono) = output {
            *output = Samples::Stereo(mono.iter().map(|&m| [m, m]).collect());
        }
        let Samples::Stereo(pairs) = output else { unreachable!() };
        for (i, pair) in pairs[first..end].iter_mut().enumerate() {
            let position = source(first + i) - start as f64;
            let at = (position as usize * 4).min(self.pcm.len() - 4);
            let next = (at + 4).min(self.pcm.len() - 4);
            for (channel, sample) in pair.iter_mut().enumerate() {
                let get = |pos: usize| {
                    let p = pos + 2 * channel;
                    f32::from(i16::from_le_bytes([self.pcm[p], self.pcm[p + 1]]))
                };
                *sample += (get(at) + position.fract() as f32 * (get(next) - get(at))) / 32768.0;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub fn test_side() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let image = image::RgbImage::from_pixel(8, 8, image::Rgb([255, 0, 0]));
    image.save(dir.path().join("00001.jpg")).unwrap();
    std::fs::write(dir.path().join("side.ld"), "HACCHI-LD1 1 1234").unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media() {
        let dir = test_side();
        let path = dir.path().join("side.ld");
        let mut disc = Disc::open(&path).unwrap();
        egui::Context::default()
            .run_ui(Default::default(), |ui| disc.show(ui, Some(1)))
            .textures_delta
            .clear();
        assert_eq!(disc.picture.as_ref().unwrap().0, 1);
        assert_eq!(disc.decode(1).unwrap().pixels().len(), 64);
        assert!(disc.audio.is_none());
        assert!(disc.decode(2).is_err());
        std::fs::write(dir.path().join("audio.pcm"), [0; 4]).unwrap();
        assert!(Disc::open(&path).is_err());
        std::fs::write(&path, "HACCHI-LD1 0 1234").unwrap();
        assert!(Disc::open(&path).is_err());
    }

    #[test]
    fn audio_starts_and_stops_within_a_buffer() {
        let dir = test_side();
        let data = [0, 64, 0, 192].repeat(1602);
        std::fs::write(dir.path().join("audio.pcm"), data).unwrap();
        let mut disc = Disc::open(&dir.path().join("side.ld")).unwrap();
        let run =
            Playback { first_frame: 1, since: CPU_FREQUENCY / 100, until: CPU_FREQUENCY / 50 };
        for rate in [44100, 48000] {
            let count = rate / 100;
            let mut output = Samples::Mono(vec![0.25; 3 * count]);
            disc.mix(run, CPU_FREQUENCY * 3 / 100, rate as u32, &mut output).unwrap();
            let Samples::Stereo(pairs) = output else { panic!() };
            assert_eq!(pairs[count - 1], [0.25; 2]);
            assert_eq!(pairs[count], [0.75, -0.25]);
            assert_eq!(pairs[2 * count - 1], [0.75, -0.25]);
            assert_eq!(pairs[2 * count], [0.25; 2]);
        }
    }
}
