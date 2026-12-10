//! ZamaREC's native window: the sessions and clips library with a player, without a browser.
//! The web UI stays the main interface; this reads the same HTTP API and changes nothing in the daemon.
//!
//!   ZAMAREC_URL           the daemon (default http://127.0.0.1:3556)
//!   ZAMAREC_NATIVE_MUTE   any value: no sound
//!   ZAMAREC_NATIVE_TEST   a folder: plays a clip and a session by script, writes clips.png, session.png
//!                         and report.txt there, then quits
mod api;
mod player;
mod theme;

use api::{Clip, Marker, Session, SessionDetail, Status};
use eframe::egui::{self, Align2, Color32, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use player::Player;
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc,
    time::{Duration, Instant},
};

enum Msg {
    Sessions(Result<Vec<Session>, String>),
    Clips(Result<Vec<Clip>, String>),
    Detail(Result<SessionDetail, String>),
    Status(Result<Status, String>),
    Thumb(String, Option<egui::ColorImage>),
    Starred(String, Result<bool, String>),
    Shot(String, std::sync::Arc<egui::ColorImage>),
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Sessions,
    Clips,
}

/// What the player has open.
#[derive(Clone)]
enum Item {
    Session(Session),
    Clip(Clip),
}

impl Item {
    fn key(&self) -> String {
        match self {
            Item::Session(s) => s.id.clone(),
            Item::Clip(c) => c.key(),
        }
    }
    fn tracks(&self) -> &[String] {
        match self {
            Item::Session(s) => &s.audio_tracks,
            Item::Clip(c) => &c.audio_tracks,
        }
    }
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// "2026-12-10T01:04:52.58+02:00" -> "10 Dec 01:04". The daemon already writes local time.
fn when(iso: Option<&str>) -> String {
    let Some(s) = iso.filter(|s| s.len() >= 16 && s.is_char_boundary(16)) else { return String::new() };
    let month = s[5..7].parse::<usize>().ok().and_then(|m| MONTHS.get(m.wrapping_sub(1))).copied().unwrap_or("?");
    format!("{} {} {}", s[8..10].trim_start_matches('0'), month, &s[11..16])
}

fn clock(t: f64) -> String {
    let t = t.max(0.0) as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 1024.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{mb:.0} MB") }
}

struct App {
    base: String,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    thumbs_tx: mpsc::Sender<(String, String)>,
    player: Player,
    logo: egui::TextureHandle,

    sessions: Vec<Session>,
    clips: Vec<Clip>,
    status: Status,
    status_asked: Instant,
    error: Option<String>,

    tab: Tab,
    search: String,
    game: Option<String>,
    starred_only: bool,
    playable_only: bool,
    thumbs: HashMap<String, Option<egui::TextureHandle>>,
    thumbs_asked: HashSet<String>,

    current: Option<Item>,
    markers: Vec<Marker>,
    stems: bool,
    volumes: Vec<f32>,
    volume: f32,

