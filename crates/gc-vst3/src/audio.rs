//! Use the same planners, IR generation and Rack as the standalone. Construction and
//! disposal happen on the control side. An isolated lane owns the left or right image
//! of each stereo input. A mono bus receives the sum at unity gain.
use super::{parameters::*, state::Session, *};
use gc_dsp::{
    blocks::{txt, Processor},
    chain::{self, *},
};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

type Definitions = HashMap<String, Value>;
type Kernels = HashMap<String, Arc<Vec<Vec<f32>>>>;
type BoxFx = Box<dyn Processor>;
const CHUNK: usize = 512;

pub struct Spec {
    preview: Option<Values>,
    pub doc: Value,
    pub users: Definitions,
    pub ir: Option<(u32, Vec<f32>)>,
}
impl Spec {
    pub fn from_state(saved: &Value, preview: Option<&Value>) -> Self {
        let mut doc = preview.unwrap_or(&saved["rig"]).clone();
        let users: Definitions = saved["pedals"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| Some((d.get("id")?.as_str()?.to_owned(), d.clone())))
            .collect();
        let ir = saved.get("ir").and_then(|ir| {
            let rate = u32::try_from(ir["rate"].as_u64()?).ok()?;
            if !(8000..=768000).contains(&rate) {
                return None;
            }
            let samples = ir["samples"]
                .as_array()?
                .iter()
                .take(131072)
                .map(|v| v.as_f64().unwrap_or(0.).clamp(-32., 32.) as f32)
                .collect::<Vec<_>>();
            (!samples.is_empty()).then_some((rate, samples))
        });
        // Keep automatable slots alive even while bypassed. All other bypassed pedals
        // are removed by the shared planner, exactly like in the standalone.
        for k in CORE {
            doc[k]["on"] = json!(true);
        }
        let chain = doc["chain"].as_array_mut().unwrap();
        if !chain.iter().any(|b| b["pedal"] == "gc.klar") {
            chain.insert(0, klar_block());
        }
        if let Some(b) = chain.iter_mut().find(|b| b["pedal"] == "gc.klar") {
            b["on"] = json!(true);
        }
        for b in chain {
            if let Some(d) = gc_model::PEDALS.iter().find(|d| d["id"] == b["pedal"]) {
                b["params"] = gc_model::rig::parameters(d, &b["params"]);
            }
        }
        Self {
            doc,
            users,
            ir,
            preview: preview.map(Values::from_rig),
        }
    }
    fn plan(&self) -> Plan {
        let mut p = chain::plan(&self.doc);
        p.nodes.retain(|n| {
            CORE.contains(&n.kind.as_str())
                || gc_model::PEDALS.iter().any(|d| d["id"] == n.kind)
                || self.users.contains_key(&n.kind)
                || n.json["__def"].is_object()
        });
        p
    }
    fn signature(&self, p: &Plan, sr: f32) -> String {
        let mut sig = p.sig.clone();
        for n in &p.nodes {
            if let Some((key, _)) = kernel_for(n, sr, &|_| None) {
                sig.push('|');
                sig.push_str(&key);
            }
            if n.json["__def"].is_object() {
                sig.push_str(&n.json["__def"].to_string());
            }
        }
        sig
    }
    fn build(&self, p: &Plan, sr: f32, channels: usize) -> Vec<Lane> {
        let decoded = self
            .ir
            .as_ref()
            .map(|(rate, samples)| super::media::resample(samples, *rate as f32, sr));
        let mut cache = Kernels::new();
        let mut kernels = |node: &PlanNode| {
            let (key, make) = kernel_for(node, sr, &|_| decoded.clone())?;
            let irs = cache
                .entry(key.clone())
                .or_insert_with(|| Arc::new(make()))
                .clone();
            Some((key, irs))
        };
        (0..channels)
            .map(|_| {
                let mut rack = Rack::new(sr);
                let (chain, _) = build_chain(p, sr, &self.users, &mut kernels);
                rack.chain = Box::new(chain);
                let mut cabs = Vec::new();
                let current = Values::from_rig(&self.doc).cab.to_index();
                if let Some(node) = p
                    .nodes
                    .iter()
                    .find(|n| n.kind == "cab" && n.json["mode"] != "ir")
                {
                    for (i, id) in Cabinet::ids().unwrap().iter().enumerate() {
                        if i == current {
                            cabs.push(None);
                            continue;
                        }
                        let mut alt = node.clone();
                        alt.json["model"] = json!(id);
                        let mut part = make(&alt, sr, &self.users).unwrap();
                        let (_, irs) = kernels(&alt).unwrap();
                        part.set_kernels(
                            irs.iter()
                                .map(|ir| Box::new(gc_dsp::conv::Convolver::new(ir)))
                                .collect(),
                        );
                        cabs.push(Some(part));
                    }
                }
                Lane {
                    rack,
                    cabs,
                    current,
                }
            })
            .collect()
    }
}

