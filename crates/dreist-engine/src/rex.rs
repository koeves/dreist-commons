//! REX files (`.rx2`, `.rex`, `.rcy`, `.rex2`, `.rcso`; [re:c0f57c]
//! [re:dcca9f], see the dreist-re sampler notes "REX").
//!
//! v2 links Propellerhead's REX SDK 1.7.0 and loads the user's
//! "REX Shared Library.bundle" ([re:273ba9]). That library has no
//! arm64 code, so on macOS the port runs a small x86_64 helper
//! (`rex/rex_helper.c`, under Rosetta) that makes the same calls and
//! streams the slices back. On Windows the x64 "REX Shared Library.dll"
//! is loaded in the process and called the same way.
//!
//! [re:ed55c5] / slice rendering [re:e4edba]:
//! output rate 44100; each slice rendered on its own; its position is
//! the sample offset of `ppq` at time base 15360, original tempo / 1000, 44100 Hz.
//! The composite [re:655d99] lays the slices end to
//! end (slice markers at their starts); a path ending in ".truncated"
//! ([re:e54ca4]) mixes each slice in at its
//! musical position in a buffer of the loop's PPQ length.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// `REXInfo` plus the rendered slices (position in PPQ, channels).
#[derive(Clone, Debug, PartialEq)]
pub struct Rex {
    pub channels: usize,
    pub slice_count: usize,
    pub tempo: i32,
    pub original_tempo: i32,
    pub ppq_length: i32,
    pub sign_num: i32,
    pub sign_den: i32,
    pub bit_depth: i32,
    pub slices: Vec<(i32, Vec<Vec<f32>>)>,
}

/// The decoded composite.
#[derive(Clone, Debug, PartialEq)]
pub struct Composite {
    pub left: Vec<f32>,
    pub right: Option<Vec<f32>>,
    /// Slice starts (frames), sorted.
    pub slices: Vec<usize>,
    /// Original tempo in BPM.
    pub tempo: f32,
    /// Bars and beats of the loop (PPQ length / 61440 ×
    /// denominator, over the numerator).
    pub bars: f32,
}

#[cfg(not(windows))]
const HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/dreist-rex-helper"));

/// Output sample rate (`REXSetOutputSampleRate(44100)`).
pub const SAMPLE_RATE: f32 = 44100.0;

/// [re:c0f57c].
pub fn is_rex(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["rcy", "rx2", "rex", "rex2", "rcso", "truncated"].iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// A sample the browsers preview, slice and load: an audio file or a REX
/// loop (decoded through the REX library, [re:c0f57c]).
pub fn is_sample(path: &Path) -> bool {
    path.extension().is_some_and(|e| crate::audio::is_supported(&e.to_string_lossy())) || is_rex(path)
}

/// The file behind a ".truncated" path, and whether it was one.
pub fn strip_truncated(path: &Path) -> (PathBuf, bool) {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("truncated")) { (path.with_extension(""), true) } else { (path.to_path_buf(), false) }
}

/// The helper extracted next to the other temporary files.
#[cfg(not(windows))]
fn helper() -> Option<PathBuf> {
    if HELPER.is_empty() {
        return None;
    }
    let p = std::env::temp_dir().join(format!("dreist-rex-helper-{}", HELPER.len()));
    if std::fs::metadata(&p).ok().map(|m| m.len() as usize) != Some(HELPER.len()) {
        let tmp = p.with_extension(format!("tmp{}", std::process::id()));
        std::fs::write(&tmp, HELPER).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).ok()?;
        }
        std::fs::rename(&tmp, &p).ok()?;
    }
    Some(p)
}