    started: Instant,
    test_dir: Option<String>,
    test_step: u8,
    ctx_cache: Option<egui::Context>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        let player = Player::new(cc, std::env::var_os("ZAMAREC_NATIVE_MUTE").is_some());
        let (tx, rx) = mpsc::channel();
        let (thumbs_tx, thumbs_rx) = mpsc::channel::<(String, String)>();
        {
            // One at a time: each thumbnail is an ffmpeg run in the daemon.
            let (tx, ctx) = (tx.clone(), cc.egui_ctx.clone());
            std::thread::spawn(move || {
                for (key, url) in thumbs_rx {
                    let image = api::get_bytes(&url).ok().and_then(|b| image::load_from_memory(&b).ok()).map(|img| {
                        let small = img.thumbnail(256, 144).to_rgba8();
                        egui::ColorImage::from_rgba_unmultiplied([small.width() as usize, small.height() as usize], &small)
                    });
                    if tx.send(Msg::Thumb(key, image)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }
        let icon = image::load_from_memory(include_bytes!("../../packaging/brand/icons/png/zamarec-icon-128.png")).expect("icon").to_rgba8();
        let logo = cc.egui_ctx.load_texture(
            "logo",
            egui::ColorImage::from_rgba_unmultiplied([icon.width() as usize, icon.height() as usize], &icon),
            egui::TextureOptions::LINEAR,
        );
        let app = App {
            base: std::env::var("ZAMAREC_URL").unwrap_or_else(|_| "http://127.0.0.1:3556".into()),
            tx,
            rx,
            thumbs_tx,
            player,
            logo,
            sessions: Vec::new(),
            clips: Vec::new(),
            status: Status::default(),
            status_asked: Instant::now(),
            error: None,
            tab: Tab::Sessions,
            search: String::new(),
            game: None,
            starred_only: false,
            playable_only: false,
            thumbs: HashMap::new(),
            thumbs_asked: HashSet::new(),
            current: None,
            markers: Vec::new(),
            stems: false,
            volumes: Vec::new(),
            volume: 100.0,
            started: Instant::now(),
            test_dir: std::env::var("ZAMAREC_NATIVE_TEST").ok(),
            test_step: 0,
            ctx_cache: Some(cc.egui_ctx.clone()),
        };
        app.fetch("/api/sessions", &cc.egui_ctx, |b| Msg::Sessions(api::parse(b)));
        app.fetch("/api/clips", &cc.egui_ctx, |b| Msg::Clips(api::parse(b)));
        app.fetch("/api/status", &cc.egui_ctx, |b| Msg::Status(api::parse(b)));
        app
    }

    /// Every request runs on its own thread: the interface never waits for the daemon.
    fn fetch(&self, path: &str, ctx: &egui::Context, wrap: fn(Result<String, String>) -> Msg) {
        let (url, tx, ctx) = (format!("{}{}", self.base, path), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(wrap(api::get_text(&url)));
            ctx.request_repaint();
        });
    }

    fn open(&mut self, item: Item, ctx: &egui::Context) {
        let url = match &item {
            Item::Session(s) => format!("{}/api/sessions/{}/playlist.m3u8", self.base, api::escape(&s.id)),
            Item::Clip(c) => format!("{}{}", self.base, c.path()),
        };
        self.error = self.player.load(&url).err();
        self.markers = match &item {
            Item::Session(s) => {
                self.fetch(&format!("/api/sessions/{}", api::escape(&s.id)), ctx, |b| Msg::Detail(api::parse(b)));
                Vec::new()
            }
            Item::Clip(c) => c.markers.clone(),
        };
        self.stems = false;
        self.volumes = vec![1.0; item.tracks().len().saturating_sub(1)];
        self.current = Some(item);
    }

    fn toggle_star(&mut self, clip: &Clip, ctx: &egui::Context) {
        let (url, key, tx, ctx) = (format!("{}{}/star", self.base, clip.path()), clip.key(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Starred(key, api::parse::<api::Starred>(api::post(&url)).map(|s| s.starred)));
            ctx.request_repaint();
        });
    }

    fn receive(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Sessions(Ok(v)) => self.sessions = v,
                Msg::Clips(Ok(v)) => self.clips = v,
                Msg::Status(Ok(s)) => self.status = s,
                Msg::Detail(Ok(d)) => {
                    if matches!(&self.current, Some(Item::Session(s)) if s.id == d.id) {
                        self.markers = d.markers;
                        if let Some(Item::Session(s)) = &mut self.current {
                            if d.recorded_seconds > 0.0 {
                                s.duration_seconds = d.recorded_seconds;
                            }
                        }
                    }
                }
                Msg::Thumb(key, image) => {
                    let tex = image.map(|img| self.logo_ctx().load_texture(format!("thumb:{key}"), img, egui::TextureOptions::LINEAR));
                    self.thumbs.insert(key, tex);
                }
                Msg::Starred(key, Ok(on)) => {
                    if let Some(c) = self.clips.iter_mut().find(|c| c.key() == key) {
                        c.starred = on;
                    }
                }
                Msg::Shot(path, image) => {
                    let _ = image::save_buffer(&path, image.as_raw(), image.width() as u32, image.height() as u32, image::ColorType::Rgba8);
                }
                Msg::Sessions(Err(e)) | Msg::Clips(Err(e)) | Msg::Detail(Err(e)) | Msg::Starred(_, Err(e)) => self.error = Some(e),
                // The daemon being away shows in the header; no need for an error line as well.
                Msg::Status(Err(_)) => self.status = Status { state: "offline".into(), ..Default::default() },
            }
        }
    }

    fn logo_ctx(&self) -> egui::Context {
        self.ctx_cache.clone().expect("set on the first pass")
    }