struct Lane {
    rack: Rack,
    cabs: Vec<Option<BoxFx>>,
    current: usize,
}
struct Frame {
    setup: gc_dsp::room::CabSetup,
    preview: Option<Values>,
    params: Vec<Value>,
    sync: Option<f64>,
    blend: f32,
    use_ir: bool,
    klar: Option<usize>,
}
impl Frame {
    fn new(p: &Plan, doc: &Value) -> Self {
        Self {
            preview: None,
            setup: gc_dsp::room::cab_setup(&doc["cab"]),
            params: p.nodes.iter().map(node_params).collect(),
            sync: gc_model::rig::sync_time(txt(&doc["delay"], "sync", "off"), 60.),
            blend: gc_dsp::blocks::num(&doc["cab"], "blend", 0.),
            use_ir: doc["cab"]["mode"] == "ir",
            klar: p
                .nodes
                .iter()
                .position(|n| n.kind == "gc.klar" && n.uid != "__audition"),
        }
    }
}

// One coalescing mailbox per instance. If the editor is busy, render the previous
// state for another block. The consumer never waits for a graph build or frees it.
#[derive(Default)]
pub struct Exchange {
    slot: Mutex<Slot>,
    signature: Mutex<String>,
}
#[derive(Default)]
struct Slot {
    pending: Option<Frame>,
    replacement: Option<Vec<Lane>>,
    retired: Option<Frame>,
    retired_graph: Option<Vec<Lane>>,
}
impl Exchange {
    pub fn prepare(&self, spec: &Spec, sr: f32, count: usize, force: bool) {
        let p = spec.plan();
        let key = spec.signature(&p, sr);
        let mut signature = self.signature.lock();
        let graph = if force || *signature != key {
            let graph = spec.build(&p, sr, count);
            *signature = key;
            Some(graph)
        } else {
            None
        };
        let mut frame = Frame::new(&p, &spec.doc);
        frame.preview = spec.preview;
        let mut slot = self.slot.lock();
        let old = slot.pending.replace(frame);
        let prev = graph.and_then(|lanes| slot.replacement.replace(lanes));
        let retired = (slot.retired.take(), slot.retired_graph.take());
        drop(slot);
        drop((old, prev, retired));
    }
    pub fn clear(&self) {
        *self.slot.lock() = Slot::default();
        self.signature.lock().clear();
    }
}

