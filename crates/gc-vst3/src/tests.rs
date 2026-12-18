use super::*;
use serde_json::{json, Value};

const RATE: f32 = 48000.;
fn signal() -> Vec<f32> {
    (0..22000)
        .map(|i| {
            if i < 14800 {
                ((i as f32) * 0.043).sin() * 0.1
            } else {
                0.
            }
        })
        .collect()
}
fn render(rack: &mut Rack, size: usize) -> Vec<f32> {
    let mut result = vec![];
    for input in signal().chunks(size) {
        let mut a = vec![0.; input.len()];
        let mut b = a.clone();
        rack.process(input, &mut a, &mut b, &mut drop);
        result.extend(a.iter().zip(b).flat_map(|(l, r)| [*l, r]));
    }
    assert!(result.iter().all(|x| x.is_finite() && x.abs() <= 1.));
    result
}
fn check(doc: &Value) {
    let source = gc_model::rig::Rig::default().prepare_audio(doc, None, 120.);
    let plan = plan(&source);
    let mut reference = Rack::new(RATE);
    reference.chain = Box::new(
        build_chain(&plan, RATE, &Default::default(), &mut |n| {
            kernel_for(n, RATE, &|_| None).map(|(key, build)| (key, Arc::new(build())))
        })
        .0,
    );
    reference.handle(Msg::Globals(globals(&source)), &mut drop);
    let want = render(&mut reference, 128);
    let spec = Spec::from_state(&json!({"rig":doc}), None);
    let plan = spec.plan();
    let mut lanes = spec.build(&plan, RATE, 1);
    let lane = &mut lanes[0];
    let mut frame = Frame::new(&plan, &spec.doc);
    let knobs = Values::from_rig(doc);
    lane.configure(&mut frame, knobs, 120., true, false);
    let heard = render(&mut lane.rack, 311);
    let delta = want
        .iter()
        .zip(&heard)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    assert!(
        delta < 0.00005,
        "{} desktop difference {}",
        doc["name"],
        delta
    );
    lane.rack.reset();
    lane.configure(&mut frame, knobs, 120., true, false);
    let replay = render(&mut lane.rack, 73);
    let error = heard
        .iter()
        .zip(&replay)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    assert!(
        error < 0.00005,
        "{} restart difference {}",
        doc["name"],
        error
    );
}
#[test]
fn desktop_factory_rigs_match_at_different_block_sizes() {
    for doc in gc_model::factory_presets() {
        check(&doc);
    }
}
#[test]
fn both_high_gain_voices_survive_an_inactive_channel_round_trip() {
    let mut doc = gc_model::default_rig("Both");
    let mut v = Values::from_rig(&doc);
    assert!(!v.punch && !v.sustain);
    v.punch = true;
    v.sustain = true;
    v.apply(&mut doc);
    let restored = Values::from_rig(&doc);
    assert!(restored.punch && restored.sustain);
    assert_eq!(doc["amp"]["channel"], "crunch");
    check(&doc);
}
#[test]
fn every_catalog_pedal_matches_the_desktop_and_resets() {
    assert_eq!(gc_model::PEDALS.len(), 25);
    for def in gc_model::PEDALS.iter() {
        let mut doc = gc_model::default_rig(def["name"].as_str().unwrap());
        doc["chain"].as_array_mut().unwrap().insert(
            0,
            json!({"uid":"fx","kind":"pedal","pedal":def["id"],"on":true,"params":{}}),
        );
        check(&doc);
    }
}
#[test]
fn dual_mic_room_moved_eq_and_synced_delay_match_desktop() {
    let mut doc = gc_model::default_rig("Stereo room");
    gc_model::cab::migrate(&mut doc["cab"]);
    doc["cab"]["mics"]["a"]["pan"] = json!(-1.);
    doc["cab"]["mics"]["b"]["on"] = json!(true);
    doc["cab"]["mics"]["b"]["pan"] = json!(1.);
    doc["cab"]["mics"]["a"]["speaker"] = json!(2);
    doc["cab"]["mics"]["b"]["speaker"] = json!(3);
    doc["cab"]["room"]["on"] = json!(true);
    doc["eq"]["highmid"] = json!(-4.);
    doc["delay"]["on"] = json!(true);
    doc["delay"]["sync"] = json!("1/8");
    doc["output"]["doubler"]["on"] = json!(true);
    doc["input"]["transpose"] = json!(-2.);
    doc["chain"].as_array_mut().unwrap().rotate_left(2);
    check(&doc);
}
#[test]
fn recalled_rack_keeps_user_pedal_and_impulse_without_disk_access() {
    let p = Controls::default();
    let mut saved = p.store.snapshot();
    let mut pedal: Value =
        serde_json::from_str(include_str!("../../gc-ui/src/builder-template.json")).unwrap();
    pedal["id"] = json!("user.test");
    pedal["format"] = json!("guitarcraft-pedal");
    saved["pedals"] = json!([pedal]);
    saved["rig"]["chain"].as_array_mut().unwrap().insert(
        1,
        json!({"uid":"local","pedal":"user.test","kind":"pedal","on":true,"params":{"drive":0.65}}),
    );
    saved["rig"]["cab"]["mode"] = json!("ir");
    saved["rig"]["cab"]["irPath"] = json!("absent.wav");
    saved["ir"] = json!({"path":"absent.wav","rate":48000,"samples":[1.,0.3,-0.1]});
    p.store.store(saved, None, false).unwrap();
    let fields = p.serialize_fields();
    let q = Controls::default();
    let mut e = q.store.activate(RATE, 1);
    q.deserialize_fields(&fields);
    assert_eq!(q.serialize_fields(), fields);
    e.reset(&q);
    let mut x = signal();
    e.run(&mut [&mut x], &q, None);
    assert!(e.lanes[0].rack.node_index("local").is_some());
    let cab = e.lanes[0]
        .rack
        .chain
        .nodes
        .iter()
        .find(|x| x.kind == "cab")
        .unwrap();
    assert!(cab.key.as_deref().unwrap().ends_with(":file"));
    assert!(x.iter().any(|v| v.abs() > 0.01));
}
#[test]
fn temporary_compare_and_audition_do_not_replace_the_project() {
    let p = Controls::default();
    let original = p.serialize_fields();
    let mut e = p.store.activate(RATE, 1);
    let mut preview = p.store.snapshot()["rig"].clone();
    preview["amp"]["on"] = json!(false);
    preview["audition"] =
        json!({"active":true,"index":0,"pedalId":"gc.pulse","params":{"depth":0.9}});
    p.store
        .store(p.store.snapshot(), Some(&preview), false)
        .unwrap();
    let mut x = signal();
    e.run(&mut [&mut x], &p, None);
    assert!(e.lanes[0].rack.node_index("__audition").is_some());
    assert!(
        e.lanes[0]
            .rack
            .chain
            .nodes
            .iter()
            .find(|n| n.kind == "amp")
            .unwrap()
            .bypassed
    );
    assert_eq!(original, p.serialize_fields());
    p.store.store(p.store.snapshot(), None, false).unwrap();
    e.run(&mut [&mut x], &p, None);
    assert!(e.lanes[0].rack.node_index("__audition").is_none());
}

