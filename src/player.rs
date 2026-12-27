//! libmpv 的最小安全 FFI 封装。通过 libloading 在运行时加载，不链接 C 头文件。
//!
//! 每个 `MpvPlayer` 有一个 mpv core 和一个 software render context。所有调用都由同一个
//! mutex 保护；渲染线程只调用 `render_rgba`（render API），普通控制方法在 UI 侧调用。

use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use libloading::{Library, Symbol};

const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_INT64: c_int = 4;
const MPV_FORMAT_DOUBLE: c_int = 5;
const MPV_RENDER_PARAM_INVALID: c_int = 0;
const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;
#[cfg(target_os = "linux")]
const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
#[cfg(target_os = "linux")]
const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
#[cfg(target_os = "linux")]
const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;
#[cfg(target_os = "linux")]
const GL_RGBA8: c_int = 0x8058;

/// 设置 `MVPLAYER_GL_TRACE` 时累计旧版 libmpv OpenGL 回退路径各阶段耗时，每 20 帧打印一次。
#[cfg(target_os = "linux")]
mod gl_profile {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering};

    static ENABLED: OnceLock<bool> = OnceLock::new();
    static FRAMES: AtomicU64 = AtomicU64::new(0);
    static MAKE_NS: AtomicU64 = AtomicU64::new(0);
    static PREPARE_NS: AtomicU64 = AtomicU64::new(0);
    static RENDER_NS: AtomicU64 = AtomicU64::new(0);
    static READ_NS: AtomicU64 = AtomicU64::new(0);
    static ALPHA_NS: AtomicU64 = AtomicU64::new(0);

    /// 是否启用阶段计时。
    pub fn enabled() -> bool {
        *ENABLED.get_or_init(|| std::env::var_os("MVPLAYER_GL_TRACE").is_some())
    }

    /// 累加一个阶段的纳秒数。
    pub fn add(counter: &AtomicU64, ns: u128) {
        counter.fetch_add(ns as u64, Ordering::Relaxed);
    }

    /// 记录一帧完成；每 20 帧输出各阶段累计均值（微秒）。
    pub fn frame_done(make: u128, prepare: u128, render: u128, read: u128, alpha: u128) {
        add(&MAKE_NS, make);
        add(&PREPARE_NS, prepare);
        add(&RENDER_NS, render);
        add(&READ_NS, read);
        add(&ALPHA_NS, alpha);
        let n = FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
        if n % 20 == 0 {
            let count = n as f64 * 1000.0;
            eprintln!(
                "gl-profile frames={} make={:.1}us prepare={:.1}us render={:.1}us read={:.1}us alpha={:.1}us",
                n,
                MAKE_NS.load(Ordering::Relaxed) as f64 / count,
                PREPARE_NS.load(Ordering::Relaxed) as f64 / count,
                RENDER_NS.load(Ordering::Relaxed) as f64 / count,
                READ_NS.load(Ordering::Relaxed) as f64 / count,
                ALPHA_NS.load(Ordering::Relaxed) as f64 / count,
            );
        }
    }
}

/// 不透明的 `mpv_handle`；这里只需要指针类型。
type MpvHandle = c_void;
/// 不透明的 `mpv_render_context`。
type MpvRenderContext = c_void;

