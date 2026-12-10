//! Spike: a native window for ZamaREC. egui draws the interface, libmpv plays the footage into a texture.
//! Everything comes from the daemon's HTTP API; nothing in the daemon changes.
//!
//!   ZAMAREC_URL          the daemon (default http://127.0.0.1:3556)
//!   ZAMAREC_SPIKE_MUTE   any value: no sound
//!   ZAMAREC_SPIKE_TEST   a folder: open the newest session, seek, write frame.ppm and report.txt there, quit
use eframe::{egui, glow};
use glow::HasContext;
use libmpv2::{
    Mpv,
    render::{OpenGLInitParams, RenderContext, RenderParam, RenderParamApiType},
};
use serde::Deserialize;
use std::{
    ffi::{CStr, CString, c_void},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Instant,
};

type ProcFn = Arc<dyn Fn(&CStr) -> *const c_void + Send + Sync>;
fn proc_address(f: &ProcFn, name: &str) -> *mut c_void {
    f(&CString::new(name).unwrap()) as *mut c_void
}

/// The daemon writes null for what it does not know (a live session has no duration yet).
fn or_default<'de, D: serde::Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Session {
    id: String,
    #[serde(default, deserialize_with = "or_default")]
    game_name: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    profile: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    map: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    duration_seconds: f64,
    #[serde(default, deserialize_with = "or_default")]
    marker_count: u32,
    #[serde(default, deserialize_with = "or_default")]
    footage_gone: bool,
    #[serde(default, deserialize_with = "or_default")]
    audio_tracks: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Marker {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default, deserialize_with = "or_default")]
    label: Option<String>,
    t_video: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Detail {
    id: String,
    #[serde(default, deserialize_with = "or_default")]
    recorded_seconds: f64,
    #[serde(default, deserialize_with = "or_default")]
    markers: Vec<Marker>,
}

enum Loaded {
    Sessions(Result<Vec<Session>, String>),
    Detail(Result<Detail, String>),
}

