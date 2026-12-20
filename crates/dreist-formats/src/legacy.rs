//! On-disk names of the legacy instrument that the apps read for
//! compatibility: where its content is installed, its marker files, its
//! document root element and the names its skins use. They must stay
//! byte-identical.

use crate::params::{LayerParam, TransmodSource};

use std::path::PathBuf;

/// The legacy documents folder under the home folder (user content).
pub const DOCUMENTS_DIR: &str = "Documents/FXpansion/Geist2";

/// The installed factory content under the home folder.
pub const CONTENT_DIR: &str = "Documents/FXpansion/Geist2/Content";

/// The demo library inside the factory content.
pub const DEMO_FACTORY: &str = "Geist2 Demo Factory";

/// The lite edition's factory content under the home folder (REX loops).
pub const LITE_FACTORY: &str = "Documents/ableton/FXpansion/GeistLite/AudioData/GeistLite Factory";

/// A folder's "do not slice" marker file.
pub const NOSLICE_FILE: &str = "Geist.noslice";

/// The document root element of project and part files.
pub const ROOT_ELEMENT: &str = "Geist";

/// The stored type name of the Reverb effect.
pub const REVERB_TYPE: &str = "FXpansion Reverb";

/// Icon font families named by legacy skins.
pub const ICON_FAMILIES: [&str; 2] = ["FXpansion-Geist2-Icons", "FXpansion-Geist2-Browser"];

/// The installed factory content (`DREIST_CONTENT` overrides it).
pub fn content_dir() -> PathBuf {
    std::env::var_os("DREIST_CONTENT").map(PathBuf::from).unwrap_or_else(|| crate::paths::home().join(CONTENT_DIR))
}

/// A file of the demo library (`rel` inside [`DEMO_FACTORY`]).
pub fn demo(rel: &str) -> PathBuf {
    content_dir().join(DEMO_FACTORY).join(rel)
}

/// The original v1's per-step routing-depth lanes (its on-disk names), the
/// step lanes after the 93 shared ones ([`crate::params::V1_ROUTING_LANE`]
/// onwards): the depths of the layer's routings 0..3.
pub const ROUTING_DEPTH_LANES: [&str; 4] = ["Ampenvdepth1", "Ampenvdepth2", "Freeenvdepth1", "Freeenvdepth2"];

/// The original v1's layer routing element and its slot names.
pub const ROUTING_ELEMENT: &str = "LayerModulationRouting";
const ROUTING_DESTS: [&str; 4] = ["Pitch", "Cutoff", "Resonance", "Drive"];
const NO_DESTINATION: &str = "No destination";

/// A routing slot's destination (0 pitch, 1 cutoff, 2 resonance, 3 drive)
/// and depth (0..1, 0.5 = none).
pub type RoutingSlot = Option<(u8, f32)>;

/// The original v1's four envelope routings of a layer, by slot (0 and 1
/// the amp envelope's, 2 and 3 the free envelope's); `None` when the layer
/// carries none (a v2 document).
pub fn routing_slots(layer: &crate::Node) -> Option<[RoutingSlot; 4]> {
    let mut any = false;
    let slots = std::array::from_fn(|i| {
        let r = layer.child(ROUTING_ELEMENT, &format!("ModRouting{i}"))?;
        any = true;
        let dest = ROUTING_DESTS.iter().position(|d| r.attr("ModulationDestination") == Some(d))? as u8;
        Some((dest, r.f32("ModulationDepth").unwrap_or(0.5)))
    });
    any.then_some(slots)
}

/// Write routing slot `i` (`None`: no destination) into `layer`.
pub fn set_routing_slot(layer: &mut crate::Node, i: usize, slot: RoutingSlot) {
    let r = layer.child_mut_or_insert(ROUTING_ELEMENT, &format!("ModRouting{i}"));
    let (dest, depth) = match slot {
        Some((d, v)) => (ROUTING_DESTS.get(d as usize).copied().unwrap_or(NO_DESTINATION), v),
        None => (NO_DESTINATION, 0.5),
    };
    r.set("ModulationDestination", dest).set("ModulationDepth", crate::node::format_g16(depth as f64));
}

