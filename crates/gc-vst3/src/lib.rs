//! GuitarCraft insert effect. The DAW owns audio devices, clock, transport and automation.
mod audio;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../../src-tauri/src/backgrounds.rs"]
mod backgrounds;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../../src-tauri/src/catalog.rs"]
mod catalog;
#[cfg(any(windows, target_os = "macos"))]
mod editor;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../../src-tauri/src/files.rs"]
#[allow(dead_code)]
mod files;
#[path = "../../../src-tauri/src/engine/input_level.rs"]
mod input_level;
#[path = "../../../src-tauri/src/engine/media.rs"]
#[allow(dead_code)]
mod media;
mod parameters;
mod state;
use nice_plug::prelude::*;
use std::sync::{atomic::Ordering::Relaxed, Arc};

#[derive(Enum, Copy, Clone, PartialEq, Debug)]
enum Channel {
    #[id = "clean"]
    Clean,
    #[id = "crunch"]
    Crunch,
    #[id = "rhythm"]
    Rhythm,
    #[id = "lead"]
    Lead,
}

#[derive(Enum, Copy, Clone, PartialEq, Debug)]
enum Cabinet {
    #[id = "1x12-open"]
    #[name = "1x12 Open Back"]
    Open,
    #[id = "2x12-chime"]
    #[name = "2x12 Chime"]
    Chime,
    #[id = "4x12-v"]
    #[name = "4x12 Vintage 30"]
    Vintage,
    #[id = "4x12-g"]
    #[name = "4x12 Greenback"]
    Green,
    #[id = "1x10-tiny"]
    #[name = "1x10 Tweed"]
    Tweed,
}

#[derive(Params)]
struct Controls {
    #[persist = "rack"]
    store: state::Session,
    #[nested]
    fx: parameters::Effects,
    #[id = "rack_revision"]
    revision: IntParam,
    #[id = "amp_on"]
    amp_on: BoolParam,
    #[id = "eq_on"]
    eq_on: BoolParam,
    #[id = "delay_on"]
    delay_on: BoolParam,
    #[id = "verb_on"]
    verb_on: BoolParam,
    #[id = "doubler"]
    double: BoolParam,
    #[id = "bypass"]
    bypass: BoolParam,
    #[id = "input"]
    input: FloatParam,
    #[id = "gate_on"]
    gate_on: BoolParam,
    #[id = "gate_db"]
    threshold: FloatParam,
    #[id = "klar_on"]
    klar_on: BoolParam,
    #[id = "klar_gain"]
    drive: FloatParam,
    #[id = "klar_bass"]
    drive_bass: FloatParam,
    #[id = "klar_treble"]
    drive_treble: FloatParam,
    #[id = "klar_out"]
    level: FloatParam,
    #[id = "channel"]
    channel: EnumParam<Channel>,
    #[id = "gain"]
    gain: FloatParam,
    #[id = "bass"]
    bass: FloatParam,
    #[id = "middle"]
    middle: FloatParam,
    #[id = "treble"]
    treble: FloatParam,
    #[id = "presence"]
    presence: FloatParam,
    #[id = "depth"]
    depth: FloatParam,
    #[id = "master"]
    master: FloatParam,
    #[id = "cab_on"]
    cab_on: BoolParam,
    #[id = "cab"]
    cab: EnumParam<Cabinet>,
    #[id = "mic"]
    mic: FloatParam,
    #[id = "output"]
    output: FloatParam,
    #[id = "rhythm_punch"]
    punch: BoolParam,
    #[id = "lead_sustain"]
    sustain: BoolParam,
}