#[cfg(not(windows))]
fn parse(d: &[u8]) -> Option<Rex> {
    if d.get(..4)? != b"GRX1" {
        return None;
    }
    let mut pos = 4;
    let int = |pos: &mut usize| -> Option<i32> {
        let v = i32::from_le_bytes(d.get(*pos..*pos + 4)?.try_into().ok()?);
        *pos += 4;
        Some(v)
    };
    let (channels, _rate, count) = (int(&mut pos)?, int(&mut pos)?, int(&mut pos)?);
    let (tempo, original_tempo, ppq_length) = (int(&mut pos)?, int(&mut pos)?, int(&mut pos)?);
    let (sign_num, sign_den, bit_depth) = (int(&mut pos)?, int(&mut pos)?, int(&mut pos)?);
    let chans = if channels == 2 { 2 } else { 1 };
    let mut slices = Vec::new();
    for _ in 0..count.max(0) {
        let ppq = int(&mut pos)?;
        let len = int(&mut pos)?.max(0) as usize;
        let mut ch = Vec::new();
        for _ in 0..chans {
            let bytes = d.get(pos..pos + len * 4)?;
            ch.push(bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect());
            pos += len * 4;
        }
        slices.push((ppq, ch));
    }
    Some(Rex { channels: chans, slice_count: count.max(0) as usize, tempo, original_tempo, ppq_length, sign_num, sign_den, bit_depth, slices })
}

/// Decode `path` (without ".truncated") through the helper (macOS) or
/// the library (Windows); each file once per process.
pub fn decode(path: &Path) -> Option<Arc<Rex>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Option<Arc<Rex>>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(r) = cache.lock().ok()?.get(path) {
        return r.clone();
    }
    let r = decode_uncached(path).map(Arc::new);
    cache.lock().ok()?.insert(path.to_path_buf(), r.clone());
    r
}

#[cfg(not(windows))]
fn decode_uncached(path: &Path) -> Option<Rex> {
    let out = std::process::Command::new(helper()?).arg(path).output().ok()?;
    out.status.success().then(|| parse(&out.stdout)).flatten()
}

#[cfg(windows)]
fn decode_uncached(path: &Path) -> Option<Rex> {
    let data = std::fs::read(path).ok()?;
    let lib = win::library()?;
    // One file at a time through the library.
    static BUSY: Mutex<()> = Mutex::new(());
    let _busy = BUSY.lock().ok()?;
    // SAFETY: the pointers come from the library's exports, with the SDK's
    // signatures.
    unsafe { decode_with(lib, &data) }
}

/// `REXInfo` as the SDK lays it out (36 bytes).
#[cfg(any(windows, test))]
#[repr(C)]
#[derive(Default)]
struct RexInfo {
    channels: i32,
    sample_rate: i32,
    slice_count: i32,
    tempo: i32,
    original_tempo: i32,
    ppq_length: i32,
    sign_num: i32,
    sign_den: i32,
    bit_depth: i32,
}

/// `REXSliceInfo` (8 bytes).
#[cfg(any(windows, test))]
#[repr(C)]
#[derive(Default)]
struct SliceInfo {
    ppq_pos: i32,
    sample_length: i32,
}

#[cfg(any(windows, test))]
type Handle = *mut std::ffi::c_void;

/// The library calls the original makes ([re:c737bf]); each returns 1 on
/// success.
#[cfg(any(windows, test))]
type CreateFn = unsafe extern "C" fn(*mut Handle, *const u8, i32, *mut std::ffi::c_void, *mut std::ffi::c_void) -> i32;
#[cfg(any(windows, test))]
type DeleteFn = unsafe extern "C" fn(*mut Handle);
#[cfg(any(windows, test))]
type InfoFn = unsafe extern "C" fn(Handle, i32, *mut RexInfo) -> i32;
#[cfg(any(windows, test))]
type SliceInfoFn = unsafe extern "C" fn(Handle, i32, i32, *mut SliceInfo) -> i32;
#[cfg(any(windows, test))]
type SetRateFn = unsafe extern "C" fn(Handle, i32) -> i32;
#[cfg(any(windows, test))]
type RenderFn = unsafe extern "C" fn(Handle, i32, i32, *mut *mut f32) -> i32;

#[cfg(any(windows, test))]
struct Calls {
    create: CreateFn,
    delete: DeleteFn,
    info: InfoFn,
    slice_info: SliceInfoFn,
    set_rate: SetRateFn,
    render: RenderFn,
}

