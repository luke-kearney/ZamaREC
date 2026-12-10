//! libmpv, drawing into a texture that egui shows like any image. mpv does the decoding (on the GPU),
//! the seeking, the audio and its sync.
use eframe::{egui, glow};
use glow::HasContext;
use libmpv2::{
    Mpv,
    render::{OpenGLInitParams, RenderContext, RenderParam, RenderParamApiType},
};
use std::{
    ffi::{CStr, CString, c_void},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

type ProcFn = Arc<dyn Fn(&CStr) -> *const c_void + Send + Sync>;
fn proc_address(f: &ProcFn, name: &str) -> *mut c_void {
    f(&CString::new(name).unwrap()) as *mut c_void
}

struct Target {
    fbo: glow::Framebuffer,
    tex: glow::Texture,
    id: egui::TextureId,
    w: i32,
    h: i32,
}

pub struct Player {
    pub mpv: &'static Mpv,
    render: RenderContext<'static>,
    gl: Arc<glow::Context>,
    target: Option<Target>,
    dirty: Arc<AtomicBool>,
    pub frames_drawn: u64,
}

impl Player {
    pub fn new(cc: &eframe::CreationContext<'_>, mute: bool) -> Self {
        let gl = cc.gl.clone().expect("the glow renderer");
        let get: ProcFn = cc.get_proc_address.clone().expect("get_proc_address");
        // The render context borrows the player for as long as it lives, which is the whole run.
        let mpv: &'static Mpv = Box::leak(Box::new(
            Mpv::with_initializer(|init| {
                init.set_property("vo", "libmpv")?;
                init.set_property("hwdec", "auto")?;
                init.set_property("keep-open", "yes")?;
                init.set_property("hr-seek", "yes")?;
                init.set_property("osc", "no")?;
                if mute {
                    init.set_property("ao", "null")?;
                }
                Ok(())
            })
            .expect("mpv"),
        ));
        let _ = mpv.set_property("background-color", "#000000");
        let mut render = mpv
            .create_render_context(vec![
                RenderParam::ApiType(RenderParamApiType::OpenGl),
                RenderParam::InitParams(OpenGLInitParams { get_proc_address: proc_address, ctx: get }),
            ])
            .expect("mpv render context");
        let dirty = Arc::new(AtomicBool::new(false));
        {
            let (dirty, ctx) = (dirty.clone(), cc.egui_ctx.clone());
            render.set_update_callback(move || {
                dirty.store(true, Ordering::Release);
                ctx.request_repaint();
            });
        }
        Player { mpv, render, gl, target: None, dirty, frames_drawn: 0 }
    }

    pub fn load(&self, url: &str) -> Result<(), String> {
        let _ = self.mpv.set_property("lavfi-complex", "");
        self.mpv.command("loadfile", &[url, "replace"]).map_err(|e| format!("mpv: {e}"))?;
        let _ = self.mpv.set_property("pause", false);
        Ok(())
    }

    pub fn seek(&self, t: f64, exact: bool) {
        let _ = self.mpv.command("seek", &[&format!("{t:.3}"), if exact { "absolute+exact" } else { "absolute+keyframes" }]);
    }

    pub fn num(&self, name: &str) -> Option<f64> {
        self.mpv.get_property::<f64>(name).ok()
    }

    pub fn flag(&self, name: &str) -> Option<bool> {
        self.mpv.get_property::<bool>(name).ok()
    }

    pub fn text(&self, name: &str) -> String {
        self.mpv.get_property::<String>(name).unwrap_or_else(|e| format!("({e})"))
    }

    /// Track 1 is the recorder's own mix, the rest are the stems. `volumes` (one per stem) makes mpv mix
    /// those itself; `None` goes back to the mix.
    pub fn set_stems(&self, volumes: Option<&[f32]>) -> Result<(), String> {
        let graph = match volumes {
            Some(v) if !v.is_empty() => {
                let ins: String = v.iter().enumerate().map(|(i, vol)| format!("[aid{}]volume={vol:.2}[a{i}];", i + 2)).collect();
                let outs: String = (0..v.len()).map(|i| format!("[a{i}]")).collect();
                format!("{ins}{outs}amix=inputs={}:normalize=0[ao]", v.len())
            }
            _ => String::new(),
        };
        self.mpv.set_property("lavfi-complex", graph.as_str()).map_err(|e| format!("mixer: {e}"))
    }

    /// Draws the current frame at w x h pixels (when there is a new one) and returns the texture.
    pub fn draw(&mut self, w: i32, h: i32, frame: &mut eframe::Frame) -> egui::TextureId {
        let gl = &self.gl;
        let resized = self.target.as_ref().is_none_or(|t| t.w != w || t.h != h);
        unsafe {
            if self.target.is_none() {
                let tex = gl.create_texture().unwrap();
                let fbo = gl.create_framebuffer().unwrap();
                let id = frame.register_native_glow_texture(tex);
                self.target = Some(Target { fbo, tex, id, w: 0, h: 0 });
            }
            let t = self.target.as_mut().unwrap();
            if resized {
                gl.bind_texture(glow::TEXTURE_2D, Some(t.tex));
                gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, w, h, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(None));
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo));
                gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(t.tex), 0);
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                (t.w, t.h) = (w, h);
            }
            if self.dirty.swap(false, Ordering::AcqRel) || resized {
                let _ = self.render.render::<ProcFn>(t.fbo.0.get() as i32, w, h, false);
                self.frames_drawn += 1;
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            }
            t.id
        }
    }
}
