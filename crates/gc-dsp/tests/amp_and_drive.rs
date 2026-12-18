use gc_dsp::{
    blocks::{Amp, Processor},
    pedals,
};
use serde_json::json;
use std::f32::consts::TAU;

const SR: f32 = 48_000.0;

fn tone(hz: f32) -> Vec<f32> {
    (0..SR as usize / 2)
        .map(|i| 0.02 * (TAU * hz * i as f32 / SR).sin())
        .collect()
}

fn tail_rms(x: &[f32]) -> f32 {
    let tail = &x[x.len() - 4800..];
    (tail.iter().map(|x| x * x).sum::<f32>() / tail.len() as f32).sqrt()
}

#[test]
fn drive_minimum_mutes_cold_and_live_and_reopens() {
    for id in [
        "gc.klar",
        "gc.verdant",
        "gc.crown",
        "gc.ironclad",
        "gc.molten",
    ] {
        let mut pedal = pedals::builtin(id, SR).unwrap();
        let mut render = |level: f32| {
            pedal.set(&json!({"level":level}));
            let mut x = tone(240.);
            for block in x.chunks_mut(128) {
                pedal.process(block);
            }
            x
        };
        assert!(
            render(0.).iter().all(|s| *s == 0.),
            "{id}: muted preset leaked"
        );
        let loud = tail_rms(&render(0.5));
        assert!(loud > 1e-5);
        let fade = render(0.);
        assert!(fade[..64].iter().any(|s| s.abs() > 1e-5), "{id}: hard cut");
        assert_eq!(tail_rms(&fade), 0., "{id}");
        let quiet = tail_rms(&render(0.05));
        let low = tail_rms(&render(0.1));
        assert!(quiet > 0. && quiet < low);
        assert!((20. * (low / loud).log10() + 9.6).abs() < 0.02, "{id}");
    }
}

#[test]
fn depth_preserves_old_amp_and_shapes_resonance_independently_of_bass() {
    for ch in ["clean", "crunch", "rhythm", "lead"] {
        let render = |hz: f32, depth: Option<f32>| {
            let mut amp = Amp::new(SR);
            let mut settings = json!({"channel":ch,"channels":{(ch):{"bass":0.45}}});
            if let Some(depth) = depth {
                settings["channels"][ch]["depth"] = json!(depth);
            }
            amp.set(&settings);
            let mut x = tone(hz);
            amp.process(&mut x);
            x
        };
        assert_eq!(render(95., None), render(95., Some(0.5)));
        let difference =
            |hz| 20. * (tail_rms(&render(hz, Some(1.))) / tail_rms(&render(hz, Some(0.)))).log10();
        assert!(difference(95.) > 6., "{ch}: no low resonance change");
        assert!(difference(1500.).abs() < 0.2, "{ch}: shifted mids");
    }
}

fn decaying_note(channel: &str, alternate: bool, level: f32, master: f32) -> Vec<f32> {
    let mut amp = Amp::new(SR);
    amp.amp_controls(channel, [0.67, 0.5, 0.5, 0.5, 0.5, 0.5, master], alternate);
    amp.process(&mut [0.; 9600]);
    let mut x: Vec<_> = (0..9600)
        .map(|i| {
            let t = i as f32 / SR;
            let s = |hz: f32| (TAU * hz * t).sin();
            level
                * (s(82.41) + 0.35 * s(165.) + 0.22 * s(817.) + 0.13 * s(2881.))
                * (t / 0.0004).min(1.)
                * (-t / 0.033).exp()
        })
        .collect();
    amp.process(&mut x);
    x
}

#[test]
fn punch_responds_to_pick_strength_and_sustain_keeps_a_longer_tail() {
    let db = |s: &[f32]| 10. * (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).log10();
    let attack = |s: &[f32]| db(&s[..960]);
    let decay = |s: &[f32]| attack(s) - db(&s[6720..8640]);
    let punch = decaying_note("rhythm", true, 0.28, 0.5);
    let soft = decaying_note("rhythm", true, 0.04, 0.5);
    let classic = decaying_note("rhythm", false, 0.28, 0.5);
    let sustained = decaying_note("lead", true, 0.28, 0.5);
    assert!(attack(&punch) - attack(&soft) > 2.5);
    assert!(decay(&punch) > decay(&classic) + 6.);
    assert!(decay(&punch) > decay(&sustained) + 6.);
    // Comparing ratios cancels the output trim. Master must change the envelope.
    for ch in ["rhythm", "lead"] {
        let low = decaying_note(ch, true, 0.28, 0.25);
        let high = decaying_note(ch, true, 0.28, 0.85);
        assert!(decay(&low) > decay(&high) + 1.5);
        let bass = |depth| {
            let mut a = Amp::new(SR);
            a.amp_controls(ch, [0.5, 0.5, 0.5, 0.5, 0.5, depth, 0.5], true);
            let mut x = tone(100.);
            a.process(&mut x);
            tail_rms(&x)
        };
        assert!(bass(1.) > 1.6 * bass(0.));
    }
}

#[test]
fn repeated_voice_switches_fade_across_blocks_and_reset_deterministically() {
    let render = |block| {
        let mut amp = Amp::new(SR);
        let mut x = tone(170.);
        let steps = [
            (2800, "rhythm", false),
            (2970, "rhythm", true),
            (3257, "lead", true),
            (3333, "rhythm", false),
            (9320, "rhythm", true),
            (x.len(), "lead", true),
        ];
        let mut start = 0;
        for (end, ch, alt) in steps {
            for s in x[start..end].chunks_mut(block) {
                amp.amp_controls(ch, [0.5; 7], alt);
                amp.process(s);
            }
            start = end;
        }
        let mut baseline = Amp::new(SR);
        baseline.set_controls("rhythm", [0.5; 7]);
        let mut y = tone(170.);
        baseline.process(&mut y);
        assert!((x[2800] - y[2800]).abs() < 0.003);
        assert!((x[15000] - y[15000]).abs() > 0.001);
        assert!(x.iter().all(|s| s.is_finite() && s.abs() < 2.));
        amp.reset();
        let mut silence = [0.; 4096];
        amp.process(&mut silence);
        assert_eq!(silence, [0.; 4096]);
        amp.reset();
        let mut replay = tone(170.);
        amp.process(&mut replay);
        let mut fresh = Amp::new(SR);
        fresh.amp_controls("lead", [0.5; 7], true);
        let mut reference = tone(170.);
        fresh.process(&mut reference);
        assert_eq!(replay, reference);
        x
    };
    assert_eq!(render(64), render(511));
}
