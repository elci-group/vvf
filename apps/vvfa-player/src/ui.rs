use crate::model::{time_label, App, ROWS};
use goya_lang::{handoff::SemanticHandoffV2, DrawNode, Frame};
use goya_layout::Rect;
use goya_runtime::Primitive;
use goya_wayland::{GoyaWindow, KeySpecial, PlatformEvent, RgbaLayer, Shortcut, MP_PER_PX};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub struct Scenes {
    pub main: SemanticHandoffV2,
    pub notifications: SemanticHandoffV2,
}
impl Scenes {
    pub fn load(directory: Option<&Path>) -> Result<Self, String> {
        fn parse(
            path: Option<PathBuf>,
            fallback: &str,
            notifications: bool,
        ) -> Result<SemanticHandoffV2, String> {
            let source = match path {
                Some(p) => {
                    use std::io::Read;
                    let mut text = String::new();
                    std::fs::File::open(&p)
                        .map_err(|e| format!("{}: {e}", p.display()))?
                        .take(1024 * 1024 + 1)
                        .read_to_string(&mut text)
                        .map_err(|e| format!("{}: {e}", p.display()))?;
                    text
                }
                None => fallback.into(),
            };
            crate::admission::admit(&source, notifications).map_err(|e| e.to_string())
        }
        Ok(Self {
            main: parse(
                directory.map(|d| d.join("player.gscene")),
                include_str!("../scenes/player.gscene"),
                false,
            )?,
            notifications: parse(
                directory.map(|d| d.join("notifications.gscene")),
                include_str!("../scenes/notifications.gscene"),
                true,
            )?,
        })
    }
    pub fn check(&self) -> Result<(), String> {
        let frame = goya_lang::layout(&self.main.parsed().scene, 280., 180.);
        for name in [
            "path_input",
            "filter_input",
            "row_0",
            "row_9",
            "timeline",
            "volume",
            "play",
            "stop",
            "previous",
            "next",
            "repeat",
            "shuffle",
            "minimize",
            "maximize",
            "close",
        ] {
            if frame.find(name).is_none() {
                return Err(format!("Scene missing control: {name}"));
            }
        }
        let notices = goya_lang::layout(&self.notifications.parsed().scene, 280., 180.);
        for i in 0..3 {
            if notices.find(&format!("notice_dismiss_{i}")).is_none() {
                return Err("Notification card is missing its dismiss action".into());
            }
        }
        Ok(())
    }
    fn input_identity(&self, name: &str) -> Option<(String, String)> {
        fn find(cell: &goya_lang::SceneCell, name: &str) -> Option<(String, String)> {
            if cell.name == name {
                if let Some(iden) = &cell.iden {
                    return Some((iden.label.clone(), iden.hint.clone().unwrap_or_default()));
                }
            }
            cell.children.iter().find_map(|c| find(c, name))
        }
        find(&self.main.parsed().scene.root, name)
    }
}
fn crop(text: &str, n: usize) -> String {
    if text.chars().count() > n {
        format!(
            "{}…",
            text.chars().take(n.saturating_sub(1)).collect::<String>()
        )
    } else {
        text.into()
    }
}
fn label(node: &DrawNode, app: &App) -> String {
    match node.name.as_str() {
        "path_input" => {
            if app.focus == Some("path") {
                format!("{}|", crop(&app.path_edit, 42))
            } else {
                crop(&app.browser.directory.to_string_lossy(), 42)
            }
        }
        "filter_input" => {
            if app.filter_edit.is_empty() {
                "Filter VVFA files…".into()
            } else {
                format!(
                    "{}{}",
                    crop(&app.filter_edit, 38),
                    if app.focus == Some("filter") { "|" } else { "" }
                )
            }
        }
        "page_label" => format!(
            "{} / {} · {} entries",
            app.browser.page + 1,
            app.browser.filtered().len().div_ceil(ROWS).max(1),
            app.browser.filtered().len()
        ),
        "track_title" => app
            .snapshot
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|n| crop(&n.to_string_lossy(), 39))
            .unwrap_or_else(|| "Choose a VVFA file".into()),
        "track_info" => app
            .snapshot
            .header
            .map(|h| {
                format!(
                    "{:.1} kHz · {} channel{} · {} · {}",
                    f64::from(h.rate) / 1000.,
                    h.channels,
                    if h.channels == 1 { "" } else { "s" },
                    match h.format {
                        vvf_container::audio::Format::I32 => "Integer PCM",
                        _ => "Float PCM",
                    },
                    if h.channels > 2 {
                        "stereo downmix"
                    } else {
                        "native decode"
                    }
                )
            })
            .unwrap_or_else(|| "Browse a folder, then open or play a file".into()),
        "time_elapsed" => app
            .snapshot
            .header
            .map(|h| time_label(app.snapshot.position, h.rate))
            .unwrap_or_else(|| "0:00".into()),
        "time_duration" => app
            .snapshot
            .header
            .map(|h| time_label(h.frames, h.rate))
            .unwrap_or_else(|| "0:00".into()),
        "play" => if app.snapshot.playing { "⏸" } else { "▶" }.into(),
        "stop" => "⏹".into(),
        "previous" => "⏮".into(),
        "next" => "⏭".into(),
        "back" => "⏪".into(),
        "forward" => "⏩".into(),
        "minimize" | "maximize" | "close" => {
            // Stock window-control assets draw these; the text slot stays
            // empty so the raster tile is not overdrawn with a glyph.
            String::new()
        }
        "mute" => if app.muted { "Unmute" } else { "Mute" }.into(),
        "volume_label" => format!("{}%", if app.muted { 0 } else { app.volume }),
        "status" => if app.snapshot.loading {
            "Loading"
        } else if app.snapshot.playing {
            "Playing"
        } else {
            "Ready"
        }
        .into(),
        "scale" => app.scale.label().into(),
        "repeat" => app.repeat.label().into(),
        "shuffle" => format!("Shuffle: {}", if app.shuffle { "On" } else { "Off" }),
        n if n.starts_with("row_") => n[4..]
            .parse::<usize>()
            .ok()
            .map(|i| crop(&app.browser.row_label(i), 38))
            .unwrap_or_default(),
        n if n.starts_with("notice_title_") => n[13..]
            .parse::<usize>()
            .ok()
            .and_then(|i| app.cards.get(i))
            .map(|c| crop(&c.title, 39))
            .unwrap_or_default(),
        n if n.starts_with("notice_message_") => n[15..]
            .parse::<usize>()
            .ok()
            .and_then(|i| app.cards.get(i))
            .map(|c| {
                let text = crop(&c.message, 90);
                let chars: Vec<_> = text.chars().collect();
                if chars.len() > 49 {
                    format!(
                        "{}\n{}",
                        chars[..49].iter().collect::<String>(),
                        chars[49..].iter().collect::<String>()
                    )
                } else {
                    text
                }
            })
            .unwrap_or_default(),
        _ => node.text.clone().unwrap_or_default(),
    }
}
fn notice_slot(name: &str) -> Option<usize> {
    name.rsplit('_').next()?.parse().ok()
}
fn hit(frame: &Frame, x: f64, y: f64, app: &App, notices: bool) -> Option<String> {
    let (x, y) = ((x * MP_PER_PX as f64) as i64, (y * MP_PER_PX as f64) as i64);
    frame
        .nodes
        .iter()
        .rev()
        .find(|n| {
            (n.is_button || n.is_input)
                && (!notices || notice_slot(&n.name).is_some_and(|i| i < app.cards.len()))
                && x >= n.rect.x
                && x < n.rect.x + n.rect.width
                && y >= n.rect.y
                && y < n.rect.y + n.rect.height
        })
        .map(|n| n.name.clone())
}
fn ratio(frame: &Frame, name: &str, x: f64) -> Option<f64> {
    frame.find(name).map(|n| {
        ((x * MP_PER_PX as f64 - n.rect.x as f64) / n.rect.width.max(1) as f64).clamp(0., 1.)
    })
}
/// Left-to-right sweep position for a child bar inside its parent button.
pub fn sweep_x(parent_x: i64, parent_w: i64, child_w: i64, phase: f64) -> i64 {
    let travel = (parent_w - child_w).max(0) as f64;
    parent_x + (phase.clamp(0., 1.) * travel) as i64
}
/// Beat phase of the play-button pulse at the fixed default BPM.
pub fn beat_phase(elapsed_ms: u64) -> f64 {
    (elapsed_ms % crate::model::BEAT_MS) as f64 / crate::model::BEAT_MS as f64
}
fn paint(
    window: &mut GoyaWindow,
    frames: [&Frame; 2],
    app: &App,
    stock: Option<&crate::stock::StockControls>,
) -> Result<(), String> {
    let theme = crate::theme::resolve();
    let (mut primitives, mut fills, mut foreground, mut sizes) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (layer, frame) in frames.into_iter().enumerate() {
        for n in &frame.nodes {
            if layer == 1
                && (n.name == "notices"
                    || !notice_slot(&n.name).is_some_and(|i| i < app.cards.len()))
            {
                continue;
            }
            let mut rect = Rect {
                x: n.rect.x,
                y: n.rect.y,
                width: n.rect.width,
                height: n.rect.height,
            };
            if n.name == "timeline_fill" {
                rect.width = 0;
                if let (Some(h), Some(t)) = (app.snapshot.header, frames[0].find("timeline")) {
                    rect.width = (t.rect.width as f64 * app.snapshot.position as f64
                        / h.frames.max(1) as f64) as i64;
                }
            }
            if n.name == "volume_fill" {
                if let Some(v) = frames[0].find("volume") {
                    rect.width =
                        v.rect.width * i64::from(if app.muted { 0 } else { app.volume }) / 100;
                }
            }
            if n.name == "timeline_knob" {
                // Track-relative motion: the knob rides the decoded position.
                if let (Some(h), Some(t)) = (app.snapshot.header, frames[0].find("timeline")) {
                    let progress = app.snapshot.position as f64 / h.frames.max(1) as f64;
                    rect.x = sweep_x(t.rect.x, t.rect.width, rect.width, progress);
                } else {
                    rect.width = 0;
                }
            }
            if n.name.starts_with("vis_") {
                // Spectrum bar: grows up from its authored baseline inside the
                // art panel; height is the smoothed band level.
                let band = n.name[4..].parse::<usize>().ok();
                match band.filter(|i| *i < crate::engine::VIS_BANDS) {
                    Some(i) => {
                        if let Some(panel) = frames[0].find("art_panel") {
                            // Baseline matches the authored bar row; the bars
                            // grow up between the art caption and it.
                            let baseline = panel.rect.y + panel.rect.height * 95 / 100;
                            let max_h = panel.rect.height * 20 / 100;
                            let level = app.snapshot.vis.get(i).copied().unwrap_or(0.) as f64;
                            rect.height = (max_h as f64 * level) as i64;
                            rect.y = baseline - rect.height;
                        } else {
                            rect.height = 0;
                        }
                    }
                    None => rect.height = 0,
                }
            }
            if n.name == "play_pulse" {
                // BPM-relative motion: a beat bar sweeping the play button.
                if let Some(p) = frames[0].find("play") {
                    if app.snapshot.playing {
                        let phase = beat_phase(
                            u64::try_from(app.started.elapsed().as_millis()).unwrap_or(u64::MAX),
                        );
                        rect.x = sweep_x(p.rect.x, p.rect.width, rect.width, phase);
                        rect.y = p.rect.y;
                        rect.height = p.rect.height;
                    } else {
                        rect.width = 0;
                    }
                }
            }
            let text = label(n, app);
            let is_text = !n.is_button && !n.is_input && n.text.is_some();
            let primitive = if n.is_button || n.is_input {
                Primitive::Button(rect, text)
            } else if is_text {
                Primitive::Text(rect, text)
            } else {
                Primitive::Panel(rect)
            };
            let mut fill = theme.fill_for(&n.name, n.fill);
            if n.name.starts_with("row_") {
                if let Ok(row) = n.name[4..].parse::<usize>() {
                    if app.browser.row(row) == app.browser.selected
                        && app.browser.selected.is_some()
                    {
                        fill = Some(theme.selected);
                    }
                }
            }
            if n.name.starts_with("notice_bg_")
                && notice_slot(&n.name)
                    .and_then(|i| app.cards.get(i))
                    .is_some_and(|c| c.error)
            {
                fill = Some(theme.error_card());
            }
            fills.push(if is_text { None } else { fill });
            foreground.push(if is_text { fill } else { Some(theme.fg) });
            sizes.push(n.text_size_mp.map(|s| s as f32 / 1000.));
            primitives.push(primitive);
        }
    }
    let channels = |h: u32| [(h >> 16) as u8, (h >> 8) as u8, h as u8];
    // Stock window controls: composite the catalogue rasters over the
    // title-bar buttons through one clipped RGBA layer.
    let mut layer_buf: Vec<u8>;
    let mut layer = None;
    if let Some(stock) = stock {
        let buttons: Vec<_> = crate::stock::CONTROLS
            .iter()
            .filter_map(|c| frames[0].find(c))
            .collect();
        if buttons.len() == crate::stock::CONTROLS.len() {
            let px = |v: i64| (v / MP_PER_PX) as i32;
            let min_x = buttons.iter().map(|n| n.rect.x).min().unwrap();
            let min_y = buttons.iter().map(|n| n.rect.y).min().unwrap();
            let max_x = buttons.iter().map(|n| n.rect.x + n.rect.width).max().unwrap();
            let max_y = buttons.iter().map(|n| n.rect.y + n.rect.height).max().unwrap();
            let (lx, ly) = (px(min_x), px(min_y));
            let (lw, lh) = (px(max_x) - lx, px(max_y) - ly);
            if lw > 0 && lh > 0 {
                layer_buf = vec![0u8; (lw * lh * 4) as usize];
                let tile_i = crate::stock::TILE as i32;
                for node in &buttons {
                    let Some(cell) = crate::stock::StockControls::index(&node.name) else {
                        continue;
                    };
                    let tile = &stock.tiles[cell];
                    let bx = px(node.rect.x) - lx + (px(node.rect.width) - tile_i) / 2;
                    let by = px(node.rect.y) - ly + (px(node.rect.height) - tile_i) / 2;
                    for ty in 0..tile_i {
                        for tx in 0..tile_i {
                            let (dx, dy) = (bx + tx, by + ty);
                            if dx < 0 || dy < 0 || dx >= lw || dy >= lh {
                                continue;
                            }
                            let si = ((ty * tile_i + tx) * 4) as usize;
                            let a = u32::from(tile[si + 3]);
                            if a == 0 {
                                continue;
                            }
                            let o = ((dy * lw + dx) * 4) as usize;
                            let da = u32::from(layer_buf[o + 3]);
                            let oa = a + da * (255 - a) / 255;
                            if oa == 0 {
                                continue;
                            }
                            for (c, sc) in tile[si..si + 3].iter().enumerate() {
                                layer_buf[o + c] = ((u32::from(*sc) * a
                                    + u32::from(layer_buf[o + c]) * da * (255 - a) / 255)
                                    / oa) as u8;
                            }
                            layer_buf[o + 3] = oa as u8;
                        }
                    }
                }
                layer = Some(RgbaLayer {
                    x: lx,
                    y: ly,
                    width: lw as u32,
                    height: lh as u32,
                    stride: lw as usize * 4,
                    rgba: &layer_buf,
                    clip: None,
                });
            }
        }
    }
    window
        .present_composited_styled(
            &primitives,
            &fills,
            &foreground,
            &sizes,
            channels(theme.fg),
            channels(theme.bg),
            2,
            layer,
        )
        .map_err(|e| e.to_string())
}

