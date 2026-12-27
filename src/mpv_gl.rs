//! 旧版 libmpv 的 Linux 离屏 OpenGL 回退。
//!
//! mpv 0.32 没有软件渲染 API，却已经支持 OpenGL 渲染 API。这里用 EGL 在
//! llvmpipe 等软件驱动上建立 1x1 pbuffer 上下文，把帧渲染到随窗口尺寸变化的
//! FBO，再读回 CPU 供 GPUI 显示。EGL/GL 均由 libloading 在运行时加载。

use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::mem::size_of;
use std::ptr;

use libloading::{Library, Symbol};

type EglBoolean = u32;
type EglEnum = u32;
type EglInt = c_int;
type EglDisplay = *mut c_void;
type EglConfig = *mut c_void;
type EglSurface = *mut c_void;
type EglContext = *mut c_void;

type EglGetDisplay = unsafe extern "C" fn(*mut c_void) -> EglDisplay;
type EglInitialize = unsafe extern "C" fn(EglDisplay, *mut EglInt, *mut EglInt) -> EglBoolean;
type EglBindAPI = unsafe extern "C" fn(EglEnum) -> EglBoolean;
type EglChooseConfig = unsafe extern "C" fn(EglDisplay, *const EglInt, *mut EglConfig, EglInt, *mut EglInt) -> EglBoolean;
type EglCreatePbufferSurface = unsafe extern "C" fn(EglDisplay, EglConfig, *const EglInt) -> EglSurface;
type EglCreateContext = unsafe extern "C" fn(EglDisplay, EglConfig, EglContext, *const EglInt) -> EglContext;
type EglMakeCurrent = unsafe extern "C" fn(EglDisplay, EglSurface, EglSurface, EglContext) -> EglBoolean;
type EglGetError = unsafe extern "C" fn() -> EglInt;
type EglGetProcAddress = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type EglDestroyContext = unsafe extern "C" fn(EglDisplay, EglContext) -> EglBoolean;
type EglDestroySurface = unsafe extern "C" fn(EglDisplay, EglSurface) -> EglBoolean;

