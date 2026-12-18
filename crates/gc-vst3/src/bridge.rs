//! Narrow local IPC for the embedded rack. Host automation and audio never access
//! files. The only paths outside the library are those picked in the native chooser.
use super::*;
use gc_model::catalog::{list, text};
use parameters::{send, Values};
use serde_json::{json, Value};
use std::{cell::Cell, path::Path};

pub struct Bridge {
    p: Arc<Controls>,
    gui: GuiContext,
    dirs: Arc<files::Dirs>,
    last: Cell<Values>,
    epoch: Cell<usize>,
    defs: RefCell<Vec<Value>>,
    picked: RefCell<Option<PathBuf>>,
}
type Result<T> = std::result::Result<T, String>;
fn inside(file: &Path, dir: &Path) -> bool {
    match (file.canonicalize(), dir.canonicalize()) {
        (Ok(p), Ok(d)) => p.starts_with(d) && p.is_file(),
        _ => false,
    }
}
pub fn user_path(encoded: &str) -> Option<PathBuf> {
    if encoded.len() % 2 != 0 || !encoded.is_ascii() || encoded.len() > 32768 {
        return None;
    }
    let bytes = (0..encoded.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&encoded[i..i + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok().map(PathBuf::from)
}
pub fn image(path: &Path, d: &files::Dirs) -> Option<(&'static str, Vec<u8>)> {
    if !inside(path, &d.skins) && !inside(path, &d.backgrounds) {
        return None;
    }
    let mime = match path.extension()?.to_str()?.to_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        _ => return None,
    };
    Some((mime, std::fs::read(path).ok()?))
}
fn stringify(e: impl ToString) -> String {
    e.to_string()
}

impl Bridge {
    pub fn new(p: Arc<Controls>, gui: GuiContext, dirs: Arc<files::Dirs>) -> Self {
        Self {
            last: Cell::new(p.values()),
            epoch: Cell::new(p.store.revision.load(Relaxed)),
            p,
            gui,
            dirs,
            defs: Default::default(),
            picked: Default::default(),
        }
    }
    fn settings(&self) -> Value {
        let mut cfg = files::load_settings(&self.dirs);
        if !cfg.is_object() {
            cfg = json!({})
        }
        let local = std::fs::read(self.dirs.data.join("vst3-settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        if let Some(fields) = local.as_ref().and_then(Value::as_object) {
            cfg.as_object_mut().unwrap().extend(fields.clone());
        }
        cfg["inputMode"] = json!("live");
        cfg["asioDriver"] = json!("");
        cfg["showAgentPanel"] = json!(false);
        cfg["mcpEnabled"] = json!(false);
        cfg["bpm"] = json!(f32::from_bits(self.p.store.manual.load(Relaxed)));
        cfg
    }
    fn document(&self) -> Value {
        let mut r = self.p.store.snapshot()["rig"].take();
        self.p.values().apply(&mut r);
        r
    }
    fn dirty(&self) {
        let s = self.gui.param_setter();
        send(&s, &self.p.revision, (self.p.revision.value() + 1) & 65535);
    }
    fn edit(&self, a: &Value) -> Result<Value> {
        let mut saved = self.p.store.snapshot();
        let data = &a["document"];
        let rig = &a["rig"];
        if !data.is_object() || !rig.is_object() {
            return Err("Missing GuitarCraft rig".into());
        }
        let preview = rig["audition"]["active"] == true || a["compare"] == true;
        saved["rig"] = data.clone();
        saved["bpm"] = a["bpm"].clone();
        let defs = self.defs.borrow();
        let mut users = Vec::new();
        for b in list(&data["chain"]) {
            let id = text(b, "pedal");
            if users.iter().any(|d: &Value| d["id"] == id) {
                continue;
            }
            if let Some(d) = defs
                .iter()
                .chain(list(&saved["pedals"]))
                .find(|d| d["id"] == id)
            {
                users.push(d.clone())
            }
        }
        saved["pedals"] = Value::Array(users);
        let cab = &data["cab"];
        if cab["mode"] == "ir" {
            let ir = text(cab, "irPath");
            if saved["ir"]["path"] != ir {
                if !inside(Path::new(ir), &self.dirs.irs) {
                    return Err("IR unavailable. Import the file again in Cabinet.".into());
                }
                let (mut samples, rate) = media::decode_file(ir)?;
                if samples.is_empty() || !(8000..=768000).contains(&rate) {
                    return Err("Invalid impulse response".into());
                }
                samples.truncate(131072);
                saved["ir"] = json!({"path":ir,"rate":rate,"samples":samples});
            }
        } else {
            saved["ir"] = Value::Null;
        }
        let v = Values::from_rig(rig);
        self.p.store.store(saved, preview.then_some(rig), false)?;
        if !preview {
            v.publish(&self.p, &self.gui.param_setter());
            self.last.set(self.p.values());
            self.dirty();
        }
        Ok(Value::Null)
    }
    fn check_pick(&self, path: &Path) -> Result<()> {
        if self.picked.borrow().as_deref() != Some(path) {
            return Err("Pick a file first".into());
        }
        Ok(())
    }
    pub fn dispatch(&self, req: &Value) -> Result<Value> {
        let p = &self.p;
        let s = &p.store;
        let a = &req["args"];
        let d = &self.dirs;
        let file = Path::new(text(a, "file"));
        let kind = text(a, "kind");
        let sr = s.rate.load(Relaxed);
        let mut out = Value::Null;
        match text(req, "name") {
            "rack_open" => {
                self.last.set(p.values());
                out = self.document();
            }
            "rack_status" => {
                let epoch = s.revision.load(std::sync::atomic::Ordering::Acquire);
                let recall = self.epoch.replace(epoch) != epoch;
                let v = p.values();
                let changed = self.last.replace(v) != v;
                out = json!({"bypass":p.bypass.value(),"rate":sr,"sync":s.sync.load(Relaxed),"tempo":f32::from_bits(s.host.load(Relaxed)),
                    "manual":f32::from_bits(s.manual.load(Relaxed)),"recall":recall});
                if recall || changed {
                    out["rig"] = self.document();
                }
            }
            "rack_bypass" => send(&self.gui.param_setter(), &p.bypass, !p.bypass.value()),
            "rack_sync" => {
                let mut saved = s.snapshot();
                saved["sync"] = json!(!s.sync.load(Relaxed));
                s.store(saved, None, false)?;
                self.dirty();
            }
            "engine_set_rig" => return self.edit(a),
            "engine_status" | "engine_configure" => {
                out = json!({"engine":"VST3","live":true,"sr":sr,"input":"DAW","output":"DAW","base_ms":0,"out_ms":0,"inChannels":s.channels.load(Relaxed),"meters":s.meters.values()})
            }
            "engine_meters" => out = s.meters.values(),
            "engine_input_level" => out = s.measurement.report(a["start"] == true, sr),
            "engine_cancel_input_level" => s.measurement.cancel(),
            "engine_mute" => s.mute.store(a["on"] == true, Relaxed),
            "engine_spectrum" => {
                out = json!(gc_dsp::analysis::spectrum_db(&s.meters.last(false, 8192)))
            }
            "engine_eq_curve" => {
                use gc_dsp::blocks::{Eq, Processor};
                let mut eq = Eq::new(sr as f32);
                eq.set(&a["eq"]);
                out = json!(list(&a["freqs"])
                    .iter()
                    .filter_map(Value::as_f64)
                    .map(|f| eq.response_db(f as f32))
                    .collect::<Vec<_>>());
            }
            "engine_tuner" => {
                out = s
                    .meters
                    .tuner(sr as f32, a["a4"].as_f64().unwrap_or(440.) as f32)
            }
            "engine_user_pedals" => *self.defs.borrow_mut() = list(&a["defs"]).to_vec(),
            "settings_load" => out = self.settings(),
            "settings_save" => {
                let mut local = json!({});
                for key in [
                    "tunerRef",
                    "tunerMute",
                    "language",
                    "sceneBackgrounds",
                    "presetTempo",
                ] {
                    if !a["data"][key].is_null() {
                        local[key] = a["data"][key].clone();
                    }
                }
                std::fs::write(d.data.join("vst3-settings.json"), local.to_string())
                    .map_err(stringify)?;
                out = json!(true);
            }
            "catalog_discover" => {
                let source = text(a, "source");
                let mut entries = if source == "plugin" {
                    vec![]
                } else {
                    catalog::discover(d, source)?
                };
                if source == "user" {
                    for def in list(&s.snapshot()["pedals"]) {
                        if !entries.iter().any(|e| e["id"] == def["id"]) {
                            if let Ok(item) = gc_model::catalog::compile_pedal(def) {
                                entries.push(item);
                            }
                        }
                    }
                }
                out = Value::Array(entries);
            }
            "fs_dirs" => out = d.json(),
            "presets_list" => out = files::list_presets(d),
            "presets_save" => {
                let bank = a["bank"].as_str();
                if bank.is_some_and(|b| matches!(b.trim(), "." | "..")) {
                    return Err("Invalid bank".into());
                }
                out = files::save_preset(d, &a["preset"], bank)?;
            }
            "presets_delete"
                if inside(file, &d.presets)
                    && file.extension().is_some_and(|x| x == "gcpreset") =>
            {
                out = json!(files::delete_preset(d, text(a, "file"))?);
            }
            "list_files" if kind == "skins" => {
                out = json!(files::walk(&d.skins, &[".gcskin.json"]))
            }
            "read_text" if inside(file, &d.skins) && text(a, "file").ends_with(".gcskin.json") => {
                out = json!(std::fs::read_to_string(file).map_err(stringify)?);
            }
            "backgrounds_list" => out = json!(backgrounds::list(&d.backgrounds)),
            "file_open" => {
                let extensions = list(&a["filters"][0]["extensions"])
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| {
                        matches!(
                            *s,
                            "wav" | "flac" | "mp3" | "ogg" | "png" | "webp" | "jpg" | "jpeg"
                        )
                    })
                    .collect::<Vec<_>>();
                let selected = rfd::FileDialog::new()
                    .set_title(text(a, "title"))
                    .add_filter("GuitarCraft", &extensions)
                    .pick_file();
                out = json!(selected);
                *self.picked.borrow_mut() = selected;
            }
            "import_to" if matches!(kind, "irs" | "skins") => {
                self.check_pick(file)?;
                let dir = d.kind(kind).unwrap();
                let name = file.file_name().ok_or("Missing name")?;
                let mut dest = dir.join(name);
                if file != dest {
                    if dest.exists() {
                        dest = dir.join(format!(
                            "{}-{}",
                            gc_model::new_uid(),
                            name.to_string_lossy()
                        ));
                    }
                    std::fs::copy(file, &dest).map_err(stringify)?;
                }
                out = json!(dest);
            }
            "background_import" => {
                self.check_pick(file)?;
                out = json!(backgrounds::import(&d.backgrounds, file)?);
            }
            "write_json" if matches!(kind, "skins" | "pedals") => {
                let name = files::safe(text(a, "name"));
                if !name.ends_with(if kind == "skins" {
                    ".gcskin.json"
                } else {
                    ".gcpedal.json"
                }) {
                    return Err("Invalid library item".into());
                }
                let dest = d.kind(kind).unwrap().join(name);
                if dest.is_symlink() {
                    return Err("Invalid destination".into());
                }
                std::fs::write(
                    &dest,
                    serde_json::to_string_pretty(&a["data"]).map_err(stringify)?,
                )
                .map_err(stringify)?;
                out = json!(dest);
            }
            "clipboard_write" => arboard::Clipboard::new()
                .and_then(|mut c| c.set_text(text(a, "text")))
                .map_err(stringify)?,
            "reveal" if inside(file, &d.presets) => {
                #[cfg(target_os = "macos")]
                std::process::Command::new("open")
                    .arg("-R")
                    .arg(file)
                    .spawn()
                    .map_err(stringify)?;
                #[cfg(windows)]
                std::process::Command::new("explorer.exe")
                    .arg(format!("/select,{}", file.display()))
                    .spawn()
                    .map_err(stringify)?;
            }
            _ => return Err(format!("Unavailable in VST3: {}", text(req, "name"))),
        }
        Ok(out)
    }
}
