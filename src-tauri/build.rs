#[path = "../tools/build_ui.rs"]
mod build_ui;
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../tools/build_ui.rs");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    build_ui::compile(root, &root.join("app/wasm"));
    tauri_build::build();
}
