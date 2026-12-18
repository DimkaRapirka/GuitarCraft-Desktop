//! The host supplies the native parent. The child loads the same gc-ui WASM, CSS,
//! equipment and artwork as GuitarCraft Desktop. No local server or Tauri process.
use super::*;
use nice_plug::{
    context::gui::GuiContext,
    editor::{dpi::NativeSize, EditorHandle, HostMethods, SpawnedEditor},
};
use std::{borrow::Cow, cell::RefCell, error::Error, path::PathBuf, rc::Rc};
use wry::{http::Response, Rect, WebContext, WebView, WebViewBuilder};
#[path = "bridge.rs"]
mod bridge;

pub struct RackEditor(pub Arc<Controls>);
pub struct Handle;
pub struct Window {
    view: Rc<WebView>,
    _context: WebContext,
    controls: Arc<Controls>,
}
impl Drop for Window {
    fn drop(&mut self) {
        self.controls.store.mute.store(false, Relaxed);
        self.controls.store.measurement.cancel();
        if self.controls.store.preview.load(Relaxed) {
            let original = self.controls.store.snapshot();
            let _ = self.controls.store.store(original, None, true);
        }
        self.controls.store.meters.visible.store(false, Relaxed);
    }
}
fn bounds(size: NativeSize<u32>) -> Rect {
    #[cfg(target_os = "macos")]
    let size = wry::dpi::LogicalSize::new(size.width as f64, size.height as f64);
    #[cfg(windows)]
    let size = wry::dpi::PhysicalSize::new(size.width, size.height);
    Rect {
        position: wry::dpi::LogicalPosition::new(0., 0.).into(),
        size: size.into(),
    }
}

impl EditorHandle for Handle {
    type Window = Window;
    type Error = wry::Error;
    fn run_until_closed(_: Window) -> Result<(), Self::Error> {
        Ok(())
    }
    fn set_parent(&self, _: ParentWindowHandle, _: &Window) -> Result<(), Self::Error> {
        Ok(())
    }
    fn show(&self, w: &Window) -> Result<(), Self::Error> {
        w.view.set_visible(true)
    }
    fn hide(&self, w: &Window) -> Result<(), Self::Error> {
        w.view.set_visible(false)
    }
    fn set_size(&self, size: NativeSize<u32>, w: &Window) -> Result<(), Self::Error> {
        w.view.set_bounds(bounds(size))
    }
    fn host_main_thread_callback(&self, _: &Window) {}
    fn param_value_changed(&self, _: &str, _: f32) {}
    fn param_modulation_changed(&self, _: &str, _: f32) {}
}