fn numbers<const N: usize>(v: &mut Value, keys: [&str; N], values: [f32; N]) {
    for (key, n) in keys.into_iter().zip(values) {
        v[key] = Value::from(n);
    }
}
impl Lane {
    fn configure(&mut self, frame: &mut Frame, v: Values, bpm: f64, changed: bool, muted: bool) {
        let f = v.fx;
        let g = Globals {
            in_db: v.input,
            transpose: f.transpose.round() as i32,
            gate_on: v.gate,
            gate_thr: v.threshold,
            gate_rel: f.release,
            out_db: v.output,
            dbl_on: v.double,
            dbl_spread: f.spread,
        };
        self.rack.handle(Msg::Globals(g), &mut drop);
        self.rack.handle(Msg::Mute(muted), &mut drop);
        for (i, (node, params)) in self
            .rack
            .chain
            .nodes
            .iter_mut()
            .zip(&mut frame.params)
            .enumerate()
        {
            let run = |node: &mut Node, params: &Value| {
                node.proc.set(params);
                if let Some(second) = node.twin.as_mut() {
                    second.set(params)
                }
            };
            let was_bypassed = node.bypassed;
            match node.kind.as_str() {
                "amp" => {
                    node.bypassed = !v.amp_on;
                    let id = Channel::ids().unwrap()[v.channel.to_index()];
                    let alternate = match v.channel {
                        Channel::Rhythm => v.punch,
                        Channel::Lead => v.sustain,
                        _ => false,
                    };
                    node.proc.amp_controls(id, v.amp, alternate);
                    if let Some(second) = node.twin.as_mut() {
                        second.amp_controls(id, v.amp, alternate);
                    }
                }
                "cab" => {
                    node.bypassed = !v.cab_on;
                    let next = v.cab.to_index();
                    let switch = self.current != next && !self.cabs.is_empty();
                    if switch {
                        let mut target = self.cabs[next].take().unwrap();
                        target.reset();
                        self.cabs[self.current] = Some(std::mem::replace(&mut node.proc, target));
                        self.current = next;
                    }
                    node.proc.cab_controls(&frame.setup);
                    if !frame.use_ir && (v.blend - frame.blend).abs() > 1e-5 {
                        node.proc.mic_blend(v.blend);
                    }
                }
                "eq" => {
                    node.bypassed = !v.eq;
                    numbers(
                        params,
                        EQ,
                        [f.lc, f.low, f.lmid, f.mid, f.hmid, f.high, f.hc],
                    );
                    run(node, params)
                }
                "delay" => {
                    node.bypassed = !v.delay;
                    let time = frame
                        .sync
                        .map(|ms| (ms * 60. / bpm).min(3000.) as f32)
                        .unwrap_or(f.time);
                    numbers(
                        params,
                        DELAY,
                        [time, f.feedback, f.mix, f.tone, f.modulation],
                    );
                    run(node, params)
                }
                "reverb" => {
                    node.bypassed = !v.verb;
                    numbers(params, ["lowcut", "mix"], [f.cut, f.wet]);
                    run(node, params)
                }
                _ if Some(i) == frame.klar => {
                    node.bypassed = !v.klar_on;
                    numbers(params, KLAR, v.klar);
                    run(node, params)
                }
                _ if changed => run(node, params),
                _ => {}
            }
            if !was_bypassed && node.bypassed {
                node.proc.reset();
                if let Some(twin) = node.twin.as_mut() {
                    twin.reset();
                }
            }
        }
    }
}

