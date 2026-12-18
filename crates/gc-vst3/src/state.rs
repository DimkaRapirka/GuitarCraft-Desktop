//! DAW projects keep an independent copy of the complete rig and its external audio
//! dependencies. State restoration never opens paths supplied by a project file.
use super::{
    audio::{Engine, Exchange, Spec},
    parameters::klar_block,
    *,
};
use nice_plug::params::persist::PersistentField;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::sync::atomic::{
    AtomicBool, AtomicU32, AtomicUsize,
    Ordering::{Acquire, Release},
};

pub struct Session {
    saved: Mutex<Value>,
    pub exchange: Exchange,
    pub rate: AtomicU32,
    pub channels: AtomicUsize,
    pub meters: Scope,
    pub measurement: Measurement,
    pub revision: AtomicUsize,
    pub mute: AtomicBool,
    pub preview: AtomicBool,
    pub sync: AtomicBool,
    pub manual: AtomicU32,
    pub host: AtomicU32,
}
impl Default for Session {
    fn default() -> Self {
        let mut rig = gc_model::default_rig("GuitarCraft");
        rig["chain"].as_array_mut().unwrap().insert(0, klar_block());
        Self {
            saved: Mutex::new(json!({"rig":rig,"sync":true,"bpm":120})),
            rate: AtomicU32::new(48000),
            channels: AtomicUsize::new(0),
            sync: AtomicBool::new(true),
            manual: AtomicU32::new(120f32.to_bits()),
            host: AtomicU32::new(0),
            exchange: Default::default(),
            meters: Default::default(),
            measurement: Default::default(),
            revision: Default::default(),
            mute: Default::default(),
            preview: Default::default(),
        }
    }
}
impl Session {
    pub fn snapshot(&self) -> Value {
        self.saved.lock().clone()
    }
    pub fn tempo(&self, t: Option<f64>) -> f64 {
        let host = t.filter(|t| t.is_finite() && *t > 0.).unwrap_or(0.);
        self.host.store((host as f32).to_bits(), Relaxed);
        if self.sync.load(Relaxed) && host > 0. {
            host
        } else {
            f32::from_bits(self.manual.load(Relaxed)) as f64
        }
    }
    pub fn activate(&self, rate: f32, count: usize) -> Engine {
        let data = self.saved.lock();
        self.meters.reset();
        self.rate.store(rate.round() as u32, Relaxed);
        self.channels.store(count, Relaxed);
        self.exchange.clear();
        self.exchange.prepare(
            &Spec::from_state(&data, None),
            rate.min(384000.),
            count,
            true,
        );
        Engine::default()
    }
    pub fn deactivate(&self) {
        let _lock = self.saved.lock();
        self.channels.store(0, Relaxed);
        self.measurement.cancel();
        self.exchange.clear();
    }
    pub fn store(
        &self,
        mut data: Value,
        preview: Option<&Value>,
        recall: bool,
    ) -> Result<(), String> {
        if !data.is_object() || !data["rig"].is_object() {
            return Err("Invalid GuitarCraft rack".into());
        }
        let doc = gc_model::normalize(&data["rig"])?;
        if doc["chain"].as_array().is_none_or(|v| {
            v.len() > 256
                || v.iter()
                    .any(|b| b["kind"] == "pedal" && !b["params"].is_object())
        }) || ["input", "output", "amp", "eq", "delay", "reverb", "cab"]
            .iter()
            .any(|k| !doc[*k].is_object())
            || !doc["amp"]["channels"].is_object()
            || !doc["input"]["gate"].is_object()
            || !doc["output"]["doubler"].is_object()
            || Channel::ids()
                .unwrap()
                .iter()
                .any(|k| !doc["amp"]["channels"][*k].is_object())
        {
            return Err("Invalid rack block".into());
        }
        data["rig"] = doc;
        let mut saved = self.saved.lock();
        let count = self.channels.load(Relaxed);
        if count != 0 {
            let force = recall || data["ir"] != saved["ir"] || data["pedals"] != saved["pedals"];
            self.exchange.prepare(
                &Spec::from_state(&data, preview),
                self.rate.load(Relaxed).min(384000) as f32,
                count,
                force,
            );
        }
        self.preview.store(preview.is_some(), Relaxed);
        if preview.is_none() {
            self.sync.store(data["sync"] != false, Relaxed);
            self.manual.store(
                (data["bpm"].as_f64().unwrap_or(120.).clamp(30., 300.) as f32).to_bits(),
                Relaxed,
            );
            *saved = data;
            if recall {
                self.revision.fetch_add(1, Release);
            }
        }
        Ok(())
    }
}
impl<'a> PersistentField<'a, Value> for Session {
    fn set(&self, v: Value) {
        let _ = self.store(v, None, true);
    }
    fn map<F, R>(&self, f: F) -> R
    where
        F: Fn(&Value) -> R,
    {
        f(&self.saved.lock())
    }
}

