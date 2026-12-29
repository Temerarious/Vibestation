//! Isolated offscreen Win32 OpenGL (`WGL`) context + FBO for libretro
//! `RETRO_ENVIRONMENT_SET_HW_RENDER` cores (Dolphin GameCube/Wii, Flycast,
//! PPSSPP, etc.).
//!
//! Runs exclusively on the `vibestation5-core` thread so it never touches
//! the base title's DX12 device or swapchain.

#![cfg_attr(not(windows), allow(dead_code, unused_variables))]

#[cfg(not(windows))]
use std::ffi::{c_char, c_void};

#[cfg(windows)]
#[allow(clippy::upper_case_acronyms)]
mod imp {
    use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
    use std::ptr::{null, null_mut};
    use std::sync::Once;

    type HWND = *mut c_void;
    type HDC = *mut c_void;
    type HGLRC = *mut c_void;
    type HINSTANCE = *mut c_void;
    type HMODULE = *mut c_void;
    type ATOM = u16;
    type BOOL = i32;
    type DWORD = u32;
    type UINT = u32;
    type WORD = u16;
    type BYTE = u8;
    type LRESULT = isize;
    type WPARAM = usize;
    type LPARAM = isize;
    type WndProc = unsafe extern "system" fn(HWND, UINT, WPARAM, LPARAM) -> LRESULT;

    #[repr(C)]
    struct WndClassA {
        style: UINT,
        lpfn_wnd_proc: WndProc,
        cb_cls_extra: c_int,
        cb_wnd_extra: c_int,
        h_instance: HINSTANCE,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const c_char,
        lpsz_class_name: *const c_char,
    }

    #[repr(C)]
    struct PixelFormatDescriptor {
        n_size: WORD,
        n_version: WORD,
        dw_flags: DWORD,
        i_pixel_type: BYTE,
        c_color_bits: BYTE,
        c_red_bits: BYTE,
        c_red_shift: BYTE,
        c_green_bits: BYTE,
        c_green_shift: BYTE,
        c_blue_bits: BYTE,
        c_blue_shift: BYTE,
        c_alpha_bits: BYTE,
        c_alpha_shift: BYTE,
        c_accum_bits: BYTE,
        c_accum_red_bits: BYTE,
        c_accum_green_bits: BYTE,
        c_accum_blue_bits: BYTE,
        c_accum_alpha_bits: BYTE,
        c_depth_bits: BYTE,
        c_stencil_bits: BYTE,
        c_aux_buffers: BYTE,
        i_layer_type: BYTE,
        b_reserved: BYTE,
        dw_layer_mask: DWORD,
        dw_visible_mask: DWORD,
        dw_damage_mask: DWORD,
    }

    const CS_OWNDC: UINT = 0x0020;
    const WS_POPUP: DWORD = 0x8000_0000;
    const PFD_DOUBLEBUFFER: DWORD = 0x0000_0001;
    const PFD_DRAW_TO_WINDOW: DWORD = 0x0000_0004;
    const PFD_SUPPORT_OPENGL: DWORD = 0x0000_0020;
    const PFD_TYPE_RGBA: BYTE = 0;
    const PFD_MAIN_PLANE: BYTE = 0;

    const WGL_CONTEXT_MAJOR_VERSION_ARB: c_int = 0x2091;
    const WGL_CONTEXT_MINOR_VERSION_ARB: c_int = 0x2092;
    const WGL_CONTEXT_PROFILE_MASK_ARB: c_int = 0x9126;
    const WGL_CONTEXT_CORE_PROFILE_BIT_ARB: c_int = 0x0001;
    const WGL_CONTEXT_COMPATIBILITY_PROFILE_BIT_ARB: c_int = 0x0002;