/// The helper's sequence: REXCreate without callback, output rate 44100,
/// REXGetInfo, then each slice's REXGetSliceInfo and REXRenderSlice.
///
/// # Safety
/// `c` holds the library's functions with the SDK's signatures.
#[cfg(any(windows, test))]
unsafe fn decode_with(c: &Calls, data: &[u8]) -> Option<Rex> {
    let size = i32::try_from(data.len()).ok()?;
    let mut h: Handle = std::ptr::null_mut();
    let mut info = RexInfo::default();
    // SAFETY: as the SDK documents the calls; buffers outlive them.
    unsafe {
        let ok = (c.create)(&mut h, data.as_ptr(), size, std::ptr::null_mut(), std::ptr::null_mut()) == 1
            && (c.set_rate)(h, 44100) == 1
            && (c.info)(h, std::mem::size_of::<RexInfo>() as i32, &mut info) == 1;
        let mut out = None;
        if ok {
            let chans = if info.channels == 2 { 2 } else { 1 };
            let mut slices = Vec::new();
            for i in 0..info.slice_count.max(0) {
                let mut si = SliceInfo::default();
                if (c.slice_info)(h, i, std::mem::size_of::<SliceInfo>() as i32, &mut si) != 1 {
                    slices.clear();
                    break;
                }
                let len = si.sample_length.max(0) as usize;
                let mut bufs = [vec![0.0f32; len + 1], vec![0.0f32; len + 1]];
                let mut ptrs = [bufs[0].as_mut_ptr(), bufs[1].as_mut_ptr()];
                if (c.render)(h, i, len as i32, ptrs.as_mut_ptr()) != 1 {
                    slices.clear();
                    break;
                }
                let ch: Vec<Vec<f32>> = bufs
                    .into_iter()
                    .take(chans)
                    .map(|mut b| {
                        b.truncate(len);
                        b
                    })
                    .collect();
                slices.push((si.ppq_pos, ch));
            }
            if slices.len() == info.slice_count.max(0) as usize {
                out = Some(Rex {
                    channels: chans,
                    slice_count: slices.len(),
                    tempo: info.tempo,
                    original_tempo: info.original_tempo,
                    ppq_length: info.ppq_length,
                    sign_num: info.sign_num,
                    sign_den: info.sign_den,
                    bit_depth: info.bit_depth,
                    slices,
                });
            }
        }
        if !h.is_null() {
            (c.delete)(&mut h);
        }
        out
    }
}

/// The user's "REX Shared Library.dll" (x64), opened once and kept for the
/// process: `Common Files\Propellerhead Software\Rex`, then the
/// application's folder and the system folders.
#[cfg(windows)]
mod win {
    use super::Calls;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::sync::OnceLock;

    const NAMES: [&str; 2] = ["REX Shared Library.dll", "REX Shared Library_x64.dll"];
    const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x100;
    const LOAD_LIBRARY_SEARCH_DEFAULT_DIRS: u32 = 0x1000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    /// Full paths first, then the names alone (application folder and
    /// system folders, never the current folder or PATH).
    fn candidates() -> Vec<(Vec<u16>, u32)> {
        let mut out = Vec::new();
        for var in ["CommonProgramW6432", "CommonProgramFiles"] {
            if let Some(d) = std::env::var_os(var) {
                let dir = PathBuf::from(d).join("Propellerhead Software").join("Rex");
                for n in NAMES {
                    out.push((wide(dir.join(n).as_os_str()), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS));
                }
            }
        }
        for n in NAMES {
            out.push((wide(std::ffi::OsStr::new(n)), LOAD_LIBRARY_SEARCH_DEFAULT_DIRS));
        }
        out
    }