    // ------------------------------------------------------------ header

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.add_space(6.0);
            ui.add(egui::Image::new(&self.logo).fit_to_exact_size(vec2(28.0, 28.0)).corner_radius(6));
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.label(egui::RichText::new("Zama").font(theme::slab(22.0)).color(theme::TEXT));
            ui.label(egui::RichText::new("REC").font(theme::slab(22.0)).color(theme::BRAND));
            ui.add_space(22.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            for (tab, name, count) in [(Tab::Sessions, "Sessions", self.sessions.len()), (Tab::Clips, "Clips", self.clips.len())] {
                let on = self.tab == tab;
                let text = egui::RichText::new(format!("{name}  {count}")).font(theme::strong(13.5)).color(if on { theme::TEXT } else { theme::MUTED });
                let button = egui::Button::new(text).fill(if on { theme::PANEL2 } else { Color32::TRANSPARENT }).stroke(Stroke::new(1.0, if on { theme::LINE2 } else { Color32::TRANSPARENT }));
                if ui.add(button).clicked() && !on {
                    self.tab = tab;
                    self.game = None;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(10.0);
                let (dot, text) = match self.status.state.as_str() {
                    "recording" => (theme::BRAND, format!("Recording {}  {}", self.status.profile.as_deref().unwrap_or(""), clock(self.status.elapsed_seconds.unwrap_or(0.0)))),
                    "paused" => (theme::ACCENT, "Paused".to_owned()),
                    "idle" => (theme::OK, "Idle".to_owned()),
                    "offline" => (theme::DIM, "Daemon not running".to_owned()),
                    "" => (theme::DIM, "…".to_owned()),
                    other => (theme::ACCENT, other.to_owned()),
                };
                ui.label(egui::RichText::new(text).font(theme::mono(12.0)).color(theme::MUTED));
                let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, dot);
            });
        });
    }

    // ------------------------------------------------------------ library

    fn library(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.add_space(8.0);
        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(if self.tab == Tab::Clips { "Search clips" } else { "Search sessions" }).desired_width(f32::INFINITY));
        let mut games: Vec<String> = match self.tab {
            Tab::Sessions => self.sessions.iter().map(|s| s.name().to_owned()).collect(),
            Tab::Clips => self.clips.iter().map(|c| c.profile.clone()).collect(),
        };
        games.sort_by_key(|g| g.to_lowercase());
        games.dedup();
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("game").width(ui.available_width() - if self.tab == Tab::Clips { 96.0 } else { 104.0 })
                .selected_text(self.game.clone().unwrap_or_else(|| "All games".into()))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.game, None, "All games");
                    for g in games {
                        ui.selectable_value(&mut self.game, Some(g.clone()), g);
                    }
                });
            if self.tab == Tab::Clips {
                ui.toggle_value(&mut self.starred_only, "★ Starred").on_hover_text("Only starred clips");
            } else {
                ui.toggle_value(&mut self.playable_only, "▶ Playable").on_hover_text("Only sessions whose footage is still there");
            }
        });
        ui.add_space(2.0);
        if let Some(e) = &self.error {
            ui.label(egui::RichText::new(e).color(theme::DANGER).small());
        }

        let needle = self.search.trim().to_lowercase();
        let current = self.current.as_ref().map(Item::key);
        let mut open = None;
        let mut star = None;
        match self.tab {
            Tab::Sessions => {
                let rows: Vec<&Session> = self.sessions.iter().filter(|s| {
                    self.game.as_deref().is_none_or(|g| s.name() == g) && (!self.playable_only || !s.footage_gone)
                        && (needle.is_empty() || s.name().to_lowercase().contains(&needle) || s.map.as_deref().is_some_and(|m| m.to_lowercase().contains(&needle)) || s.id.contains(&needle))
                }).collect();
                if rows.is_empty() {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| ui.label(egui::RichText::new("No sessions").color(theme::DIM)));
                }
                egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 56.0, rows.len(), |ui, range| {
                    for s in &rows[range] {
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), if s.footage_gone { Sense::hover() } else { Sense::click() });
                        let p = ui.painter().with_clip_rect(rect);
                        let selected = current.as_deref() == Some(s.id.as_str());
                        card(&p, rect, selected, resp.hovered() && !s.footage_gone);
                        let ink = if s.footage_gone { theme::DIM } else { theme::TEXT };
                        let x = rect.left() + 12.0;
                        let end = p.text(pos2(x, rect.top() + 10.0), Align2::LEFT_TOP, s.name(), theme::strong(14.0), ink);
                        if let Some(map) = &s.map {
                            p.text(pos2(end.right() + 8.0, rect.top() + 12.0), Align2::LEFT_TOP, map, theme::body(12.5), theme::MUTED);
                        }
                        let mut meta = format!("{}  ·  {}", when(s.started_at.as_deref()), clock(s.duration_seconds));
                        if s.marker_count > 0 {
                            meta += &format!("  ·  {}", plural(s.marker_count as usize, "marker"));
                        }
                        if s.clip_count > 0 {
                            meta += &format!("  ·  {}", plural(s.clip_count as usize, "clip"));
                        }
                        p.text(pos2(x, rect.top() + 33.0), Align2::LEFT_TOP, meta, theme::mono(11.5), if s.footage_gone { theme::DIM } else { theme::MUTED });
                        let mut right = rect.right() - 10.0;
                        for (on, text, color) in [(s.live, "LIVE", theme::BRAND), (s.ram && !s.footage_gone, "RAM", theme::CYAN), (s.footage_gone, "FOOTAGE GONE", theme::DIM)] {
                            if on {
                                right = badge(&p, pos2(right, rect.top() + 11.0), text, color) - 6.0;
                            }
                        }
                        if resp.clicked() {
                            open = Some(Item::Session((*s).clone()));
                        }
                    }
                });
            }
            Tab::Clips => {
                let rows: Vec<&Clip> = self.clips.iter().filter(|c| {
                    self.game.as_deref().is_none_or(|g| c.profile == g) && (!self.starred_only || c.starred)
                        && (needle.is_empty() || c.profile.to_lowercase().contains(&needle) || c.label.as_deref().is_some_and(|l| l.to_lowercase().contains(&needle)) || c.file.contains(&needle))
                }).collect();
                if rows.is_empty() {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| ui.label(egui::RichText::new("No clips").color(theme::DIM)));
                }
                // Thumbnails are made by the daemon on the CPU: only while nothing is being recorded.
                let may_ask = self.status.state == "idle";
                egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 70.0, rows.len(), |ui, range| {
                    for c in &rows[range] {
                        let key = c.key();
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 70.0), Sense::click());
                        let p = ui.painter().with_clip_rect(rect);
                        card(&p, rect, current.as_deref() == Some(key.as_str()), resp.hovered());

                        let thumb = Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(96.0, 54.0));
                        p.rect_filled(thumb, 6.0, theme::BG);
                        match self.thumbs.get(&key) {
                            Some(Some(tex)) => egui::Image::new(tex).corner_radius(6).paint_at(ui, thumb),
                            Some(None) => {}
                            None if may_ask && self.thumbs_asked.insert(key.clone()) => {
                                let at = c.markers.first().map(|m| m.t).unwrap_or(c.duration_seconds / 2.0).max(0.0).floor();
                                let _ = self.thumbs_tx.send((key.clone(), format!("{}{}/thumb?t={at}", self.base, c.path())));
                            }
                            None => {}
                        }
                        let length = clock(c.duration_seconds);
                        let tag = Rect::from_min_max(pos2(thumb.right() - 8.0 - length.len() as f32 * 6.6, thumb.bottom() - 18.0), thumb.max - vec2(3.0, 3.0));
                        p.rect_filled(tag, 4.0, Color32::from_black_alpha(190));
                        p.text(tag.center(), Align2::CENTER_CENTER, length, theme::mono(10.5), theme::TEXT);

                        let x = thumb.right() + 12.0;
                        let title = c.label.as_deref().filter(|l| !l.is_empty()).unwrap_or(&c.profile);
                        p.with_clip_rect(rect.with_max_x(rect.right() - 34.0)).text(pos2(x, rect.top() + 9.0), Align2::LEFT_TOP, title, theme::strong(13.5), theme::TEXT);
                        if c.label.as_deref().is_some_and(|l| !l.is_empty()) {
                            p.text(pos2(x, rect.top() + 28.0), Align2::LEFT_TOP, &c.profile, theme::body(12.0), theme::MUTED);
                        }
                        let mut meta = format!("{}  ·  {}", when(c.recorded_at.as_deref()), size(c.bytes));
                        if !c.markers.is_empty() {
                            meta += &format!("  ·  {}", plural(c.markers.len(), "marker"));
                        }
                        p.text(pos2(x, rect.bottom() - 23.0), Align2::LEFT_TOP, meta, theme::mono(11.0), theme::MUTED);

                        let star_rect = Rect::from_center_size(pos2(rect.right() - 18.0, rect.top() + 18.0), vec2(24.0, 24.0));
                        let star_resp = ui.interact(star_rect, ui.scope_id().with(("star", &key)), Sense::click());
                        if c.starred || resp.hovered() || star_resp.hovered() {
                            p.text(star_rect.center(), Align2::CENTER_CENTER, if c.starred { "★" } else { "☆" }, theme::body(16.0),
                                if c.starred { theme::ACCENT } else if star_resp.hovered() { theme::TEXT } else { theme::DIM });
                        }
                        if star_resp.clicked() {
                            star = Some((*c).clone());
                        } else if resp.clicked() {
                            open = Some(Item::Clip((*c).clone()));
                        }
                    }
                });
            }
        }
        if let Some(c) = star {
            self.toggle_star(&c, &ctx);
        }
        if let Some(item) = open {
            self.open(item, &ctx);
        }
    }

    // ------------------------------------------------------------ player

    fn title(&self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.add_space(8.0);
            match &self.current {
                Some(Item::Session(s)) => {
                    ui.label(egui::RichText::new(s.name()).font(theme::strong(15.0)));
                    if let Some(map) = &s.map {
                        ui.label(egui::RichText::new(map).color(theme::MUTED));
                    }
                    ui.label(egui::RichText::new(format!("Session  ·  {}", when(s.started_at.as_deref()))).font(theme::mono(11.5)).color(theme::DIM));
                }
                Some(Item::Clip(c)) => {
                    ui.label(egui::RichText::new(c.label.as_deref().filter(|l| !l.is_empty()).unwrap_or(&c.profile)).font(theme::strong(15.0)));
                    if c.label.as_deref().is_some_and(|l| !l.is_empty()) {
                        ui.label(egui::RichText::new(&c.profile).color(theme::MUTED));
                    }
                    ui.label(egui::RichText::new(format!("Clip  ·  {}  ·  {}", when(c.recorded_at.as_deref()), size(c.bytes))).font(theme::mono(11.5)).color(theme::DIM));
                }
                None => {
                    ui.label(egui::RichText::new("Nothing open").color(theme::DIM));
                }
            }
        });
    }

    fn timeline(&mut self, ui: &mut egui::Ui, pos: f64, duration: f64) {
        let (rect, bar) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::click_and_drag());
        let p = ui.painter_at(rect);
        let track = Rect::from_min_max(pos2(rect.left(), rect.top() + 18.0), rect.max);
        p.rect_filled(track, 7.0, theme::TRACK2);
        let x_of = |t: f64| track.left() + (if duration > 0.0 { (t / duration).clamp(0.0, 1.0) } else { 0.0 }) as f32 * track.width();
        if duration > 0.0 {
            // played part, a shade lighter
            p.rect_filled(Rect::from_min_max(track.min, pos2(x_of(pos), track.bottom())), 7.0, theme::TRACK1);
            // ruler: the smallest step that keeps the labels ~90 px apart
            let step = [1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0]
                .into_iter().find(|s| s / duration * track.width() as f64 >= 90.0).unwrap_or(14400.0);
            let mut t = 0.0;
            while t < duration {
                let x = x_of(t);
                p.line_segment([pos2(x, rect.top() + 12.0), pos2(x, track.top() + 6.0)], Stroke::new(1.0, theme::LINE2));
                p.text(pos2(x + 4.0, rect.top()), Align2::LEFT_TOP, clock(t), theme::mono(10.5), theme::DIM);
                t += step;
            }
        }
        let hover = bar.hover_pos();
        let mut tip = None;
        for m in &self.markers {
            let x = x_of(m.t);
            let near = hover.is_some_and(|h| (h.x - x).abs() < 4.0);
            let color = theme::marker(&m.kind);
            p.rect_filled(Rect::from_min_max(pos2(x - if near { 2.0 } else { 1.0 }, track.top() + 5.0), pos2(x + if near { 2.0 } else { 1.0 }, track.bottom() - 5.0)), 1.0, color);
            p.circle_filled(pos2(x, track.top() + 5.0), if near { 4.0 } else { 3.0 }, color);
            if near {
                tip = Some(format!("{}   {}{}", clock(m.t), m.kind.replace('_', " "), m.label.as_ref().filter(|l| !l.is_empty()).map(|l| format!("   {l}")).unwrap_or_default()));
            }
        }
        if duration > 0.0 {
            if let Some(h) = hover {
                let x = h.x.clamp(track.left(), track.right());
                p.line_segment([pos2(x, track.top()), pos2(x, track.bottom())], Stroke::new(1.0, Color32::from_white_alpha(70)));
                let t = ((x - track.left()) / track.width()) as f64 * duration;
                bar.clone().on_hover_text_at_pointer(tip.unwrap_or_else(|| clock(t)));
            }
            let x = x_of(pos);
            p.line_segment([pos2(x, track.top() - 2.0), pos2(x, track.bottom())], Stroke::new(2.0, Color32::WHITE));
            p.add(egui::Shape::convex_polygon(vec![pos2(x - 6.0, track.top() - 8.0), pos2(x + 6.0, track.top() - 8.0), pos2(x, track.top() + 1.0)], Color32::WHITE, Stroke::NONE));
            if let Some(at) = bar.interact_pointer_pos() {
                let t = ((at.x - track.left()) / track.width()).clamp(0.0, 1.0) as f64 * duration;
                // Keyframes while the pointer moves (cheap), the exact frame where it lets go.
                self.player.seek(t, bar.clicked() || bar.drag_stopped());
            } else if bar.drag_stopped() {
                self.player.seek(pos, true);
            }
        }
    }

    fn legend(&self, ui: &mut egui::Ui) {
        let mut kinds: Vec<&str> = self.markers.iter().map(|m| m.kind.as_str()).collect();
        kinds.sort_unstable();
        kinds.dedup();
        for kind in kinds {
            let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, theme::marker(kind));
            ui.label(egui::RichText::new(kind.replace('_', " ")).font(theme::mono(11.0)).color(theme::MUTED));
            ui.add_space(4.0);
        }
    }

    fn transport(&mut self, ui: &mut egui::Ui, pos: f64, duration: f64, paused: bool) {
        ui.horizontal(|ui| {
            let (r, play) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
            let p = ui.painter();
            p.circle_filled(r.center(), 18.0, if play.hovered() { theme::rgb(0xffc966) } else { theme::ACCENT });
            let c = r.center();
            if paused {
                p.add(egui::Shape::convex_polygon(vec![c + vec2(-5.0, -8.0), c + vec2(9.0, 0.0), c + vec2(-5.0, 8.0)], theme::ACCENT_INK, Stroke::NONE));
            } else {
                p.rect_filled(Rect::from_center_size(c - vec2(4.5, 0.0), vec2(5.0, 15.0)), 1.0, theme::ACCENT_INK);
                p.rect_filled(Rect::from_center_size(c + vec2(4.5, 0.0), vec2(5.0, 15.0)), 1.0, theme::ACCENT_INK);
            }
            if play.on_hover_text("Play / pause (Space)").clicked() {
                let _ = self.player.mpv.set_property("pause", !paused);
            }
            if ui.button("−5s").on_hover_text("Back 5 seconds (←)").clicked() {
                self.player.seek((pos - 5.0).max(0.0), true);
            }
            if ui.button("+5s").on_hover_text("Forward 5 seconds (→)").clicked() {
                self.player.seek(pos + 5.0, true);
            }
            ui.add_space(6.0);
            ui.label(egui::RichText::new(clock(pos)).font(theme::mono(14.0)));
            ui.label(egui::RichText::new(format!("/ {}", clock(duration))).font(theme::mono(14.0)).color(theme::DIM));

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().slider_width = 90.0;
                ui.spacing_mut().interact_size.y = 20.0;
                if ui.add(egui::Slider::new(&mut self.volume, 0.0..=100.0).show_value(false)).on_hover_text("Volume").changed() {
                    let _ = self.player.mpv.set_property("volume", self.volume as f64);
                }
                ui.label(egui::RichText::new("Volume").small().color(theme::MUTED));
                if self.current.as_ref().is_some_and(|i| i.tracks().len() > 1) {
                    ui.separator();
                    if ui.toggle_value(&mut self.stems, "Stems").on_hover_text("Mix the separate audio tracks yourself").changed() {
                        self.error = self.player.set_stems(self.stems.then_some(&self.volumes[..])).err();
                    }
                }
                // What is left between the time and the controls on the right.
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_clip_rect(ui.max_rect());
                    ui.add_space(10.0);
                    self.legend(ui);
                });
            });
        });
        if self.stems {
            let tracks: Vec<String> = self.current.as_ref().map(|i| i.tracks().iter().skip(1).cloned().collect()).unwrap_or_default();
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().slider_width = 120.0;
                ui.spacing_mut().interact_size.y = 20.0;
                ui.label(egui::RichText::new("Stems").font(theme::strong(12.5)).color(theme::MUTED));
                let mut changed = false;
                for (name, v) in tracks.iter().zip(self.volumes.iter_mut()) {
                    ui.add_space(14.0);
                    ui.label(egui::RichText::new(name).small().color(theme::MUTED));
                    changed |= ui.add(egui::Slider::new(v, 0.0..=1.5).show_value(false)).on_hover_text(format!("{name}: {:.0}%", *v * 100.0)).drag_stopped();
                }
                if changed {
                    self.error = self.player.set_stems(Some(&self.volumes[..])).err();
                }
            });
        }
    }

    fn keys(&mut self, ctx: &egui::Context, pos: f64, paused: bool) {
        if ctx.egui_wants_keyboard_input() || self.current.is_none() {
            return;
        }
        let pressed = |k| ctx.input(|i| i.key_pressed(k));
        if pressed(egui::Key::Space) {
            let _ = self.player.mpv.set_property("pause", !paused);
        }
        if pressed(egui::Key::ArrowLeft) {
            self.player.seek((pos - 5.0).max(0.0), true);
        }
        if pressed(egui::Key::ArrowRight) {
            self.player.seek(pos + 5.0, true);
        }
        if pressed(egui::Key::Period) {
            let _ = self.player.mpv.command("frame-step", &[]);
        }
        if pressed(egui::Key::Comma) {
            let _ = self.player.mpv.command("frame-back-step", &[]);
        }
    }

    // ------------------------------------------------------------ scripted run

    fn shot(&self, ctx: &egui::Context, name: &str) {
        let Some(dir) = &self.test_dir else { return };
        let (path, tx, repaint) = (format!("{dir}/{name}"), self.tx.clone(), ctx.clone());
        ctx.request_screenshot(move |image| {
            let _ = tx.send(Msg::Shot(path, image));
            repaint.request_repaint();
        });
    }

    /// Plays a clip and a session without anyone at the keyboard, and takes a picture of the window for each.
    fn test_tick(&mut self, ctx: &egui::Context) {
        let Some(dir) = self.test_dir.clone() else { return };
        ctx.request_repaint_after(Duration::from_millis(100));
        let at = self.started.elapsed().as_secs_f64();
        match self.test_step {
            0 if at > 1.0 && !self.clips.is_empty() => {
                self.tab = Tab::Clips;
                let clip = self.clips.iter().find(|c| !c.markers.is_empty()).unwrap_or(&self.clips[0]).clone();
                self.open(Item::Clip(clip), ctx);
                self.test_step = 1;
            }
            1 if at > 6.0 => {
                self.shot(ctx, "clips.png");
                self.test_step = 2;
            }
            2 if at > 7.0 => {
                self.tab = Tab::Sessions;
                if let Some(s) = self.sessions.iter().find(|s| !s.footage_gone && s.marker_count > 0).or(self.sessions.iter().find(|s| !s.footage_gone)).cloned() {
                    self.open(Item::Session(s), ctx);
                }
                self.test_step = 3;
            }
            3 if at > 9.0 => {
                self.player.seek(60.0, true);
                self.stems = true;
                self.error = self.player.set_stems(Some(&self.volumes[..])).err();
                self.test_step = 4;
            }
            4 if at > 13.0 => {
                self.shot(ctx, "session.png");
                self.test_step = 5;
            }
            5 if at > 14.0 => {
                let mut report = String::new();
                for n in ["hwdec-current", "video-codec", "current-ao", "lavfi-complex"] {
                    report += &format!("{n}: {}\n", self.player.text(n));
                }
                for n in ["time-pos", "duration", "width", "height", "estimated-vf-fps", "frame-drop-count", "track-list/count"] {
                    report += &format!("{n}: {}\n", self.player.num(n).map(|v| format!("{v:.3}")).unwrap_or_else(|| "-".into()));
                }
                report += &format!("frames drawn: {}\nsessions: {}  clips: {}  thumbnails: {} of {} asked\nmarkers on the timeline: {}\nstatus: {}\nerror: {:?}\n",
                    self.player.frames_drawn, self.sessions.len(), self.clips.len(), self.thumbs.values().filter(|t| t.is_some()).count(), self.thumbs_asked.len(),
                    self.markers.len(), self.status.state, self.error);
                let _ = std::fs::write(format!("{dir}/report.txt"), report);
                self.test_step = 6;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            _ => {}
        }
    }
}