    const GL_TEXTURE_2D: c_uint = 0x0DE1;
    const GL_RGBA: c_uint = 0x1908;
    const GL_RGBA8: c_int = 0x8058;
    const GL_UNSIGNED_BYTE: c_uint = 0x1401;
    const GL_TEXTURE_MIN_FILTER: c_uint = 0x2801;
    const GL_TEXTURE_MAG_FILTER: c_uint = 0x2800;
    const GL_LINEAR: c_int = 0x2601;
    const GL_PACK_ROW_LENGTH: c_uint = 0x0D02;
    const GL_PACK_SKIP_ROWS: c_uint = 0x0D03;
    const GL_PACK_SKIP_PIXELS: c_uint = 0x0D04;
    const GL_PACK_ALIGNMENT: c_uint = 0x0D05;
    const GL_PIXEL_PACK_BUFFER: c_uint = 0x88EB;
    const GL_PIXEL_PACK_BUFFER_BINDING: c_uint = 0x88ED;
    const GL_STREAM_READ: c_uint = 0x88E1;
    const GL_MAP_READ_BIT: c_uint = 0x0001;
    const GL_SYNC_GPU_COMMANDS_COMPLETE: c_uint = 0x9117;
    const GL_SYNC_FLUSH_COMMANDS_BIT: c_uint = 0x0000_0001;
    const GL_ALREADY_SIGNALED: c_uint = 0x911A;
    const GL_CONDITION_SATISFIED: c_uint = 0x911C;
    const GL_FRAMEBUFFER: c_uint = 0x8D40;
    const GL_READ_FRAMEBUFFER: c_uint = 0x8CA8;
    const GL_READ_FRAMEBUFFER_BINDING: c_uint = 0x8CAA;
    const GL_RENDERBUFFER: c_uint = 0x8D41;
    const GL_COLOR_ATTACHMENT0: c_uint = 0x8CE0;
    const GL_DEPTH_STENCIL_ATTACHMENT: c_uint = 0x821A;
    const GL_DEPTH24_STENCIL8: c_uint = 0x88F0;
    const GL_FRAMEBUFFER_COMPLETE: c_uint = 0x8CD5;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleA(name: *const c_char) -> HMODULE;
        fn LoadLibraryA(name: *const c_char) -> HMODULE;
        fn GetProcAddress(module: HMODULE, name: *const c_char) -> *const c_void;
    }

    #[link(name = "user32")]
    extern "system" {
        fn DefWindowProcA(hwnd: HWND, msg: UINT, w: WPARAM, l: LPARAM) -> LRESULT;
        fn RegisterClassA(wc: *const WndClassA) -> ATOM;
        fn CreateWindowExA(
            ex: DWORD,
            class: *const c_char,
            title: *const c_char,
            style: DWORD,
            x: c_int,
            y: c_int,
            w: c_int,
            h: c_int,
            parent: HWND,
            menu: *mut c_void,
            inst: HINSTANCE,
            param: *mut c_void,
        ) -> HWND;
        fn DestroyWindow(hwnd: HWND) -> BOOL;
        fn GetDC(hwnd: HWND) -> HDC;
        fn ReleaseDC(hwnd: HWND, hdc: HDC) -> c_int;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn ChoosePixelFormat(hdc: HDC, pfd: *const PixelFormatDescriptor) -> c_int;
        fn SetPixelFormat(hdc: HDC, fmt: c_int, pfd: *const PixelFormatDescriptor) -> BOOL;
    }

    #[link(name = "opengl32")]
    extern "system" {
        fn wglCreateContext(hdc: HDC) -> HGLRC;
        fn wglDeleteContext(hglrc: HGLRC) -> BOOL;
        fn wglMakeCurrent(hdc: HDC, hglrc: HGLRC) -> BOOL;
        fn wglGetProcAddress(name: *const c_char) -> *const c_void;
        fn glGenTextures(n: c_int, textures: *mut c_uint);
        fn glDeleteTextures(n: c_int, textures: *const c_uint);
        fn glBindTexture(target: c_uint, texture: c_uint);
        fn glTexImage2D(
            target: c_uint,
            level: c_int,
            internal: c_int,
            w: c_int,
            h: c_int,
            border: c_int,
            format: c_uint,
            ty: c_uint,
            pixels: *const c_void,
        );
        fn glTexParameteri(target: c_uint, pname: c_uint, param: c_int);
        fn glReadPixels(x: c_int, y: c_int, w: c_int, h: c_int, format: c_uint, ty: c_uint, pixels: *mut c_void);
        fn glPixelStorei(pname: c_uint, param: c_int);
        fn glGetIntegerv(pname: c_uint, data: *mut c_int);
        fn glFlush();
    }

    type WglCreateContextAttribsArb = unsafe extern "system" fn(HDC, HGLRC, *const c_int) -> HGLRC;
    type GlGenFramebuffers = unsafe extern "system" fn(c_int, *mut c_uint);
    type GlDeleteFramebuffers = unsafe extern "system" fn(c_int, *const c_uint);
    type GlBindFramebuffer = unsafe extern "system" fn(c_uint, c_uint);
    type GlFramebufferTexture2D = unsafe extern "system" fn(c_uint, c_uint, c_uint, c_uint, c_int);
    type GlGenRenderbuffers = unsafe extern "system" fn(c_int, *mut c_uint);
    type GlDeleteRenderbuffers = unsafe extern "system" fn(c_int, *const c_uint);
    type GlBindRenderbuffer = unsafe extern "system" fn(c_uint, c_uint);
    type GlRenderbufferStorage = unsafe extern "system" fn(c_uint, c_uint, c_int, c_int);
    type GlFramebufferRenderbuffer = unsafe extern "system" fn(c_uint, c_uint, c_uint, c_uint);
    type GlCheckFramebufferStatus = unsafe extern "system" fn(c_uint) -> c_uint;
    type GlGenBuffers = unsafe extern "system" fn(c_int, *mut c_uint);
    type GlDeleteBuffers = unsafe extern "system" fn(c_int, *const c_uint);
    type GlBindBuffer = unsafe extern "system" fn(c_uint, c_uint);
    type GlBufferData = unsafe extern "system" fn(c_uint, isize, *const c_void, c_uint);
    type GlMapBufferRange = unsafe extern "system" fn(c_uint, isize, isize, c_uint) -> *mut c_void;
    type GlUnmapBuffer = unsafe extern "system" fn(c_uint) -> BYTE;
    type GLsync = *mut c_void;
    type GlFenceSync = unsafe extern "system" fn(c_uint, c_uint) -> GLsync;
    type GlClientWaitSync = unsafe extern "system" fn(GLsync, c_uint, u64) -> c_uint;
    type GlDeleteSync = unsafe extern "system" fn(GLsync);

    struct FboProcs {
        gen_fb: GlGenFramebuffers,
        del_fb: GlDeleteFramebuffers,
        bind_fb: GlBindFramebuffer,
        fb_tex2d: GlFramebufferTexture2D,
        gen_rb: GlGenRenderbuffers,
        del_rb: GlDeleteRenderbuffers,
        bind_rb: GlBindRenderbuffer,
        rb_storage: GlRenderbufferStorage,
        fb_rb: GlFramebufferRenderbuffer,
        check_fb: GlCheckFramebufferStatus,
        gen_buf: GlGenBuffers,
        del_buf: GlDeleteBuffers,
        bind_buf: GlBindBuffer,
        buf_data: GlBufferData,
        map_buf_range: GlMapBufferRange,
        unmap_buf: GlUnmapBuffer,
        fence_sync: GlFenceSync,
        client_wait_sync: GlClientWaitSync,
        delete_sync: GlDeleteSync,
    }

    pub struct GlContext {
        hwnd: HWND,
        hdc: HDC,
        hglrc: HGLRC,
        gl_module: HMODULE,
        procs: FboProcs,
        fbo: c_uint,
        color_tex: c_uint,
        depth_rb: c_uint,
        pbos: [c_uint; 3],
        pbo_fences: [GLsync; 3],
        pbo_size: usize,
        pbo_write: usize,
        use_depth: bool,
        width: u32,
        height: u32,
    }

    // SAFETY: `GlContext` is created, used, and dropped strictly on the single
    // `vibestation5-core` thread (stored inside `STATE` only while that thread runs).
    unsafe impl Send for GlContext {}

    fn register_window_class() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            let hinst = GetModuleHandleA(null());
            let wc = WndClassA {
                style: CS_OWNDC,
                lpfn_wnd_proc: DefWindowProcA,
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: hinst,
                h_icon: null_mut(),
                h_cursor: null_mut(),
                hbr_background: null_mut(),
                lpsz_menu_name: null(),
                lpsz_class_name: c"VIbeStation5GL".as_ptr(),
            };
            let _ = RegisterClassA(&wc);
        });
    }

    unsafe fn resolve_raw(gl_module: HMODULE, name: *const c_char) -> *const c_void {
        if name.is_null() {
            return null();
        }
        let p = wglGetProcAddress(name);
        let addr = p as usize;
        if addr > 3 && addr != usize::MAX {
            return p;
        }
        if !gl_module.is_null() {
            GetProcAddress(gl_module, name)
        } else {
            null()
        }
    }

    unsafe fn resolve_named<T: Copy>(gl_module: HMODULE, name: &CStr) -> Result<T, String> {
        let p = resolve_raw(gl_module, name.as_ptr());
        if p.is_null() {
            return Err(format!("OpenGL driver missing {}", name.to_string_lossy()));
        }
        Ok(std::mem::transmute_copy(&p))
    }

    impl GlContext {
        pub fn new(core_profile: bool, major: u32, minor: u32, depth: bool, stencil: bool) -> Result<Self, String> {
            register_window_class();
            unsafe {
                let gl_module = {
                    let h = GetModuleHandleA(c"opengl32.dll".as_ptr());
                    if h.is_null() { LoadLibraryA(c"opengl32.dll".as_ptr()) } else { h }
                };
                let hinst = GetModuleHandleA(null());
                let hwnd = CreateWindowExA(
                    0,
                    c"VIbeStation5GL".as_ptr(),
                    c"VIbeStation5".as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    16,
                    16,
                    null_mut(),
                    null_mut(),
                    hinst,
                    null_mut(),
                );
                if hwnd.is_null() {
                    return Err("CreateWindowExA failed for OpenGL context".into());
                }
                let hdc = GetDC(hwnd);
                if hdc.is_null() {
                    DestroyWindow(hwnd);
                    return Err("GetDC failed for OpenGL context".into());
                }

                let pfd = PixelFormatDescriptor {
                    n_size: std::mem::size_of::<PixelFormatDescriptor>() as WORD,
                    n_version: 1,
                    dw_flags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
                    i_pixel_type: PFD_TYPE_RGBA,
                    c_color_bits: 32,
                    c_red_bits: 0,
                    c_red_shift: 0,
                    c_green_bits: 0,
                    c_green_shift: 0,
                    c_blue_bits: 0,
                    c_blue_shift: 0,
                    c_alpha_bits: 8,
                    c_alpha_shift: 0,
                    c_accum_bits: 0,
                    c_accum_red_bits: 0,
                    c_accum_green_bits: 0,
                    c_accum_blue_bits: 0,
                    c_accum_alpha_bits: 0,
                    c_depth_bits: 24,
                    c_stencil_bits: 8,
                    c_aux_buffers: 0,
                    i_layer_type: PFD_MAIN_PLANE,
                    b_reserved: 0,
                    dw_layer_mask: 0,
                    dw_visible_mask: 0,
                    dw_damage_mask: 0,
                };
                let fmt = ChoosePixelFormat(hdc, &pfd);
                if fmt == 0 || SetPixelFormat(hdc, fmt, &pfd) == 0 {
                    ReleaseDC(hwnd, hdc);
                    DestroyWindow(hwnd);
                    return Err("SetPixelFormat failed for OpenGL context".into());
                }

                let temp_rc = wglCreateContext(hdc);
                if temp_rc.is_null() || wglMakeCurrent(hdc, temp_rc) == 0 {
                    if !temp_rc.is_null() {
                        wglDeleteContext(temp_rc);
                    }
                    ReleaseDC(hwnd, hdc);
                    DestroyWindow(hwnd);
                    return Err("wglCreateContext failed".into());
                }

                // Upgrade to a modern OpenGL Core / Compatibility context if WGL_ARB_create_context is supported.
                let mut hglrc = temp_rc;
                let create_attribs_ptr = wglGetProcAddress(c"wglCreateContextAttribsARB".as_ptr());
                if (create_attribs_ptr as usize) > 3 {
                    let create_attribs: WglCreateContextAttribsArb = std::mem::transmute(create_attribs_ptr);
                    let req_maj = if major >= 3 { major as c_int } else { 3 };
                    let req_min = if major >= 3 { minor as c_int } else { 3 };
                    let profile = if core_profile {
                        WGL_CONTEXT_CORE_PROFILE_BIT_ARB
                    } else {
                        WGL_CONTEXT_COMPATIBILITY_PROFILE_BIT_ARB
                    };
                    let attempts = [
                        [WGL_CONTEXT_MAJOR_VERSION_ARB, 4, WGL_CONTEXT_MINOR_VERSION_ARB, 6, WGL_CONTEXT_PROFILE_MASK_ARB, profile, 0],
                        [WGL_CONTEXT_MAJOR_VERSION_ARB, 4, WGL_CONTEXT_MINOR_VERSION_ARB, 5, WGL_CONTEXT_PROFILE_MASK_ARB, profile, 0],
                        [WGL_CONTEXT_MAJOR_VERSION_ARB, 4, WGL_CONTEXT_MINOR_VERSION_ARB, 3, WGL_CONTEXT_PROFILE_MASK_ARB, profile, 0],
                        [WGL_CONTEXT_MAJOR_VERSION_ARB, req_maj, WGL_CONTEXT_MINOR_VERSION_ARB, req_min, WGL_CONTEXT_PROFILE_MASK_ARB, profile, 0],
                        [WGL_CONTEXT_MAJOR_VERSION_ARB, 3, WGL_CONTEXT_MINOR_VERSION_ARB, 3, WGL_CONTEXT_PROFILE_MASK_ARB, WGL_CONTEXT_COMPATIBILITY_PROFILE_BIT_ARB, 0],
                    ];
                    for attribs in &attempts {
                        let rc = create_attribs(hdc, null_mut(), attribs.as_ptr());
                        if !rc.is_null() {
                            if wglMakeCurrent(hdc, rc) != 0 {
                                wglDeleteContext(temp_rc);
                                hglrc = rc;
                                break;
                            }
                            wglDeleteContext(rc);
                        }
                    }
                }

                let procs = FboProcs {
                    gen_fb: resolve_named(gl_module, c"glGenFramebuffers")?,
                    del_fb: resolve_named(gl_module, c"glDeleteFramebuffers")?,
                    bind_fb: resolve_named(gl_module, c"glBindFramebuffer")?,
                    fb_tex2d: resolve_named(gl_module, c"glFramebufferTexture2D")?,
                    gen_rb: resolve_named(gl_module, c"glGenRenderbuffers")?,
                    del_rb: resolve_named(gl_module, c"glDeleteRenderbuffers")?,
                    bind_rb: resolve_named(gl_module, c"glBindRenderbuffer")?,
                    rb_storage: resolve_named(gl_module, c"glRenderbufferStorage")?,
                    fb_rb: resolve_named(gl_module, c"glFramebufferRenderbuffer")?,
                    check_fb: resolve_named(gl_module, c"glCheckFramebufferStatus")?,
                    gen_buf: resolve_named(gl_module, c"glGenBuffers")?,
                    del_buf: resolve_named(gl_module, c"glDeleteBuffers")?,
                    bind_buf: resolve_named(gl_module, c"glBindBuffer")?,
                    buf_data: resolve_named(gl_module, c"glBufferData")?,
                    map_buf_range: resolve_named(gl_module, c"glMapBufferRange")?,
                    unmap_buf: resolve_named(gl_module, c"glUnmapBuffer")?,
                    fence_sync: resolve_named(gl_module, c"glFenceSync")?,
                    client_wait_sync: resolve_named(gl_module, c"glClientWaitSync")?,
                    delete_sync: resolve_named(gl_module, c"glDeleteSync")?,
                };

                let mut ctx = Self {
                    hwnd,
                    hdc,
                    hglrc,
                    gl_module,
                    procs,
                    fbo: 0,
                    color_tex: 0,
                    depth_rb: 0,
                    pbos: [0; 3],
                    pbo_fences: [null_mut(); 3],
                    pbo_size: 0,
                    pbo_write: 0,
                    use_depth: depth || stencil,
                    width: 0,
                    height: 0,
                };
                ctx.ensure_size(640, 480)?;
                Ok(ctx)
            }
        }

        pub fn fbo_id(&self) -> usize {
            self.fbo as usize
        }

        pub fn proc_address(&self, name: *const c_char) -> *const c_void {
            unsafe { resolve_raw(self.gl_module, name) }
        }

        pub fn ensure_size(&mut self, w: u32, h: u32) -> Result<(), String> {
            let w = w.clamp(64, 2048);
            let h = h.clamp(64, 2048);
            if self.fbo != 0 && self.width >= w && self.height >= h {
                return Ok(());
            }
            let nw = w.max(self.width);
            let nh = h.max(self.height);
            unsafe {
                if self.fbo == 0 {
                    (self.procs.gen_fb)(1, &mut self.fbo);
                }
                if self.color_tex == 0 {
                    glGenTextures(1, &mut self.color_tex);
                }
                glBindTexture(GL_TEXTURE_2D, self.color_tex);
                glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, nw as c_int, nh as c_int, 0, GL_RGBA, GL_UNSIGNED_BYTE, null());
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
                glBindTexture(GL_TEXTURE_2D, 0);

                (self.procs.bind_fb)(GL_FRAMEBUFFER, self.fbo);
                (self.procs.fb_tex2d)(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, self.color_tex, 0);

                if self.use_depth {
                    if self.depth_rb == 0 {
                        (self.procs.gen_rb)(1, &mut self.depth_rb);
                    }
                    (self.procs.bind_rb)(GL_RENDERBUFFER, self.depth_rb);
                    (self.procs.rb_storage)(GL_RENDERBUFFER, GL_DEPTH24_STENCIL8, nw as c_int, nh as c_int);
                    (self.procs.fb_rb)(GL_FRAMEBUFFER, GL_DEPTH_STENCIL_ATTACHMENT, GL_RENDERBUFFER, self.depth_rb);
                    (self.procs.bind_rb)(GL_RENDERBUFFER, 0);
                }

                let status = (self.procs.check_fb)(GL_FRAMEBUFFER);
                if status != GL_FRAMEBUFFER_COMPLETE {
                    (self.procs.bind_fb)(GL_FRAMEBUFFER, 0);
                    return Err(format!("OpenGL FBO incomplete (status {status:#x})"));
                }
            }
            self.width = nw;
            self.height = nh;
            Ok(())
        }

        /// Non-blocking 3-PBO async readback with `GLsync` fences. Returns `true`
        /// when a completed frame was written into `out`, or `false` if the GPU
        /// DMA is still in flight (so Dolphin's CPU/audio thread never stalls on
        /// the base title's DX12 GPU load).
        pub fn read_rgba(&mut self, width: u32, height: u32, bottom_left_origin: bool, out: &mut Vec<u8>) -> bool {
            if width == 0 || height == 0 || self.fbo == 0 {
                return false;
            }
            let w = width.min(self.width);
            let h = height.min(self.height);
            let need = (w as usize) * (h as usize) * 4;
            let mut got_frame = false;
            unsafe {
                let mut prev_read_fb: c_int = 0;
                let mut prev_pbo: c_int = 0;
                let mut prev_pack_align: c_int = 4;
                let mut prev_pack_row: c_int = 0;
                let mut prev_pack_skip_rows: c_int = 0;
                let mut prev_pack_skip_px: c_int = 0;
                glGetIntegerv(GL_READ_FRAMEBUFFER_BINDING, &mut prev_read_fb);
                glGetIntegerv(GL_PIXEL_PACK_BUFFER_BINDING, &mut prev_pbo);
                glGetIntegerv(GL_PACK_ALIGNMENT, &mut prev_pack_align);
                glGetIntegerv(GL_PACK_ROW_LENGTH, &mut prev_pack_row);
                glGetIntegerv(GL_PACK_SKIP_ROWS, &mut prev_pack_skip_rows);
                glGetIntegerv(GL_PACK_SKIP_PIXELS, &mut prev_pack_skip_px);

                if self.pbos[0] == 0 {
                    (self.procs.gen_buf)(3, self.pbos.as_mut_ptr());
                }
                if self.pbo_size != need {
                    for i in 0..3 {
                        if !self.pbo_fences[i].is_null() {
                            (self.procs.delete_sync)(self.pbo_fences[i]);
                            self.pbo_fences[i] = null_mut();
                        }
                        (self.procs.bind_buf)(GL_PIXEL_PACK_BUFFER, self.pbos[i]);
                        (self.procs.buf_data)(GL_PIXEL_PACK_BUFFER, need as isize, null(), GL_STREAM_READ);
                    }
                    self.pbo_size = need;
                    self.pbo_write = 0;
                }

                // 1. Harvest the oldest completed PBO (zero-timeout poll: NEVER stalls!).
                let mut ready_slot: Option<usize> = None;
                for offset in 1..=3 {
                    let idx = (self.pbo_write + offset) % 3;
                    let fence = self.pbo_fences[idx];
                    if !fence.is_null() {
                        let st = (self.procs.client_wait_sync)(fence, GL_SYNC_FLUSH_COMMANDS_BIT, 0);
                        if st == GL_ALREADY_SIGNALED || st == GL_CONDITION_SATISFIED {
                            (self.procs.delete_sync)(fence);
                            self.pbo_fences[idx] = null_mut();
                            ready_slot = Some(idx);
                            break;
                        }
                    }
                }
                if let Some(idx) = ready_slot {
                    out.resize(need, 0);
                    (self.procs.bind_buf)(GL_PIXEL_PACK_BUFFER, self.pbos[idx]);
                    let mapped = (self.procs.map_buf_range)(GL_PIXEL_PACK_BUFFER, 0, need as isize, GL_MAP_READ_BIT) as *const u8;
                    if !mapped.is_null() {
                        let src = std::slice::from_raw_parts(mapped, need);
                        let stride = (w as usize) * 4;
                        if bottom_left_origin && h > 1 {
                            for y in 0..(h as usize) {
                                let s_off = (h as usize - 1 - y) * stride;
                                let d_off = y * stride;
                                out[d_off..d_off + stride].copy_from_slice(&src[s_off..s_off + stride]);
                            }
                        } else {
                            out.copy_from_slice(src);
                        }
                        let _ = (self.procs.unmap_buf)(GL_PIXEL_PACK_BUFFER);
                        got_frame = true;
                    }
                }

                // 2. Kick off async DMA readback into a free PBO slot if one is available.
                let write_idx = self.pbo_write;
                if self.pbo_fences[write_idx].is_null() {
                    glPixelStorei(GL_PACK_ALIGNMENT, 1);
                    glPixelStorei(GL_PACK_ROW_LENGTH, 0);
                    glPixelStorei(GL_PACK_SKIP_ROWS, 0);
                    glPixelStorei(GL_PACK_SKIP_PIXELS, 0);

                    (self.procs.bind_fb)(GL_READ_FRAMEBUFFER, self.fbo);
                    (self.procs.bind_buf)(GL_PIXEL_PACK_BUFFER, self.pbos[write_idx]);
                    glReadPixels(0, 0, w as c_int, h as c_int, GL_RGBA, GL_UNSIGNED_BYTE, null_mut());
                    self.pbo_fences[write_idx] = (self.procs.fence_sync)(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
                    glFlush();
                    self.pbo_write = (write_idx + 1) % 3;
                }

                glPixelStorei(GL_PACK_ALIGNMENT, prev_pack_align);
                glPixelStorei(GL_PACK_ROW_LENGTH, prev_pack_row);
                glPixelStorei(GL_PACK_SKIP_ROWS, prev_pack_skip_rows);
                glPixelStorei(GL_PACK_SKIP_PIXELS, prev_pack_skip_px);
                (self.procs.bind_buf)(GL_PIXEL_PACK_BUFFER, prev_pbo as c_uint);
                (self.procs.bind_fb)(GL_READ_FRAMEBUFFER, prev_read_fb as c_uint);
            }

            if got_frame {
                // Ensure opaque alpha (some GL cores clear alpha to 0).
                for px in out.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            }
            got_frame
        }
    }

    impl Drop for GlContext {
        fn drop(&mut self) {
            unsafe {
                let _ = wglMakeCurrent(self.hdc, self.hglrc);
                for fence in &mut self.pbo_fences {
                    if !fence.is_null() {
                        (self.procs.delete_sync)(*fence);
                        *fence = null_mut();
                    }
                }
                if self.pbos[0] != 0 {
                    (self.procs.del_buf)(3, self.pbos.as_ptr());
                }
                if self.depth_rb != 0 {
                    (self.procs.del_rb)(1, &self.depth_rb);
                }
                if self.color_tex != 0 {
                    glDeleteTextures(1, &self.color_tex);
                }
                if self.fbo != 0 {
                    (self.procs.del_fb)(1, &self.fbo);
                }
                let _ = wglMakeCurrent(null_mut(), null_mut());
                let _ = wglDeleteContext(self.hglrc);
                let _ = ReleaseDC(self.hwnd, self.hdc);
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }

    #[allow(dead_code)]
    fn _check_cstr() {
        let _ = CString::new("glClear");
    }
}

#[cfg(windows)]
pub use imp::GlContext;

#[cfg(not(windows))]
pub struct GlContext;

#[cfg(not(windows))]
impl GlContext {
    pub fn new(_core_profile: bool, _major: u32, _minor: u32, _depth: bool, _stencil: bool) -> Result<Self, String> {
        Err("OpenGL HW_RENDER is only supported on Windows".into())
    }
    pub fn fbo_id(&self) -> usize { 0 }
    pub fn proc_address(&self, _name: *const c_char) -> *const c_void { std::ptr::null() }
    pub fn ensure_size(&mut self, _w: u32, _h: u32) -> Result<(), String> { Ok(()) }
    pub fn read_rgba(&mut self, _w: u32, _h: u32, _bottom_left: bool, _out: &mut Vec<u8>) -> bool { false }
}