thread_local! {
    /// 本线程当前处于 current 状态的离屏上下文地址；0 表示本线程没有绑定离屏上下文。
    static CURRENT_CONTEXT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

const EGL_OPENGL_API: EglEnum = 0x30A2;
const EGL_OPENGL_ES_API: EglEnum = 0x30A0;
const EGL_SURFACE_TYPE: EglInt = 0x3033;
const EGL_PBUFFER_BIT: EglInt = 0x0001;
const EGL_RENDERABLE_TYPE: EglInt = 0x3040;
const EGL_OPENGL_BIT: EglInt = 0x0008;
const EGL_RED_SIZE: EglInt = 0x3024;
const EGL_GREEN_SIZE: EglInt = 0x3023;
const EGL_BLUE_SIZE: EglInt = 0x3022;
const EGL_ALPHA_SIZE: EglInt = 0x3021;
const EGL_NONE: EglInt = 0x3038;
const EGL_WIDTH: EglInt = 0x3057;
const EGL_HEIGHT: EglInt = 0x3056;
const EGL_CONTEXT_MAJOR_VERSION: EglInt = 0x3098;
const EGL_CONTEXT_MINOR_VERSION: EglInt = 0x30FB;

type GlEnum = c_uint;
type GlInt = c_int;
type GlSizeI = c_int;
type GlUint = c_uint;
type GlGenTextures = unsafe extern "C" fn(GlSizeI, *mut GlUint);
type GlBindTexture = unsafe extern "C" fn(GlEnum, GlUint);
type GlTexImage2d = unsafe extern "C" fn(GlEnum, GlInt, GlInt, GlSizeI, GlSizeI, GlInt, GlEnum, GlEnum, *const c_void);
type GlTexParameteri = unsafe extern "C" fn(GlEnum, GlEnum, GlInt);
type GlGenFramebuffers = unsafe extern "C" fn(GlSizeI, *mut GlUint);
type GlBindFramebuffer = unsafe extern "C" fn(GlEnum, GlUint);
type GlFramebufferTexture2d = unsafe extern "C" fn(GlEnum, GlEnum, GlEnum, GlUint, GlInt);
type GlCheckFramebufferStatus = unsafe extern "C" fn(GlEnum) -> GlEnum;
type GlReadPixels = unsafe extern "C" fn(GlInt, GlInt, GlSizeI, GlSizeI, GlEnum, GlEnum, *mut c_void);
type GlDeleteTextures = unsafe extern "C" fn(GlSizeI, *const GlUint);
type GlDeleteFramebuffers = unsafe extern "C" fn(GlSizeI, *const GlUint);

const GL_TEXTURE_2D: GlEnum = 0x0DE1;
const GL_TEXTURE_MIN_FILTER: GlEnum = 0x2801;
const GL_TEXTURE_MAG_FILTER: GlEnum = 0x2800;
const GL_LINEAR: GlInt = 0x2601;
const GL_RGBA: GlEnum = 0x1908;
const GL_RGBA8: GlInt = 0x8058;
const GL_UNSIGNED_BYTE: GlEnum = 0x1401;
const GL_FRAMEBUFFER: GlEnum = 0x8D40;
const GL_COLOR_ATTACHMENT0: GlEnum = 0x8CE0;
const GL_FRAMEBUFFER_COMPLETE: GlEnum = 0x8CD5;

struct EglApi {
    _library: Library,
    get_display: EglGetDisplay,
    initialize: EglInitialize,
    bind_api: EglBindAPI,
    choose_config: EglChooseConfig,
    create_pbuffer_surface: EglCreatePbufferSurface,
    create_context: EglCreateContext,
    make_current: EglMakeCurrent,
    get_error: EglGetError,
    get_proc_address: EglGetProcAddress,
    destroy_context: EglDestroyContext,
    destroy_surface: EglDestroySurface,
}

/// 从已经加载的库复制一个函数指针。
unsafe fn load_symbol<T: Copy>(library: &Library, name: &[u8]) -> Result<T, String> {
    let symbol: Symbol<'_, T> = unsafe { library.get(name) }.map_err(|e| e.to_string())?;
    Ok(*symbol)
}

impl EglApi {
    /// 加载 libEGL 并取得离屏上下文需要的入口。
    unsafe fn load() -> Result<Self, String> {
        let library = unsafe { Library::new("libEGL.so.1") }
            .map_err(|e| format!("无法加载 libEGL.so.1：{e}"))?;
        let get_display = unsafe { load_symbol(&library, b"eglGetDisplay\0") }?;
        let initialize = unsafe { load_symbol(&library, b"eglInitialize\0") }?;
        let bind_api = unsafe { load_symbol(&library, b"eglBindAPI\0") }?;
        let choose_config = unsafe { load_symbol(&library, b"eglChooseConfig\0") }?;
        let create_pbuffer_surface = unsafe { load_symbol(&library, b"eglCreatePbufferSurface\0") }?;
        let create_context = unsafe { load_symbol(&library, b"eglCreateContext\0") }?;
        let make_current = unsafe { load_symbol(&library, b"eglMakeCurrent\0") }?;
        let get_error = unsafe { load_symbol(&library, b"eglGetError\0") }?;
        let get_proc_address = unsafe { load_symbol(&library, b"eglGetProcAddress\0") }?;
        let destroy_context = unsafe { load_symbol(&library, b"eglDestroyContext\0") }?;
        let destroy_surface = unsafe { load_symbol(&library, b"eglDestroySurface\0") }?;
        Ok(Self {
            _library: library,
            get_display,
            initialize,
            bind_api,
            choose_config,
            create_pbuffer_surface,
            create_context,
            make_current,
            get_error,
            get_proc_address,
            destroy_context,
            destroy_surface,
        })
    }
}

struct GlApi {
    gen_textures: GlGenTextures,
    bind_texture: GlBindTexture,
    tex_image_2d: GlTexImage2d,
    tex_parameter_i: GlTexParameteri,
    gen_framebuffers: GlGenFramebuffers,
    bind_framebuffer: GlBindFramebuffer,
    framebuffer_texture_2d: GlFramebufferTexture2d,
    check_framebuffer_status: GlCheckFramebufferStatus,
    read_pixels: GlReadPixels,
    delete_textures: GlDeleteTextures,
    delete_framebuffers: GlDeleteFramebuffers,
}

struct ProcAddressContext {
    egl_get_proc_address: EglGetProcAddress,
    gl_library: Option<Library>,
}

/// mpv_opengl_init_params.get_proc_address 的回调。
///
/// 优先使用 EGL 的跨 API 入口；极少数核心 GL 1.x 函数若 EGL 不提供，再查
/// libGL 的普通导出符号。
pub(crate) unsafe extern "C" fn get_proc_address(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    if ctx.is_null() || name.is_null() {
        return ptr::null_mut();
    }
    let context = unsafe { &*(ctx as *const ProcAddressContext) };
    let symbol = unsafe { (context.egl_get_proc_address)(name) };
    if !symbol.is_null() {
        return symbol;
    }
    if let Some(library) = &context.gl_library {
        let name = unsafe { CStr::from_ptr(name) }.to_bytes_with_nul();
        if let Ok(found) = unsafe { library.get::<*mut c_void>(name) } {
            return *found;
        }
    }
    ptr::null_mut()
}

/// 通过 EGL 的回调取得一个 GL 函数。调用时上下文须已 current。
unsafe fn gl_function<T: Copy>(ctx: *mut c_void, name: &[u8]) -> Result<T, String> {
    let pointer = unsafe { get_proc_address(ctx, name.as_ptr().cast()) };
    if pointer.is_null() {
        return Err(format!(
            "OpenGL 函数 {} 不可用",
            String::from_utf8_lossy(&name[..name.len().saturating_sub(1)])
        ));
    }
    debug_assert_eq!(size_of::<T>(), size_of::<*mut c_void>());
    Ok(unsafe { std::mem::transmute_copy(&pointer) })
}

/// 在已经 current 的离屏上下文里解析帧缓冲与读回需要的函数。
unsafe fn load_gl_api(ctx: *mut c_void) -> Result<GlApi, String> {
    Ok(GlApi {
        gen_textures: unsafe { gl_function(ctx, b"glGenTextures\0") }?,
        bind_texture: unsafe { gl_function(ctx, b"glBindTexture\0") }?,
        tex_image_2d: unsafe { gl_function(ctx, b"glTexImage2D\0") }?,
        tex_parameter_i: unsafe { gl_function(ctx, b"glTexParameteri\0") }?,
        gen_framebuffers: unsafe { gl_function(ctx, b"glGenFramebuffers\0") }?,
        bind_framebuffer: unsafe { gl_function(ctx, b"glBindFramebuffer\0") }?,
        framebuffer_texture_2d: unsafe { gl_function(ctx, b"glFramebufferTexture2D\0") }?,
        check_framebuffer_status: unsafe { gl_function(ctx, b"glCheckFramebufferStatus\0") }?,
        read_pixels: unsafe { gl_function(ctx, b"glReadPixels\0") }?,
        delete_textures: unsafe { gl_function(ctx, b"glDeleteTextures\0") }?,
        delete_framebuffers: unsafe { gl_function(ctx, b"glDeleteFramebuffers\0") }?,
    })
}

struct Target {
    framebuffer: GlUint,
    texture: GlUint,
    width: u32,
    height: u32,
}

/// 一个不显示到 X11 窗口的 EGL OpenGL 上下文及其帧缓冲。
pub(crate) struct OffscreenGl {
    egl: EglApi,
    display: EglDisplay,
    surface: EglSurface,
    context: EglContext,
    gl: GlApi,
    proc_address_context: Box<ProcAddressContext>,
    target: Option<Target>,
}

/// 创建 1x1 pbuffer 上下文，并让它在当前线程上处于 current 状态。
fn create_context(egl: &EglApi) -> Result<(EglDisplay, EglSurface, EglContext), String> {
    let display = unsafe { (egl.get_display)(ptr::null_mut()) };
    if display.is_null() {
        return Err(format!("eglGetDisplay 失败（EGL error 0x{:x}）", unsafe { (egl.get_error)() }));
    }
    let mut major: EglInt = 0;
    let mut minor: EglInt = 0;
    if unsafe { (egl.initialize)(display, &mut major, &mut minor) } == 0 {
        return Err(format!("eglInitialize 失败（EGL error 0x{:x}）", unsafe { (egl.get_error)() }));
    }
    if unsafe { (egl.bind_api)(EGL_OPENGL_API) } == 0 {
        return Err(format!("eglBindAPI 失败（EGL error 0x{:x}）", unsafe { (egl.get_error)() }));
    }
    let config_attributes = [
        EGL_SURFACE_TYPE, EGL_PBUFFER_BIT,
        EGL_RENDERABLE_TYPE, EGL_OPENGL_BIT,
        EGL_RED_SIZE, 8,
        EGL_GREEN_SIZE, 8,
        EGL_BLUE_SIZE, 8,
        EGL_ALPHA_SIZE, 8,
        EGL_NONE,
    ];
    let mut config: EglConfig = ptr::null_mut();
    let mut count: EglInt = 0;
    if unsafe { (egl.choose_config)(display, config_attributes.as_ptr(), &mut config, 1, &mut count) } == 0
        || count == 0
    {
        return Err(format!("eglChooseConfig 没有 OpenGL pbuffer 配置（EGL error 0x{:x}）", unsafe { (egl.get_error)() }));
    }
    let pbuffer_attributes = [EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE];
    let surface = unsafe { (egl.create_pbuffer_surface)(display, config, pbuffer_attributes.as_ptr()) };
    if surface.is_null() {
        return Err(format!("eglCreatePbufferSurface 失败（EGL error 0x{:x}）", unsafe { (egl.get_error)() }));
    }
    let context_attributes = [
        EGL_CONTEXT_MAJOR_VERSION, 2,
        EGL_CONTEXT_MINOR_VERSION, 1,
        EGL_NONE,
    ];
    let context = unsafe { (egl.create_context)(display, config, ptr::null_mut(), context_attributes.as_ptr()) };
    if context.is_null() {
        unsafe { (egl.destroy_surface)(display, surface) };
        return Err(format!("eglCreateContext 失败（EGL error 0x{:x}）", unsafe { (egl.get_error)() }));
    }
    if unsafe { (egl.make_current)(display, surface, surface, context) } == 0 {
        unsafe {
            (egl.destroy_context)(display, context);
            (egl.destroy_surface)(display, surface);
        }
        return Err(format!("eglMakeCurrent 失败（EGL error 0x{:x}）", unsafe { (egl.get_error)() }));
    }
    Ok((display, surface, context))
}

impl OffscreenGl {
    /// 建立 EGL 上下文并解析 GL 函数；成功时上下文已释放为未 current，供渲染线程使用。
    pub(crate) fn new() -> Result<Self, String> {
        let egl = unsafe { EglApi::load() }?;
        let (display, surface, context) = match create_context(&egl) {
            Ok(value) => value,
            Err(error) => {
                unsafe { (egl.bind_api)(EGL_OPENGL_ES_API) };
                return Err(error);
            }
        };
        let proc_address_context = Box::new(ProcAddressContext {
            egl_get_proc_address: egl.get_proc_address,
            gl_library: unsafe { Library::new("libGL.so.1") }.ok(),
        });
        let ctx = (&*proc_address_context as *const ProcAddressContext) as *mut c_void;
        let gl = match unsafe { load_gl_api(ctx) } {
            Ok(gl) => gl,
            Err(error) => {
                unsafe {
                    (egl.make_current)(display, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
                    (egl.bind_api)(EGL_OPENGL_ES_API);
                    (egl.destroy_context)(display, context);
                    (egl.destroy_surface)(display, surface);
                }
                return Err(error);
            }
        };
        if unsafe { (egl.make_current)(display, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) } == 0 {
            return Err(format!("释放 eglMakeCurrent 失败（EGL error 0x{:x}）", unsafe { (egl.get_error)() }));
        }
        unsafe { (egl.bind_api)(EGL_OPENGL_ES_API) };
        Ok(Self {
            egl,
            display,
            surface,
            context,
            gl,
            proc_address_context,
            target: None,
        })
    }

    /// 传给 MPV_RENDER_PARAM_OPENGL_INIT_PARAMS 的回调上下文；地址在生命周期内稳定。
    pub(crate) fn proc_address_ctx(&self) -> *mut c_void {
        (&*self.proc_address_context as *const ProcAddressContext) as *mut c_void
    }

    /// 在当前线程把这个离屏上下文设为 current；本线程已绑定它时直接返回。
    pub(crate) fn make_current(&self) -> Result<(), String> {
        let key = self.context as usize;
        if CURRENT_CONTEXT.with(|current| current.get()) == key {
            return Ok(());
        }
        if unsafe { (self.egl.bind_api)(EGL_OPENGL_API) } == 0 {
            return Err(format!("eglBindAPI(OpenGL) 失败（EGL error 0x{:x}）", unsafe { (self.egl.get_error)() }));
        }
        if unsafe { (self.egl.make_current)(self.display, self.surface, self.surface, self.context) } == 0 {
            return Err(format!("eglMakeCurrent 失败（EGL error 0x{:x}）", unsafe { (self.egl.get_error)() }));
        }
        CURRENT_CONTEXT.with(|current| current.set(key));
        Ok(())
    }

    /// 若本线程绑定的是这个离屏上下文，则释放它并把 EGL 的当前 API 恢复为 OpenGL ES。
    pub(crate) fn release_current(&self) {
        let key = self.context as usize;
        if CURRENT_CONTEXT.with(|current| current.get()) != key {
            return;
        }
        CURRENT_CONTEXT.with(|current| current.set(0));
        unsafe {
            (self.egl.make_current)(self.display, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
            (self.egl.bind_api)(EGL_OPENGL_ES_API);
        }
    }

    /// 确保存在目标尺寸的 RGBA8 FBO，并返回 FBO 名；尺寸变化时重建附件。
    pub(crate) fn prepare_target(&mut self, width: u32, height: u32) -> Result<GlInt, String> {
        if width == 0 || height == 0 {
            return Err("OpenGL 渲染目标尺寸为 0".to_string());
        }
        if let Some(target) = &self.target {
            if target.width == width && target.height == height {
                return Ok(target.framebuffer as GlInt);
            }
        }
        if let Some(old) = self.target.take() {
            unsafe {
                (self.gl.delete_framebuffers)(1, &old.framebuffer);
                (self.gl.delete_textures)(1, &old.texture);
            }
        }
        let mut texture: GlUint = 0;
        unsafe { (self.gl.gen_textures)(1, &mut texture) };
        if texture == 0 {
            return Err("glGenTextures 返回 0".to_string());
        }
        unsafe {
            (self.gl.bind_texture)(GL_TEXTURE_2D, texture);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
            (self.gl.tex_image_2d)(
                GL_TEXTURE_2D,
                0,
                GL_RGBA8,
                width as GlSizeI,
                height as GlSizeI,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                ptr::null(),
            );
        }
        let mut framebuffer: GlUint = 0;
        unsafe { (self.gl.gen_framebuffers)(1, &mut framebuffer) };
        if framebuffer == 0 {
            unsafe {
                (self.gl.delete_textures)(1, &texture);
                (self.gl.bind_texture)(GL_TEXTURE_2D, 0);
            }
            return Err("glGenFramebuffers 返回 0".to_string());
        }
        unsafe {
            (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, framebuffer);
            (self.gl.framebuffer_texture_2d)(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, texture, 0);
        }
        let status = unsafe { (self.gl.check_framebuffer_status)(GL_FRAMEBUFFER) };
        unsafe {
            (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, 0);
            (self.gl.bind_texture)(GL_TEXTURE_2D, 0);
        }
        if status != GL_FRAMEBUFFER_COMPLETE {
            unsafe {
                (self.gl.delete_framebuffers)(1, &framebuffer);
                (self.gl.delete_textures)(1, &texture);
            }
            return Err(format!("OpenGL FBO 不完整（0x{status:x}）"));
        }
        self.target = Some(Target { framebuffer, texture, width, height });
        Ok(framebuffer as GlInt)
    }

    /// 从当前目标的 RGBA8 附件读回一行接一行、自下而上的像素。
    pub(crate) fn read_pixels(&self, width: u32, height: u32, pixels: &mut [u8]) -> Result<(), String> {
        let target = self.target.as_ref().ok_or_else(|| "OpenGL 渲染目标尚未创建".to_string())?;
        if target.width != width || target.height != height {
            return Err("OpenGL 渲染目标尺寸不匹配".to_string());
        }
        let needed = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        if pixels.len() < needed {
            return Err("像素缓冲区太小".to_string());
        }
        unsafe {
            (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, target.framebuffer);
            (self.gl.read_pixels)(
                0,
                0,
                width as GlSizeI,
                height as GlSizeI,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                pixels.as_mut_ptr().cast(),
            );
            (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, 0);
        }
        Ok(())
    }
}

impl Drop for OffscreenGl {
    fn drop(&mut self) {
        self.release_current();
        unsafe {
            (self.egl.destroy_context)(self.display, self.context);
            (self.egl.destroy_surface)(self.display, self.surface);
        }
    }
}
