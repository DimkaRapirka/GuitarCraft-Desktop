//! The original amp and two optional high-gain voicings. All three are prepared
//! at instantiation. During a live switch only the fading paths run in parallel.
use super::{num, txt, Biquad, Classic, Curve, Kind, Processor, Shaper, Smooth, Value};
use crate::util::{exp_map, lerp};

pub struct Amp {
    classic: Classic,
    high: [HighGain; 2],
    selected: usize,
    weights: [f32; 3],
    remaining: u32,
    fade_samples: u32,
    started: bool,
}

impl Amp {
    pub fn new(sr: f32) -> Self {
        Self {
            classic: Classic::new(sr),
            high: [HighGain::new(sr, true), HighGain::new(sr, false)],
            selected: 0,
            weights: [1., 0., 0.],
            remaining: 0,
            fade_samples: (sr * 0.014).round().max(1.) as u32,
            started: false,
        }
    }

    pub fn set_controls(&mut self, channel: &str, values: [f32; 7]) {
        self.amp_controls(channel, values, false);
    }

    fn settle(&mut self) {
        self.remaining = 0;
        self.weights = [0.; 3];
        self.weights[self.selected] = 1.;
    }

    #[inline]
    fn sample(&mut self, i: usize, x: f32) -> f32 {
        if i == 0 {
            self.classic.tick(x)
        } else {
            self.high[i - 1].tick(x)
        }
    }
}

impl Processor for Amp {
    fn reset(&mut self) {
        self.classic.reset();
        for amp in &mut self.high {
            amp.reset();
        }
        self.started = false;
        self.settle();
    }

    fn set(&mut self, v: &Value) {
        let ch = txt(v, "channel", "crunch");
        let k = &v["channels"][ch];
        let alternate = matches!(
            (ch, txt(k, "voice", "classic")),
            ("rhythm", "punch") | ("lead", "sustain")
        );
        let knobs = [
            "gain", "bass", "mid", "treble", "presence", "depth", "master",
        ]
        .map(|key| num(k, key, 0.5));
        self.amp_controls(ch, knobs, alternate);
    }

    fn amp_controls(&mut self, ch: &str, knobs: [f32; 7], alternate: bool) {
        let index = match (ch, alternate) {
            ("rhythm", true) => 1,
            ("lead", true) => 2,
            _ => 0,
        };
        if index == 0 {
            self.classic.set_controls(ch, knobs);
        } else {
            self.high[index - 1].set(knobs);
        }
        let cold = !self.started || (index != self.selected && self.weights[index] == 0.);
        if cold {
            if index != 0 {
                self.high[index - 1].reset();
            } else if self.started {
                self.classic.reset();
            }
        }
        if index != self.selected {
            self.selected = index;
            if self.started {
                self.remaining = self.fade_samples;
            } else {
                self.settle();
            }
        }
    }

    fn process(&mut self, buf: &mut [f32]) {
        if buf.is_empty() {
            return;
        }
        self.started = true;
        let n = buf.len().min(self.remaining as usize);
        for x in &mut buf[..n] {
            let mut y = 0.;
            for i in 0..3 {
                let target = if self.selected == i { 1. } else { 0. };
                self.weights[i] += (target - self.weights[i]) / self.remaining as f32;
                if self.weights[i] > 0. {
                    y += self.weights[i] * self.sample(i, *x);
                }
            }
            *x = y;
            self.remaining -= 1;
            if self.remaining == 0 {
                self.settle();
            }
        }
        for x in &mut buf[n..] {
            *x = self.sample(self.selected, *x);
        }
    }
}

struct Envelope {
    rise: f32,
    fall: f32,
    value: f32,
}
impl Envelope {
    fn new(sr: f32, rise_ms: f32, fall_ms: f32) -> Self {
        let coeff = |ms: f32| 1. - (-1000. / (sr * ms)).exp();
        Self {
            rise: coeff(rise_ms),
            fall: coeff(fall_ms),
            value: 0.,
        }
    }
    #[inline]
    fn follow(&mut self, x: f32) -> f32 {
        self.value += (x - self.value) * if x > self.value { self.rise } else { self.fall };
        if self.value < 1e-16 {
            self.value = 0.;
        }
        self.value
    }
}

