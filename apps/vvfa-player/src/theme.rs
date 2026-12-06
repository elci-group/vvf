//! GY-CHROMA/1 derived presentation palette for the player.
//!
//! The scenes stay the admitted colour source; this module is the runtime
//! theme layer that replaces the hand-picked hex values with a coherent
//! OKLCH-derived palette whose foreground pairs are WCAG-AA checked by
//! goya-chroma itself. Resolution is a pure function of the theme — no
//! time, environment or RNG dependence.

use goya_chroma::{
    aa_ratio, palette, Polarity, PropertyRelation, Rgb8, Theme, ThemeRole, WcagLevel,
};

/// Resolved player palette in 0xRRGGBB form.
pub struct Palette {
    pub bg: u32,
    pub fg: u32,
    pub muted: u32,
    pub accent: u32,
    pub border: u32,
    pub err: u32,
    /// Derived surfaces (deterministic blends of the chroma roles).
    pub panel: u32,
    pub button: u32,
    pub input: u32,
    pub card: u32,
    pub danger_card: u32,
    pub row: u32,
    pub row_alt: u32,
    pub selected: u32,
    pub accent_deep: u32,
}

fn mix(a: Rgb8, b: Rgb8, t: f64) -> Rgb8 {
    Rgb8 {
        r: (a.r as f64 + (b.r as f64 - a.r as f64) * t).round() as u8,
        g: (a.g as f64 + (b.g as f64 - a.g as f64) * t).round() as u8,
        b: (a.b as f64 + (b.b as f64 - a.b as f64) * t).round() as u8,
    }
}
fn hex(c: Rgb8) -> u32 {
    (u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b)
}

/// Blend `c` toward `fg` until it reaches WCAG AA against `bg` (bounded
/// deterministic search; never lightens past the foreground itself).
fn lift_to_aa(c: Rgb8, bg: Rgb8, fg: Rgb8) -> Rgb8 {
    let mut candidate = c;
    for step in 1..=10 {
        if aa_ratio(candidate, bg) >= 4.5 {
            return candidate;
        }
        candidate = mix(c, fg, f64::from(step) / 10.);
    }
    if aa_ratio(candidate, bg) >= 4.5 {
        candidate
    } else {
        fg
    }
}

/// The player theme: brand-locked teal anchor, near-neutral dark surface.
pub fn theme() -> Theme {
    Theme {
        anchor: goya_chroma::srgb_to_oklch(Rgb8::new(0x67, 0xe8, 0xcf)),
        harmony: goya_chroma::Harmony::NeutralDominant,
        surface: ThemeRole {
            lightness: PropertyRelation::Polar(0.62),
            chroma: PropertyRelation::Scale(0.14),
            ..ThemeRole::default()
        },
        foreground: ThemeRole {
            lightness: PropertyRelation::Polar(-0.55),
            contrast: Some(WcagLevel::AA),
            ..ThemeRole::default()
        },
        accent: ThemeRole {
            lightness: PropertyRelation::Absolute,
            brand_lock: true,
            ..ThemeRole::default()
        },
        border: ThemeRole {
            lightness: PropertyRelation::Polar(0.10),
            opacity: 0.65,
            ..ThemeRole::default()
        },
    }
}

/// Resolve the palette. The theme is contradictory if this fails; the
/// failure is a programming error, not a runtime condition.
pub fn resolve() -> Palette {
    let derived = palette(&theme(), Polarity::Dark).expect("player theme resolves");
    let bg = derived.bg;
    let fg = derived.fg;
    let accent = derived.accent;
    // goya-chroma enforces AA for foreground roles but ships `muted` as a
    // fixed 55% blend; secondary text still gets lifted to AA here.
    let muted = lift_to_aa(derived.muted, bg, fg);
    Palette {
        bg: hex(bg),
        fg: hex(fg),
        muted: hex(muted),
        accent: hex(accent),
        border: hex(derived.border),
        err: hex(derived.err),
        panel: hex(mix(bg, fg, 0.045)),
        button: hex(mix(bg, fg, 0.10)),
        input: hex(mix(bg, fg, 0.08)),
        card: hex(mix(bg, derived.ok, 0.10)),
        danger_card: hex(mix(bg, derived.err, 0.22)),
        row: hex(mix(bg, fg, 0.055)),
        row_alt: hex(mix(bg, fg, 0.025)),
        selected: hex(mix(bg, accent, 0.30)),
        accent_deep: hex(mix(bg, accent, 0.22)),
    }
}