/// The UI requests a fresh measurement. Only the audio thread owns the running
/// counters. Missing a publication never skips a frame of the underlying signal.
#[derive(Default)]
pub struct Measurement {
    pub request: AtomicUsize,
    next: AtomicUsize,
    pub latest: Mutex<Option<(usize, input_level::InputLevel)>>,
}
impl Measurement {
    pub fn cancel(&self) {
        self.request.store(0, Release);
    }
    pub fn report(&self, start: bool, rate: u32) -> Value {
        if start {
            let id = self.next.fetch_add(1, Relaxed).wrapping_add(1);
            self.request.store(id, Release);
        }
        let id = self.request.load(Acquire);
        if id == 0 {
            return json!({"state":"unavailable"});
        }
        let snapshot = *self.latest.lock();
        match snapshot {
            Some((ticket, probe)) if ticket == id => probe.report(),
            _ => input_level::InputLevel::new(rate).report(),
        }
    }
}

const WINDOW: usize = 32768;
pub struct Scope {
    peaks: [AtomicU32; 3],
    gate: AtomicBool,
    pub visible: AtomicBool,
    // Keep stereo channels separate. The UI chooses a complete analysis
    // window from one channel, so phase-opposed inputs can't cancel.
    ring: [Vec<AtomicU32>; 4],
    end: [AtomicUsize; 4],
}
impl Default for Scope {
    fn default() -> Self {
        Self {
            peaks: Default::default(),
            gate: Default::default(),
            visible: Default::default(),
            ring: std::array::from_fn(|_| (0..WINDOW).map(|_| AtomicU32::new(0)).collect()),
            end: Default::default(),
        }
    }
}
impl Scope {
    pub fn reset(&self) {
        for x in &self.peaks {
            x.store(0, Relaxed);
        }
        for end in &self.end {
            end.store(0, Release);
        }
        self.gate.store(false, Relaxed);
    }
    pub fn capture(&self, buf: &[f32], input: bool, channel: usize) {
        if !self.visible.load(Relaxed) {
            return;
        }
        let i = 2 * input as usize + channel;
        let mut pos = self.end[i].load(Relaxed);
        for x in buf {
            self.ring[i][pos % WINDOW].store(x.to_bits(), Relaxed);
            pos = pos.wrapping_add(1);
        }
        self.end[i].store(pos, Release);
    }
    pub fn update(&self, new: [f32; 3], gate: bool, n: usize, sr: u32) {
        let decay = (-5. * n as f32 / sr as f32).exp();
        for (m, x) in self.peaks.iter().zip(new) {
            m.store(
                (f32::from_bits(m.load(Relaxed)) * decay).max(x).to_bits(),
                Relaxed,
            )
        }
        self.gate.store(gate, Relaxed);
    }
    pub fn values(&self) -> Value {
        let [raw, input, output] = self
            .peaks
            .each_ref()
            .map(|x| f32::from_bits(x.load(Relaxed)));
        json!({"raw":raw,"input":input,"output":output,"gateOpen":self.gate.load(Relaxed)})
    }
    pub fn last(&self, input: bool, n: usize) -> Vec<f32> {
        let i = 2 * input as usize;
        let left = self.window(i, n);
        if self.end[i + 1].load(Acquire) == 0 {
            return left;
        }
        let right = self.window(i + 1, n);
        let power = |data: &[f32]| data.iter().map(|x| x * x).sum::<f32>();
        if power(&right) > power(&left) {
            right
        } else {
            left
        }
    }
    fn window(&self, i: usize, n: usize) -> Vec<f32> {
        let end = self.end[i].load(Acquire);
        (0..n)
            .rev()
            .map(|k| {
                if end <= k {
                    0.
                } else {
                    f32::from_bits(self.ring[i][(end - k - 1) % WINDOW].load(Relaxed))
                }
            })
            .collect()
    }
    pub fn tuner(&self, sr: f32, reference: f32) -> Value {
        let x = self.last(true, ((sr * 0.1) as usize).clamp(2048, WINDOW));
        let f = gc_dsp::analysis::yin(&x, sr, 0.12);
        if f <= 0. {
            return Value::Null;
        }
        let note = 12. * (f / reference.clamp(350., 500.)).log2() + 69.;
        let key = note.round() as i32;
        let names = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
        ];
        json!({"freq":f,"note":names[key.rem_euclid(12) as usize],"octave":key.div_euclid(12)-1,"cents":((note-key as f32)*100.).round() as i32})
    }
}