#[test]
fn input_measurement_counts_stereo_frames_without_losing_peaks_to_polling() {
    let p = Controls::default();
    let mut engine = Engine::default();
    let s = &p.store;
    let read = |start| s.measurement.report(start, 48000);
    let unchanged = p.serialize_fields();
    assert_eq!(read(true)["seconds"], 6);
    let poll = s.measurement.latest.lock();
    let mut l = vec![0.0; 48000];
    let mut r = vec![0.06; 48000];
    r[0] = -0.5;
    engine.measure(&[&mut l, &mut r], s);
    drop(poll);
    r[0] = 0.06;
    for seconds in (1..=4).rev() {
        engine.measure(&[&mut l, &mut r], s);
        assert_eq!(read(false)["seconds"], seconds);
    }
    let mut opposite = vec![-0.06; 48000];
    engine.measure(&[&mut opposite, &mut r], s);
    assert_eq!(read(false)["gain"], -6.0);
    assert_eq!(read(true)["state"], "listening");
    for _ in 0..6 {
        engine.measure(&[&mut l], s);
    }
    assert_eq!(read(false)["state"], "quiet");
    s.measurement.cancel();
    assert_eq!(read(false)["state"], "unavailable");
    assert_eq!(p.serialize_fields(), unchanged);
}

#[test]
fn input_measurement_precedes_processing_and_is_isolated_per_instance() {
    let a = Controls::default();
    let b = Controls::default();
    let mut audio = a.store.activate(44100., 1);
    a.store.measurement.report(true, 44100);
    let mut di = vec![0.1; 44100 * 6 + 30];
    di[44100 * 6 - 1] = -0.5;
    di[44100 * 6] = 1.0; // outside the six-second window, inside the last block
    for block in di.chunks_mut(511) {
        audio.run(&mut [block], &a, None);
    }
    assert_eq!(a.store.measurement.report(false, 44100)["gain"], -6.0);
    assert_eq!(
        b.store.measurement.report(false, 44100)["state"],
        "unavailable"
    );
    a.store.deactivate();
    assert_eq!(
        a.store.measurement.report(false, 44100)["state"],
        "unavailable"
    );
}

#[test]
fn tuner_and_analyser_follow_the_audible_input_without_phase_cancellation() {
    let p = Controls::default();
    let meters = &p.store.meters;
    meters.visible.store(true, Relaxed);
    let mut engine = p.store.activate(RATE, 2);
    for left_gain in [0., -1.] {
        engine.reset(&p);
        let mut r: Vec<_> = (0..4800)
            .map(|i| (i as f32 * std::f32::consts::TAU * 110. / RATE).sin() * 0.2)
            .collect();
        let mut l: Vec<_> = r.iter().map(|x| x * left_gain).collect();
        engine.run(&mut [&mut l, &mut r], &p, None);
        let note = meters.tuner(RATE, 440.);
        assert_eq!(note["note"], "A");
        assert_eq!(note["octave"], 2);
        assert!(meters.last(false, 4096).iter().any(|v| v.abs() > 0.01));
    }
    let _mono = p.store.activate(RATE, 1);
    assert!(meters.tuner(RATE, 440.).is_null());
}

#[test]
fn synced_delay_uses_host_tempo_without_overwriting_manual_tempo() {
    let p = Controls::default();
    let mut data = p.store.snapshot();
    data["bpm"] = json!(100);
    data["rig"]["delay"]["sync"] = json!("1/8.");
    p.store.store(data.clone(), None, true).unwrap();
    let mut audio = p.store.activate(RATE, 1);
    for (sync, tempo, ms) in [
        (true, Some(90.), 500.),
        (true, Some(150.), 300.),
        (false, Some(150.), 450.),
        (true, None, 450.),
    ] {
        data["sync"] = json!(sync);
        p.store.store(data.clone(), None, false).unwrap();
        audio.run(&mut [&mut [0.; 128]], &p, tempo);
        let delay = audio.lanes[0].rack.node_index("delay").unwrap();
        let actual = audio.frame.as_ref().unwrap().params[delay]["time"]
            .as_f64()
            .unwrap();
        assert!((actual - ms).abs() < 0.01);
        assert_eq!(p.store.snapshot()["bpm"], 100);
    }
}