    fn open() -> Option<Calls> {
        for (name, flags) in candidates() {
            // SAFETY: a NUL-terminated wide path.
            let m = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), flags) };
            if m.is_null() {
                continue;
            }
            let get = |n: &[u8]| {
                // SAFETY: `n` is NUL-terminated, `m` a loaded module.
                let p = unsafe { GetProcAddress(m, n.as_ptr()) };
                (!p.is_null()).then_some(p)
            };
            let (Some(o), Some(cr), Some(de), Some(inf), Some(si), Some(sr), Some(re)) =
                (get(b"Open\0"), get(b"REXCreate\0"), get(b"REXDelete\0"), get(b"REXGetInfo\0"), get(b"REXGetSliceInfo\0"), get(b"REXSetOutputSampleRate\0"), get(b"REXRenderSlice\0"))
            else {
                continue;
            };
            // SAFETY: the SDK's exports and signatures; the library stays
            // loaded (and open) for the rest of the process.
            unsafe {
                let open = std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> std::ffi::c_char>(o);
                if open() == 0 {
                    continue;
                }
                return Some(Calls {
                    create: std::mem::transmute::<*mut c_void, super::CreateFn>(cr),
                    delete: std::mem::transmute::<*mut c_void, super::DeleteFn>(de),
                    info: std::mem::transmute::<*mut c_void, super::InfoFn>(inf),
                    slice_info: std::mem::transmute::<*mut c_void, super::SliceInfoFn>(si),
                    set_rate: std::mem::transmute::<*mut c_void, super::SetRateFn>(sr),
                    render: std::mem::transmute::<*mut c_void, super::RenderFn>(re),
                });
            }
        }
        None
    }

    pub fn library() -> Option<&'static Calls> {
        static LIB: OnceLock<Option<Calls>> = OnceLock::new();
        LIB.get_or_init(open).as_ref()
    }
}

/// [re:c30adb].
fn samples_for_ppq(ppq: i32, bpm: f64) -> usize {
    if bpm <= 0.0 {
        return 0;
    }
    (ppq as f64 / 15360.0 * 60.0 / bpm * SAMPLE_RATE as f64).max(0.0) as usize
}

