#[path = "../../tools/build_ui.rs"]
mod build_ui;

use std::{
    env, fs,
    path::{Path, PathBuf},
};

// Resolve only packaged resources. The WebView must never turn a URL into an arbitrary file read.
fn collect(dir: &Path, prefix: &str, code: &mut String) {
    let mut files = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    files.sort();
    for file in files {
        let name = file.file_name().unwrap().to_str().unwrap();
        if name.starts_with('.') {
            continue;
        }
        let key = format!("{prefix}/{name}");
        if file.is_dir() {
            collect(&file, &key, code);
            continue;
        }
        let mime = match file
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or_default()
        {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "js" => "text/javascript",
            "wasm" => "application/wasm",
            "svg" => "image/svg+xml",
            _ => continue,
        };
        code.push_str(&format!(
            "{key:?} => Some(({mime:?},include_bytes!({file:?}))),\n"
        ));
    }
}
fn main() {
    // The GNU build uses LLVM-MinGW. MSVC links the WebView2 loader statically.
    if env::var("TARGET").unwrap() == "x86_64-pc-windows-gnu" {
        println!("cargo:rustc-cdylib-link-arg=-Wl,--delayload=WebView2Loader.dll");
        println!("cargo:rustc-link-lib=delayimp");
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../tools/build_ui.rs");
    if !matches!(
        env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("macos" | "windows")
    ) {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    build_ui::compile(root, &out.join("wasm"));
    let mut code = String::from("match path {\n");
    collect(&out.join("wasm"), "/wasm", &mut code);
    for kind in ["gear", "skins"] {
        collect(
            &root.join("app/assets").join(kind),
            &format!("/assets/{kind}"),
            &mut code,
        );
    }
    code.push_str("_=>None,\n}");
    fs::write(out.join("resources.rs"), code).unwrap();
}