/// Layer version written by the last original ([re:87acba]).
const LAYER_VERSION: u32 = 3300;

/// Bring every layer under `n` saved before version 3.3 to the present
/// parameters, as the original's loader does ([re:87acba]). A layer is
/// older when its `Ver` says so; the others stay untouched.
///
/// A value the layer already stores under its present name stays: the
/// original never writes both, but a project of an older file saved again
/// by the app has the old attributes next to the values edited since.
pub fn upgrade_layers(n: &mut crate::Node) {
    if n.class == "Layer" {
        upgrade_layer(n);
    } else {
        n.children.iter_mut().for_each(upgrade_layers);
    }
}

fn upgrade_layer(n: &mut crate::Node) {
    let Some(ver) = n.f32("Ver").map(|v| (v * 1000.0).round() as u32).filter(|v| *v < LAYER_VERSION) else { return };
    let old = n.clone();
    n.version = Some(LAYER_VERSION);
    n.attrs.retain(|(k, _)| !OLD_LAYER_ATTRS.contains(&k.as_str()) && !k.starts_with("Envelope"));
    n.children.retain(|c| c.class != ROUTING_ELEMENT);
    let num = |v: f32| crate::node::format_g16(v as f64);
    let mut set = |k: &str, v: f32| {
        if old.attr(k).is_none() {
            n.set(k, num(v));
        }
    };
    // Velocity amounts: depths of the velocity source.
    for (k, p) in [("V2C", LayerParam::FilterCutoff), ("V2P", LayerParam::CoarseTune)] {
        if let (Some(v), Some(key)) = (old.f32(k), TransmodSource::Velocity.attr(p.name())) {
            set(&key, v + v - 1.0);
        }
    }
    let switch = |on: bool| if on { 1.0 } else { 0.0 };
    set(LayerParam::TimestretchActive.name(), switch(old.bool("UsesTimestretch").unwrap_or(false)));
    set(LayerParam::TimestretchTracksBPM.name(), switch(old.bool("TSTracksBPM").unwrap_or(false)));
    set(LayerParam::TimestretchMode.name(), switch(old.attr("TSMode") == Some("Fast")));
    envelopes(&old, ver, &mut set);
    // The last of an envelope's routings to a destination counts.
    for i in (0..4).rev() {
        let Some(r) = old.child(ROUTING_ELEMENT, &format!("ModRouting{i}")) else { continue };
        let depth = r.f32("ModulationDepth").unwrap_or(0.5);
        let param = match r.attr("ModulationDestination") {
            Some("Cutoff") => LayerParam::FilterCutoff,
            Some("Resonance") => LayerParam::FilterResonance,
            Some("Drive") => LayerParam::FilterDrive,
            Some("Pitch") => LayerParam::CoarseTune,
            _ => continue,
        };
        let source = if i < 2 { TransmodSource::AmpEnvelope } else { TransmodSource::FreeEnvelope };
        if let Some(key) = source.attr(param.name()).filter(|k| (depth - 0.5).abs() >= 1e-6 && n.attr(k).is_none()) {
            n.set(&key, num((depth + depth - 1.0).clamp(-1.0, 1.0)));
        }
    }
    // The filter's scales before 3.2.
    if ver < 3200 {
        let get = |p: LayerParam| old.f32(p.name()).unwrap_or(p.default_value());
        let c = get(LayerParam::FilterCutoff).powi(2);
        let cutoff = ((c * c * 400.36362 + 0.5454545).ln() + 2.0794415) * 0.12022459;
        let resonance = get(LayerParam::FilterResonance) * 1.320132 - 0.11111111;
        n.set(LayerParam::FilterCutoff.name(), num(cutoff.clamp(0.0, 1.0)));
        n.set(LayerParam::FilterResonance.name(), num(resonance.clamp(0.0, 1.0)));
    }
}

/// Attributes only older layers have (besides the envelopes').
const OLD_LAYER_ATTRS: [&str; 8] = ["Ver", "V2C", "V2P", "UsesTimestretch", "TSTracksBPM", "TSMode", "SourceBPM", "DestinationBPM"];