struct HighGain {
    punch: bool,
    input: Biquad,
    contour: Biquad,
    bite: Biquad,
    gain: [Smooth; 3],
    pre: [Shaper; 3],
    coupling: [Biquad; 3],
    rolloff: [Biquad; 3],
    bass: Biquad,
    middle: Biquad,
    treble: Biquad,
    master: Smooth,
    depth: Smooth,
    power: Shaper,
    dc: Biquad,
    presence: Biquad,
    resonance: Biquad,
    fast: Envelope,
    body: Envelope,
    load: Envelope,
}
impl HighGain {
    fn new(sr: f32, punch: bool) -> Self {
        let bq = |kind, f, q, g| Biquad::new(sr, kind, f, q, g);
        let hp = |freq| bq(Kind::Highpass, freq, -2.8, 0.);
        let lp = |freq| bq(Kind::Lowpass, freq, -2.2, 0.);
        let sm = |v| Smooth::new(v, sr, 0.012);
        // Keep the low strings out of the first clipping stage. Shape the
        // bottom end again after distortion so bass doesn't mask the attack.
        Self {
            punch,
            input: hp(if punch { 94. } else { 72. }),
            contour: bq(Kind::Lowshelf, 310., 0.7, if punch { -5.5 } else { -2.8 }),
            bite: if punch {
                bq(Kind::Peaking, 1880., 0.85, 3.8)
            } else {
                bq(Kind::Peaking, 1060., 0.70, 2.4)
            },
            gain: [sm(1.); 3],
            pre: if punch {
                [
                    Shaper::new(Curve::Soft, 0.50),
                    Shaper::new(Curve::Tube, 0.63),
                    Shaper::new(Curve::Soft, 0.34),
                ]
            } else {
                [
                    Shaper::new(Curve::Tube, 0.84),
                    Shaper::new(Curve::Soft, 0.65),
                    Shaper::new(Curve::Tube, 0.48),
                ]
            },
            coupling: if punch {
                [hp(106.), hp(50.), hp(31.)]
            } else {
                [hp(83.), hp(49.), hp(24.)]
            },
            rolloff: if punch {
                [lp(8900.), lp(7500.), lp(6400.)]
            } else {
                [lp(7400.), lp(5700.), lp(4850.)]
            },
            bass: bq(Kind::Lowshelf, 148., 0.7, 0.),
            middle: bq(Kind::Peaking, if punch { 550. } else { 1080. }, 0.78, 0.),
            treble: bq(Kind::Highshelf, if punch { 2450. } else { 2850. }, 0.7, 0.),
            master: sm(0.5),
            depth: sm(0.5),
            power: Shaper::new(Curve::Tube, 0.22),
            dc: hp(22.),
            presence: bq(Kind::Highshelf, 4100., 0.7, 0.),
            resonance: bq(
                Kind::Peaking,
                if punch { 104. } else { 92. },
                if punch { 0.92 } else { 1.14 },
                0.,
            ),
            fast: Envelope::new(sr, 0.65, 8.),
            body: Envelope::new(sr, 16., if punch { 42. } else { 94. }),
            load: Envelope::new(
                sr,
                if punch { 15. } else { 25. },
                if punch { 55. } else { 125. },
            ),
        }
    }
    fn reset(&mut self) {
        for b in [
            &mut self.input,
            &mut self.contour,
            &mut self.bite,
            &mut self.bass,
            &mut self.middle,
            &mut self.treble,
            &mut self.dc,
            &mut self.presence,
            &mut self.resonance,
        ] {
            b.reset();
        }
        for b in self.coupling.iter_mut().chain(&mut self.rolloff) {
            b.reset();
        }
        for ws in &mut self.pre {
            ws.reset();
        }
        self.power.reset();
        for v in self
            .gain
            .iter_mut()
            .chain([&mut self.master, &mut self.depth])
        {
            v.snap(v.target);
        }
        self.fast.value = 0.;
        self.body.value = 0.;
        self.load.value = 0.;
    }
    fn set(&mut self, knobs: [f32; 7]) {
        let [gain, bass, mid, treble, presence, depth, master] = knobs.map(|x| x.clamp(0., 1.));
        let p = self.punch;
        self.gain[0].set(exp_map(gain, 0.6, if p { 13. } else { 17. }));
        self.gain[1].set(lerp(0.55, if p { 1.85 } else { 2.35 }, gain));
        self.gain[2].set(lerp(0.50, if p { 1.03 } else { 1.27 }, gain));
        self.bass
            .set_gain((bass - 0.5) * 20. + if p { 1.8 } else { 0.3 });
        self.middle
            .set_gain((mid - 0.5) * 18. + if p { -2.4 } else { 1.2 });
        self.treble.set_gain((treble - 0.5) * 16.);
        self.presence.set_gain((presence - 0.5) * 13.);
        self.resonance
            .set_gain(lerp(-3., if p { 8. } else { 6.5 }, depth));
        self.depth.set(depth);
        self.master.set(master);
    }
    #[inline]
    fn tick(&mut self, sample: f32) -> f32 {
        let x = self.input.tick(sample);
        let fast = self.fast.follow(x.abs());
        let body = self.body.follow(x.abs());
        let attack = (fast - body).max(0.) / (fast + body + 0.016);
        let mut x = self.bite.tick(self.contour.tick(x));
        for i in 0..3 {
            x = self.pre[i].tick(x * self.gain[i].next());
            x = self.rolloff[i].tick(self.coupling[i].tick(x));
        }
        x = self.treble.tick(self.middle.tick(self.bass.tick(x)));
        let m = self.master.next();
        let depth = self.depth.next();
        // Master sets drive and the amount of headroom lost after a strong
        // note. Load recovers between notes, with no free-running modulation.
        let drive = 0.34 + 1.08 * m * m;
        let load = self.load.follow((x.abs() * drive).min(1.));
        let headroom = 1. - m * load * if self.punch { 0.32 } else { 0.40 };
        let power = self.power.tick(x * drive / headroom) * headroom;
        let direct = self.presence.tick(self.dc.tick(power));
        let low = self.resonance.tick(direct) - direct;
        let impact = if self.punch {
            1. + attack * depth * 0.68
        } else {
            1.
        };
        let articulation = if self.punch {
            0.84 + 0.50 * attack
        } else {
            0.90 + 0.10 * attack + 0.10 * fast / (fast + 0.05)
        };
        let output = if self.punch { 0.64 } else { 0.46 };
        // Compensate for compression as the output stage saturates. The lead
        // preamp drives it harder, so it needs more compensation above noon.
        let boost = if self.punch { 1.25 } else { 2.85 };
        let trim = 0.56 + 0.88 * m + boost * (m - 0.5).max(0.).powi(2);
        (direct + low * impact) * articulation * output * trim / drive.sqrt()
    }
}