fn embedded(path: &str) -> Option<(&'static str, &'static [u8])> {
    match path {
        "/" | "/index.html" => Some((
            "text/html; charset=utf-8",
            include_bytes!("../../../app/index.html"),
        )),
        "/styles.css" => Some(("text/css", include_bytes!("../../../app/styles.css"))),
        _ => include!(concat!(env!("OUT_DIR"), "/resources.rs")),
    }
}
fn asset(path: &str, dirs: &files::Dirs) -> Response<Cow<'static, [u8]>> {
    let mut res=Response::builder().header("X-Content-Type-Options","nosniff")
      .header("Content-Security-Policy","default-src 'none'; script-src 'self' 'wasm-unsafe-eval' 'unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; frame-src 'none'; base-uri 'none'");
    let body = if let Some((mime, data)) = embedded(path) {
        res = res.header("Content-Type", mime);
        Cow::Borrowed(data)
    } else if let Some(decoded) = path.strip_prefix("/user/").and_then(bridge::user_path) {
        match bridge::image(&decoded, dirs) {
            Some((mime, data)) => {
                res = res.header("Content-Type", mime);
                Cow::Owned(data)
            }
            None => {
                res = res.status(404);
                Cow::Owned(Vec::new())
            }
        }
    } else {
        res = res.status(404);
        Cow::Owned(Vec::new())
    };
    res.body(body).unwrap()
}
impl Editor for RackEditor {
    type Handle = Handle;
    fn size(&self) -> NativeSize<u32> {
        NativeSize::new(1160, 740)
    }
    fn resize_hint(&self) -> ResizeHint {
        ResizeHint {
            can_resize: true,
            can_resize_horizontally: true,
            can_resize_vertically: true,
            ..ResizeHint::default()
        }
    }
    fn spawn(
        &self,
        parent: Option<ParentWindowHandle>,
        _: bool,
        _: Option<f64>,
        gui: GuiContext,
        _: Option<HostMethods>,
    ) -> Result<SpawnedEditor<Handle>, Box<dyn Error>> {
        let parent = parent.ok_or("VST3 editor needs a host window")?;
        #[cfg(all(windows, target_env = "gnu"))]
        load_webview_runtime()?;
        let dirs = Arc::new(files::Dirs::new());
        let data: PathBuf = dirs.data.join("VST3-WebView");
        let mut context = WebContext::new(Some(data));
        let bridge = bridge::Bridge::new(self.0.clone(), gui, dirs.clone());
        let owner = Rc::new(RefCell::new(std::rc::Weak::<WebView>::new()));
        let weak = owner.clone();
        let builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_bounds(bounds(self.size()))
            .with_background_color((23, 24, 26, 255))
            .with_navigation_handler(|s| {
                s.starts_with("gcrack://localhost/")
                    || s.starts_with("http://gcrack.localhost/")
                    || s == "about:blank"
            })
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_custom_protocol("gcrack".into(), move |_, req| {
                asset(req.uri().path(), &dirs)
            })
            .with_initialization_script(include_str!("host.js"))
            .with_ipc_handler(move |message| {
                #[cfg(feature = "editor-test")]
                if message.body().starts_with("QA ") {
                    eprintln!("{}", message.body());
                    return;
                }
                let Some(view) = weak.borrow().upgrade() else {
                    return;
                };
                let Ok(request) = serde_json::from_str::<serde_json::Value>(message.body()) else {
                    return;
                };
                let Some(id) = request["id"].as_u64() else {
                    return;
                };
                let result = bridge.dispatch(&request);
                let (ok, data) = match result {
                    Ok(data) => (true, data),
                    Err(message) => (false, message.into()),
                };
                let _ = view.evaluate_script(&format!("window.__gcReply?.({id},{ok},{data})"));
            })
            .with_url("gcrack://localhost/index.html");
        #[cfg(feature = "editor-test")]
        let builder =
            builder.with_initialization_script(include_str!("../../../tools/check-vst3-editor.js"));
        let view = Rc::new(builder.build_as_child(&parent)?);
        *owner.borrow_mut() = Rc::downgrade(&view);
        self.0.store.meters.visible.store(true, Relaxed);
        Ok(SpawnedEditor {
            handle: Handle,
            window: Window {
                view,
                _context: context,
                controls: self.0.clone(),
            },
        })
    }
}

// A DAW may not search the plug-in directory for dependent DLLs. Resolve our
// delay-loaded loader by absolute path before Wry creates its first child.
#[cfg(all(windows, target_env = "gnu"))]
fn load_webview_runtime() -> std::io::Result<()> {
    use std::{
        ffi::OsString,
        io::Error,
        os::windows::ffi::{OsStrExt, OsStringExt},
        ptr::null_mut,
        sync::OnceLock,
    };
    use windows_sys::Win32::System::LibraryLoader::*;
    static LOADED: OnceLock<()> = OnceLock::new();
    if LOADED.get().is_some() {
        return Ok(());
    }
    let mut module = null_mut();
    let mut buf = vec![0u16; 32768];
    // SAFETY: this function is in the plug-in image and both output buffers are valid.
    let len = unsafe {
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            load_webview_runtime as *const () as *const u16,
            &mut module,
        ) == 0
        {
            return Err(Error::last_os_error());
        }
        GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) as usize
    };
    if len == 0 || len >= buf.len() {
        return Err(Error::last_os_error());
    }
    let path = PathBuf::from(OsString::from_wide(&buf[..len])).with_file_name("WebView2Loader.dll");
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: name is a NUL-terminated absolute path. WebView2 callbacks can outlive
    // the editor, so the module is held for the lifetime of the process.
    if unsafe {
        LoadLibraryExW(
            name.as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    }
    .is_null()
    {
        return Err(Error::last_os_error());
    }
    let _ = LOADED.set(());
    Ok(())
}