/// `Envelope<e>Param<i>`: the amp (0) and free (1) envelope's attack,
/// decay, sustain, hold, release and three curves. Before 3.0 the holds
/// come from the sample (−1) and the old default envelope's decay of .5
/// becomes the present default.
fn envelopes(old: &crate::Node, ver: u32, set: &mut impl FnMut(&str, f32)) {
    for (e, first) in [LayerParam::AmpEnvAttack, LayerParam::FreeEnvAttack].into_iter().enumerate() {
        let param = |i: usize| LayerParam::ALL[first as usize + i];
        let mut vals: [Option<f32>; 8] = std::array::from_fn(|i| old.f32(&format!("Envelope{e}Param{i}")).map(|v| v.clamp(0.0, 1.0)));
        if ver < 3000 {
            vals[3] = Some(-1.0);
            let is = |i: usize, x: f32| (vals[i].unwrap_or(param(i).default_value()) - x).abs() <= 1e-6;
            if is(0, 0.0) && is(1, 0.5) && is(2, 1.0) && is(4, 0.001) {
                vals[1] = Some(0.02);
            }
        }
        for (i, v) in vals.into_iter().enumerate() {
            if let Some(v) = v {
                set(param(i).name(), v);
            }
        }
    }
}

#[cfg(test)]
mod routing_tests {
    use super::*;