type MpvCreate = unsafe extern "C" fn() -> *mut MpvHandle;
type MpvInitialize = unsafe extern "C" fn(*mut MpvHandle) -> c_int;
type MpvTerminateDestroy = unsafe extern "C" fn(*mut MpvHandle);
type MpvSetOptionString = unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type MpvSetProperty = unsafe extern "C" fn(*mut MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type MpvGetProperty = unsafe extern "C" fn(*mut MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type MpvCommand = unsafe extern "C" fn(*mut MpvHandle, *const *const c_char) -> c_int;
type MpvErrorString = unsafe extern "C" fn(c_int) -> *const c_char;
type MpvRenderContextCreate = unsafe extern "C" fn(*mut *mut MpvRenderContext, *mut MpvHandle, *mut MpvRenderParam) -> c_int;
type MpvRenderContextRender = unsafe extern "C" fn(*mut MpvRenderContext, *mut MpvRenderParam) -> c_int;
type MpvRenderContextUpdate = unsafe extern "C" fn(*mut MpvRenderContext) -> u64;
type MpvRenderContextFree = unsafe extern "C" fn(*mut MpvRenderContext);

#[repr(C)]
struct MpvRenderParam {
    kind: c_int,
    data: *mut c_void,
}

/// mpv 0.32 的 OpenGL 渲染上下文初始化参数。
#[cfg(target_os = "linux")]
#[repr(C)]
struct MpvOpenglInitParams {
    get_proc_address: Option<unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void>,
    get_proc_address_ctx: *mut c_void,
    extra_exts: *const c_char,
}

/// 渲染目标：一个随窗口尺寸创建的 RGBA8 FBO。
#[cfg(target_os = "linux")]
#[repr(C)]
struct MpvOpenglFbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

/// 已加载的 libmpv 函数表。库本身由 `_library` 持有，确保函数指针不悬空。
pub struct MpvLibrary {
    _library: Library,
    create: MpvCreate,
    initialize: MpvInitialize,
    terminate_destroy: MpvTerminateDestroy,
    set_option_string: MpvSetOptionString,
    set_property: MpvSetProperty,
    get_property: MpvGetProperty,
    command: MpvCommand,
    error_string: MpvErrorString,
    render_create: MpvRenderContextCreate,
    render_render: MpvRenderContextRender,
    render_update: MpvRenderContextUpdate,
    render_free: MpvRenderContextFree,
}

fn default_library_names() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    { &["libmpv-2.dll"] }
    #[cfg(target_os = "macos")]
    { &["libmpv.2.dylib", "libmpv.dylib"] }
    #[cfg(all(unix, not(target_os = "macos")))]
    { &["libmpv.so.2", "libmpv.so.1", "libmpv.so"] }
    #[cfg(not(any(unix, target_os = "windows")))]
    { &[] }
}

unsafe fn load_symbol<T: Copy>(library: &Library, name: &[u8]) -> Result<T, libloading::Error> {
    let symbol: Symbol<'_, T> = unsafe { library.get::<T>(name) }?;
    Ok(*symbol)
}

impl MpvLibrary {
    /// 查找并加载 libmpv：`MVPLAYER_LIBMPV` → 可执行文件同目录 → 系统库名。
    pub fn load() -> Result<Arc<Self>, String> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(explicit) = std::env::var_os("MVPLAYER_LIBMPV") {
            if !explicit.is_empty() {
                candidates.push(PathBuf::from(explicit));
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                for name in default_library_names() {
                    candidates.push(dir.join(name));
                }
            }
        }
        for name in default_library_names() {
            candidates.push(PathBuf::from(name));
        }
        let mut errors = Vec::new();
        for candidate in candidates {
            match Self::load_path(&candidate) {
                Ok(lib) => return Ok(Arc::new(lib)),
                Err(err) => errors.push(format!("{}: {err}", candidate.display())),
            }
        }
        Err(format!("无法加载 libmpv。{}", errors.join("; ")))
    }

    fn load_path(path: &Path) -> Result<Self, String> {
        let library = unsafe { Library::new(path) }.map_err(|e| e.to_string())?;
        let loaded = (move || -> Result<Self, String> {
            let create = unsafe { load_symbol(&library, b"mpv_create\0") }.map_err(|e| e.to_string())?;
            let initialize = unsafe { load_symbol(&library, b"mpv_initialize\0") }.map_err(|e| e.to_string())?;
            let terminate_destroy = unsafe { load_symbol(&library, b"mpv_terminate_destroy\0") }.map_err(|e| e.to_string())?;
            let set_option_string = unsafe { load_symbol(&library, b"mpv_set_option_string\0") }.map_err(|e| e.to_string())?;
            let set_property = unsafe { load_symbol(&library, b"mpv_set_property\0") }.map_err(|e| e.to_string())?;
            let get_property = unsafe { load_symbol(&library, b"mpv_get_property\0") }.map_err(|e| e.to_string())?;
            let command = unsafe { load_symbol(&library, b"mpv_command\0") }.map_err(|e| e.to_string())?;
            let error_string = unsafe { load_symbol(&library, b"mpv_error_string\0") }.map_err(|e| e.to_string())?;
            let render_create = unsafe { load_symbol(&library, b"mpv_render_context_create\0") }.map_err(|e| e.to_string())?;
            let render_render = unsafe { load_symbol(&library, b"mpv_render_context_render\0") }.map_err(|e| e.to_string())?;
            let render_update = unsafe { load_symbol(&library, b"mpv_render_context_update\0") }.map_err(|e| e.to_string())?;
            let render_free = unsafe { load_symbol(&library, b"mpv_render_context_free\0") }.map_err(|e| e.to_string())?;
            Ok(Self {
                _library: library,
                create, initialize, terminate_destroy, set_option_string, set_property,
                get_property, command, error_string, render_create, render_render, render_update, render_free,
            })
        })();
        loaded
    }

    fn describe(&self, code: c_int) -> String {
        let text = unsafe { (self.error_string)(code) };
        if text.is_null() {
            format!("mpv error {code}")
        } else {
            format!("{} (mpv error {code})", unsafe { CStr::from_ptr(text) }.to_string_lossy())
        }
    }
}

