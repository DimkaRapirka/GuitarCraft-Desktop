//! Native audio engine: CPAL or Windows ASIO, a shared callback around `gc_dsp::chain::Rack`,
//! analysis/tuner/recorder in a background thread, and the control side that turns rigs into chains.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat};
use crossbeam_channel::{bounded, Receiver, Sender};
use gc_dsp::chain::{build_chain, globals, kernel_for, node_params, plan, Garbage, Msg, Rack};
use gc_dsp::conv::Convolver;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
mod di;
mod input_level;
#[cfg(any(windows, test))]
mod asio;
use input_level::InputLevel;

fn f2u(v: f32) -> u32 { v.to_bits() }
fn u2f(v: u32) -> f32 { f32::from_bits(v) }

/// State shared with the audio callback. The error lock is used only off the render path.
#[derive(Default)]
pub struct Shared {
    pub meter_raw: AtomicU32, pub meter_in: AtomicU32, pub meter_out: AtomicU32, pub gate_open: AtomicBool,
    pub di_playing: AtomicBool, pub di_restart: AtomicBool, pub live: AtomicBool,
    pub metro_on: AtomicBool, pub bpm: AtomicU32, pub metro_level: AtomicU32, pub test_tone: AtomicU32,
    pub recording: AtomicBool, pub out_latency_us: AtomicU32, pub underruns: AtomicU64,
    pub in_latency_us: AtomicU32, pub queued_frames: AtomicU32,
    pub output_error: Mutex<Option<String>>,
}

