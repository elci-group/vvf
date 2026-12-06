//! Native VVFA audio player. The GSSH/4-live scenes own the complete interface.
#![forbid(unsafe_code)]
#[cfg(test)]
#[path = "../tests/acceptance.rs"]
mod acceptance;
mod admission;
mod engine;
mod model;
mod stock;
mod theme;
mod ui;

use std::path::PathBuf;
use std::time::{Duration, Instant};

fn main() {
    if let Err(error) = run() {
        eprintln!("vvfa-player: {error}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), String> {
    let mut file = None;
    let mut scene_dir = None;
    let mut directory = None;
    let mut check = false;
    let mut smoke = false;
    let mut smoke_seconds = 1u64;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" => {
                println!("vvfa-player {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--help" | "-h" => {
                println!("VVFA Audio · native Goya player\n\nvvfa-player [track.vvfa] [--directory PATH] [--scenes DIRECTORY]\nvvfa-player --check [track.vvfa]\nvvfa-player --smoke-audio track.vvfa\n\nThe normal window opens paused. --check validates the scenes and all audio blocks without opening a device. --smoke-audio exercises one second of PipeWire playback at zero volume.");
                return Ok(());
            }
            "--scenes" => {
                scene_dir = Some(PathBuf::from(
                    args.next().ok_or("--scenes needs a directory")?,
                ))
            }
            "--directory" => {
                directory = Some(model::expand_home(
                    &args.next().ok_or("--directory needs a path")?,
                ))
            }
            "--check" => check = true,
            "--smoke-audio" => smoke = true,
            "--smoke-seconds" => {
                smoke_seconds = args
                    .next()
                    .ok_or("--smoke-seconds requires 1..60")?
                    .parse()
                    .map_err(|_| "--smoke-seconds requires 1..60")?;
                if !(1..=60).contains(&smoke_seconds) {
                    return Err("--smoke-seconds requires 1..60".into());
                }
            }
            _ if arg.starts_with('-') => return Err(format!("Unknown option: {arg}")),
            _ => {
                if file.is_some() {
                    return Err("Open one initial VVFA file at a time".into());
                }
                file = Some(model::expand_home(&arg));
            }
        }
    }
    let installed = model::expand_home("~/.gscene/vvfa-player");
    let scene_dir = scene_dir.or_else(|| {
        installed
            .join("player.gscene")
            .is_file()
            .then_some(installed)
    });
    let scenes = ui::Scenes::load(scene_dir.as_deref())?;
    scenes.check()?;
    if check {
        if let Some(path) = file {
            let mut track = engine::Track::open(&path)?;
            let header = track.header;
            let mut frame = 0;
            while frame < header.frames {
                let count = (header.frames - frame).min(4096) as u32;
                track.frames(frame, count)?;
                frame += u64::from(count);
            }
            println!("PASS: strict GSSH/4-live scenes, controls, cards; decoded {frame} frames at {} Hz, {} channels",header.rate,header.channels);
        } else {
            println!("PASS: strict GSSH/4-live player and notification scenes; all authored controls present");
        }
        return Ok(());
    }
    let directory = directory
        .or_else(|| {
            file.as_ref()
                .and_then(|p| p.parent())
                .filter(|p| !p.as_os_str().is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| model::expand_home("~"));
    let mut app = model::App::new(directory)?;
    if smoke {
        let path = file.ok_or("--smoke-audio needs a .vvfa file")?;
        app.send(engine::Command::Volume(0.));
        app.load(path, true);
        let deadline = Instant::now() + Duration::from_secs(smoke_seconds + 5);
        let mut progressed = false;
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            app.tick();
            if let Some(n) = app.snapshot.notice.as_ref() {
                if n.error {
                    return Err(n.message.clone());
                }
            }
            if app.snapshot.header.is_some_and(|h| {
                app.snapshot.position >= (u64::from(h.rate) * smoke_seconds).min(h.frames)
            }) {
                progressed = true;
                break;
            }
        }
        app.send(engine::Command::Pause);
        if !progressed {
            return Err("Audio output did not advance within the playback deadline".into());
        }
        println!(
            "PASS: native VVFA block decode -> float stereo -> PipeWire; {smoke_seconds} second(s) at zero volume"
        );
        return Ok(());
    }
    if let Some(path) = file {
        // A track named on the command line starts playing; the explorer
        // still opens paused ("Open selected") so browsing stays non-intrusive.
        app.load(path, true);
    }
    ui::run(app, scenes)
}