impl Default for Controls {
    fn default() -> Self {
        let dial = |name, value| {
            FloatParam::new(name, value, FloatRange::Linear { min: 0., max: 10. })
                .with_step_size(0.01)
        };
        let db = |name, value, min, max| {
            FloatParam::new(name, value, FloatRange::Linear { min, max })
                .with_step_size(0.1)
                .with_unit(" dB")
        };
        Self {
            store: Default::default(),
            fx: Default::default(),
            amp_on: BoolParam::new("Amplifier enabled", true),
            punch: BoolParam::new("Rhythm Punch", false),
            sustain: BoolParam::new("Lead Sustain", false),
            eq_on: BoolParam::new("EQ enabled", true),
            delay_on: BoolParam::new("Delay enabled", false),
            verb_on: BoolParam::new("Reverb enabled", true),
            double: BoolParam::new("Doubler", false),
            revision: IntParam::new("Rack revision", 0, IntRange::Linear { min: 0, max: 65535 })
                .non_automatable()
                .hide(),
            bypass: BoolParam::new("Bypass", false).make_bypass(),
            input: db("Input", 0., -24., 24.),
            gate_on: BoolParam::new("Gate", true),
            threshold: db("Gate threshold", -62., -96., -10.),
            klar_on: BoolParam::new("Klar Drive", false),
            drive: dial("Klar gain", 3.),
            drive_bass: dial("Klar bass", 6.),
            drive_treble: dial("Klar treble", 5.),
            level: dial("Klar output", 5.5),
            channel: EnumParam::new("Channel", Channel::Crunch),
            gain: dial("Gain", 5.),
            bass: dial("Bass", 5.),
            middle: dial("Middle", 5.),
            treble: dial("Treble", 5.),
            presence: dial("Presence", 5.),
            depth: dial("Depth", 5.),
            master: dial("Master", 5.),
            cab_on: BoolParam::new("Cabinet enabled", true),
            cab: EnumParam::new("Cabinet", Cabinet::Vintage),
            mic: FloatParam::new(
                "Ribbon 121 blend",
                0.,
                FloatRange::Linear { min: 0., max: 100. },
            )
            .with_step_size(0.1)
            .with_unit(" %"),
            output: db("Output", 0., -36., 12.),
        }
    }
}

#[derive(Default)]
struct GuitarCraft {
    params: Arc<Controls>,
    audio: audio::Engine,
}

impl Plugin for GuitarCraft {
    const NAME: &'static str = "GuitarCraft";
    const VENDOR: &'static str = "GuitarCraft";
    const URL: &'static str = "https://guitarcraft.netlify.app";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const SAMPLE_ACCURATE_AUTOMATION: bool = true;
    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(2),
            main_output_channels: NonZeroU32::new(2),
            ..AudioIOLayout::const_default()
        },
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(1),
            main_output_channels: NonZeroU32::new(1),
            ..AudioIOLayout::const_default()
        },
    ];
    #[cfg(any(windows, target_os = "macos"))]
    type Editor = editor::RackEditor;
    #[cfg(not(any(windows, target_os = "macos")))]
    type Editor = ();
    type SysExMessage = ();
    type BackgroundTask = ();
    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }
    fn filter_state(state: &mut PluginState) {
        // Loading a pre-0.14 project into a running instance must also switch
        // off an alternate voice left on by the previous session.
        for id in ["rhythm_punch", "lead_sustain"] {
            state
                .params
                .entry(id.into())
                .or_insert(nice_plug::plugin::ParamValue::Bool(false));
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    fn editor(&mut self, _: AsyncExecutor<Self>) -> Option<Self::Editor> {
        Some(editor::RackEditor(self.params.clone()))
    }
    fn activate(
        &mut self,
        layout: &AudioIOLayout,
        cfg: &BufferConfig,
        _: &mut impl ActivateContext<Self>,
    ) -> bool {
        let channels = layout.main_output_channels.map_or(0, |n| n.get());
        if !(1000.0..=2000000.).contains(&cfg.sample_rate) || !(1..=2).contains(&channels) {
            return false;
        }
        self.audio = self
            .params
            .store
            .activate(cfg.sample_rate, channels as usize);
        true
    }
    fn reset(&mut self) {
        self.audio.reset(&self.params);
    }
    fn deactivate(&mut self) {
        self.params.store.deactivate();
        self.audio = Default::default();
    }
    fn process(
        &mut self,
        buffer: &mut Buffer,
        _: &mut AuxiliaryBuffers,
        ctx: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        if buffer.samples() == 0 {
            return ProcessStatus::Normal;
        }
        let sr = self.params.store.rate.load(Relaxed);
        self.audio
            .run(buffer.as_slice(), &self.params, ctx.transport().tempo);
        ProcessStatus::Tail(sr.saturating_mul(30))
    }
}
impl Vst3Plugin for GuitarCraft {
    const VST3_CLASS_ID: [u8; 16] = *b"GtrCraftAmpVST01";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Distortion];
}
nice_export_vst3!(GuitarCraft);