struct MpvInner {
    handle: *mut MpvHandle,
    render: *mut MpvRenderContext,
    closed: bool,
    #[cfg(target_os = "linux")]
    gl: Option<crate::mpv_gl::OffscreenGl>,
}

impl MpvInner {
    fn destroy(&mut self, api: &MpvLibrary) {
        if self.closed {
            return;
        }
        self.closed = true;
        if !self.render.is_null() {
            #[cfg(target_os = "linux")]
            if let Some(gl) = self.gl.as_ref() {
                let _ = gl.make_current();
                unsafe { (api.render_free)(self.render) };
                gl.release_current();
            } else {
                unsafe { (api.render_free)(self.render) };
            }
            #[cfg(not(target_os = "linux"))]
            unsafe { (api.render_free)(self.render) };
            self.render = std::ptr::null_mut();
            #[cfg(target_os = "linux")]
            {
                self.gl = None;
            }
        }
        if !self.handle.is_null() {
            unsafe { (api.terminate_destroy)(self.handle) };
            self.handle = std::ptr::null_mut();
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlaybackStatus {
    pub position_ms: i64,
    pub duration_ms: i64,
    pub paused: bool,
    pub ended: bool,
    pub video_width: u32,
    pub video_height: u32,
}

/// 一个画格的 libmpv 播放器。可用 `Arc<MpvPlayer>` 在 worker 与 UI 间共享。
pub struct MpvPlayer {
    api: Arc<MpvLibrary>,
    inner: Mutex<MpvInner>,
}

// libmpv 的 client API 是线程安全的；render 与普通调用被同一个 Mutex 串行化。
unsafe impl Send for MpvPlayer {}
unsafe impl Sync for MpvPlayer {}

fn cstring(text: &str) -> Result<CString, String> {
    CString::new(text).map_err(|_| "字符串中包含 NUL，libmpv 无法接受".to_string())
}

impl MpvPlayer {
    /// 创建并初始化一个 mpv core 与 software render context。
    pub fn new(api: Arc<MpvLibrary>) -> Result<Self, String> {
        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            return Err("mpv_create 返回空指针".to_string());
        }
        let options: [(&str, &str); 4] = [
            ("vo", "libmpv"),
            ("audio-pitch-correction", "yes"),
            ("hwdec", "auto-safe"),
            ("keep-open", "yes"),
        ];
        for (name, value) in options {
            if let (Ok(name), Ok(value)) = (cstring(name), cstring(value)) {
                // Fyne 版同样不检查每个非致命 option 的返回值。
                unsafe { (api.set_option_string)(handle, name.as_ptr(), value.as_ptr()) };
            }
        }
        #[cfg(target_os = "linux")]
        {
            let sw_options: [(&str, &str); 2] = [("sws-fast", "yes"), ("vd-lavc-threads", "2")];
            for (name, value) in sw_options {
                if let (Ok(name), Ok(value)) = (cstring(name), cstring(value)) {
                    unsafe { (api.set_option_string)(handle, name.as_ptr(), value.as_ptr()) };
                }
            }
        }
        if let Ok(log_path) = std::env::var("MVPLAYER_MPV_LOG") {
            if !log_path.is_empty() {
                if let (Ok(name), Ok(value)) = (cstring("log-file"), cstring(&log_path)) {
                    unsafe { (api.set_option_string)(handle, name.as_ptr(), value.as_ptr()) };
                }
            }
        }
        if let Ok(ao) = std::env::var("MVPLAYER_AO") {
            if !ao.is_empty() {
                if let (Ok(name), Ok(value)) = (cstring("ao"), cstring(&ao)) {
                    unsafe { (api.set_option_string)(handle, name.as_ptr(), value.as_ptr()) };
                }
            }
        }
        if let Ok(extra) = std::env::var("MVPLAYER_MPV_OPTS") {
            for pair in extra.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                if let Some((name, value)) = pair.split_once('=') {
                    if let (Ok(name), Ok(value)) = (cstring(name.trim()), cstring(value.trim())) {
                        unsafe { (api.set_option_string)(handle, name.as_ptr(), value.as_ptr()) };
                    }
                }
            }
        }
        let rc = unsafe { (api.initialize)(handle) };
        if rc < 0 {
            let message = api.describe(rc);
            unsafe { (api.terminate_destroy)(handle) };
            return Err(format!("mpv_initialize 失败：{message}"));
        }
        let mut render: *mut MpvRenderContext = std::ptr::null_mut();
        let api_name = cstring("sw")?;
        let mut params = [
            MpvRenderParam { kind: MPV_RENDER_PARAM_API_TYPE, data: api_name.as_ptr() as *mut c_void },
            MpvRenderParam { kind: MPV_RENDER_PARAM_INVALID, data: std::ptr::null_mut() },
        ];
        let rc = unsafe { (api.render_create)(&mut render, handle, params.as_mut_ptr()) };
        #[cfg(target_os = "linux")]
        let mut gl_renderer: Option<crate::mpv_gl::OffscreenGl> = None;
        if rc < 0 {
            let sw_error = api.describe(rc);
            #[cfg(not(target_os = "linux"))]
            {
                unsafe { (api.terminate_destroy)(handle) };
                return Err(format!("mpv_render_context_create 失败：{sw_error}"));
            }
            #[cfg(target_os = "linux")]
            {
                let offscreen = match crate::mpv_gl::OffscreenGl::new() {
                    Ok(offscreen) => offscreen,
                    Err(error) => {
                        unsafe { (api.terminate_destroy)(handle) };
                        return Err(format!(
                            "mpv_render_context_create 失败：{sw_error}；EGL/OpenGL 回退初始化失败：{error}"
                        ));
                    }
                };
                if let Err(error) = offscreen.make_current() {
                    offscreen.release_current();
                    unsafe { (api.terminate_destroy)(handle) };
                    return Err(format!(
                        "mpv_render_context_create 失败：{sw_error}；EGL/OpenGL 回退上下文不可用：{error}"
                    ));
                }
                let mut init_params = MpvOpenglInitParams {
                    get_proc_address: Some(crate::mpv_gl::get_proc_address),
                    get_proc_address_ctx: offscreen.proc_address_ctx(),
                    extra_exts: std::ptr::null(),
                };
                let opengl_name = CString::new("opengl").expect("opengl has no NUL");
                let mut opengl_params = [
                    MpvRenderParam {
                        kind: MPV_RENDER_PARAM_API_TYPE,
                        data: opengl_name.as_ptr() as *mut c_void,
                    },
                    MpvRenderParam {
                        kind: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                        data: (&mut init_params as *mut MpvOpenglInitParams).cast(),
                    },
                    MpvRenderParam { kind: MPV_RENDER_PARAM_INVALID, data: std::ptr::null_mut() },
                ];
                let rc = unsafe { (api.render_create)(&mut render, handle, opengl_params.as_mut_ptr()) };
                offscreen.release_current();
                if rc < 0 {
                    let message = api.describe(rc);
                    unsafe { (api.terminate_destroy)(handle) };
                    return Err(format!(
                        "mpv_render_context_create 失败：{sw_error}；OpenGL 回退失败：{message}"
                    ));
                }
                gl_renderer = Some(offscreen);
                eprintln!("mvplayer: libmpv 软件渲染不可用（{sw_error}），已切换到 EGL/OpenGL 回退");
            }
        }
        Ok(Self {
            api,
            inner: Mutex::new(MpvInner {
                handle,
                render,
                closed: false,
                #[cfg(target_os = "linux")]
                gl: gl_renderer,
            }),
        })
    }

    fn lock(&self) -> MutexGuard<'_, MpvInner> {
        self.inner.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    /// 发送 libmpv 的 `loadfile` 命令（默认 replace；等价于 Fyne 的 `loadfile "path"`）。
    pub fn open(&self, path: &Path) -> Result<(), String> {
        let inner = self.lock();
        if inner.closed { return Ok(()); }
        let cmd = cstring("loadfile")?;
        let arg = cstring(&path.to_string_lossy())?;
        let mut argv = [cmd.as_ptr(), arg.as_ptr(), std::ptr::null()];
        let rc = unsafe { (self.api.command)(inner.handle, argv.as_mut_ptr()) };
        if rc < 0 { Err(self.api.describe(rc)) } else { Ok(()) }
    }

    fn get_int_locked(&self, inner: &MpvInner, name: &str) -> Option<i64> {
        if inner.closed || inner.handle.is_null() { return None; }
        let name = cstring(name).ok()?;
        let mut value: i64 = 0;
        let rc = unsafe { (self.api.get_property)(inner.handle, name.as_ptr(), MPV_FORMAT_INT64, (&mut value as *mut i64).cast()) };
        (rc >= 0).then_some(value)
    }

    fn get_double_locked(&self, inner: &MpvInner, name: &str) -> Option<f64> {
        if inner.closed || inner.handle.is_null() { return None; }
        let name = cstring(name).ok()?;
        let mut value: c_double = 0.0;
        let rc = unsafe { (self.api.get_property)(inner.handle, name.as_ptr(), MPV_FORMAT_DOUBLE, (&mut value as *mut c_double).cast()) };
        (rc >= 0).then_some(value)
    }

    fn get_flag_locked(&self, inner: &MpvInner, name: &str) -> Option<bool> {
        if inner.closed || inner.handle.is_null() { return None; }
        let name = cstring(name).ok()?;
        let mut value: c_int = 0;
        let rc = unsafe { (self.api.get_property)(inner.handle, name.as_ptr(), MPV_FORMAT_FLAG, (&mut value as *mut c_int).cast()) };
        (rc >= 0).then_some(value != 0)
    }

    fn set_flag_locked(&self, inner: &MpvInner, name: &str, on: bool) -> Result<(), String> {
        if inner.closed || inner.handle.is_null() { return Ok(()); }
        let name = cstring(name)?;
        let mut value: c_int = if on { 1 } else { 0 };
        let rc = unsafe { (self.api.set_property)(inner.handle, name.as_ptr(), MPV_FORMAT_FLAG, (&mut value as *mut c_int).cast()) };
        if rc < 0 { Err(self.api.describe(rc)) } else { Ok(()) }
    }

    fn set_double_locked(&self, inner: &MpvInner, name: &str, value: f64) -> Result<(), String> {
        if inner.closed || inner.handle.is_null() { return Ok(()); }
        let name = cstring(name)?;
        let mut value = value as c_double;
        let rc = unsafe { (self.api.set_property)(inner.handle, name.as_ptr(), MPV_FORMAT_DOUBLE, (&mut value as *mut c_double).cast()) };
        if rc < 0 { Err(self.api.describe(rc)) } else { Ok(()) }
    }

    fn ended_locked(&self, inner: &MpvInner) -> bool {
        self.get_flag_locked(inner, "eof-reached").unwrap_or(false)
    }

    fn seek_locked(&self, inner: &MpvInner, ms: i64) -> Result<(), String> {
        if inner.closed { return Ok(()); }
        let cmd = cstring("seek")?;
        let pos = cstring(&format!("{:.3}", ms as f64 / 1000.0))?;
        let flags = cstring("absolute+exact")?;
        let mut argv = [cmd.as_ptr(), pos.as_ptr(), flags.as_ptr(), std::ptr::null()];
        let rc = unsafe { (self.api.command)(inner.handle, argv.as_mut_ptr()) };
        if rc < 0 { Err(self.api.describe(rc)) } else { Ok(()) }
    }

    /// 开始播放；如果已经 EOF（keep-open 保留末帧）则先回到 0，即“重播”。
    pub fn play(&self) -> Result<(), String> {
        let inner = self.lock();
        if inner.closed { return Ok(()); }
        if self.ended_locked(&inner) {
            self.seek_locked(&inner, 0)?;
        }
        self.set_flag_locked(&inner, "pause", false)
    }

    pub fn pause(&self) -> Result<(), String> {
        let inner = self.lock();
        self.set_flag_locked(&inner, "pause", true)
    }

    pub fn paused(&self) -> bool {
        let inner = self.lock();
        self.get_flag_locked(&inner, "pause").unwrap_or(true)
    }

    pub fn ended(&self) -> bool {
        let inner = self.lock();
        self.ended_locked(&inner)
    }

    pub fn seek_to(&self, ms: i64) -> Result<(), String> {
        let inner = self.lock();
        self.seek_locked(&inner, ms)
    }

    pub fn position(&self) -> i64 {
        let inner = self.lock();
        self.get_double_locked(&inner, "time-pos").map(|v| (v * 1000.0) as i64).unwrap_or(0)
    }

    pub fn duration(&self) -> i64 {
        let inner = self.lock();
        self.get_double_locked(&inner, "duration").map(|v| (v * 1000.0) as i64).unwrap_or(0)
    }

    pub fn set_rate(&self, rate: f64) -> Result<(), String> {
        let inner = self.lock();
        self.set_double_locked(&inner, "speed", crate::model::clamp_rate(rate))
    }

    pub fn rate(&self) -> f64 {
        let inner = self.lock();
        self.get_double_locked(&inner, "speed").unwrap_or(1.0)
    }

    fn status_locked(&self, inner: &MpvInner) -> PlaybackStatus {
        let video_width = self.get_int_locked(inner, "dwidth").unwrap_or(0).clamp(0, u32::MAX as i64) as u32;
        let video_height = self.get_int_locked(inner, "dheight").unwrap_or(0).clamp(0, u32::MAX as i64) as u32;
        PlaybackStatus {
            position_ms: self.get_double_locked(inner, "time-pos").map(|v| (v * 1000.0) as i64).unwrap_or(0),
            duration_ms: self.get_double_locked(inner, "duration").map(|v| (v * 1000.0) as i64).unwrap_or(0),
            paused: self.get_flag_locked(inner, "pause").unwrap_or(true),
            ended: self.ended_locked(inner),
            video_width,
            video_height,
        }
    }

    /// 一次锁内读取 HUD/控制器需要的状态快照。
    pub fn playback_status(&self) -> PlaybackStatus {
        let inner = self.lock();
        self.status_locked(&inner)
    }

    /// 用旧版 libmpv 的 OpenGL 渲染 API 输出一帧，读回为行优先 RGBA 字节。
    /// 渲染后上下文保持在当前渲染线程上，由调用线程在切换任务或退出时释放。
    #[cfg(target_os = "linux")]
    fn render_opengl_locked(&self, inner: &mut MpvInner, w: u32, h: u32) -> Option<Vec<u8>> {
        let render = inner.render;
        let gl = inner.gl.as_mut()?;
        static REPORTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        let tracing = gl_profile::enabled();
        let started = tracing.then(std::time::Instant::now);
        if let Err(error) = gl.make_current() {
            gl.release_current();
            if REPORTED.set(()).is_ok() {
                eprintln!("mvplayer: OpenGL 回退上下文切换失败：{error}");
            }
            return None;
        }
        let made = tracing.then(std::time::Instant::now);
        let result = (|| -> Result<Vec<u8>, String> {
            let fbo = gl.prepare_target(w, h)?;
            let prepared = tracing.then(std::time::Instant::now);
            let mut fbo_param = MpvOpenglFbo {
                fbo,
                w: w as c_int,
                h: h as c_int,
                internal_format: GL_RGBA8,
            };
            let mut flip_y: c_int = 0;
            let mut params = [
                MpvRenderParam {
                    kind: MPV_RENDER_PARAM_OPENGL_FBO,
                    data: (&mut fbo_param as *mut MpvOpenglFbo).cast(),
                },
                MpvRenderParam {
                    kind: MPV_RENDER_PARAM_FLIP_Y,
                    data: (&mut flip_y as *mut c_int).cast(),
                },
                MpvRenderParam { kind: MPV_RENDER_PARAM_INVALID, data: std::ptr::null_mut() },
            ];
            let rc = unsafe { (self.api.render_render)(render, params.as_mut_ptr()) };
            if rc < 0 {
                return Err(self.api.describe(rc));
            }
            let rendered = tracing.then(std::time::Instant::now);
            let len = (w as usize)
                .checked_mul(4)
                .and_then(|value| value.checked_mul(h as usize))
                .ok_or_else(|| "像素尺寸溢出".to_string())?;
            let mut pixels = vec![0u8; len];
            gl.read_pixels(w, h, &mut pixels)?;
            let read = tracing.then(std::time::Instant::now);
            for pixel in pixels.chunks_exact_mut(4) {
                pixel[3] = 255;
            }
            if let (Some(started), Some(made), Some(prepared), Some(rendered), Some(read)) =
                (started, made, prepared, rendered, read)
            {
                let now = std::time::Instant::now();
                gl_profile::frame_done(
                    made.duration_since(started).as_nanos(),
                    prepared.duration_since(made).as_nanos(),
                    rendered.duration_since(prepared).as_nanos(),
                    read.duration_since(rendered).as_nanos(),
                    now.duration_since(read).as_nanos(),
                );
            }
            Ok(pixels)
        })();
        if let Err(error) = &result {
            if REPORTED.set(()).is_ok() {
                eprintln!("mvplayer: OpenGL 回退渲染失败：{error}");
            }
        }
        result.ok()
    }

    /// 释放当前线程持有的离屏 OpenGL 上下文（旧版 libmpv 的 Linux 回退路径）。
    /// 必须在曾经调用过 render_rgba 的那个渲染线程上、切换任务或线程退出前调用。
    #[cfg(target_os = "linux")]
    pub fn release_render_gl(&self) {
        let inner = self.lock();
        if let Some(gl) = inner.gl.as_ref() {
            gl.release_current();
        }
    }

    /// 释放当前线程持有的离屏 OpenGL 上下文；非 Linux 路径没有线程绑定的上下文，无需操作。
    #[cfg(not(target_os = "linux"))]
    pub fn release_render_gl(&self) {}

    /// 渲染一帧到 RGBA 字节缓冲（行优先、非预乘，alpha 填 255）。返回像素与同一把锁内
    /// 读到的状态，UI 线程只消费随帧状态，不再在每帧 render 中直接等这把锁。
    /// 只应作为渲染线程的调用入口（worker 线程不调用其它普通 API）。
    ///
    /// `force` 为 true 时即使没有新帧也重绘当前缓存的帧，用于暂停/结束时切换到新尺寸。
    pub fn render_rgba(&self, w: u32, h: u32, force: bool) -> Option<(Vec<u8>, PlaybackStatus)> {
        let inner = self.lock();
        if inner.closed || inner.render.is_null() || w == 0 || h == 0 { return None; }
        #[cfg(target_os = "linux")]
        if inner.gl.is_some() {
            let flags = unsafe { (self.api.render_update)(inner.render) };
            if flags & 1 == 0 && !force { return None; }
            let mut inner = inner;
            let pixels = self.render_opengl_locked(&mut inner, w, h)?;
            let status = self.status_locked(&inner);
            return Some((pixels, status));
        }
        // 只有 libmpv 报告有新帧时才渲染，避免把旧帧重复计入产出；目标尺寸变化时例外。
        let flags = unsafe { (self.api.render_update)(inner.render) };
        if flags & 1 == 0 && !force { return None; }
        let width = w as c_int;
        let height = h as c_int;
        let stride = (w as usize).checked_mul(4)?;
        let len = stride.checked_mul(h as usize)?;
        let mut size = [width, height];
        let format = cstring("bgr0").ok()?;
        let mut stride = stride;
        let mut pixels = vec![0u8; len];
        let mut params = [
            MpvRenderParam { kind: MPV_RENDER_PARAM_SW_SIZE, data: size.as_mut_ptr().cast() },
            MpvRenderParam { kind: MPV_RENDER_PARAM_SW_FORMAT, data: format.as_ptr() as *mut c_void },
            MpvRenderParam { kind: MPV_RENDER_PARAM_SW_STRIDE, data: (&mut stride as *mut usize).cast() },
            MpvRenderParam { kind: MPV_RENDER_PARAM_SW_POINTER, data: pixels.as_mut_ptr().cast() },
            MpvRenderParam { kind: MPV_RENDER_PARAM_INVALID, data: std::ptr::null_mut() },
        ];
        let rc = unsafe { (self.api.render_render)(inner.render, params.as_mut_ptr()) };
        if rc < 0 { return None; }
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        let status = self.status_locked(&inner);
        Some((pixels, status))
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        let mut inner = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        inner.destroy(&self.api);
    }
}
