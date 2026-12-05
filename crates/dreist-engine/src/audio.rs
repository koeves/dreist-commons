//! Sample file loading (WAV, AIFF, FLAC, Ogg Vorbis, MP3 and REX) into
//! `dreist_dsp::voice::SampleData`.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dreist_dsp::voice::SampleData;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_MP3, DecoderOptions};
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

#[derive(Debug)]
pub struct LoadError(pub String);

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoadError {}

/// Audio file extensions [`load`] decodes, lower case (REX formats aside).
pub const EXTENSIONS: [&str; 6] = ["wav", "aif", "aiff", "flac", "ogg", "mp3"];

/// Whether [`load`] decodes files with this extension (any case; REX formats aside).
pub fn is_supported(ext: &str) -> bool {
    EXTENSIONS.iter().any(|x| ext.eq_ignore_ascii_case(x))
}

/// Encoder delay and padding trimmed (MP3 with a LAME tag); no effect on PCM.
fn format_options() -> FormatOptions {
    FormatOptions { enable_gapless: true, ..Default::default() }
}

fn probe(path: &Path) -> Result<symphonia::core::probe::ProbeResult, symphonia::core::errors::Error> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    symphonia::default::get_probe().format(&hint, mss, &format_options(), &MetadataOptions::default())
}

/// Decode a whole file to de-interleaved f32 (integer PCM scaled by 2^-(bits-1)).
pub fn load(path: &Path) -> Result<SampleData, LoadError> {
    load_unless(path, &|| false)
}

/// [`load`], giving up (with an error) between packets once `cancelled`
/// returns true.
pub fn load_unless(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<SampleData, LoadError> {
    let err = |e: &dyn std::fmt::Display| LoadError(format!("{}: {e}", path.display()));
    // REX loops through the helper ([re:e1396a]).
    if crate::rex::is_rex(path) {
        let c = crate::rex::load(path).ok_or_else(|| err(&"REX DLL was unable to create REXHandle"))?;
        return Ok(SampleData { left: c.left, right: c.right, sample_rate: crate::rex::SAMPLE_RATE });
    }
    let probed = probe(path).map_err(|e| err(&e))?;
    let mut format = probed.format;
    let track = format.default_track().ok_or_else(|| err(&"no audio track"))?;
    let track_id = track.id;
    let sample_rate = track.codec_params.sample_rate.unwrap_or(44100) as f32;
    // The stream length without encoder delay and padding, where the header
    // has it exactly (Ogg leaves the end padding in the last packet).
    let exact_frames = track.codec_params.n_frames.filter(|_| track.codec_params.codec != CODEC_TYPE_MP3);
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default()).map_err(|e| err(&e))?;
    let mut channels = 0usize;
    let mut interleaved: Vec<f32> = Vec::new();
    loop {
        if cancelled() {
            return Err(err(&"cancelled"));
        }
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(symphonia::core::errors::Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            // A chained Ogg stream: keep the first part.
            Err(symphonia::core::errors::Error::ResetRequired) => break,
            Err(e) => return Err(err(&e)),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            // A damaged frame in a compressed stream: skip it, as players do.
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(e) => return Err(err(&e)),
        };
        channels = decoded.spec().channels.count();
        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, *decoded.spec());
        buf.copy_interleaved_ref(decoded);
        interleaved.extend_from_slice(buf.samples());
    }
    let channels = channels.max(1);
    let frames = exact_frames.map_or(usize::MAX, |n| n as usize).min(interleaved.len() / channels);
    let left: Vec<f32> = (0..frames).map(|i| interleaved[i * channels]).collect();
    let right = (channels > 1).then(|| (0..frames).map(|i| interleaved[i * channels + 1]).collect());
    Ok(SampleData { left, right, sample_rate })
}

