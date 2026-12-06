//! Stock window-control rasters from Goya's `assets/window-controls`
//! library (GY-GVI/0 inventories, CC0-1.0).
//!
//! The player's presenter draws rects and text only, so each set's vector
//! geometry is decoded with `goya-gvi`, rendered with Goya's reference
//! rasterizer (the GIR conformance oracle) into straight-alpha RGBA tiles,
//! and composited over the title-bar buttons through the presenter's RGBA
//! layer. If the library is missing or an asset refuses to open, `load`
//! returns `None` and the caller falls back to the text glyphs.

use std::path::PathBuf;

use goya_graphics_ir::reference::{render, RenderLimits};
use goya_gvi::{stored_parent, GviLimits, Inventory};

/// Set chosen for the player: rounded-square badges whose maximize green
/// (`#60b39b`) is the closest stock colour to the chroma theme anchor.
const SET: &str = "squircle";
/// Cell order inside a stock set, per `assets/window-controls/README.md`.
pub const CONTROLS: [&str; 3] = ["minimize", "maximize", "close"];
/// Tile edge in pixels; the assets are authored on a 24×24 viewBox.
pub const TILE: u32 = 24;

pub struct StockControls {
    /// Straight-alpha RGBA tiles in `CONTROLS` order, `TILE*TILE*4` bytes each.
    pub tiles: Vec<Vec<u8>>,
}

impl StockControls {
    /// Decode and rasterize the stock set; `None` when the library is
    /// unavailable or an asset is refused (the caller falls back to text).
    pub fn load() -> Option<StockControls> {
        let path =
            PathBuf::from("/home/sal/goya/assets/window-controls").join(format!("{SET}.gvi"));
        let bytes = std::fs::read(&path).ok()?;
        let limits = GviLimits::default();
        let (_parent, binding) = stored_parent(&bytes, &limits).ok()?;
        let inv = Inventory::open(&bytes, &binding, &limits).ok()?;
        let paths = inv.decode_geometry().ok()?;
        let mut tiles = Vec::new();
        for (cell, control) in CONTROLS.iter().enumerate() {
            let state = inv.state(&[("control", control)]).ok()?;
            let projection = inv.resolve(&state).ok()?;
            let drawing = projection.drawing(&paths);
            tiles.push(crop_cell(&drawing, cell)?);
        }
        Some(StockControls { tiles })
    }

    /// Tile index for a window-control node name.
    pub fn index(name: &str) -> Option<usize> {
        CONTROLS.iter().position(|c| *c == name)
    }
}

/// Render a state's drawing and crop its 24×24 cell. GIR geometry is
/// 16.16 fixed-point, so `px_per_pt = 1000/65536` maps one fixed-point
/// unit to one device pixel; the cells sit side by side on a 72×24 canvas.
fn crop_cell(drawing: &goya_graphics_ir::Drawing, cell: usize) -> Option<Vec<u8>> {
    let px_per_pt = 1000.0 / f64::from(goya_graphics_ir::FIXED_ONE);
    let image = render(drawing, px_per_pt, &RenderLimits::default()).ok()?;
    if image.width < TILE * (cell as u32 + 1) || image.height < TILE {
        return None;
    }
    let x0 = TILE * cell as u32;
    let mut tile = Vec::with_capacity((TILE * TILE * 4) as usize);
    for y in 0..TILE {
        let row = ((y * image.width + x0) * 4) as usize;
        tile.extend_from_slice(&image.rgba[row..row + (TILE * 4) as usize]);
    }
    Some(tile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_set_decodes_and_rasterizes() {
        let Some(stock) = StockControls::load() else {
            // The goya checkout is a build-time path dependency; its asset
            // library must be present in this workspace.
            panic!("stock window-control library did not load");
        };
        assert_eq!(stock.tiles.len(), CONTROLS.len());
        for tile in &stock.tiles {
            assert_eq!(tile.len(), (TILE * TILE * 4) as usize);
            assert!(tile.chunks(4).any(|p| p[3] > 0), "control raster is empty");
        }
        // Each tile must show both layers: the bright badge fill and the
        // dark glyph stroke on top of it. The stroke is ~1.65px wide, so
        // its colour channels stay exact under straight alpha even where
        // coverage never reaches a full pixel.
        for name in CONTROLS {
            let tile = &stock.tiles[StockControls::index(name).unwrap()];
            let bright = tile
                .chunks(4)
                .any(|p| p[3] > 200 && u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]) > 300);
            let dark = tile
                .chunks(4)
                .any(|p| p[3] > 100 && u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]) < 250);
            assert!(bright, "{name}: badge fill did not rasterize");
            assert!(dark, "{name}: glyph stroke did not rasterize");
        }
        // Cell order: the close badge is the red one.
        let close = &stock.tiles[StockControls::index("close").unwrap()];
        let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
        for p in close.chunks(4) {
            r += u64::from(p[0]) * u64::from(p[3]);
            g += u64::from(p[1]) * u64::from(p[3]);
            b += u64::from(p[2]) * u64::from(p[3]);
        }
        assert!(r > g && r > b, "close badge is not red-dominant");
    }
}
