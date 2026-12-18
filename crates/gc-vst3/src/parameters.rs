//! Stable host parameter IDs. The complete, ordered preset is stored separately so even
//! duplicate and user-defined pedals round-trip without inventing parameter IDs on the fly.
use super::*;
use gc_dsp::blocks::{num, txt};
use serde_json::{json, Value};

pub const AMP: [&str; 7] = [
    "gain", "bass", "mid", "treble", "presence", "depth", "master",
];
pub const KLAR: [&str; 4] = ["gain", "bass", "tone", "level"];
pub const EQ: [&str; 7] = [
    "lowcut", "low", "lowmid", "mid", "highmid", "high", "highcut",
];
pub const DELAY: [&str; 5] = ["time", "feedback", "mix", "tone", "mod"];

macro_rules! effects {
    ($($id:literal $prop:ident $name:literal $path:literal $default:literal $lo:expr,$hi:expr;)*)=>{
        #[derive(Params)]
        pub struct Effects {$(#[id=$id] pub $prop:FloatParam,)*}
        impl Default for Effects {
            fn default()->Self {Self {$($prop: FloatParam::new($name,$default,FloatRange::Linear{min:$lo,max:$hi}),)*}}
        }
        #[derive(Copy,Clone,PartialEq,Debug)]
        pub struct FxValues {$(pub $prop:f32,)*}
        impl FxValues {
            fn read(f:&Effects)->Self {Self {$($prop:f.$prop.value(),)*}}
            fn extract(doc:&Value)->Self {Self {$($prop:doc.pointer($path).and_then(Value::as_f64).map_or($default,|x|x as f32).clamp($lo,$hi),)*}}
            fn apply(&self,doc:&mut Value) {
                $(if let Some(v)=doc.pointer_mut($path){ *v=json!(self.$prop); })*
            }
            pub fn publish(&self,f:&Effects,s:&ParamSetter) {
                $(send(s,&f.$prop,self.$prop);)*
            }
        }
    }
}
effects! {
    "transpose" transpose "Transpose" "/input/transpose" 0. -12.,12.;
    "gate_release" release "Gate release (ms)" "/input/gate/release" 80. 1.,1000.;
    "spread" spread "Doubler spread (ms)" "/output/doubler/spread" 12. 3.,35.;
    "eq_lc" lc "EQ low cut (Hz)" "/eq/lowcut" 20. 20.,400.;
    "eq_low" low "EQ low" "/eq/low" 0. -12.,12.;
    "eq_lmid" lmid "EQ low mid" "/eq/lowmid" 0. -12.,12.;
    "eq_mid" mid "EQ mid" "/eq/mid" 0. -12.,12.;
    "eq_hmid" hmid "EQ high mid" "/eq/highmid" 0. -12.,12.;
    "eq_high" high "EQ high" "/eq/high" 0. -12.,12.;
    "eq_hc" hc "EQ high cut (Hz)" "/eq/highcut" 20000. 2000.,20000.;
    "delay_time" time "Delay time (ms)" "/delay/time" 380. 20.,3000.;
    "delay_fb" feedback "Delay feedback" "/delay/feedback" 0.35 0.,0.95;
    "delay_mix" mix "Delay mix" "/delay/mix" 0.25 0.,1.;
    "delay_tone" tone "Delay tone" "/delay/tone" 0.5 0.,1.;
    "delay_mod" modulation "Delay modulation" "/delay/mod" 0.15 0.,1.;
    "verb_mix" wet "Reverb mix" "/reverb/mix" 0.12 0.,1.;
    "verb_lc" cut "Reverb low cut (Hz)" "/reverb/lowcut" 200. 40.,800.;
}

#[derive(Copy, Clone, PartialEq, Debug)]
pub struct Values {
    pub input: f32,
    pub output: f32,
    pub threshold: f32,
    pub gate: bool,
    pub double: bool,
    pub amp_on: bool,
    pub punch: bool,
    pub sustain: bool,
    pub channel: Channel,
    pub amp: [f32; 7],
    pub klar_on: bool,
    pub klar: [f32; 4],
    pub cab_on: bool,
    pub cab: Cabinet,
    pub blend: f32,
    pub eq: bool,
    pub delay: bool,
    pub verb: bool,
    pub fx: FxValues,
}
pub fn send<P: Param<Plain: Copy>>(s: &ParamSetter, p: &P, value: P::Plain) {
    if (p.unmodulated_normalized_value() - p.preview_normalized(value)).abs() > 0.000001 {
        s.begin_set_parameter(p);
        s.set_parameter(p, value);
        s.end_set_parameter(p);
    }
}
fn index<T: Enum>(id: &str, default: usize) -> T {
    T::from_index(
        T::ids()
            .unwrap()
            .iter()
            .position(|k| *k == id)
            .unwrap_or(default),
    )
}
impl Controls {
    fn amp_dials(&self) -> [&FloatParam; 7] {
        [
            &self.gain,
            &self.bass,
            &self.middle,
            &self.treble,
            &self.presence,
            &self.depth,
            &self.master,
        ]
    }
    fn klar_dials(&self) -> [&FloatParam; 4] {
        [
            &self.drive,
            &self.drive_bass,
            &self.drive_treble,
            &self.level,
        ]
    }
    pub fn values(&self) -> Values {
        Values {
            input: self.input.value(),
            output: self.output.value(),
            threshold: self.threshold.value(),
            gate: self.gate_on.value(),
            amp_on: self.amp_on.value(),
            punch: self.punch.value(),
            sustain: self.sustain.value(),
            channel: self.channel.value(),
            amp: self.amp_dials().map(|x| x.value() * 0.1),
            klar_on: self.klar_on.value(),
            klar: self.klar_dials().map(|x| x.value() * 0.1),
            cab_on: self.cab_on.value(),
            cab: self.cab.value(),
            blend: self.mic.value() * 0.01,
            eq: self.eq_on.value(),
            delay: self.delay_on.value(),
            verb: self.verb_on.value(),
            double: self.double.value(),
            fx: FxValues::read(&self.fx),
        }
    }
}
impl Values {
    pub fn from_rig(r: &Value) -> Self {
        let g = gc_dsp::chain::globals(r);
        let ch = txt(&r["amp"], "channel", "crunch");
        let p = r["chain"]
            .as_array()
            .and_then(|b| b.iter().find(|x| x["pedal"] == "gc.klar"));
        let defaults = gc_model::PEDALS
            .iter()
            .find(|d| d["id"] == "gc.klar")
            .unwrap();
        let q =
            &gc_model::rig::parameters(defaults, p.map(|x| &x["params"]).unwrap_or(&Value::Null));
        let c = &r["cab"];
        Self {
            input: g.in_db,
            output: g.out_db,
            gate: g.gate_on,
            threshold: g.gate_thr,
            double: g.dbl_on,
            amp_on: r["amp"]["on"] != false,
            punch: r["amp"]["channels"]["rhythm"]["voice"] == "punch",
            sustain: r["amp"]["channels"]["lead"]["voice"] == "sustain",
            channel: index(ch, 1),
            amp: AMP.map(|k| num(&r["amp"]["channels"][ch], k, 0.5)),
            klar_on: p.is_some_and(|x| x["on"] != false),
            klar: [
                num(q, "gain", 0.3),
                num(q, "bass", 0.5),
                num(q, "tone", 0.5),
                num(q, "level", 0.55),
            ],
            cab_on: c["on"] != false,
            cab: index(txt(c, "model", "4x12-v"), 2),
            blend: num(c, "blend", 0.),
            eq: r["eq"]["on"] != false,
            delay: r["delay"]["on"] == true,
            verb: r["reverb"]["on"] == true,
            fx: FxValues::extract(r),
        }
    }
    pub fn publish(&self, p: &Controls, s: &ParamSetter) {
        send(s, &p.input, self.input);
        send(s, &p.output, self.output);
        send(s, &p.threshold, self.threshold);
        send(s, &p.channel, self.channel);
        send(s, &p.cab, self.cab);
        send(s, &p.mic, self.blend * 100.);
        for (dial, v) in p
            .amp_dials()
            .into_iter()
            .zip(self.amp)
            .chain(p.klar_dials().into_iter().zip(self.klar))
        {
            send(s, dial, v * 10.);
        }
        for (dial, on) in [
            (&p.klar_on, self.klar_on),
            (&p.cab_on, self.cab_on),
            (&p.gate_on, self.gate),
            (&p.amp_on, self.amp_on),
            (&p.punch, self.punch),
            (&p.sustain, self.sustain),
            (&p.eq_on, self.eq),
            (&p.delay_on, self.delay),
            (&p.verb_on, self.verb),
            (&p.double, self.double),
        ] {
            send(s, dial, on)
        }
        self.fx.publish(&p.fx, s);
    }
    pub fn apply(&self, r: &mut Value) {
        r["input"]["gain"] = json!(self.input);
        r["output"]["gain"] = json!(self.output);
        r["input"]["gate"]["on"] = json!(self.gate);
        r["input"]["gate"]["threshold"] = json!(self.threshold);
        r["output"]["doubler"]["on"] = json!(self.double);
        for (id, on) in [
            ("amp", self.amp_on),
            ("eq", self.eq),
            ("delay", self.delay),
            ("reverb", self.verb),
            ("cab", self.cab_on),
        ] {
            r[id]["on"] = json!(on)
        }
        let ch = Channel::ids().unwrap()[self.channel.to_index()];
        r["amp"]["channel"] = json!(ch);
        r["amp"]["channels"]["rhythm"]["voice"] =
            json!(if self.punch { "punch" } else { "classic" });
        r["amp"]["channels"]["lead"]["voice"] =
            json!(if self.sustain { "sustain" } else { "classic" });
        for (key, val) in AMP.into_iter().zip(self.amp) {
            r["amp"]["channels"][ch][key] = json!(val)
        }
        let blocks = r["chain"].as_array_mut().unwrap();
        if self.klar_on && !blocks.iter().any(|b| b["pedal"] == "gc.klar") {
            blocks.insert(0, klar_block());
        }
        if let Some(b) = blocks.iter_mut().find(|b| b["pedal"] == "gc.klar") {
            b["on"] = json!(self.klar_on);
            for (key, val) in KLAR.into_iter().zip(self.klar) {
                b["params"][key] = json!(val)
            }
        }
        let c = &mut r["cab"];
        c["model"] = json!(Cabinet::ids().unwrap()[self.cab.to_index()]);
        if (num(c, "blend", 0.) - self.blend).abs() > 1e-5 {
            gc_model::cab::migrate(c);
            for (id, g) in [("a", 1. - self.blend), ("b", self.blend)] {
                c["mics"][id]["on"] = json!(g > 0.);
                c["mics"][id]["level"] = json!(20. * g.max(0.001).log10());
            }
            c["blend"] = json!(self.blend);
        }
        self.fx.apply(r);
    }
}
pub fn klar_block() -> Value {
    json!({"uid":"vst-klar","kind":"pedal","pedal":"gc.klar","on":false,
        "params":{"gain":0.3,"bass":0.6,"tone":0.5,"level":0.55}})
}