impl Palette {
    /// Presentation colour for one scene element. `authored` is the scene's
    /// own fill, used only for elements the theme does not stage.
    pub fn fill_for(&self, name: &str, authored: Option<u32>) -> Option<u32> {
        Some(match name {
            "window" => self.bg,
            "header" | "explorer_panel" | "art_panel" => self.panel,
            "close" => self.err,
            "play" | "path_go" | "play_pulse" | "timeline_knob" | "timeline_fill"
            | "volume_fill" => self.accent_deep,
            "timeline" | "volume" => self.border,
            "path_input" | "filter_input" => self.input,
            "brand" | "explorer_title" | "art_mark" | "now_title" | "status" => self.accent,
            "subtitle" | "explorer_hint" | "track_info" | "time_elapsed" | "time_duration"
            | "page_label" | "volume_label" | "art_caption" => self.muted,
            "track_title" => self.fg,
            "notice_bg_0" | "notice_bg_1" | "notice_bg_2" => self.card,
            n if n.starts_with("vis_") => self.accent,
            "stop" | "previous" | "next" | "back" | "forward" | "mute" | "repeat" | "shuffle"
            | "scale" | "home" | "up" | "refresh" | "page_previous" | "page_next" | "open"
            | "play_selected" | "help" | "minimize" | "maximize" | "notice_dismiss_0"
            | "notice_dismiss_1" | "notice_dismiss_2" => self.button,
            n if n.starts_with("row_") => {
                let row: usize = n[4..].parse().unwrap_or(0);
                if row.is_multiple_of(2) {
                    self.row
                } else {
                    self.row_alt
                }
            }
            _ => return authored,
        })
    }
    /// Error notification cards take the danger blend.
    pub fn error_card(&self) -> u32 {
        self.danger_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_is_deterministic_and_aa_checked() {
        let a = resolve();
        let b = resolve();
        assert_eq!(a.bg, b.bg);
        assert_eq!(a.accent, b.accent);
        // goya-chroma enforces AA on the fg/bg pair during resolution;
        // assert it independently so a theme edit cannot silently regress.
        let to_rgb = |h: u32| Rgb8 {
            r: (h >> 16) as u8,
            g: (h >> 8) as u8,
            b: h as u8,
        };
        assert!(aa_ratio(to_rgb(a.fg), to_rgb(a.bg)) >= 4.5);
        assert!(aa_ratio(to_rgb(a.muted), to_rgb(a.bg)) >= 4.5);
        assert_ne!(a.button, a.bg, "buttons must read as distinct surfaces");
        assert_ne!(a.selected, a.row, "selection must be visible");
    }

    #[test]
    fn every_staged_element_has_a_colour() {
        let p = resolve();
        for name in [
            "window",
            "header",
            "play",
            "close",
            "stop",
            "timeline",
            "timeline_fill",
            "timeline_knob",
            "play_pulse",
            "volume",
            "volume_fill",
            "path_input",
            "filter_input",
            "brand",
            "track_title",
            "track_info",
            "row_0",
            "row_1",
            "notice_bg_0",
            "page_previous",
            "help",
            "art_mark",
        ] {
            assert!(p.fill_for(name, None).is_some(), "{name} unstaged");
        }
        // Unknown elements keep their authored scene colour.
        assert_eq!(p.fill_for("something_new", Some(0x123456)), Some(0x123456));
    }
}