pub fn run(mut app: App, scenes: Scenes) -> Result<(), String> {
    let mut window =
        GoyaWindow::create("VVFA Audio · Goya", 1120, 720).map_err(|e| e.to_string())?;
    let stock = match crate::stock::StockControls::load() {
        Some(loaded) => Some(loaded),
        None => {
            eprintln!(
                "vvfa-player: stock window-control library unavailable; using text glyphs"
            );
            None
        }
    };
    app.notify(
        "Welcome to VVFA",
        "Browse folders on the left. Double-click a track to play; Open selected keeps it paused."
            .into(),
        false,
    );
    let mut last_paint = Instant::now() - Duration::from_secs(1);
    let mut dirty = true;
    let mut closed = false;
    while !closed && !window.close_requested() {
        let (w, h) = window.size();
        let (w, h) = (w.max(1) as f64 / 4., h.max(1) as f64 / 4.);
        let frame = goya_lang::layout(&scenes.main.parsed().scene, w, h);
        let notices = goya_lang::layout(&scenes.notifications.parsed().scene, w, h);
        app.tick();
        for event in window.poll() {
            dirty = true;
            match event {
                PlatformEvent::PointerPress(x, y) => {
                    if let Some(name) = hit(&notices, x, y, &app, true) {
                        app.activate(&name);
                        continue;
                    }
                    if let Some(name) = hit(&frame, x, y, &app, false) {
                        match name.as_str() {
                            "close" => {
                                closed = true;
                            }
                            "minimize" => {
                                window.request_minimize();
                            }
                            "maximize" => {
                                if app.maximized {
                                    window.request_restore();
                                } else {
                                    window.request_maximize();
                                }
                                app.maximized = !app.maximized;
                            }
                            "timeline" => {
                                app.dragging = Some("timeline");
                                app.resume_drag = app.snapshot.playing;
                                app.send(crate::engine::Command::Pause);
                                if let Some(r) = ratio(&frame, "timeline", x) {
                                    app.seek_fraction(r);
                                }
                            }
                            "volume" => {
                                app.dragging = Some("volume");
                                if let Some(r) = ratio(&frame, "volume", x) {
                                    app.volume_fraction(r);
                                }
                            }
                            _ => {
                                if !matches!(name.as_str(), "path_input" | "filter_input") {
                                    app.focus = None;
                                }
                                app.activate(&name);
                                if let Some((label, hint)) = scenes.input_identity(&name) {
                                    app.notify(&label, hint, false);
                                }
                            }
                        }
                    } else {
                        app.focus = None;
                    }
                    window.set_text_input_active(app.focus.is_some());
                }
                PlatformEvent::PointerMove(x, _) => match app.dragging {
                    Some("timeline") => {
                        if let Some(r) = ratio(&frame, "timeline", x) {
                            app.seek_fraction(r);
                        }
                    }
                    Some("volume") => {
                        if let Some(r) = ratio(&frame, "volume", x) {
                            app.volume_fraction(r);
                        }
                    }
                    _ => {}
                },
                PlatformEvent::PointerRelease(..) => {
                    if app.dragging == Some("timeline") && app.resume_drag {
                        app.send(crate::engine::Command::Play);
                    }
                    app.dragging = None;
                    app.resume_drag = false;
                }
                PlatformEvent::PointerScroll(delta) => {
                    app.browser.turn(if delta > 0 { -1 } else { 1 })
                }
                PlatformEvent::KeyChar(c) => app.type_char(c),
                PlatformEvent::CommitText(text) => {
                    for c in text.chars() {
                        app.type_char(c);
                    }
                }
                PlatformEvent::Shortcut(Shortcut::Quit) => closed = true,
                PlatformEvent::Shortcut(Shortcut::Paste) if app.focus.is_some() => {
                    window.request_clipboard_text()
                }
                PlatformEvent::ClipboardText(Some(text)) if app.focus.is_some() => {
                    let text: String = text
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(4096)
                        .collect();
                    if app.focus == Some("path") {
                        app.path_edit = text;
                    } else {
                        app.filter_edit = text.clone();
                        app.browser.filter = text;
                        app.browser.page = 0;
                    }
                }
                PlatformEvent::KeySpecial(KeySpecial::Escape) => {
                    if app.focus.is_some() {
                        app.focus = None;
                    } else {
                        app.cards.pop_front();
                    }
                }
                PlatformEvent::KeySpecial(KeySpecial::Tab) => {
                    let field = if app.focus == Some("path") {
                        "filter_input"
                    } else {
                        "path_input"
                    };
                    app.activate(field);
                    if let Some((label, hint)) = scenes.input_identity(field) {
                        app.notify(&label, hint, false);
                    }
                    window.set_text_input_active(true);
                }
                PlatformEvent::KeySpecial(key) if app.focus.is_none() => match key {
                    KeySpecial::ArrowLeft => app.jump(-10),
                    KeySpecial::ArrowRight => app.jump(10),
                    KeySpecial::ArrowUp => app.volume_fraction((f64::from(app.volume) + 5.) / 100.),
                    KeySpecial::ArrowDown => {
                        app.volume_fraction((f64::from(app.volume) - 5.) / 100.)
                    }
                    KeySpecial::Home => app.seek_fraction(0.),
                    KeySpecial::End => app.seek_fraction(1.),
                    KeySpecial::PageUp => app.browser.turn(-1),
                    KeySpecial::PageDown => app.browser.turn(1),
                    _ => {}
                },
                _ => {}
            }
        }
        app.maximized = window.toplevel_state().maximized;
        if dirty || last_paint.elapsed() >= Duration::from_millis(100) {
            paint(&mut window, [&frame, &notices], &app, stock.as_ref())?;
            last_paint = Instant::now();
            dirty = false;
        }
        window.pump(1);
        std::thread::sleep(Duration::from_millis(8));
    }
    Ok(())
}