    #[test]
    fn routing_slots_round_trip() {
        let mut l = crate::Node::parse(r#"<Layer name="Layer0"><LayerModulationRouting name="ModRouting0" ModulationDepth="0.9" ModulationDestination="Cutoff" /><LayerModulationRouting name="ModRouting3" ModulationDepth="0.3" ModulationDestination="No destination" /></Layer>"#).unwrap();
        assert_eq!(routing_slots(&l), Some([Some((1, 0.9)), None, None, None]));
        set_routing_slot(&mut l, 2, Some((0, 0.25)));
        set_routing_slot(&mut l, 0, None);
        assert_eq!(routing_slots(&l), Some([None, None, Some((0, 0.25)), None]));
        assert_eq!(routing_slots(&crate::Node::new("Layer", Some("Layer0"))), None);
        assert_eq!(crate::params::step_lane_index("Freeenvdepth2"), Some(crate::params::V1_ROUTING_LANE + 3));
        assert_eq!(crate::params::step_lane_name(crate::params::V1_ROUTING_LANE), Some("Ampenvdepth1"));
        assert_eq!(crate::params::step_lane_default(crate::params::V1_ROUTING_LANE + 2), 0.5);
    }

    fn upgraded(layer: &str) -> crate::Node {
        let mut root = crate::Node::parse(&format!(r#"<root><Engine name="Engine0"><Pad name="Pad0">{layer}</Pad></Engine></root>"#)).unwrap();
        upgrade_layers(&mut root);
        root.children[0].children[0].children[0].clone()
    }

    fn near(n: &crate::Node, k: &str, v: f32) {
        let got = n.f32(k);
        assert!(got.is_some_and(|g| (g - v).abs() < 1e-5), "{k}: {got:?}, not {v}");
    }

    const ENVELOPES: &str = r#"Envelope0Param0="0.1" Envelope0Param1="0.4" Envelope0Param2="0" Envelope0Param3="0.41" Envelope0Param4="0.2" Envelope0Param5="0.3" Envelope0Param6="0.6" Envelope0Param7="0.7"
        Envelope1Param0="0" Envelope1Param1="0.35" Envelope1Param2="0.25" Envelope1Param3="-1" Envelope1Param4="1.5" Envelope1Param5="0.5" Envelope1Param6="0.5" Envelope1Param7="0.5" EnvelopeType0="ADSR""#;

    #[test]
    fn older_layers_keep_their_envelopes() {
        let l = upgraded(&format!(r#"<Layer name="Layer0" Ver="3.2" {ENVELOPES} />"#));
        for (k, v) in [
            ("AmpEnvAttack", 0.1),
            ("AmpEnvDecay", 0.4),
            ("AmpEnvSustain", 0.0),
            ("AmpEnvHold", 0.41),
            ("AmpEnvRelease", 0.2),
            ("AmpEnvAttackCurve", 0.3),
            ("AmpEnvDecayCurve", 0.6),
            ("AmpEnvReleaseCurve", 0.7),
            ("FreeEnvDecay", 0.35),
            ("FreeEnvSustain", 0.25),
            ("FreeEnvHold", 0.0),
            ("FreeEnvRelease", 1.0),
        ] {
            near(&l, k, v);
        }
        assert_eq!(l.version, Some(3300));
        assert!(!l.attrs.iter().any(|(k, _)| k == "Ver" || k.starts_with("Envelope")));
    }

    /// Before 3.0 the hold comes from the sample, and an untouched
    /// envelope's decay is the newer default.
    #[test]
    fn layers_before_3_0_get_their_hold_from_the_sample() {
        let l = upgraded(r#"<Layer name="Layer0" Ver="2.9" Envelope0Param0="0" Envelope0Param1="0.5" Envelope0Param2="1" Envelope0Param3="0.3" Envelope0Param4="0.001" Envelope1Param1="0.4" />"#);
        near(&l, "AmpEnvHold", -1.0);
        near(&l, "FreeEnvHold", -1.0);
        near(&l, "AmpEnvDecay", 0.02);
        near(&l, "FreeEnvDecay", 0.4);
    }

    #[test]
    fn older_layers_keep_modulation_stretch_and_filter() {
        let l = upgraded(
            r#"<Layer name="Layer0" Ver="3.1" V2C="0.75" V2P="0.25" UsesTimestretch="true" TSTracksBPM="true" TSMode="Fast" SourceBPM="90" DestinationBPM="120" Cutoff="0.5" Resonance="0.5">
                <LayerModulationRouting name="ModRouting0" ModulationDepth="0.9" ModulationDestination="Cutoff" />
                <LayerModulationRouting name="ModRouting1" ModulationDepth="0.7" ModulationDestination="Cutoff" />
                <LayerModulationRouting name="ModRouting2" ModulationDepth="0.25" ModulationDestination="Pitch" />
                <LayerModulationRouting name="ModRouting3" ModulationDepth="0.5" ModulationDestination="Drive" />
                <FixedString name="LayerName" string="Kick" />
            </Layer>"#,
        );
        near(&l, "Cutoff_Velocity", 0.5);
        near(&l, "CoarseTune_Velocity", -0.5);
        near(&l, "TimestretchActive", 1.0);
        near(&l, "TimestretchTracksBPM", 1.0);
        near(&l, "TimestretchMode", 1.0);
        // The last routing to a destination counts.
        near(&l, "Cutoff_AmpEnvelope", 0.4);
        near(&l, "CoarseTune_FreeEnvelope", -0.5);
        assert_eq!(l.f32("FilterDrive_FreeEnvelope"), None);
        near(&l, "Cutoff", ((0.0625f32 * 400.36362 + 0.5454545).ln() + 2.0794415) * 0.12022459);
        near(&l, "Resonance", 0.5 * 1.320132 - 0.11111111);
        // Only what the newer layer knows is left.
        assert!(l.f32("SourceBPM").is_none() && routing_slots(&l).is_none());
        assert_eq!(l.children.len(), 1);
    }

    #[test]
    fn present_layers_are_left_alone() {
        for x in [r#"<Layer name="Layer0" version="3300" AmpEnvDecay="0.3" />"#, r#"<Layer name="Layer0" Ver="3.3" AmpEnvDecay="0.3" Envelope0Param1="0.9" />"#] {
            assert_eq!(upgraded(x), crate::Node::parse(x).unwrap());
        }
    }

    /// A project of an older file saved again by this app has the old
    /// attributes and the values edited since: those stay.
    #[test]
    fn values_edited_since_stay() {
        let l = upgraded(r#"<Layer name="Layer0" Ver="3.2" Envelope0Param1="0.4" Envelope0Param2="0" AmpEnvSustain="0.7" />"#);
        near(&l, "AmpEnvDecay", 0.4);
        near(&l, "AmpEnvSustain", 0.7);
    }
}