/// The composite for `path` (".truncated" mixes slices at their musical
/// positions in the loop's length).
pub fn load(path: &Path) -> Option<Composite> {
    let (file, truncated) = strip_truncated(path);
    let rex = decode(&file)?;
    let bpm = rex.original_tempo as f64 * 0.001;
    let len = if truncated { samples_for_ppq(rex.ppq_length, bpm) } else { rex.slices.iter().map(|s| s.1[0].len()).sum() };
    let mut chans = vec![vec![0.0f32; len]; rex.channels];
    let mut marks = Vec::new();
    let mut at = 0usize;
    for (ppq, data) in &rex.slices {
        let start = if truncated { samples_for_ppq(*ppq, bpm) } else { at };
        if start < len || len == 0 {
            marks.push(start);
        }
        for (c, src) in data.iter().enumerate() {
            for (i, v) in src.iter().enumerate() {
                let k = start + i;
                if k >= len {
                    break;
                }
                if truncated {
                    chans[c][k] += v;
                } else {
                    chans[c][k] = *v;
                }
            }
        }
        at += data[0].len();
    }
    marks.sort_unstable();
    let quarters = rex.ppq_length as f32 / 15360.0;
    let bars = if rex.sign_num > 0 { (quarters / 4.0 * rex.sign_den as f32 / rex.sign_num as f32).floor() } else { 0.0 };
    let mut it = chans.into_iter();
    let left = it.next().unwrap_or_default();
    Some(Composite { left, right: it.next(), slices: marks, tempo: bpm as f32, bars })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_files_and_rex_loops_are_samples() {
        for f in ["a.wav", "a.FLAC", "a.rx2", "a.REX"] {
            assert!(is_sample(Path::new(f)), "{f}");
        }
        for f in ["a.gsa", "a.geist", "wav", "a"] {
            assert!(!is_sample(Path::new(f)), "{f}");
        }
    }

    #[test]
    #[cfg(not(windows))]
    fn decodes_a_rex_loop_through_the_helper() {
        let home = std::env::var("HOME").unwrap_or_default();
        let f = PathBuf::from(home).join(dreist_formats::legacy::LITE_FACTORY).join("Loops/Breaks/130 Whitekit 03 KS.rx2");
        if !f.exists() || HELPER.is_empty() {
            return;
        }
        let Some(c) = load(&f) else { return };
        assert_eq!(c.slices.len(), 14);
        assert_eq!(c.slices[0], 0);
        assert!((c.tempo - 130.052).abs() < 1e-3);
        assert_eq!(c.bars, 1.0);
        let t = load(&f.with_extension("rx2.truncated")).unwrap();
        // One 4/4 bar at 130.052 BPM.
        assert_eq!(t.left.len(), (4.0 * 60.0 / 130.052 * 44100.0) as usize);
    }

    // A stand-in library: a stereo loop of two slices (100 and 50 frames)
    // at 120 BPM, one 4/4 bar, frames numbered from the slice index.
    mod fake {
        use super::super::{Handle, RexInfo, SliceInfo};
        use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};
        pub static RATE: AtomicI32 = AtomicI32::new(0);
        pub static DELETED: AtomicBool = AtomicBool::new(false);
        pub unsafe extern "C" fn create(h: *mut Handle, data: *const u8, size: i32, _: *mut std::ffi::c_void, _: *mut std::ffi::c_void) -> i32 {
            // SAFETY: test buffers.
            unsafe {
                if size < 4 || *data != b'R' {
                    return 101;
                }
                *h = 0x10 as Handle;
            }
            1
        }
        pub unsafe extern "C" fn delete(h: *mut Handle) {
            // SAFETY: the test's handle.
            unsafe { *h = std::ptr::null_mut() };
            DELETED.store(true, Relaxed);
        }
        pub unsafe extern "C" fn info(_: Handle, size: i32, out: *mut RexInfo) -> i32 {
            assert_eq!(size, 36);
            // SAFETY: the caller's struct.
            unsafe { *out = RexInfo { channels: 2, sample_rate: 44100, slice_count: 2, tempo: 120000, original_tempo: 120000, ppq_length: 61440, sign_num: 4, sign_den: 4, bit_depth: 16 } };
            1
        }
        pub unsafe extern "C" fn slice_info(_: Handle, i: i32, size: i32, out: *mut SliceInfo) -> i32 {
            assert_eq!(size, 8);
            // SAFETY: the caller's struct.
            unsafe { *out = SliceInfo { ppq_pos: i * 30720, sample_length: if i == 0 { 100 } else { 50 } } };
            1
        }
        pub unsafe extern "C" fn set_rate(_: Handle, r: i32) -> i32 {
            RATE.store(r, Relaxed);
            1
        }
        pub unsafe extern "C" fn render(_: Handle, i: i32, frames: i32, out: *mut *mut f32) -> i32 {
            // SAFETY: two buffers of `frames` + 1.
            unsafe {
                for c in 0..2 {
                    let b = std::slice::from_raw_parts_mut(*out.add(c), frames as usize + 1);
                    for (k, v) in b.iter_mut().take(frames as usize).enumerate() {
                        *v = (i * 1000 + c as i32 * 500 + k as i32) as f32;
                    }
                }
            }
            1
        }
    }

    #[test]
    fn decodes_through_the_library_calls() {
        let calls = Calls { create: fake::create, delete: fake::delete, info: fake::info, slice_info: fake::slice_info, set_rate: fake::set_rate, render: fake::render };
        // SAFETY: the stand-in functions.
        let r = unsafe { decode_with(&calls, b"REX2 data") }.expect("decodes");
        use std::sync::atomic::Ordering::Relaxed;
        assert_eq!(fake::RATE.load(Relaxed), 44100);
        assert!(fake::DELETED.load(Relaxed), "the handle is deleted");
        assert_eq!((r.channels, r.slice_count, r.original_tempo, r.ppq_length), (2, 2, 120000, 61440));
        assert_eq!(r.slices[0].0, 0);
        assert_eq!(r.slices[1].0, 30720);
        assert_eq!(r.slices[0].1[0].len(), 100);
        assert_eq!(r.slices[1].1[1][3], 1503.0);
        // SAFETY: as above; a buffer the library refuses.
        assert!(unsafe { decode_with(&calls, b"junk") }.is_none());
    }
}