#[derive(Default)]
pub struct Engine {
    measuring: Option<(usize, input_level::InputLevel)>,
    published: usize,
    lanes: Vec<Lane>,
    frame: Option<Frame>,
    previous: Option<Vec<Lane>>,
    fade: usize,
    last: Option<(Values, f64, bool)>,
    rendered: bool,
}
impl Engine {
    fn measure(&mut self, bus: &[&mut [f32]], s: &Session) {
        let request = s
            .measurement
            .request
            .load(std::sync::atomic::Ordering::Acquire);
        if request == 0 || request == self.published {
            return;
        }
        if self.measuring.as_ref().map(|m| m.0) != Some(request) {
            self.measuring = Some((request, input_level::InputLevel::new(s.rate.load(Relaxed))));
        }
        let Some((_, probe)) = self.measuring.as_mut() else {
            return;
        };
        // Count stereo as one frame. Avoid phase cancellation and include right-only DI.
        if let [left, right] = bus {
            for (&l, &r) in left.iter().zip(right.iter()) {
                probe.push(if !l.is_finite() || !r.is_finite() {
                    1.0
                } else {
                    l.abs().max(r.abs())
                });
            }
        } else {
            for &x in bus[0].iter() {
                probe.push(x);
            }
        }
        if let Some(mut out) = s.measurement.latest.try_lock() {
            *out = Some((request, *probe));
            if probe.finished() {
                self.published = request;
            }
        }
    }
    fn receive(&mut self, s: &Session) -> bool {
        let Some(mut slot) = s.exchange.slot.try_lock() else {
            return false;
        };
        let Some(frame) = slot.pending.take() else {
            return false;
        };
        slot.retired = self.frame.replace(frame);
        if let Some(lanes) = slot.replacement.take() {
            slot.retired_graph = self.previous.take();
            self.previous = Some(std::mem::replace(&mut self.lanes, lanes));
            self.fade = if self.rendered {
                (s.rate.load(Relaxed) / 40) as usize
            } else {
                0
            };
        }
        true
    }
    pub fn reset(&mut self, p: &Controls) {
        self.receive(&p.store);
        self.last = None;
        self.fade = 0;
        if self.rendered {
            for l in &mut self.lanes {
                l.rack.reset();
            }
        }
        self.rendered = false;
        p.store.meters.reset();
    }
    pub fn run(&mut self, bus: &mut [&mut [f32]], p: &Controls, tempo: Option<f64>) {
        let s = &p.store;
        self.measure(bus, s);
        let changed = self.receive(s);
        let Some(frame) = self.frame.as_mut() else {
            return;
        };
        let bpm = s.tempo(tempo);
        let values = frame.preview.unwrap_or_else(|| p.values());
        let muted = s.mute.load(Relaxed);
        if changed || self.last != Some((values, bpm, muted)) {
            for lane in &mut self.lanes {
                lane.configure(frame, values, bpm, changed || self.last.is_none(), muted)
            }
            self.last = Some((values, bpm, muted));
        }
        let n = bus[0].len();
        let mono = bus.len() == 1;
        let mut peaks = [0f32; 3];
        let mut open = false;
        let fade_len = (s.rate.load(Relaxed) / 40).max(1) as f32;
        let bypass = p.bypass.value();
        // A stopped rack must not replay old delay or reverb tails on resume.
        // Clear history once on entry, even when the host never stops transport.
        if bypass && self.rendered {
            self.fade = 0;
            for lane in &mut self.lanes {
                lane.rack.reset();
            }
        }
        for (ch, (lane, data)) in self.lanes.iter_mut().zip(bus.iter_mut()).enumerate() {
            let (mut l, mut r, mut old_l, mut old_r) =
                ([0.; CHUNK], [0.; CHUNK], [0.; CHUNK], [0.; CHUNK]);
            let mut left = self.fade;
            for samples in data.chunks_mut(CHUNK) {
                let n = samples.len();
                s.meters.capture(samples, true, ch);
                if !bypass {
                    lane.rack
                        .process(samples, &mut l[..n], &mut r[..n], &mut drop);
                    if left != 0 {
                        if let Some(old) = self.previous.as_mut().and_then(|a| a.get_mut(ch)) {
                            old.rack
                                .process(samples, &mut old_l[..n], &mut old_r[..n], &mut drop);
                            for i in 0..n {
                                let mix = left as f32 / fade_len;
                                l[i] += (old_l[i] - l[i]) * mix;
                                r[i] += (old_r[i] - r[i]) * mix;
                                left = left.saturating_sub(1);
                            }
                        }
                    }
                    for (i, x) in samples.iter_mut().enumerate() {
                        *x = if mono {
                            0.5 * (l[i] + r[i])
                        } else if ch == 0 {
                            l[i]
                        } else {
                            r[i]
                        };
                        if !x.is_finite() {
                            *x = 0.
                        }
                    }
                    let m = &lane.rack.meters;
                    open |= m.gate_open;
                    for (dst, peak) in peaks.iter_mut().zip([m.raw, m.input, m.output]) {
                        *dst = dst.max(peak);
                    }
                } else {
                    let peak = samples.iter().fold(0f32, |p, x| p.max(x.abs()));
                    for dst in &mut peaks {
                        *dst = dst.max(peak)
                    }
                }
                s.meters.capture(samples, false, ch);
            }
        }
        self.rendered = !bypass;
        self.fade = self.fade.saturating_sub(n);
        s.meters.update(peaks, open, n, s.rate.load(Relaxed));
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
