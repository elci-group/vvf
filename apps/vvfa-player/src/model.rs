use crate::engine::{Command, Engine, Scale, Snapshot};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const ROWS: usize = 10;
const MAX_ENTRIES: usize = 10000;
/// Play-button pulse period. VVF audio carries no BPM metadata, so the beat
/// is a fixed 120 BPM default until a tempo field exists in the container.
pub const BEAT_MS: u64 = 500;
#[derive(Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub directory: bool,
}
pub struct Browser {
    pub directory: PathBuf,
    pub entries: Vec<Entry>,
    pub page: usize,
    pub selected: Option<usize>,
    pub filter: String,
}
impl Browser {
    pub fn new(path: PathBuf) -> Result<Self, String> {
        let mut browser = Self {
            directory: path,
            entries: Vec::new(),
            page: 0,
            selected: None,
            filter: String::new(),
        };
        browser.refresh()?;
        Ok(browser)
    }
    pub fn refresh(&mut self) -> Result<(), String> {
        let path = self.directory.canonicalize().map_err(|e| e.to_string())?;
        let mut entries = Vec::new();
        for (index, entry) in std::fs::read_dir(&path)
            .map_err(|e| e.to_string())?
            .enumerate()
        {
            if index >= MAX_ENTRIES {
                return Err("Directory exceeds 10,000 entries; enter a narrower path".into());
            }
            let entry = entry.map_err(|e| e.to_string())?;
            let p = entry.path();
            let directory = p.is_dir();
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if !hidden && (directory || is_audio(&p)) {
                entries.push(Entry { path: p, directory });
            }
        }
        entries.sort_by(|a, b| {
            b.directory.cmp(&a.directory).then_with(|| {
                a.path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase()
                    .cmp(
                        &b.path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_lowercase(),
                    )
            })
        });
        self.directory = path;
        self.entries = entries;
        self.page = 0;
        self.selected = None;
        Ok(())
    }
    pub fn filtered(&self) -> Vec<usize> {
        let query = self.filter.to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&query)
            })
            .map(|(i, _)| i)
            .collect()
    }
    pub fn row(&self, row: usize) -> Option<usize> {
        self.filtered().get(self.page * ROWS + row).copied()
    }
    pub fn turn(&mut self, delta: i32) {
        let pages = self.filtered().len().div_ceil(ROWS).max(1);
        self.page = (self.page as i64 + i64::from(delta)).clamp(0, pages as i64 - 1) as usize;
    }
    pub fn enter(&mut self, path: PathBuf) -> Result<(), String> {
        let old = self.directory.clone();
        self.directory = path;
        if let Err(e) = self.refresh() {
            self.directory = old;
            return Err(e);
        }
        Ok(())
    }
    pub fn row_label(&self, row: usize) -> String {
        self.row(row)
            .map(|i| {
                format!(
                    "{} {}{}",
                    if self.selected == Some(i) { ">" } else { " " },
                    self.entries[i]
                        .path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy(),
                    if self.entries[i].directory { "/" } else { "" }
                )
            })
            .unwrap_or_default()
    }
}
pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("vvfa"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Off,
    One,
    All,
}
impl Repeat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Repeat: Off",
            Self::One => "Repeat: One",
            Self::All => "Repeat: All",
        }
    }
}
pub struct Card {
    pub title: String,
    pub message: String,
    pub error: bool,
    pub until: Instant,
}
pub struct App {
    pub engine: Engine,
    pub snapshot: Snapshot,
    pub browser: Browser,
    pub queue: Vec<PathBuf>,
    pub current: Option<usize>,
    pub volume: u8,
    pub muted: bool,
    pub scale: Scale,
    pub repeat: Repeat,
    pub shuffle: bool,
    pub cards: VecDeque<Card>,
    pub path_edit: String,
    pub filter_edit: String,
    pub focus: Option<&'static str>,
    pub dragging: Option<&'static str>,
    pub seen_notice: u64,
    pub seen_end: u64,
    pub maximized: bool,
    pub resume_drag: bool,
    pub last_click: Option<(usize, Instant)>,
    /// Monotonic clock origin for the BPM-relative play-button pulse.
    pub started: Instant,
    random: u64,
}
impl App {
    pub fn new(directory: PathBuf) -> Result<Self, String> {
        Ok(Self {
            engine: Engine::new(),
            snapshot: Snapshot::default(),
            browser: Browser::new(directory)?,
            queue: Vec::new(),
            current: None,
            volume: 70,
            muted: false,
            scale: Scale::Auto,
            repeat: Repeat::Off,
            shuffle: false,
            cards: VecDeque::new(),
            path_edit: String::new(),
            filter_edit: String::new(),
            focus: None,
            dragging: None,
            seen_notice: 0,
            seen_end: 0,
            maximized: false,
            resume_drag: false,
            last_click: None,
            started: Instant::now(),
            random: 0x9876fabcdef,
        })
    }
    pub fn notify(&mut self, title: &str, message: String, error: bool) {
        self.cards.push_front(Card {
            title: title.into(),
            message,
            error,
            until: Instant::now() + Duration::from_secs(if error { 18 } else { 7 }),
        });
        self.cards.truncate(3);
    }
    pub fn send(&mut self, command: Command) {
        if let Err(e) = self.engine.send(command) {
            self.notify("Control unavailable", e, true);
        }
    }
    pub fn load(&mut self, path: PathBuf, play: bool) {
        if !is_audio(&path) {
            self.notify(
                "Select a VVFA file",
                "Only .vvfa files can be played".into(),
                true,
            );
            return;
        }
        let queue: Vec<_> = self
            .browser
            .entries
            .iter()
            .filter(|e| !e.directory)
            .map(|e| e.path.clone())
            .collect();
        self.queue = queue;
        self.current = self.queue.iter().position(|p| p == &path);
        if self.current.is_none() {
            self.queue.push(path.clone());
            self.current = Some(self.queue.len() - 1);
        }
        self.send(Command::Open(path, play));
    }
    pub fn selected(&mut self, play: bool) {
        if let Some(i) = self.browser.selected {
            if let Some(e) = self.browser.entries.get(i) {
                let e = e.clone();
                if e.directory {
                    self.navigate(e.path);
                } else {
                    self.load(e.path, play);
                }
            }
        }
    }
    pub fn navigate(&mut self, path: PathBuf) {
        match self.browser.enter(path) {
            Ok(()) => {
                self.path_edit.clear();
                self.focus = None;
            }
            Err(e) => self.notify("Cannot open folder", e, true),
        }
    }
    pub fn submit_path(&mut self) {
        let p = expand_home(self.path_edit.trim());
        let p = if p.is_absolute() {
            p
        } else {
            self.browser.directory.join(p)
        };
        if p.is_dir() {
            self.navigate(p);
        } else {
            self.load(p, false);
            self.focus = None;
        }
    }
    pub fn next(&mut self, direction: i32, automatic: bool) {
        if self.queue.is_empty() {
            return;
        }
        let old = self.current.unwrap_or(0);
        let target = if automatic && self.repeat == Repeat::One {
            Some(old)
        } else if self.shuffle && self.queue.len() > 1 {
            self.random ^= self.random << 13;
            self.random ^= self.random >> 7;
            self.random ^= self.random << 17;
            Some((old + 1 + self.random as usize % (self.queue.len() - 1)) % self.queue.len())
        } else if direction < 0 {
            Some(old.saturating_sub(1))
        } else if old + 1 < self.queue.len() {
            Some(old + 1)
        } else if !automatic || self.repeat == Repeat::All {
            Some(0)
        } else {
            None
        };
        if let Some(index) = target {
            self.current = Some(index);
            self.send(Command::Open(
                self.queue[index].clone(),
                automatic || self.snapshot.playing,
            ));
        } else {
            self.notify(
                "Queue finished",
                "All tracks have finished playing".into(),
                false,
            );
        }
    }
    pub fn tick(&mut self) {
        self.snapshot = self.engine.snapshot();
        if let Some(n) = self.snapshot.notice.clone() {
            if n.serial != self.seen_notice {
                self.seen_notice = n.serial;
                self.notify(&n.title, n.message, n.error);
            }
        }
        if self.snapshot.ended != self.seen_end {
            self.seen_end = self.snapshot.ended;
            self.next(1, true);
        }
        self.cards.retain(|c| c.until > Instant::now());
    }
    pub fn seek_fraction(&mut self, f: f64) {
        if let Some(h) = self.snapshot.header {
            self.send(Command::Seek((f.clamp(0., 1.) * h.frames as f64) as u64));
        }
    }
    pub fn volume_fraction(&mut self, f: f64) {
        self.volume = (f.clamp(0., 1.) * 100.).round() as u8;
        self.muted = false;
        self.send(Command::Volume(self.volume as f32 / 100.));
    }
    pub fn jump(&mut self, seconds: i64) {
        if let Some(h) = self.snapshot.header {
            let frames = seconds.unsigned_abs() * u64::from(h.rate);
            let p = if seconds < 0 {
                self.snapshot.position.saturating_sub(frames)
            } else {
                self.snapshot.position.saturating_add(frames)
            };
            self.send(Command::Seek(p));
        }
    }
    pub fn activate(&mut self, name: &str) {
        match name{
        "play"=>if self.snapshot.path.is_none(){self.selected(true);}else if self.snapshot.playing{self.send(Command::Pause);}else{self.send(Command::Play);},
        "stop"=>self.send(Command::Stop),"previous"=>if self.snapshot.position>self.snapshot.header.map_or(0,|h|u64::from(h.rate)*3){self.send(Command::Seek(0));}else{self.next(-1,false);},
        "next"=>self.next(1,false),"back"=>self.jump(-10),"forward"=>self.jump(10),
        "mute"=>{self.muted= !self.muted;self.send(Command::Volume(if self.muted{0.}else{self.volume as f32/100.}));},
        "repeat"=>self.repeat=match self.repeat{Repeat::Off=>Repeat::One,Repeat::One=>Repeat::All,Repeat::All=>Repeat::Off},
        "shuffle"=>self.shuffle= !self.shuffle,
        "scale"=>{self.scale=self.scale.next();self.send(Command::Scale(self.scale));self.notify("Playback scale",format!("{}; decoded source data is unchanged",self.scale.label()),false);},
        "home"=>self.navigate(expand_home("~")),"up"=>if let Some(p)=self.browser.directory.parent(){self.navigate(p.to_path_buf());},
        "refresh"=>if let Err(e)=self.browser.refresh(){self.notify("Cannot refresh",e,true);},
        "page_previous"=>self.browser.turn(-1),"page_next"=>self.browser.turn(1),
        "open"=>self.selected(false),"play_selected"=>self.selected(true),"path_go"=>self.submit_path(),
        "path_input"=>{self.path_edit=self.browser.directory.to_string_lossy().into_owned();self.focus=Some("path");},
        "filter_input"=>self.focus=Some("filter"),
        "help"=>self.notify("Keyboard shortcuts","Space play/pause · arrows seek/volume · S stop · M mute · N/P next/previous · Esc dismiss".into(),false),
        n if n.starts_with("row_")=>if let Ok(row)=n[4..].parse::<usize>(){if let Some(i)=self.browser.row(row){let double=self.last_click.is_some_and(|(old,t)|old==i&&t.elapsed()<Duration::from_millis(450));self.browser.selected=Some(i);self.last_click=Some((i,Instant::now()));if double{self.selected(true);}}},
        n if n.starts_with("notice_dismiss_")=>if let Ok(i)=n[15..].parse::<usize>(){self.cards.remove(i);},
        _=>{}
    }
    }
    pub fn type_char(&mut self, c: char) {
        if let Some(field) = self.focus {
            if c == '\n' || c == '\r' {
                if field == "path" {
                    self.submit_path();
                } else {
                    self.focus = None;
                }
                return;
            }
            let text = if field == "path" {
                &mut self.path_edit
            } else {
                &mut self.filter_edit
            };
            if c == '\u{8}' || c == '\u{7f}' {
                text.pop();
            } else if !c.is_control() && text.len() + c.len_utf8() <= 4096 {
                text.push(c);
            }
            if field == "filter" {
                self.browser.filter = self.filter_edit.clone();
                self.browser.page = 0;
            }
        } else {
            match c {
                ' ' => self.activate("play"),
                's' | 'S' => self.activate("stop"),
                'm' | 'M' => self.activate("mute"),
                'n' | 'N' => self.activate("next"),
                'p' | 'P' => self.activate("previous"),
                '?' => self.activate("help"),
                _ => {}
            }
        }
    }
}
pub fn expand_home(text: &str) -> PathBuf {
    if text == "~" {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"))
    } else if let Some(tail) = text.strip_prefix("~/") {
        expand_home("~").join(tail)
    } else {
        PathBuf::from(text)
    }
}
pub fn time_label(frame: u64, rate: u32) -> String {
    let seconds = frame / u64::from(rate.max(1));
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            (seconds / 60) % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}