fn card(p: &egui::Painter, rect: Rect, selected: bool, hovered: bool) {
    let inner = rect.shrink2(vec2(0.0, 1.0));
    if selected {
        p.rect_filled(inner, 9.0, theme::PANEL2);
        p.rect_stroke(inner, 9.0, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);
        p.rect_filled(Rect::from_min_max(inner.min + vec2(0.0, 12.0), pos2(inner.left() + 3.0, inner.bottom() - 12.0)), 2.0, theme::ACCENT);
    } else if hovered {
        p.rect_filled(inner, 9.0, theme::PANEL);
    }
}

/// A small outlined label, right-aligned at `at`. Returns its left edge.
fn badge(p: &egui::Painter, at: egui::Pos2, text: &str, color: Color32) -> f32 {
    let galley = p.layout_no_wrap(text.to_owned(), theme::mono(9.5), color);
    let rect = Rect::from_min_size(pos2(at.x - galley.size().x - 10.0, at.y), galley.size() + vec2(10.0, 5.0));
    p.rect_stroke(rect, 4.0, Stroke::new(1.0, color.gamma_multiply(0.6)), StrokeKind::Inside);
    p.galley(rect.min + vec2(5.0, 2.5), galley, color);
    rect.left()
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.ctx_cache.get_or_insert_with(|| ctx.clone());
        self.receive();
        self.test_tick(&ctx);
        // The recording state, every 5 s and only while the window is the one in use.
        if self.status_asked.elapsed() > Duration::from_secs(5) && ctx.input(|i| i.focused) {
            self.status_asked = Instant::now();
            self.fetch("/api/status", &ctx, |b| Msg::Status(api::parse(b)));
        }
        ctx.request_repaint_after(Duration::from_secs(5));

        let pos = self.player.num("time-pos").unwrap_or(0.0);
        let paused = self.player.flag("pause").unwrap_or(true);
        let duration = self.player.num("duration").filter(|d| *d > 0.0).unwrap_or_else(|| match &self.current {
            Some(Item::Session(s)) => s.duration_seconds,
            Some(Item::Clip(c)) => c.duration_seconds,
            None => 0.0,
        });
        self.keys(&ctx, pos, paused);

        let bar = egui::Frame::new().fill(theme::rgb(0x121722)).inner_margin(egui::Margin::symmetric(8, 0));
        egui::Panel::top("header").exact_size(52.0).frame(bar).show(ui, |ui| self.header(ui));
        let side = egui::Frame::new().fill(theme::BG2).inner_margin(egui::Margin::symmetric(10, 0));
        egui::Panel::left("library").default_size(380.0).size_range(300.0..=560.0).frame(side).show(ui, |ui| self.library(ui));
        let bottom = egui::Frame::new().fill(theme::rgb(0x121722)).inner_margin(egui::Margin::symmetric(14, 10));
        egui::Panel::bottom("transport").frame(bottom).show(ui, |ui| {
            self.timeline(ui, pos, duration);
            ui.add_space(4.0);
            self.transport(ui, pos, duration, paused);
        });
        egui::Panel::top("title").exact_size(40.0).frame(egui::Frame::new().fill(theme::BG)).show(ui, |ui| self.title(ui));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(ui, |ui| {
            let rect = ui.available_rect_before_wrap();
            let ppp = ctx.pixels_per_point();
            let (w, h) = (((rect.width() * ppp) as i32).max(2), ((rect.height() * ppp) as i32).max(2));
            let tex = self.player.draw(w, h, frame);
            if self.current.is_some() {
                ui.painter().image(tex, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                if ui.interact(rect, ui.scope_id().with("video"), Sense::click()).clicked() {
                    let _ = self.player.mpv.set_property("pause", !paused);
                }
            } else {
                ui.painter().rect_filled(rect, 0.0, theme::BG);
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Pick a session or a clip", theme::body(15.0), theme::DIM);
            }
        });
    }
}

fn main() -> eframe::Result {
    let icon = image::load_from_memory(include_bytes!("../../packaging/brand/icons/png/zamarec-icon-128.png")).expect("icon").to_rgba8();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ZamaREC")
            .with_inner_size([1500.0, 880.0])
            .with_min_inner_size([900.0, 560.0])
            .with_app_id("zamarec-native")
            .with_icon(egui::IconData { width: icon.width(), height: icon.height(), rgba: icon.into_raw() }),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native("zamarec-native", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
