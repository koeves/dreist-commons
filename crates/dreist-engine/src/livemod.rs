//! The live (modulated) parameter values the editor's transmod knobs and
//! sliders show as their modulation mark ([re:b1312e] [re:c4583c]
//! [re:55a64c] [re:cd91fd]): the audio thread stores what it applied, the
//! editor reads it each tick.
//!
//! - Layers: the newest playing voice of each layer of the viewed pad
//!   (the last [`LiveView`] asked for) writes its modulated layer
//!   parameters (normalised) every block; other pads' voices skip it.
//! - Strips (layer, pad and engine mixer channels): gain, pan, pitch and the
//!   four aux sends as the strip applied them.
//! - Effects: kept in each chain ([`crate::fx::FxChain::live`]).
//!
//! Every value starts at −1 (nothing played yet) and keeps its last value
//! after the voice ends, as the original's store does ([re:169cd6]).

use dreist_dsp::voice::LAYER_PARAMS;

use crate::engine::{ENGINES, LAYERS};
use crate::pattern::TRACKS;

/// A strip's live values: gain, pan, pitch, aux sends 1–4.
pub const STRIP: usize = 7;

/// The audio thread's store, allocated once.
pub struct LiveStore {
    /// The engine and pad whose voices report their layer parameters.
    pub viewed: (usize, usize),
    layer_params: Vec<[f32; LAYER_PARAMS]>,
    layer_strips: Vec<[f32; STRIP]>,
    pad_strips: Vec<[f32; STRIP]>,
    engine_strips: [[f32; STRIP]; ENGINES],
}

impl Default for LiveStore {
    fn default() -> Self {
        LiveStore {
            viewed: (0, 0),
            layer_params: vec![[-1.0; LAYER_PARAMS]; ENGINES * TRACKS * LAYERS],
            layer_strips: vec![[-1.0; STRIP]; ENGINES * TRACKS * LAYERS],
            pad_strips: vec![[-1.0; STRIP]; ENGINES * TRACKS],
            engine_strips: [[-1.0; STRIP]; ENGINES],
        }
    }
}

fn layer_index(e: usize, p: usize, l: usize) -> Option<usize> {
    (e < ENGINES && p < TRACKS && l < LAYERS).then_some((e * TRACKS + p) * LAYERS + l)
}

impl LiveStore {
    pub fn layer_params_mut(&mut self, e: usize, p: usize, l: usize) -> Option<&mut [f32; LAYER_PARAMS]> {
        layer_index(e, p, l).map(|i| &mut self.layer_params[i])
    }

    pub fn layer_params(&self, e: usize, p: usize, l: usize) -> Option<&[f32; LAYER_PARAMS]> {
        layer_index(e, p, l).map(|i| &self.layer_params[i])
    }

    pub fn layer_strip_mut(&mut self, e: usize, p: usize, l: usize) -> Option<&mut [f32; STRIP]> {
        layer_index(e, p, l).map(|i| &mut self.layer_strips[i])
    }

    pub fn layer_strip(&self, e: usize, p: usize, l: usize) -> Option<&[f32; STRIP]> {
        layer_index(e, p, l).map(|i| &self.layer_strips[i])
    }

    pub fn pad_strip_mut(&mut self, e: usize, p: usize) -> Option<&mut [f32; STRIP]> {
        (e < ENGINES && p < TRACKS).then(|| &mut self.pad_strips[e * TRACKS + p])
    }

    pub fn pad_strip(&self, e: usize, p: usize) -> Option<&[f32; STRIP]> {
        (e < ENGINES && p < TRACKS).then(|| &self.pad_strips[e * TRACKS + p])
    }

    pub fn engine_strip_mut(&mut self, e: usize) -> Option<&mut [f32; STRIP]> {
        self.engine_strips.get_mut(e)
    }

    pub fn engine_strip(&self, e: usize) -> Option<&[f32; STRIP]> {
        self.engine_strips.get(e)
    }
}

/// Which values the editor shows: the selected engine and pad, and the
/// effect chain on screen (`[engine, pad, layer]`, −1 for none; aux
/// returns `[-4, aux, -1]`, the master `[-3, -1, -1]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct LiveView {
    pub engine: usize,
    pub pad: usize,
    pub fx: Option<[i8; 3]>,
}

/// What the editor gets each tick for a [`LiveView`] (fixed size, filled
/// without allocating).
#[derive(Clone, Debug)]
pub struct LiveSnapshot {
    pub view: LiveView,
    /// The selected pad's layers.
    pub layers: [[f32; LAYER_PARAMS]; LAYERS],
    pub layer_strips: [[f32; STRIP]; LAYERS],
    /// The selected engine's pads.
    pub pad_strips: [[f32; STRIP]; TRACKS],
    pub engine_strips: [[f32; STRIP]; ENGINES],
    /// The viewed effect chain's slots ([`crate::fx::FX_LIVE`] values each).
    pub fx: [[f32; crate::fx::FX_LIVE]; 6],
    /// Per modulator slot: its parameters as the last block used them
    /// ([re:d45697]; −1 for an empty slot) and its output as the slot's
    /// source value from the block's mean ([re:37ad21]).
    pub mod_params: [[f32; crate::modulation::MAX_PARAMS]; 16],
    pub mod_out: [f32; 16],
    /// Per modulator slot: an LFO's running phase (0..1), −1 for the other
    /// types and empty slots.
    pub mod_phase: [f32; 16],
}

impl Default for LiveSnapshot {
    fn default() -> Self {
        LiveSnapshot {
            view: LiveView::default(),
            layers: [[-1.0; LAYER_PARAMS]; LAYERS],
            layer_strips: [[-1.0; STRIP]; LAYERS],
            pad_strips: [[-1.0; STRIP]; TRACKS],
            engine_strips: [[-1.0; STRIP]; ENGINES],
            fx: [[-1.0; crate::fx::FX_LIVE]; 6],
            mod_params: [[-1.0; crate::modulation::MAX_PARAMS]; 16],
            mod_out: [0.0; 16],
            mod_phase: [-1.0; 16],
        }
    }
}