/// Frame count and sample rate from the file's header (no decoding). MP3
/// headers give at best an estimate, so MP3 counts the packets' lengths.
pub fn info(path: &Path) -> Option<(u64, f32)> {
    if crate::rex::is_rex(path) {
        return crate::rex::load(path).map(|c| (c.left.len() as u64, crate::rex::SAMPLE_RATE));
    }
    let mut format = probe(path).ok()?.format;
    let track = format.default_track()?;
    let (track_id, params) = (track.id, track.codec_params.clone());
    let sample_rate = params.sample_rate.unwrap_or(44100) as f32;
    if params.codec != CODEC_TYPE_MP3 && params.n_frames.is_some() {
        return Some((params.n_frames?, sample_rate));
    }
    let mut frames = 0u64;
    loop {
        match format.next_packet() {
            Ok(p) if p.track_id() == track_id => frames += p.dur(),
            Ok(_) => {}
            Err(symphonia::core::errors::Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(symphonia::core::errors::Error::ResetRequired) => break,
            Err(_) => return None,
        }
    }
    Some((frames, sample_rate))
}

/// Loads each file once.
#[derive(Default)]
pub struct SampleCache {
    files: HashMap<PathBuf, Option<Arc<SampleData>>>,
    /// `.gsa` BPMs by sidecar path, with the file's (size, modification
    /// time) when read.
    sidecars: HashMap<PathBuf, (Option<(u64, std::time::SystemTime)>, Option<f32>)>,
    pub errors: Vec<String>,
    /// Called once per lookup (the loader's progress for the browser's
    /// loading bar).
    pub on_lookup: Option<Box<dyn FnMut() + Send>>,
}

impl SampleCache {
    pub fn get(&mut self, path: &Path) -> Option<Arc<SampleData>> {
        if let Some(f) = self.on_lookup.as_mut() {
            f();
        }
        if let Some(s) = self.files.get(path) {
            return s.clone();
        }
        let s = match load(path) {
            Ok(s) => Some(Arc::new(s)),
            Err(e) => {
                self.errors.push(e.0);
                None
            }
        };
        self.files.insert(path.to_owned(), s.clone());
        s
    }

    /// Tempo from the sample's `.gsa` sidecar (positive): the active
    /// analysis (User, else Master; [re:fb32a7] →
    /// [re:1d38e7], read by the timestretch parameter update at
    /// [re:dc2d9d]). Read again only when the file changed.
    pub fn sidecar_bpm(&mut self, sample: &Path) -> Option<f32> {
        let places = crate::gsa::places();
        let gsa = places.find(sample).unwrap_or_else(|| places.save_path(sample));
        let stamp = std::fs::metadata(&gsa).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
        if let Some((_, bpm)) = self.sidecars.get(&gsa).filter(|(s, _)| *s == stamp) {
            return *bpm;
        }
        let bpm = stamp.and_then(|_| crate::gsa::SliceFile::load(&gsa)).map(|f| f.bpm).filter(|b| *b > 0.0);
        self.sidecars.insert(gsa, (stamp, bpm));
        bpm
    }

    /// Forget `paths`: the next lookup reads them from disk again (a
    /// file changed outside the app).
    pub fn forget(&mut self, paths: &[PathBuf]) {
        for p in paths {
            self.files.remove(p);
        }
    }

    /// Forget samples nothing else holds any more and failed lookups (a
    /// file may have appeared since; its error is reported again).
    pub fn prune(&mut self) {
        self.files.retain(|_, s| s.as_ref().is_some_and(|d| Arc::strong_count(d) > 1));
        self.errors.clear();
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn forgotten_samples_load_again() {
        let mut c = SampleCache::default();
        c.files.insert("a".into(), Some(Arc::new(SampleData { left: vec![0.0; 4], right: None, sample_rate: 44100.0 })));
        c.forget(&["a".into()]);
        assert!(!c.files.contains_key(Path::new("a")));
    }

    #[test]
    fn prune_keeps_samples_in_use() {
        let mut c = SampleCache::default();
        let kept = Arc::new(SampleData { left: vec![0.0; 4], right: None, sample_rate: 44100.0 });
        c.files.insert("a".into(), Some(kept.clone()));
        c.files.insert("b".into(), Some(Arc::new(SampleData { left: vec![0.0; 4], right: None, sample_rate: 44100.0 })));
        c.files.insert("c".into(), None);
        c.prune();
        assert_eq!(c.files.len(), 1);
        assert!(c.files.contains_key(Path::new("a")));
    }

    /// The `.gsa` BPM is read again when the sidecar changes or goes.
    #[test]
    fn sidecar_bpm_follows_the_file() {
        let dir = std::env::temp_dir().join(format!("dreist-sidecar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("loop.wav");
        let write = |bpm: &str| {
            let xml = format!(r#"<root><SliceAnalysis name="Master" version="3000"><AudioFileMetaData name="Meta" BPM="{bpm}"/></SliceAnalysis></root>"#);
            std::fs::write(wav.with_extension("gsa"), xml).unwrap();
        };
        let mut c = SampleCache::default();
        assert_eq!(c.sidecar_bpm(&wav), None);
        write("100");
        assert_eq!(c.sidecar_bpm(&wav), Some(100.0));
        write("120.5");
        assert_eq!(c.sidecar_bpm(&wav), Some(120.5));
        std::fs::remove_file(wav.with_extension("gsa")).unwrap();
        assert_eq!(c.sidecar_bpm(&wav), None);
        let _ = std::fs::remove_dir(&dir);
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;

    /// A quarter second: 50 ms of silence, then a 441 Hz sine at 0.25
    /// (ffmpeg; the stereo files hold it at -3 dB). `tone-noxing.mp3` has
    /// no LAME tag, so nothing tells the decoder its encoder delay.
    fn tone(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    fn onset(x: &[f32]) -> Option<usize> {
        x.iter().position(|v| v.abs() > 0.05)
    }

    #[test]
    fn compressed_formats_decode_to_the_tone() {
        for (name, stereo) in [("tone.flac", true), ("tone.ogg", true), ("tone.mp3", false)] {
            let s = load(&tone(name)).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(s.sample_rate, 44100.0, "{name}");
            assert_eq!(s.left.len(), 11025, "{name}: length without encoder delay and padding");
            assert_eq!(s.right.is_some(), stereo, "{name}");
            let on = onset(&s.left).unwrap();
            assert!(on.abs_diff(2205) <= 4, "{name}: onset {on}");
            let r = rms(&s.left[3000..10000]);
            let want = if stereo { 0.125 } else { 0.25 / 2f32.sqrt() };
            assert!((r - want).abs() < 0.015, "{name}: rms {r}");
            assert_eq!(info(&tone(name)), Some((11025, 44100.0)), "{name}: header length");
        }
    }

    #[test]
    fn mp3_without_a_lame_tag_reports_its_decoded_length() {
        let s = load(&tone("tone-noxing.mp3")).unwrap();
        assert!(s.left.len() >= 11025);
        assert_eq!(info(&tone("tone-noxing.mp3")), Some((s.left.len() as u64, 44100.0)));
    }

    #[test]
    fn supported_extensions_ignore_case() {
        assert!(is_supported("FLAC") && is_supported("Ogg") && is_supported("mp3") && is_supported("aif"));
        assert!(!is_supported("rx2") && !is_supported("m4a"));
    }
}