/// Messages to the audio callback.
pub enum Cb { Rack(Msg), Di(Box<Vec<f32>>) }

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct AudioConfig { #[serde(default)] pub asio: Option<String>, pub mode: String, pub input: Option<String>, pub channel: u16, pub output: Option<String>, #[serde(default)] pub output_pair: u16, #[serde(default)] pub mono: bool, pub buffer: u32, pub sample_rate: Option<u32> }
#[derive(Clone, Debug, Serialize, Default)]
pub struct StreamInfo { pub input_names: Vec<String>, pub output_names: Vec<String>, pub sample_rate: u32, pub buffer: u32, pub output: String, pub input: Option<String>, pub in_channels: u16, pub channel: u16, pub out_channels: u16, pub output_pair: u16, pub output_default_buffer: bool, pub sample_rates: Vec<u32> }

enum AudioCmd {
    Configure(AudioConfig, Sender<Result<StreamInfo, String>>),
    Shutdown(Sender<()>),
}

pub struct Analysis {
    out: Vec<f32>,
    out_pos: usize,
    inp: Vec<f32>,
    inp_pos: usize,
    inp_count: usize,
    inp_rate: u32,
    inp_updated: Option<Instant>,
    input_level: Option<InputLevel>,
    writer: Option<(hound::WavWriter<std::io::BufWriter<std::fs::File>>, PathBuf)>,
}
impl Analysis {
    fn last(buf: &[f32], pos: usize, n: usize) -> Vec<f32> { let len = buf.len(); (0..n).map(|i| buf[(pos + len - n + i) % len]).collect() }
    pub fn last_out(&self, n: usize) -> Vec<f32> { Self::last(&self.out, self.out_pos, n) }
    fn tuner_window(&self) -> Option<(Vec<f32>, f32)> {
        let n = self.inp_rate as usize * gc_dsp::analysis::TUNER_WINDOW_MS / 1000;
        if n == 0 || n > self.inp_count
            || self.inp_updated?.elapsed() > Duration::from_millis(200)
        {
            return None;
        }
        Some((Self::last(&self.inp, self.inp_pos, n), self.inp_rate as f32))
    }
}

struct Control { rig: Value, sig: String, keys: Vec<Option<String>>, user: HashMap<String, Value>, kernels: HashMap<String, Arc<Vec<Vec<f32>>>>, ir_files: HashMap<String, Vec<f32>>, di_src: Option<(Vec<f32>, u32)> }

pub struct Engine {
    pub shared: Arc<Shared>,
    pub analysis: Arc<Mutex<Analysis>>,
    tx: Mutex<Option<Sender<Cb>>>,
    ctl: Mutex<Control>,
    audio: Sender<AudioCmd>,
    pub info: Mutex<StreamInfo>,
    pub di_name: Mutex<String>,
}

impl Engine {
    pub fn new() -> Arc<Self> {
        let (atx, arx) = bounded::<AudioCmd>(8);
        let shared = Arc::new(Shared::default());
        shared.bpm.store(f2u(120.0), Relaxed); shared.metro_level.store(f2u(0.5), Relaxed);
        let analysis = Arc::new(Mutex::new(Analysis {
            out: vec![0.0; 1 << 16], out_pos: 0, inp: Vec::new(), inp_pos: 0,
            inp_count: 0, inp_rate: 0, inp_updated: None, input_level: None, writer: None,
        }));
        let e = Arc::new(Engine { shared, analysis, tx: Mutex::new(None), ctl: Mutex::new(Control { rig: Value::Null, sig: String::new(), keys: vec![], user: HashMap::new(), kernels: HashMap::new(), ir_files: HashMap::new(), di_src: None }),
            audio: atx, info: Mutex::new(StreamInfo::default()), di_name: Mutex::new(String::new()) });
        let e2 = e.clone();
        std::thread::Builder::new().name("gc-audio-ctl".into()).spawn(move || audio_thread(e2, arx)).unwrap();
        e
    }
    pub fn sr(&self) -> f32 { self.info.lock().sample_rate.max(8000) as f32 }
    fn send(&self, m: Cb) { if let Some(tx) = self.tx.lock().as_ref() { let _ = tx.try_send(m); } }

    /// Let the audio thread release the device before the desktop process exits.
    pub fn shutdown(&self) {
        let (done, ack) = bounded(1);
        if self.audio.send_timeout(AudioCmd::Shutdown(done), Duration::from_millis(100)).is_ok() {
            let _ = ack.recv_timeout(Duration::from_secs(2));
        }
    }

    /// (Re)open audio devices. Rebuilds the chain at the new sample rate.
    pub fn configure(&self, cfg: AudioConfig) -> Result<StreamInfo, String> {
        let (rtx, rrx) = bounded(1);
        self.audio.send(AudioCmd::Configure(cfg, rtx)).map_err(|e| e.to_string())?;
        let info = rrx.recv().map_err(|e| e.to_string())??;
        // fresh rack: resend everything
        { let mut c = self.ctl.lock(); c.sig.clear(); c.keys.clear(); c.kernels.clear(); c.ir_files.clear(); }
        let rig = self.ctl.lock().rig.clone();
        if !rig.is_null() { self.set_rig(rig); }
        let di = self.ctl.lock().di_src.clone();
        if let Some((d, sr)) = di { self.send(Cb::Di(Box::new(resample(&d, sr as f32, self.sr())))); }
        Ok(info)
    }

    /// New rig state from the UI: cheap parameter updates when the structure is unchanged, crossfaded rebuild otherwise.
    pub fn set_rig(&self, rig: Value) {
        let sr = self.sr();
        let mut c = self.ctl.lock();
        let p = plan(&rig);
        self.send(Cb::Rack(Msg::Globals(globals(&rig))));
        let ir_cache = c.ir_files.clone();
        let ir_file = |path: &str| -> Option<Vec<f32>> { ir_cache.get(path).cloned().or_else(|| decode_file(path).ok().map(|(d, s)| resample(&d, s as f32, sr))) };
        if p.sig != c.sig {
            let c = &mut *c;
            let (user, cache) = (&c.user, &mut c.kernels);
            let (chain, keys) = build_chain(&p, sr, user, &mut |n| {
                let (k, build) = kernel_for(n, sr, &ir_file)?;
                Some((k.clone(), cache.entry(k).or_insert_with(|| Arc::new(build())).clone()))
            });
            c.keys = keys; c.sig = p.sig.clone();
            self.send(Cb::Rack(Msg::Swap(Box::new(chain))));
        } else {
            let list: Vec<(usize, Value)> = p.nodes.iter().enumerate().map(|(i, n)| (i, node_params(n))).collect();
            self.send(Cb::Rack(Msg::Params(list)));
            let split = p.nodes.iter().position(|n| n.kind == "cab");
            for (i, n) in p.nodes.iter().enumerate() {
                if let Some((k, build)) = kernel_for(n, sr, &ir_file) {
                    if c.keys.get(i).cloned().flatten().as_deref() != Some(k.as_str()) {
                        let irs = c.kernels.entry(k.clone()).or_insert_with(|| Arc::new(build())).clone();
                        if c.kernels.len() > 96 { c.kernels.clear(); }
                        let convs = || irs.iter().map(|ir| Box::new(Convolver::new(ir))).collect::<Vec<_>>();
                        let twin = if split.map_or(false, |s| i > s) { convs() } else { vec![] };
                        self.send(Cb::Rack(Msg::Kernel(i, k.clone(), convs(), twin)));
                        if let Some(slot) = c.keys.get_mut(i) { *slot = Some(k); }
                    }
                }
            }
        }
        // remember decoded IR files
        if let Some(path) = rig.get("cab").and_then(|x| x.get("irPath")).and_then(|x| x.as_str()) {
            if !c.ir_files.contains_key(path) { if let Ok((d, s)) = decode_file(path) { c.ir_files.insert(path.into(), resample(&d, s as f32, sr)); } }
        }
        c.rig = rig;
    }
    pub fn set_user_pedals(&self, defs: Vec<Value>) {
        let mut c = self.ctl.lock();
        c.user = defs.into_iter().filter_map(|d| { let id = d.get("id")?.as_str()?.to_string(); Some((if id.starts_with("user.") { id } else { format!("user.{id}") }, d)) }).collect();
        c.sig.clear();
        let rig = c.rig.clone(); drop(c);
        if !rig.is_null() { self.set_rig(rig); }
    }
    pub fn mute(&self, m: bool) { self.send(Cb::Rack(Msg::Mute(m))); }

    // ---------- DI player ----------
    pub fn load_di(&self, data: Vec<f32>, sr: u32, name: &str) {
        *self.di_name.lock() = name.to_string();
        self.ctl.lock().di_src = Some((data.clone(), sr));
        self.send(Cb::Di(Box::new(resample(&data, sr as f32, self.sr()))));
    }

    // ---------- analysis ----------
    pub fn spectrum(&self, n: usize) -> Vec<f32> { let x = self.analysis.lock().last_out(n); gc_dsp::analysis::spectrum_db(&x) }
    pub fn analyze(&self, seconds: f32) -> Value {
        let sr = self.sr(); let fft = 8192usize; let mut acc = vec![0f32; fft / 2 + 1]; let mut frames = 0;
        let end = std::time::Instant::now() + std::time::Duration::from_secs_f32(seconds.clamp(0.3, 10.0));
        while std::time::Instant::now() < end {
            let x = self.analysis.lock().last_out(fft);
            for (a, p) in acc.iter_mut().zip(gc_dsp::analysis::power_spectrum(&x)) { *a += p; } frames += 1;
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        acc.iter_mut().for_each(|v| *v /= frames.max(1) as f32);
        let (b, total) = gc_dsp::analysis::bands(&acc, sr, fft);
        let names = gc_dsp::analysis::BANDS.map(|x| x.0);
        let r1 = |v: f32| (v * 10.0).round() / 10.0;
        let abs: serde_json::Map<String, Value> = names.iter().zip(b.iter()).map(|(k, v)| (k.to_string(), json!(r1(*v)))).collect();
        let rel: serde_json::Map<String, Value> = names.iter().zip(b.iter()).map(|(k, v)| (k.to_string(), json!(r1(v - total)))).collect();
        let reference: serde_json::Map<String, Value> = names.iter().zip(gc_dsp::analysis::REFERENCE.iter()).map(|(k, v)| (k.to_string(), json!(v))).collect();
        let dev: serde_json::Map<String, Value> = names.iter().zip(b.iter().zip(gc_dsp::analysis::REFERENCE.iter())).map(|(k, (v, r))| (k.to_string(), json!(r1(v - total - r)))).collect();
        let d = |k: &str| dev.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0);
        let mut notes = vec![];
        if d("sub") > 4.0 || d("low") > 3.0 { notes.push(format!("лишний низ: sub {:+.1} дБ, low {:+.1} дБ к эталону. Бубнение 120–250 Гц снимается eq.low (полка 100 Гц, но широкая) и eq.lowmid (400 Гц) или low cut 100–160 Гц", d("sub"), d("low"))); }
        if d("highmid") > 4.0 || d("high") > 5.0 { notes.push("резкий верх: уберите eq.highmid / eq.high или highcut".into()); }
        if d("mid") < -4.0 && d("lowmid") < -4.0 { notes.push("провал середины".into()); }
        let off: Vec<String> = names.iter().filter(|k| d(k).abs() > 3.0).map(|k| format!("{k} {:+.1}", d(k))).collect();
        if notes.is_empty() && off.is_empty() { notes.push("все полосы в пределах ±3 дБ от эталона".into()); }
        else if !off.is_empty() { notes.push(format!("вне ±3 дБ: {}", off.join(", "))); }
        json!({ "bands_dbfs": abs, "bands_relative_db": rel, "reference_relative_db": reference, "deviation_from_reference_db": dev, "assessment": notes.join("; "), "total_dbfs": r1(total), "seconds": seconds, "engine": "rust" })
    }
    pub fn tuner(&self, a4: f32) -> Value {
        let window = self.analysis.lock().tuner_window();
        let Some((x, rate)) = window else { return Value::Null };
        let f = gc_dsp::analysis::yin(&x, rate, 0.12);
        if f <= 0.0 { return Value::Null; }
        const NOTES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
        let a4 = if a4.is_finite() && a4 > 0.0 { a4 } else { 440.0 };
        let n = 12.0 * (f / a4).log2() + 69.0; let ni = n.round() as i32;
        json!({ "freq": (f * 10.0).round() / 10.0, "note": NOTES[ni.rem_euclid(12) as usize], "octave": ni.div_euclid(12) - 1, "cents": ((n - ni as f32) * 100.0).round() as i32 })
    }
    pub fn test_tone(&self) -> Result<(), String> {
        if let Some(error) = self.shared.output_error.lock().clone() {
            return Err(error);
        }
        if self.info.lock().out_channels == 0 {
            return Err("Аудиовыход не открыт".into());
        }
        self.shared.test_tone.fetch_add(1, Relaxed);
        Ok(())
    }
    pub fn input_level(&self, start: bool) -> Value {
        let mut analysis = self.analysis.lock();
        if start {
            analysis.input_level = Some(InputLevel::new(analysis.inp_rate));
        }
        match analysis.input_level.as_ref() {
            Some(probe) => probe.report(),
            None => json!({"state":"unavailable"}),
        }
    }
    pub fn meters(&self) -> Value {
        let s = &self.shared;
        json!({ "raw": u2f(s.meter_raw.load(Relaxed)), "input": u2f(s.meter_in.load(Relaxed)), "output": u2f(s.meter_out.load(Relaxed)), "gateOpen": s.gate_open.load(Relaxed) })
    }

    // ---------- recording (app output → WAV) ----------
    pub fn record_start(&self, path: PathBuf) -> Result<(), String> {
        let spec = hound::WavSpec { channels: 2, sample_rate: self.sr() as u32, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let w = hound::WavWriter::create(&path, spec).map_err(|e| e.to_string())?;
        self.analysis.lock().writer = Some((w, path));
        self.shared.recording.store(true, Relaxed);
        Ok(())
    }
    pub fn record_stop(&self) -> Option<(PathBuf, u64)> {
        self.shared.recording.store(false, Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(80));
        let (w, path) = self.analysis.lock().writer.take()?;
        let _ = w.finalize();
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        Some((path, bytes))
    }
}

mod media;
pub use media::{decode_file, decode_bytes, resample};

pub fn list_devices() -> Value {
    let host = cpal::default_host();
    let names = |it: Option<Vec<cpal::Device>>| it.unwrap_or_default().iter().filter_map(|d| d.name().ok()).collect::<Vec<_>>();
    let inputs = names(host.input_devices().ok().map(|i| i.collect()));
    let outputs = names(host.output_devices().ok().map(|i| i.collect()));
    let di = host.default_input_device().and_then(|d| d.name().ok()); let dout = host.default_output_device().and_then(|d| d.name().ok());
    #[cfg(windows)]
    let drivers = asio::drivers();
    #[cfg(not(windows))]
    let drivers = Vec::<String>::new();
    json!({ "asioDrivers":drivers, "driver":host.id().name(), "inputs": inputs, "outputs": outputs, "defaultInput": di, "defaultOutput": dout })
}

// ------------------------------------------------------------------ audio thread
struct ActiveStreams {
    streams: Vec<cpal::Stream>,
    #[cfg(windows)]
    asio: Option<asio::Session>,
    analysis_worker: JoinHandle<()>,
}

fn audio_thread(e: Arc<Engine>, rx: Receiver<AudioCmd>) {
    let mut active: Option<ActiveStreams> = None;
    // garbage disposal for objects coming back from the callback
    let (gtx, grx) = bounded::<Garbage>(256);
    std::thread::Builder::new().name("gc-garbage".into()).spawn(move || { for g in grx { drop(g); } }).unwrap();
    while let Ok(command) = rx.recv() {
        if let Some(previous) = active.take() {
            drop(previous.streams);
            #[cfg(windows)]
            drop(previous.asio);
            let _ = previous.analysis_worker.join();
        }
        let (cfg, reply) = match command {
            AudioCmd::Configure(cfg, reply) => (cfg, reply),
            AudioCmd::Shutdown(done) => {
                let _ = done.send(());
                break;
            }
        };
        {
            let mut analysis = e.analysis.lock();
            analysis.inp_updated = None;
            analysis.input_level = None;
            analysis.inp_rate = 0;
        }
        e.shared.live.store(false, Relaxed);
        e.shared.in_latency_us.store(0, Relaxed);
        e.shared.out_latency_us.store(0, Relaxed);
        e.shared.queued_frames.store(0, Relaxed);
        *e.tx.lock() = None;
        *e.shared.output_error.lock() = None;
        let result = if let Some(name) = cfg.asio.as_deref() {
            #[cfg(windows)]
            { asio::open(&e, &cfg, name, gtx.clone()) }
            #[cfg(not(windows))]
            { Err(format!("ASIO · {name}: Windows only")) }
        } else {
            let result = open_streams(&e, &cfg, gtx.clone(), None, false);
            #[cfg(windows)]
            let result = retry_wasapi_format(result, &e, &cfg, &gtx);
            result
        };
        let r = result.map(|(streams, info)| { active = Some(streams); info });
        if let Err(error) = &r {
            *e.shared.output_error.lock() = Some(error.clone());
        }
        *e.info.lock() = r.as_ref().cloned().unwrap_or_default();
        let _ = reply.send(r);
    }
}

fn find_input_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    if let Some(name) = name.filter(|name| *name != "default") {
        // A missing guitar interface must not silently open the system microphone.
        return host.input_devices().ok()?.find(|device| device.name().ok().as_deref() == Some(name));
    }
    host.default_input_device()
}

fn find_output_device(host: &cpal::Host, name: Option<&str>) -> Result<cpal::Device, String> {
    if let Some(name) = name.filter(|name| *name != "default") {
        return host.output_devices().map_err(|e| format!("выход: {e}"))?
            .find(|device| device.name().ok().as_deref() == Some(name))
            .ok_or_else(|| format!("выход: устройство недоступно — {name}"));
    }
    host.default_output_device().ok_or_else(|| "выход: нет устройства вывода".into())
}

#[cfg(any(windows, test))]
const OUTPUT_START_TIMEOUT: &str = "выход: драйвер не начал передачу звука";

#[cfg(any(windows, test))]
fn await_output(startup: Receiver<Result<(), String>>, timeout: Duration) -> Result<(), String> {
    startup.recv_timeout(timeout).map_err(|_| OUTPUT_START_TIMEOUT.to_owned())?
}

#[cfg(windows)]
fn retry_wasapi_format(
    mut result: Result<(ActiveStreams, StreamInfo), String>,
    engine: &Arc<Engine>,
    config: &AudioConfig,
    garbage: &Sender<Garbage>,
) -> Result<(ActiveStreams, StreamInfo), String> {
    let unsupported = |reason: &String| {
        let reason = reason.to_ascii_lowercase();
        reason.starts_with("выход:") && (reason.contains("0x88890008")
            || reason.contains("stream configuration is not supported"))
    };
    let retry = |reason: &String| reason == OUTPUT_START_TIMEOUT || unsupported(reason);
    let native = AudioConfig { sample_rate: None, ..config.clone() };
    if config.sample_rate.is_some() && result.as_ref().is_err_and(retry) {
        result = open_streams(engine, &native, garbage.clone(), None, false);
    }
    if result.as_ref().is_err_and(retry) {
        // The native device period is a compatibility fallback for drivers that
        // accept a requested buffer yet never deliver an audio callback.
        result = open_streams(engine, &native, garbage.clone(), None, true);
    }
    if result.as_ref().is_err_and(unsupported) {
        // Some USB drivers reject float during Initialize despite advertising it.
        result = open_streams(engine, &native, garbage.clone(), Some(SampleFormat::I16), true);
    }
    result
}

fn capture_samples<T: Sample>(
    data: &[T],
    channels: usize,
    channel: usize,
    mut send: impl FnMut(f32),
) where f32: FromSample<T> {
    for frame in data.chunks_exact(channels) {
        send(frame[channel].to_sample::<f32>());
    }
}

fn render_samples<T: Sample + FromSample<f32>>(
    data: &mut [T],
    channels: usize,
    pair: usize,
    mono: bool,
    left: &[f32],
    right: &[f32],
) {
    data.fill(T::EQUILIBRIUM);
    for ((frame, &a), &b) in data.chunks_exact_mut(channels).zip(left).zip(right) {
        let first = if mono { (a + b) * 0.5 } else { a };
        frame[pair] = T::from_sample(first.clamp(-1., 1.));
        if let Some(next) = frame.get_mut(pair + 1) {
            *next = T::from_sample(if mono { first } else { b }.clamp(-1., 1.));
        }
    }
}

macro_rules! sample_types {
    ($format:expr, $sample:ident, $body:expr) => {{
        match $format {
            SampleFormat::F32 => { type $sample = f32; $body }
            SampleFormat::F64 => { type $sample = f64; $body }
            SampleFormat::I8 => { type $sample = i8; $body }
            SampleFormat::I16 => { type $sample = i16; $body }
            SampleFormat::I32 => { type $sample = i32; $body }
            SampleFormat::I64 => { type $sample = i64; $body }
            SampleFormat::U8 => { type $sample = u8; $body }
            SampleFormat::U16 => { type $sample = u16; $body }
            SampleFormat::U32 => { type $sample = u32; $body }
            SampleFormat::U64 => { type $sample = u64; $body }
            _ => {}
        }
    }};
}

/// Keep at most one extra capture callback in reserve for timing differences
/// between the two devices. After a stall, jump back near the live edge.
fn trim_live_queue(
    input: &mut rtrb::Consumer<f32>,
    output_frames: usize,
    capture_frames: usize,
) -> usize {
    let available = input.slots();
    let excess = available.saturating_sub(output_frames);
    let reserve = capture_frames.max(output_frames);
    if excess <= reserve {
        return excess;
    }

    let keep = reserve / 4;
    if let Ok(chunk) = input.read_chunk(excess - keep) {
        chunk.commit_all();
        keep
    } else {
        excess
    }
}

// The device layer only supplies and receives frames. Both paths use the same rack,
// dry DI feed, recording and meters. ASIO needs no intermediate capture queue.
type Capture<'a> = dyn FnMut(usize, &mut [f32]) + 'a;
type Playback<'a> = dyn FnMut(usize, &[f32], &[f32]) + 'a;
struct Queues {
    tx: Sender<Cb>,
    acons: rtrb::Consumer<f32>,
    rcons: rtrb::Consumer<f32>,
    tuner_consumer: rtrb::Consumer<f32>,
}
fn renderer(
    shared: Arc<Shared>, sr: u32, live: bool, gtx: Sender<Garbage>,
    mut tuner: Option<rtrb::Producer<f32>>, tuner_consumer: rtrb::Consumer<f32>,
) -> (impl FnMut(usize, &mut Capture<'_>, &mut Playback<'_>) + Send + 'static, Queues) {
    let (tx, rx) = bounded::<Cb>(512);
    let mut rack = Rack::new(sr as f32);
    let (mut aprod, acons) = rtrb::RingBuffer::<f32>::new(1 << 17);
    let (mut rprod, rcons) = rtrb::RingBuffer::<f32>::new(1 << 18);
    let mut di = di::Player::new(sr);
    let mut last_click_bpm = 0.;
    let (mut inp, mut l, mut r) = (vec![0f32; 4096], vec![0f32; 4096], vec![0f32; 4096]);
    let mut metro_n: u64 = 0; let mut tone_seen = shared.test_tone.load(Relaxed); let mut tone_left = 0usize; let mut tone_ph = 0f32;
    let srf = sr as f32;
    let mut trash = move |g: Garbage| { let _ = gtx.try_send(g); };
    let render = move |frames: usize, capture: &mut Capture<'_>, output: &mut Playback<'_>| {
        let mut clip_changed = false;
        while let Ok(m) = rx.try_recv() {
            match m {
                Cb::Rack(m) => rack.handle(m, &mut trash),
                Cb::Di(d) => {
                    trash(Garbage::Samples(di.replace(d)));
                    clip_changed = true;
                }
            }
        }
        let restart = shared.di_restart.swap(false, Relaxed);
        let playing = !live && shared.di_playing.load(Relaxed);
        di.transport(playing, restart);
        let mut done = 0;
        let (mut mr, mut mi, mut mo) = (0f32, 0f32, 0f32);
        let metro = shared.metro_on.load(Relaxed); let bpm = u2f(shared.bpm.load(Relaxed)).max(20.0); let mlev = u2f(shared.metro_level.load(Relaxed));
        if playing && metro && (restart || clip_changed || bpm != last_click_bpm) {
            metro_n = di.position();
        }
        last_click_bpm = if metro { bpm } else { 0. };
        let tt = shared.test_tone.load(Relaxed); if tt != tone_seen { tone_seen = tt; tone_left = (srf * 0.7) as usize; }
        while done < frames {
            let n = (frames - done).min(inp.len());
            let input = &mut inp[..n];
            if live { capture(done, input); }
            else { di.render(input); }
            if let Some(tuner) = tuner.as_mut() {
                for &sample in input.iter() {
                    let _ = tuner.push(sample);
                }
            }
            rack.process(input, &mut l[..n], &mut r[..n], &mut trash);
            mr = mr.max(rack.meters.raw); mi = mi.max(rack.meters.input); mo = mo.max(rack.meters.output);
            let rec = shared.recording.load(Relaxed);
            for i in 0..n {
                let (mut a, mut b) = (l[i], r[i]);
                if rec { let _ = rprod.push(a); let _ = rprod.push(b); }
                let _ = aprod.push(a);
                if metro { // click on every beat, accent on the first of four
                    let period = (srf * 60.0 / bpm) as u64; let ph = metro_n % period; let beat = (metro_n / period) % 4;
                    if (ph as f32) < srf * 0.05 { let t = ph as f32 / srf; let f = if beat == 0 { 1760.0 } else { 1320.0 }; let c = (t * f * std::f32::consts::TAU).sin() * (-t * 90.0).exp() * mlev * 0.5; a += c; b += c; }
                    metro_n += 1;
                }
                if tone_left > 0 { tone_ph += 440.0 / srf; let env = (tone_left as f32 / (srf * 0.05)).min(1.0); let t = (tone_ph * std::f32::consts::TAU).sin() * 0.15 * env; a += t; b += t; tone_left -= 1; }
                l[i] = a;
                r[i] = b;
            }
            output(done, &l[..n], &r[..n]);
            done += n;
        }
        shared.meter_raw.store(f2u(mr), Relaxed); shared.meter_in.store(f2u(mi), Relaxed); shared.meter_out.store(f2u(mo), Relaxed); shared.gate_open.store(rack.meters.gate_open, Relaxed);
    };
    (render, Queues { tx, acons, rcons, tuner_consumer })
}

impl Queues {
    fn start(self, e: &Engine, live: bool, tuner_rate: u32) -> JoinHandle<()> {
        let Self { tx, mut acons, mut rcons, mut tuner_consumer } = self;
        *e.tx.lock() = Some(tx);
        e.shared.live.store(live, Relaxed);

        // analysis / recorder thread for this stream generation
        let an = e.analysis.clone();
        {
            let mut analysis = an.lock();
            analysis.inp_rate = tuner_rate;
            analysis.inp.resize(tuner_rate as usize * gc_dsp::analysis::TUNER_WINDOW_MS / 1000, 0.0);
            analysis.inp_pos = 0;
            analysis.inp_count = 0;
            analysis.inp_updated = None;
        }
        let analysis_worker = std::thread::Builder::new().name("gc-analysis".into()).spawn(move || loop {
            let mut got = false;
            {
                let mut a = an.lock();
                while let Ok(x) = acons.pop() {
                    let pos = a.out_pos;
                    a.out[pos] = x;
                    a.out_pos = (pos + 1) % a.out.len();
                    got = true;
                }
                let mut count = 0;
                while let Ok(x) = tuner_consumer.pop() {
                    if let Some(probe) = a.input_level.as_mut() { probe.push(x); }
                    let pos = a.inp_pos;
                    a.inp[pos] = x;
                    a.inp_pos = (pos + 1) % a.inp.len();
                    count += 1;
                }
                if count > 0 {
                    a.inp_count = (a.inp_count + count).min(a.inp.len());
                    a.inp_updated = Some(Instant::now());
                }
                if let Some((w, _)) = a.writer.as_mut() {
                    while let Ok(x) = rcons.pop() {
                        let _ = w.write_sample((x.clamp(-1.0, 1.0) * 32767.0) as i16);
                    }
                } else {
                    while rcons.pop().is_ok() {}
                }
            }
            if acons.is_abandoned() && !got { break; }
            std::thread::sleep(Duration::from_millis(15));
        }).unwrap();

        analysis_worker
    }
}

fn open_streams(
    e: &Arc<Engine>,
    cfg: &AudioConfig,
    gtx: Sender<Garbage>,
    output_format: Option<SampleFormat>,
    use_device_buffer: bool,
) -> Result<(ActiveStreams, StreamInfo), String> {
    *e.shared.output_error.lock() = None;
    let host = cpal::default_host();
    let out_dev = find_output_device(&host, cfg.output.as_deref())?;
    let def = out_dev.default_output_config().map_err(|e| format!("выход: {e}"))?;
    let format = output_format.unwrap_or(def.sample_format());
    let mut rates = vec![def.sample_rate().0];
    if let Ok(configs) = out_dev.supported_output_configs() {
        for config in configs.filter(|c| c.channels() == def.channels() && c.sample_format() == format) {
            for rate in [44100, 48000, 88200, 96000] {
                if (config.min_sample_rate().0..=config.max_sample_rate().0).contains(&rate) {
                    rates.push(rate);
                }
            }
        }
    }
    rates.sort_unstable();
    rates.dedup();
    let sr = cfg.sample_rate.filter(|r| rates.contains(r)).unwrap_or(def.sample_rate().0);
    let out_ch = def.channels();
    let buffer = cfg.buffer.clamp(32, 4096);
    let out_cfg = cpal::StreamConfig {
        channels: out_ch,
        sample_rate: cpal::SampleRate(sr),
        buffer_size: if use_device_buffer { cpal::BufferSize::Default } else { cpal::BufferSize::Fixed(buffer) },
    };

    // input (live guitar)
    let live = cfg.mode == "live";
    let (mut prod, mut cons) = rtrb::RingBuffer::<f32>::new((sr as usize).max(4096));
    let (tuner_producer, tuner_consumer) = rtrb::RingBuffer::<f32>::new(1 << 16);
    let (live_tuner, di_tuner) = if live {
        (Some(tuner_producer), None)
    } else {
        (None, Some(tuner_producer))
    };
    let capture_frames = Arc::new(AtomicU32::new(0));

    // output + processing
    let (mut render, queues) = renderer(e.shared.clone(), sr, live, gtx, di_tuner, tuner_consumer);
    let shared = e.shared.clone();
    let nch = out_ch as usize;
    let pair_start = (cfg.output_pair as usize * 2).min(nch.saturating_sub(1) / 2 * 2);
    let mono = cfg.mono || pair_start + 1 == nch;
    let output_capture_frames = capture_frames.clone();
    let output_errors = e.shared.clone();
    #[cfg(windows)]
    let (output_started, startup) = bounded(1);
    #[cfg(windows)]
    let output_start_errors = output_started.clone();
    #[cfg(windows)]
    let mut output_started = Some(output_started);
    let out_stream = out_dev.build_output_stream_raw(&out_cfg, format, move |data, info| {
        let timestamp = info.timestamp();
        let latency = timestamp.playback.duration_since(&timestamp.callback);
        shared.out_latency_us.store(latency.map_or(0, |d| d.as_micros().min(u32::MAX as u128) as u32), Relaxed);
        let frames = data.len() / nch;
        if live {
            let queued = trim_live_queue(&mut cons, frames, output_capture_frames.load(Relaxed) as usize);
            shared.queued_frames.store(queued as u32, Relaxed);
        }
        render(frames, &mut |_, input| {
            for s in input { *s = cons.pop().unwrap_or(0.0); }
        }, &mut |offset, left, right| {
            sample_types!(format, T, if let Some(data) = data.as_slice_mut::<T>() {
                render_samples(&mut data[offset*nch..(offset+left.len())*nch], nch, pair_start, mono, left, right);
            });
        });
        #[cfg(windows)]
        if frames > 0 {
            if let Some(started) = output_started.take() {
                let _ = started.try_send(Ok(()));
            }
        }
    }, move |err| {
        let message = format!("выход: {err}");
        eprintln!("[gc] {message}");
        #[cfg(windows)]
        let _ = output_start_errors.try_send(Err(message.clone()));
        *output_errors.output_error.lock() = Some(message);
    }, None).map_err(|e| format!("выход: {e}"))?;
    // Opening the output can set the hardware sample rate of a duplex interface.
    // Query the input afterward so its resampler and tuner see the current rate.
    out_stream.play().map_err(|e| format!("выход: {e}"))?;
    #[cfg(windows)]
    await_output(startup, Duration::from_millis(900))?;
    let mut streams = vec![out_stream];
    let mut in_name = None;
    let mut in_ch = 0;
    let mut channel = cfg.channel;
    let mut tuner_rate = sr;
    if live {
        let in_dev = find_input_device(&host, cfg.input.as_deref()).ok_or("вход: выберите доступное устройство входа")?;
        let icfg = in_dev.default_input_config().map_err(|e| format!("вход: {e}"))?;
        in_ch = icfg.channels(); channel = channel.min(in_ch.saturating_sub(1));
        let in_sr = icfg.sample_rate().0;
        tuner_rate = in_sr;
        let mut tuner_input = live_tuner.unwrap();
        let capture_frames = capture_frames.clone();
        let shared = e.shared.clone();
        in_name = in_dev.name().ok();
        let ratio = in_sr as f32 / sr as f32; let mut phase = 0f32; let mut prev = 0f32;
        let ch = channel as usize; let nch = in_ch as usize;
        let format = icfg.sample_format();
        let s = in_dev.build_input_stream_raw(&cpal::StreamConfig { channels: in_ch, sample_rate: cpal::SampleRate(in_sr), buffer_size: cpal::BufferSize::Fixed(buffer) },
            format, move |data, info| {
                let timestamp = info.timestamp();
                let latency = timestamp.callback.duration_since(&timestamp.capture);
                shared.in_latency_us.store(latency.map_or(0, |d| d.as_micros().min(u32::MAX as u128) as u32), Relaxed);
                capture_frames.store(((data.len() / nch) as f32 / ratio).ceil() as u32, Relaxed);
                sample_types!(format, T, if let Some(data) = data.as_slice::<T>() {
                    capture_samples(data, nch, ch, |x| {
                        let _ = tuner_input.push(x);
                        if (ratio - 1.0).abs() < 1e-4 { let _ = prod.push(x); return; }
                        while phase < 1.0 { let _ = prod.push(prev + (x - prev) * phase); phase += ratio; }
                        phase -= 1.0; prev = x;
                    });
                });
            }, |err| eprintln!("[gc] input stream error: {err}"), None).map_err(|e| format!("вход: {e}"))?;
        s.play().map_err(|e| format!("вход: {e}"))?;
        streams.push(s);
    }
    let analysis_worker = queues.start(e, live, tuner_rate);
    let info = StreamInfo {
        input_names: vec![], output_names: vec![],
        sample_rate: sr, buffer, output: out_dev.name().unwrap_or_default(), input: in_name,
        in_channels: in_ch, channel, out_channels: out_ch, output_pair: (pair_start / 2) as u16,
        output_default_buffer: use_device_buffer, sample_rates: rates,
    };
    Ok((ActiveStreams { streams, #[cfg(windows)] asio: None, analysis_worker }, info))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplex_render_feeds_raw_tuner_and_meters_and_processes_large_blocks() {
        let shared = Arc::new(Shared::default());
        let (garbage, _rx) = bounded(16);
        let (dry, input) = rtrb::RingBuffer::new(8192);
        let (mut render, mut queues) = renderer(shared.clone(), 48000, true, garbage, Some(dry), input);
        let frames = 4096 + 137;
        let mut output = vec![0.0; frames];
        render(frames, &mut |offset, buf| buf.fill(if offset == 0 { 0.1 } else { -0.3 }),
            &mut |offset, l, r| {
                assert_eq!(l, r);
                output[offset..offset + l.len()].copy_from_slice(l);
            });
        assert_eq!(queues.tuner_consumer.slots(), frames);
        for i in 0..frames {
            assert_eq!(queues.tuner_consumer.pop().unwrap(), if i < 4096 { 0.1 } else { -0.3 });
        }
        assert_eq!(u2f(shared.meter_raw.load(Relaxed)), 0.3);
        assert!(output[4095] > 0.0 && output[4096] < 0.0);
    }

    #[test]
    fn live_queue_keeps_only_a_small_reserve_at_256_frames() {
        let (mut producer, mut consumer) = rtrb::RingBuffer::new(4096);
        for i in 0..512 {
            producer.push(i as f32).unwrap();
        }
        // Two arriving callbacks are normal when input and output wake at different times.
        assert_eq!(trim_live_queue(&mut consumer, 256, 256), 256);
        assert_eq!(consumer.slots(), 512);

        for i in 512..1024 {
            producer.push(i as f32).unwrap();
        }
        assert_eq!(trim_live_queue(&mut consumer, 256, 256), 64);
        assert_eq!(consumer.slots(), 320);
        assert_eq!(consumer.pop().unwrap(), 704.0);
    }

    #[test]
    fn output_start_reports_silent_and_failed_drivers() {
        let (tx, rx) = bounded(1);
        assert_eq!(await_output(rx.clone(), Duration::ZERO), Err(OUTPUT_START_TIMEOUT.into()));
        tx.send(Err("device error".into())).unwrap();
        assert_eq!(await_output(rx.clone(), Duration::ZERO), Err("device error".into()));
        tx.send(Ok(())).unwrap();
        assert_eq!(await_output(rx, Duration::ZERO), Ok(()));
    }

    #[test]
    fn integer_audio_uses_the_selected_inputs_and_output_pair() {
        let mut captured = Vec::new();
        capture_samples(&[0i16, 16384, 0, -16384], 2, 1, |sample| captured.push(sample));
        assert_eq!(captured, [0.5, -0.5]);

        let mut output = [0u16; 4];
        render_samples(&mut output, 4, 2, false, &[0.5], &[-0.5]);
        assert_eq!(output, [32768, 32768, 49152, 16384]);
        render_samples(&mut output, 4, 2, true, &[0.75], &[0.25]);
        assert_eq!(output, [32768, 32768, 49152, 49152]);
    }
}
