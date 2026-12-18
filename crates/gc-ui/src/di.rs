//! Recorded loops and legacy clips. Keep the original API indices 0..3.
//! Files opened by the musician are session-only, even if a name collides.
use crate::{
    desktop::{app, id_button, task, toast_error},
    dom::*,
    editor::attr,
    host::{command, resolved},
    i18n, js, preferences, transport,
};
use js_sys::Array;
use serde_json::{json, Value};
use wasm_bindgen::{prelude::*, JsCast};
use web_sys::Element;

const CATALOG: &str = include_str!("../../../app/assets/di/loops.json");
const DEFAULT: &str = "di_punch_e.wav";

fn catalog() -> Vec<Value> {
    serde_json::from_str(CATALOG).expect("DI catalog")
}

fn initial(entries: &[Value], last: &str) -> usize {
    let index = |name: &str| entries.iter().position(|v| v["file"] == name);
    index(last).or_else(|| index(DEFAULT)).unwrap_or(0)
}

pub async fn init(a: &JsValue) -> Result<(), JsValue> {
    let mut entries = catalog();
    let index = initial(&entries, &string(&get(a, "settings"), "diClip"));
    for entry in &mut entries {
        let file = entry["file"].take();
        entry["url"] = json!(format!("assets/di/{}", file.as_str().unwrap()));
        entry["clip"] = file;
    }
    set(a, "diList", &js(&entries)?);
    load(index as u32, false).await
}

async fn load(index: u32, remember: bool) -> Result<(), JsValue> {
    let a = app();
    let item = Array::from(&get(&a, "diList")).get(index);
    if !item.is_object() {
        return Err(crate::err("DI-запись не найдена".into()));
    }
    let engine = get(&a, "engine");
    let file = get(&item, "file");
    if file.is_truthy() {
        resolved(invoke(&engine, "loadDIPath", &[file])?).await?;
    } else {
        resolved(invoke(
            &engine,
            "loadDI",
            &[get(&item, "url"), get(&item, "name")],
        )?)
        .await?;
    }
    set(&a, "diIndex", &index.into());
    let clip = string(&item, "clip");
    if remember && !clip.is_empty() && string(&get(&a, "settings"), "diClip") != clip {
        if let Err(e) = preferences::save_settings(a, js(&json!({"diClip":clip}))?).await {
            toast_error(&e);
        }
    }
    Ok(())
}

async fn open_file() -> Result<bool, JsValue> {
    let args = json!({"title":i18n::text("DI-запись"),"filters":[
        {"name":"Audio","extensions":["wav","mp3","flac","ogg","m4a"]}
    ]});
    let Some(file) = command("file_open", &js(&args)?).await?.as_string() else {
        return Ok(false);
    };
    let a = app();
    let engine = get(&a, "engine");
    resolved(invoke(&engine, "loadDIPath", &[file.clone().into()])?).await?;
    let list = get(&a, "diList").unchecked_into::<Array>();
    let index = if let Some(i) = list.iter().position(|d| string(&d, "file") == file) {
        i as u32
    } else {
        list.push(&js(
            &json!({"group":"user","name":string(&engine,"diName"),"file":file}),
        )?) - 1
    };
    set(&a, "diIndex", &index.into());
    Ok(true)
}

// Serialize WebView fetch/decode operations. An older response must never
// overwrite a newer selection. Restore the selector on error or cancellation.
pub async fn select(index: Option<u32>) -> Result<(), JsValue> {
    let a = app();
    if get(&a, "diLoading").is_truthy() {
        return Err(crate::err("Загружается DI-запись".into()));
    }
    set(&a, "diLoading", &true.into());
    let result = async {
        transport::render_footer()?;
        if let Some(i) = index {
            load(i, true).await?;
        } else if !open_file().await? {
            return Ok(());
        }
        invoke(&a, "toggleDI", &[true.into()])?;
        Ok(())
    }
    .await;
    set(&a, "diLoading", &false.into());
    transport::render_footer()?;
    result
}

pub fn controls(root: &Element) {
    let a = app();
    let files = Array::from(&get(&a, "diList"));
    let selected = num(&a, "diIndex", 0.) as u32;
    let active = files.get(selected);
    let busy = get(&a, "diLoading").is_truthy();
    let sel = child(root, "select", "", "");
    sel.set_id("di-select");
    attr(&sel, "aria-label", "Выбрать DI-партию");
    let title = match string(&active, "group").as_str() {
        "mute" => "Монтаж из записанных ударов · Guitar-TECHS",
        "take" => "Живое исполнение · Guitar-TECHS",
        _ => "Выбрать DI-партию",
    };
    attr(&sel, "title", title);
    for (group, title) in [
        ("mute", "Palm mute · риффы"),
        ("take", "Живые партии"),
        ("classic", "Классика · синтез"),
        ("user", "Свои файлы"),
    ] {
        let items = make("optgroup", "");
        attr(&items, "label", i18n::text(title));
        for (i, item) in files.iter().enumerate() {
            if string(&item, "group") != group {
                continue;
            }
            let opt = child(&items, "option", "", &string(&item, "name"));
            attr(&opt, "value", &i.to_string());
            if i as u32 == selected {
                attr(&opt, "selected", "");
            }
        }
        if items.child_element_count() != 0 {
            sel.append_child(&items).unwrap();
        }
    }
    listen(&sel, "change", |e| {
        if let Ok(index) = string(&e.current_target().unwrap(), "value").parse() {
            task(select(Some(index)));
        }
    });
    let rate = num(&active, "bpm", 0.);
    let label = if rate > 0. {
        format!("{rate:.0} BPM")
    } else {
        "—".into()
    };
    let bpm = id_button(
        root,
        "di-tempo",
        "di-tempo",
        "Применить темп партии к задержке и метроному",
        &label,
    );
    if rate > 0. {
        listen(&bpm, "click", move |_| task(transport::tempo(rate)));
    } else {
        attr(&bpm, "disabled", "");
        attr(&bpm, "title", "Темп не указан");
    }
    let file = id_button(
        root,
        "di-file",
        "di-file",
        "Открыть свою DI-запись",
        "Файл…",
    );
    listen(&file, "click", |_| task(select(None)));
    if busy {
        for el in [&sel, &file, &bpm] {
            attr(el, "disabled", "");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn di_indices_and_saved_selection() {
        let items = catalog();
        assert_eq!(items[0]["file"], "di_riff.wav");
        assert_eq!(items[3]["file"], "di_open_strings.wav");
        assert_eq!(initial(&items, ""), 4);
        assert_eq!(initial(&items, "/outside.wav"), 4);
        assert_eq!(initial(&items, "di_gallop_d.wav"), 5);
        assert_eq!(items.iter().filter(|v| v["group"] == "mute").count(), 4);
    }
}