fn color_of(kind: &str) -> egui::Color32 {
    let hex = match kind {
        "manual" => 0xf5c542,
        "save" | "export" => 0x4cc9f0,
        "kill" => 0xff5c5c,
        "headshot" => 0xff8c42,
        "death" => 0x8d99ae,
        "round_win" => 0x43d17a,
        "round_loss" => 0xc1121f,
        "mvp" => 0xc77dff,
        "map_start" | "map_end" => 0x6c757d,
        _ => 0x9aa4b2,
    };
    egui::Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

fn clock(t: f64) -> String {
    let t = t.max(0.0) as u64;
    format!("{}:{:02}", t / 60, t % 60)
}

struct Target {
    fbo: glow::Framebuffer,
    tex: glow::Texture,
    id: egui::TextureId,
    w: i32,
    h: i32,
}

struct App {
    base: String,
    tx: mpsc::Sender<Loaded>,
    rx: mpsc::Receiver<Loaded>,
    sessions: Vec<Session>,
    error: Option<String>,
    current: Option<Session>,
    detail: Option<Detail>,
    mpv: &'static Mpv,
    render: RenderContext<'static>,
    gl: Arc<glow::Context>,
    target: Option<Target>,
    dirty: Arc<AtomicBool>,
    stems: bool,
    volumes: Vec<f32>,
    started: Instant,
    test_dir: Option<String>,
    test_step: u8,
    frames_drawn: u64,
    frames_ui: u64,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        eprintln!("spike: creating");
        let gl = cc.gl.clone().expect("the glow renderer");
        let get: ProcFn = cc.get_proc_address.clone().expect("get_proc_address");
        let mute = std::env::var_os("ZAMAREC_SPIKE_MUTE").is_some();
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
        eprintln!("spike: mpv render context ready");
        let (tx, rx) = mpsc::channel();
        let app = App {
            base: std::env::var("ZAMAREC_URL").unwrap_or_else(|_| "http://127.0.0.1:3556".into()),
            tx,
            rx,
            sessions: Vec::new(),
            error: None,
            current: None,
            detail: None,
            mpv,
            render,
            gl,
            target: None,
            dirty,
            stems: false,
            volumes: Vec::new(),
            started: Instant::now(),
            test_dir: std::env::var("ZAMAREC_SPIKE_TEST").ok(),
            test_step: 0,
            frames_drawn: 0,
            frames_ui: 0,
        };
        app.fetch("/api/sessions", &cc.egui_ctx, |body| Loaded::Sessions(body.and_then(|b| serde_json::from_str(&b).map_err(|e| e.to_string()))));
        app
    }

    /// The request runs on its own thread: the interface never waits for the daemon.
    fn fetch(&self, path: &str, ctx: &egui::Context, wrap: fn(Result<String, String>) -> Loaded) {
        let (url, tx, ctx) = (format!("{}{}", self.base, path), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let body = ureq::get(&url).call().map_err(|e| e.to_string()).and_then(|mut r| r.body_mut().read_to_string().map_err(|e| e.to_string()));
            let _ = tx.send(wrap(body));
            ctx.request_repaint();
        });
    }

    fn open(&mut self, s: Session, ctx: &egui::Context) {
        let url = format!("{}/api/sessions/{}/playlist.m3u8", self.base, s.id);
        let _ = self.mpv.set_property("lavfi-complex", "");
        if let Err(e) = self.mpv.command("loadfile", &[&url, "replace"]) {
            self.error = Some(format!("mpv: {e}"));
        }
        let _ = self.mpv.set_property("pause", false);
        self.fetch(&format!("/api/sessions/{}", s.id), ctx, |body| Loaded::Detail(body.and_then(|b| serde_json::from_str(&b).map_err(|e| e.to_string()))));
        self.stems = false;
        self.volumes = vec![1.0; s.audio_tracks.len().saturating_sub(1)];
        self.detail = None;
        self.current = Some(s);
    }

    /// Track 1 is the recorder's own mix; the rest are the stems. With "stems" on, mpv mixes those itself.
    fn apply_mixer(&mut self) {
        let graph = if self.stems && !self.volumes.is_empty() {
            let n = self.volumes.len();
            let ins: String = (0..n).map(|i| format!("[aid{}]volume={:.2}[a{}];", i + 2, self.volumes[i], i)).collect();
            let outs: String = (0..n).map(|i| format!("[a{i}]")).collect();
            format!("{ins}{outs}amix=inputs={n}:normalize=0[ao]")
        } else {
            String::new()
        };
        if let Err(e) = self.mpv.set_property("lavfi-complex", graph.as_str()) {
            self.error = Some(format!("mixer: {e}"));
        }
    }

    fn seek(&self, t: f64, exact: bool) {
        let _ = self.mpv.command("seek", &[&format!("{t:.3}"), if exact { "absolute+exact" } else { "absolute+keyframes" }]);
    }

    /// mpv draws into a texture the size of the video area; egui then shows that texture like any image.
    fn draw_video(&mut self, w: i32, h: i32, frame: &mut eframe::Frame) -> egui::TextureId {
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
                if let Err(e) = self.render.render::<ProcFn>(t.fbo.0.get() as i32, w, h, false) {
                    self.error = Some(format!("render: {e}"));
                }
                self.frames_drawn += 1;
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            }
            t.id
        }
    }

    /// The scripted run: proves frames arrive, a seek lands, and the stems mix, without anyone watching.
    fn test_tick(&mut self, ctx: &egui::Context) {
        let Some(dir) = self.test_dir.clone() else { return };
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        let at = self.started.elapsed().as_secs_f64();
        if self.test_step == 0 && self.current.is_none() {
            if let Some(s) = self.sessions.iter().find(|s| !s.footage_gone).cloned() {
                self.open(s, ctx);
                self.test_step = 1;
            }
        } else if self.test_step == 1 && at > 4.0 {
            let asked = Instant::now();
            self.seek(60.0, true);
            self.test_step = 2;
            let _ = std::fs::write(format!("{dir}/seek-asked"), format!("{:?}", asked));
        } else if self.test_step == 2 && at > 6.0 {
            self.stems = true;
            self.apply_mixer();
            self.test_step = 3;
        } else if self.test_step == 3 && at > 10.0 {
            let get_s = |n: &str| self.mpv.get_property::<String>(n).unwrap_or_else(|e| format!("({e})"));
            let get_f = |n: &str| self.mpv.get_property::<f64>(n).map(|v| format!("{v:.3}")).unwrap_or_else(|e| format!("({e})"));
            let mut report = String::new();
            for n in ["hwdec-current", "video-codec", "current-vo", "current-ao", "lavfi-complex", "audio-codec-name"] {
                report += &format!("{n}: {}\n", get_s(n));
            }
            for n in ["time-pos", "duration", "width", "height", "container-fps", "estimated-vf-fps", "frame-drop-count", "decoder-frame-drop-count", "track-list/count", "avsync"] {
                report += &format!("{n}: {}\n", get_f(n));
            }
            report += &format!("frames drawn into the texture: {}\nsession: {}\nmarkers: {}\n", self.frames_drawn,
                self.current.as_ref().map(|s| s.id.as_str()).unwrap_or("-"), self.detail.as_ref().map(|d| d.markers.len()).unwrap_or(0));
            if let Some(e) = &self.error {
                report += &format!("error: {e}\n");
            }
            if let Some(t) = &self.target {
                let mut px = vec![0u8; (t.w * t.h * 4) as usize];
                unsafe {
                    self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo));
                    self.gl.read_pixels(0, 0, t.w, t.h, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px)));
                    self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                }
                let mut ppm = format!("P6\n{} {}\n255\n", t.w, t.h).into_bytes();
                ppm.extend(px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
                let _ = std::fs::write(format!("{dir}/frame.ppm"), ppm);
            }
            let _ = std::fs::write(format!("{dir}/report.txt"), report);
            self.test_step = 4;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Loaded::Sessions(Ok(list)) => { eprintln!("spike: {} sessions", list.len()); self.sessions = list }
                Loaded::Detail(Ok(d)) => {
                    eprintln!("spike: session details at {} ms", self.started.elapsed().as_millis());
                    if self.current.as_ref().is_some_and(|s| s.id == d.id) {
                        self.detail = Some(d);
                    }
                }
                Loaded::Sessions(Err(e)) | Loaded::Detail(Err(e)) => { eprintln!("spike: load failed: {e}"); self.error = Some(e) }
            }
        }
        if self.frames_ui == 0 { eprintln!("spike: first ui pass {} ms after the window was set up", self.started.elapsed().as_millis()); }
        self.frames_ui += 1;
        self.test_tick(&ctx);

        let pos = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
        let paused = self.mpv.get_property::<bool>("pause").unwrap_or(true);
        let duration = self.mpv.get_property::<f64>("duration").ok().filter(|d| *d > 0.0)
            .or(self.detail.as_ref().map(|d| d.recorded_seconds))
            .or(self.current.as_ref().map(|s| s.duration_seconds))
            .unwrap_or(0.0);
        if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
            let _ = self.mpv.set_property("pause", !paused);
        }

        let mut open = None;
        egui::Panel::left("sessions").default_size(300.0).show_inside(ui, |ui| {
            ui.heading("Sessions");
            if let Some(e) = &self.error {
                ui.colored_label(egui::Color32::from_rgb(0xff, 0x5c, 0x5c), e);
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                for s in &self.sessions {
                    let name = s.game_name.clone().or(s.profile.clone()).unwrap_or_else(|| "?".into());
                    let line = format!("{name}{}\n{}  ·  {}  ·  {} markers", s.map.as_ref().map(|m| format!("  {m}")).unwrap_or_default(),
                        s.id.get(..16).unwrap_or(&s.id), clock(s.duration_seconds), s.marker_count);
                    let selected = self.current.as_ref().is_some_and(|c| c.id == s.id);
                    let row = ui.add_enabled(!s.footage_gone, egui::Button::selectable(selected, line).min_size(egui::vec2(ui.available_width(), 0.0)));
                    if row.clicked() {
                        open = Some(s.clone());
                    }
                }
            });
        });
        if let Some(s) = open {
            self.open(s, &ctx);
        }

        egui::Panel::bottom("transport").show_inside(ui, |ui| {
            ui.add_space(6.0);
            let (rect, bar) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 56.0), egui::Sense::click_and_drag());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, 6.0, egui::Color32::from_gray(28));
            let x_of = |t: f64| rect.left() + (if duration > 0.0 { (t / duration).clamp(0.0, 1.0) } else { 0.0 }) as f32 * rect.width();
            if let Some(d) = &self.detail {
                for m in &d.markers {
                    let x = x_of(m.t_video);
                    p.line_segment([egui::pos2(x, rect.top() + 6.0), egui::pos2(x, rect.bottom() - 6.0)], egui::Stroke::new(2.0, color_of(&m.kind)));
                }
            }
            let x = x_of(pos);
            p.line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], egui::Stroke::new(2.0, egui::Color32::WHITE));
            if duration > 0.0 {
                if let Some(at) = bar.interact_pointer_pos() {
                    let t = ((at.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64 * duration;
                    // Keyframes while the pointer moves (cheap), the exact frame where it lets go.
                    self.seek(t, bar.clicked() || bar.drag_stopped());
                } else if bar.drag_stopped() {
                    self.seek(pos, true);
                }
                if let (Some(at), Some(d)) = (bar.hover_pos(), &self.detail) {
                    if let Some(m) = d.markers.iter().find(|m| (x_of(m.t_video) - at.x).abs() < 4.0) {
                        bar.clone().on_hover_text(format!("{}  {}{}", clock(m.t_video), m.kind, m.label.as_ref().map(|l| format!("  {l}")).unwrap_or_default()));
                    }
                }
            }
            ui.horizontal(|ui| {
                if ui.button(if paused { "Play" } else { "Pause" }).clicked() {
                    let _ = self.mpv.set_property("pause", !paused);
                }
                ui.monospace(format!("{} / {}", clock(pos), clock(duration)));
                let tracks = self.current.as_ref().map(|s| s.audio_tracks.clone()).unwrap_or_default();
                if tracks.len() > 1 {
                    ui.separator();
                    let mut changed = ui.checkbox(&mut self.stems, "Stems").changed();
                    if self.stems {
                        for (i, name) in tracks.iter().skip(1).enumerate() {
                            if let Some(v) = self.volumes.get_mut(i) {
                                changed |= ui.add(egui::Slider::new(v, 0.0..=1.5).text(name.as_str()).show_value(false)).drag_stopped();
                            }
                        }
                    }
                    if changed {
                        self.apply_mixer();
                    }
                }
            });
            ui.add_space(4.0);
        });

        egui::CentralPanel::default().show_inside(ui, |ui| {
            let rect = ui.available_rect_before_wrap();
            let ppp = ctx.pixels_per_point();
            let (w, h) = (((rect.width() * ppp) as i32).max(2), ((rect.height() * ppp) as i32).max(2));
            let tex = self.draw_video(w, h, frame);
            ui.painter().image(tex, rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
            if self.current.is_none() {
                ui.centered_and_justified(|ui| ui.label("Pick a session"));
            }
        });
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("ZamaREC native spike").with_inner_size([1400.0, 820.0]).with_app_id("zamarec-native-spike"),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native("zamarec-native-spike", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
