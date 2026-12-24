//! The envelope curve the layer wave displays draw.

use dreist_dsp::envelope::{AhrEnvelope, Envelope, EnvelopeParams};

/// Curve points (time in seconds, level) of an envelope run through the
/// engine's `Envelope` ([re:50f14d] / [re:f00247]: A, D to sustain, then
/// hold in one-shot modes or sustain until the end marker in gated /
/// looping modes, then the release), from the start marker `start_t`.
pub fn points(params: &EnvelopeParams, mode: &str, start_t: f32, end_t: f32) -> Vec<(f32, f32)> {
    // Length-bound envelope: the AHR envelope laid over the played
    // part (start..end marker).
    if mode == "OneShotLengthBound" {
        let n = 600u32;
        let mut env = AhrEnvelope::default();
        env.initialize(params, n, 1, 1.0);
        env.note_on();
        let mut buf = vec![0.0f32; n as usize + 1];
        env.process(&mut buf);
        let span = (end_t - start_t).max(1e-6);
        return buf.iter().enumerate().map(|(i, v)| (start_t + span * i as f32 / n as f32, *v)).collect();
    }
    let p4 = |x: f32| x * x * x * x;
    let (a, d, hold, r) = (p4(params.attack) * 10.0, p4(params.decay) * 10.0, p4(params.hold) * 60.0, p4(params.release) * 15.0);
    let gated = matches!(mode, "Gated" | "Looping");
    let sustain_end = if gated { (start_t + a + d).max(end_t) - start_t } else { a + d + hold };
    let total = (sustain_end + r).max(1e-3);
    // Run the envelope at an engine rate (up to 200 000 samples), so its
    // 4-sample minimum attack and 32-sample minimum release are as short as
    // the engine's, also when a short region fills the view (#197, #300,
    // #303), then keep about 600 points plus every corner.
    let steps = 600usize;
    let sr = 48_000f32.min(200_000.0 / total);
    let n = (total * sr).ceil() as usize;
    let mut env = Envelope::new(sr);
    env.initialize(params, !gated, 1.0);
    env.note_on();
    let mut buf = vec![0.0f32; n + 1];
    let off = gated.then(|| ((sustain_end * sr).ceil() as usize).clamp(1, n));
    match off {
        Some(k) => {
            env.process(&mut buf[..k]);
            env.note_off();
            env.process(&mut buf[k..]);
        }
        None => {
            env.process(&mut buf);
        }
    }
    // The peak sample as the engine reaches it (its sum can reach the peak
    // a little before the attack's sample count), so it is kept.
    let ai = (p4(params.attack) * (sr * 10.0)).floor().max(4.0) as usize;
    let ai = buf.iter().position(|v| *v >= 1.0).unwrap_or(ai);
    let di = ai + (p4(params.decay) * (sr * 10.0)).floor() as usize;
    let corners = [Some(ai), Some(di), (!gated).then(|| (di as f32 + hold * sr).ceil() as usize), off];
    let stride = (n / steps).max(1);
    let corner = |i: usize| corners.iter().flatten().any(|&c| i + 1 >= c && i <= c + 1);
    buf.iter().enumerate().filter(|&(i, _)| i % stride == 0 || i == n || corner(i)).map(|(i, v)| (start_t + i as f32 / sr, *v)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dreist #197: with a long hold or release the drawn attack still
    /// peaks where its handle sits.
    #[test]
    fn the_attack_peaks_at_its_handle() {
        for (mode, attack, hold, release) in [("OneShot", 0.3f32, 1.0f32, 0.8f32), ("OneShot", 0.5, 0.9, 1.0), ("Gated", 0.3, 0.0, 1.0), ("OneShot", 0.6, 0.0, 0.0)] {
            let p = EnvelopeParams { attack, decay: 0.5, sustain: 0.5, hold, release, attack_curve: 0.5, decay_curve: 0.5, release_curve: 0.5 };
            let pts = points(&p, mode, 1.0, 40.0);
            let a = attack.powi(4) * 10.0;
            let peak = pts.iter().find(|p| p.1 >= 1.0).expect("the curve reaches the peak").0 - 1.0;
            assert!((peak - a).abs() < 0.01, "{mode} attack {attack}: peak at {peak} s, handle at {a} s");
            assert!(pts.len() < 700, "{}", pts.len());
        }
    }

    /// Dreist #300, #303: a zero attack (as the slicer sets it) rises
    /// within the engine's 4 samples, and a minimum release falls within
    /// its 32 samples, also for a short slice drawn across the whole view.
    #[test]
    fn zero_attack_and_release_are_vertical() {
        for (mode, hold) in [("OneShot", 0.25f32), ("OneShot", 0.6), ("Gated", 0.0)] {
            let p = EnvelopeParams { attack: 0.0, decay: 0.02, sustain: 1.0, hold, release: 0.001, attack_curve: 0.5, decay_curve: 0.5, release_curve: 0.5 };
            let pts = points(&p, mode, 0.0, 0.2);
            let peak = pts.iter().find(|p| p.1 >= 1.0).expect("the curve reaches the peak").0;
            // At most a fifth of a millisecond: under a pixel at 1000 px for 0.2 s.
            assert!(peak <= 2e-4, "{mode} hold {hold}: peak at {} ms", peak * 1000.0);
            let top = pts.iter().rev().find(|p| p.1 >= 1.0).unwrap().0;
            let end = pts.last().unwrap().0;
            assert!(end - top <= 2e-3, "{mode} hold {hold}: release takes {} ms", (end - top) * 1000.0);
        }
    }
}
