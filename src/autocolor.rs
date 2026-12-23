//! Auto color: recolor installed web apps' icons to the
//! active Noctalia theme, automatically, as the theme changes.
//!
//! The recolor method is a faithful port of AKSprayPaint's
//! (Gabriel's `akspraypaint` CLI, Akinus21/akspraypaint —
//! the engine behind the SprayPaint Noctalia plugin):
//!
//! - The palette is Noctalia's own, parsed from
//!   `~/.config/noctalia/colors.json` (the same file
//!   SprayPaint's watcher reads), into the seven slots
//!   primary / on_primary / surface / on_surface /
//!   surface_variant / on_surface_variant / error.
//! - The theme NAME comes from
//!   `~/.local/state/noctalia/settings.toml` (source →
//!   builtin / community_palette / custom_palette key),
//!   sanitized the way akspraypaint sanitizes it (spaces to
//!   underscores); it names the per-theme storage folder.
//! - Raster icons are recolored with AKSprayPaint
//!   v0.0.141's recolor method (recolor::recolor_wallpaper):
//!   a palette-to-palette recolor. The icon's own color
//!   scheme is extracted (weighted k-means in Oklab over a
//!   quantized histogram, deterministic), each source color
//!   is paired with a theme color by role (lightness first,
//!   chroma next, hue as tiebreak; neutrals pair only with
//!   theme neutrals), the paired theme color is relit to
//!   the source color's lightness with chroma bounded
//!   relative to the source's, and every pixel is remapped
//!   through the anchors as a smooth displacement field —
//!   the pixel keeps its offset from its anchor region
//!   (shading, texture, gradients) while the region's base
//!   color becomes the theme color outright. Black and
//!   white are pinned by synthetic anchors. (v0.0.140's
//!   relative delta transfer only tinted — hue rotated by
//!   the mean anchor delta, colors never became the
//!   theme's; v0.0.139's absolute mapping reassigned
//!   lightness from the palette and destroyed brightness.
//!   Do not re-port from either.) Ingot adds alpha
//!   preservation, which the RGB-only original does not
//!   need.
//! - NEVER recolor a recolor: SprayPaint marks its own
//!   outputs with a `-spraypaint` filename suffix and never
//!   feeds them back in (its guard for that was once broken
//!   and outputs degraded over ~20 generations). Ingot's
//!   equivalent rule is structural: recolors are always
//!   made from the stored original in `originals/`, never
//!   from the currently installed icon when that icon is
//!   one of our own recolors (detected by hash in apply()).
//! - SVG icons are recolored with akspraypaint's SVG
//!   method: every fill/stroke/stop-color hex is mapped to
//!   the nearest theme slot in OKLCH and rewritten.
//!
//! Storage (all under Ingot's resource dir,
//! `~/.local/share/ingot/`):
//!
//! - `icon-pack/` — the bundled Niello Icons pack.
//! - `originals/<slug>.png|svg` — each app's original icon,
//!   captured before any recolor; recolors are always made
//!   FROM the original, and turning auto color off installs
//!   the originals back. Originals are never overwritten by
//!   a recolor.
//! - `recolored/<Theme_Name>/<slug>.png|svg` — the
//!   recolored variants, one folder per theme name.
//! - `autocolor.toml` — the toggle state, the last applied
//!   theme, and per-app bookkeeping (hashes of the stored
//!   original and of the currently applied recolor, so a
//!   manual icon edit is detected and becomes the new
//!   original).
//!
//! While the toggle is on, a systemd user path unit watches
//! colors.json and the state settings.toml (the same two
//! triggers SprayPaint watches) and runs
//! `ingot autocolor apply`, so theme changes recolor the
//! icons even when Ingot's window is closed. Ingot's GUI
//! also applies on startup when the theme has moved on.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::core::{self, IconKind};

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

/// Ingot's resource directory: `~/.local/share/ingot`.
pub fn resources_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("~/.local/share"))
        .join("ingot")
}

/// Where the bundled Niello Icons pack lives once installed.
pub fn pack_dir() -> PathBuf {
    resources_dir().join("icon-pack")
}

fn originals_dir() -> PathBuf {
    resources_dir().join("originals")
}

fn recolored_dir(theme_name: &str) -> PathBuf {
    resources_dir().join("recolored").join(theme_name)
}

fn state_file() -> PathBuf {
    resources_dir().join("autocolor.toml")
}

fn colors_json_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("noctalia")
        .join("colors.json")
}

fn noctalia_state_settings() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("~"))
        .join(".local")
        .join("state")
        .join("noctalia")
        .join("settings.toml")
}

/// Noctalia detection: the shell's config directory and its
/// rendered palette file. colors.json is the feature's data
/// source (the palette), so its presence is the meaningful
/// signal — a Noctalia install that has never rendered it
/// has no theme to recolor to.
pub fn noctalia_detected() -> bool {
    let config_dir = dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("noctalia");
    config_dir.is_dir() && colors_json_path().is_file()
}

// ---------------------------------------------------------------------------
// Theme: palette + name (ports of akspraypaint's
// parse_theme and get_current_theme_name)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoctaliaTheme {
    pub primary: [u8; 3],
    pub on_primary: [u8; 3],
    pub surface: [u8; 3],
    pub on_surface: [u8; 3],
    pub surface_variant: [u8; 3],
    pub on_surface_variant: [u8; 3],
    pub error: [u8; 3],
}

impl NoctaliaTheme {
    pub fn palette(&self) -> Vec<[u8; 3]> {
        vec![
            self.primary,
            self.on_primary,
            self.surface,
            self.on_surface,
            self.surface_variant,
            self.on_surface_variant,
        ]
    }
}

#[derive(Debug, Deserialize)]
struct RawColorsFlat {
    #[serde(rename = "mPrimary")]
    primary: Option<String>,
    #[serde(rename = "mOnPrimary")]
    on_primary: Option<String>,
    #[serde(rename = "mSurface")]
    surface: Option<String>,
    #[serde(rename = "mOnSurface")]
    on_surface: Option<String>,
    #[serde(rename = "mSurfaceVariant")]
    surface_variant: Option<String>,
    #[serde(rename = "mOnSurfaceVariant")]
    on_surface_variant: Option<String>,
    #[serde(rename = "mError")]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawColorsV5 {
    dark: Option<RawColorsFlat>,
    light: Option<RawColorsFlat>,
}

fn parse_hex_color(hex: &str) -> Option<[u8; 3]> {
    let hex = hex.strip_prefix('#')?;
    let (r, g, b) = match hex.len() {
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            (r, g, b)
        }
        8 => {
            let _a = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let r = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let g = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let b = u8::from_str_radix(&hex[6..8], 16).ok()?;
            (r, g, b)
        }
        _ => return None,
    };
    Some([r, g, b])
}

fn colors_from_raw(raw: &RawColorsFlat) -> Option<NoctaliaTheme> {
    Some(NoctaliaTheme {
        primary: parse_hex_color(raw.primary.as_deref()?)?,
        on_primary: parse_hex_color(raw.on_primary.as_deref()?)?,
        surface: parse_hex_color(raw.surface.as_deref()?)?,
        on_surface: parse_hex_color(raw.on_surface.as_deref()?)?,
        surface_variant: parse_hex_color(raw.surface_variant.as_deref()?)?,
        on_surface_variant: parse_hex_color(raw.on_surface_variant.as_deref()?)?,
        error: parse_hex_color(raw.error.as_deref()?)?,
    })
}

/// Parse a colors.json body into the theme palette
/// (akspraypaint's parse_theme: v5 dark/light wrapper first,
/// then the flat form).
pub fn parse_theme(content: &str) -> Option<NoctaliaTheme> {
    if let Ok(v5) = serde_json::from_str::<RawColorsV5>(content) {
        if let Some(ref dark) = v5.dark {
            if let Some(theme) = colors_from_raw(dark) {
                return Some(theme);
            }
        }
        if let Some(ref light) = v5.light {
            if let Some(theme) = colors_from_raw(light) {
                return Some(theme);
            }
        }
    }
    if let Ok(flat) = serde_json::from_str::<RawColorsFlat>(content) {
        return colors_from_raw(&flat);
    }
    None
}

/// The active theme's palette, from colors.json.
pub fn read_theme() -> Result<NoctaliaTheme, String> {
    let content = std::fs::read_to_string(colors_json_path()).map_err(|e| {
        format!(
            "cannot read {}: {} (is the Noctalia palette rendered?)",
            colors_json_path().display(),
            e
        )
    })?;
    parse_theme(&content).ok_or_else(|| "cannot parse the Noctalia palette".to_string())
}

/// Extract a string value for a top-level key from TOML
/// content (akspraypaint's extract_toml_string).
fn extract_toml_string(content: &str, key: &str) -> Option<String> {
    for line in content.lines() {
        let line = line.trim();
        if !line.starts_with(key) {
            continue;
        }
        let rest = &line[key.len()..];
        let rest = rest.trim_start();
        if !rest.starts_with('=') {
            continue;
        }
        let rest = rest[1..].trim();
        let val = rest.trim_matches('"').trim_matches('\'');
        return Some(val.to_string());
    }
    None
}

/// The current Noctalia theme name, resolved and sanitized
/// the way akspraypaint does it (source → the key holding
/// the theme name; spaces become underscores), with the
/// source vocabulary corrected for Noctalia v5 (see below).
pub fn current_theme_name() -> Result<String, String> {
    let path = noctalia_state_settings();
    let content = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    Ok(theme_name_from_settings(&content))
}

fn theme_name_from_settings(content: &str) -> String {
    let source = extract_toml_string(content, "source").unwrap_or_else(|| "custom".to_string());
    // Noctalia v5 writes source as "builtin" / "community" /
    // "custom" / "wallpaper" (verified against the live
    // settings.toml and `noctalia msg color-scheme-get`).
    // akspraypaint's match arms expect "community_palette",
    // which v5 never writes, so its name resolution falls
    // through to custom_palette for community themes; the
    // arms here cover both vocabularies.
    let theme_name = match source.as_str() {
        "builtin" => extract_toml_string(content, "builtin"),
        "community" | "community_palette" => extract_toml_string(content, "community_palette"),
        _ => extract_toml_string(content, "custom_palette"),
    }
    .unwrap_or_else(|| "Custom".to_string());
    theme_name.split_whitespace().collect::<Vec<_>>().join("_")
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EntryState {
    /// sha256 of the stored original icon file.
    pub original_sha: String,
    /// "svg" or "png" — the stored original's form.
    pub kind: String,
    /// sha256 of the recolor currently installed, if any.
    #[serde(default)]
    pub applied_sha: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AutoColorState {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub applied_theme: Option<String>,
    #[serde(default)]
    pub entries: BTreeMap<String, EntryState>,
}

pub fn load_state() -> AutoColorState {
    let Ok(text) = std::fs::read_to_string(state_file()) else {
        return AutoColorState::default();
    };
    toml::from_str(&text).unwrap_or_default()
}

fn save_state(state: &AutoColorState) -> Result<(), String> {
    let dir = resources_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    let text =
        toml::to_string_pretty(state).map_err(|e| format!("cannot serialize state: {}", e))?;
    std::fs::write(state_file(), text).map_err(|e| format!("cannot write state: {}", e))
}

pub fn is_enabled() -> bool {
    load_state().enabled
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect()
}

fn kind_ext(kind: &IconKind) -> &'static str {
    if *kind == IconKind::Svg {
        "svg"
    } else {
        "png"
    }
}

fn original_path(slug: &str, kind: &str) -> PathBuf {
    originals_dir().join(format!("{}.{}", slug, kind))
}

fn recolored_path(theme_name: &str, slug: &str, kind: &str) -> PathBuf {
    recolored_dir(theme_name).join(format!("{}.{}", slug, kind))
}

/// Store a recolored variant in its theme folder.
///
/// Storage contract (explicit, tested): exactly ONE file
/// per entry per theme folder, at a deterministic path
/// derived only from the entry's slug — never from a
/// timestamp or generation counter. Storing again for the
/// same entry and theme OVERWRITES that file in place, so
/// theme folders can never accumulate duplicate or
/// generation-suffixed copies of the same icon. (The
/// SprayPaint cascade is the failure mode this avoids:
/// thousands of repetitive output files.) Deleting an
/// entry removes its per-theme files with it (see
/// forget()).
fn store_recolored(
    theme_name: &str,
    slug: &str,
    ext: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let dir = recolored_dir(theme_name);
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    let path = recolored_path(theme_name, slug, ext);
    std::fs::write(&path, bytes).map_err(|e| format!("cannot store recolored icon: {}", e))?;
    Ok(path)
}

// ---------------------------------------------------------------------------
// Raster recolor — AKSprayPaint v0.0.141's palette-to-palette
// method (utils/recolor.rs recolor_wallpaper, ported
// faithfully: extract the image's own scheme, pair clusters
// to theme slots by role, relight targets to source
// lightness, remap through a smooth displacement field;
// neutrals and extremes pinned)
// ---------------------------------------------------------------------------

mod raster {
    use super::NoctaliaTheme;
    use image::{Rgb, RgbImage};
    use palette::{FromColor, IntoColor, Oklab, OklabHue, Oklch, Srgb};

    pub const EPSILON: f32 = 1e-6;

    pub fn rgb_to_oklch(p: &Rgb<u8>) -> Oklch<f32> {
        let s = Srgb::new(
            p[0] as f32 / 255.0,
            p[1] as f32 / 255.0,
            p[2] as f32 / 255.0,
        );
        Oklch::from_color(s.into_linear())
    }

    pub fn rgb_array_to_oklch(c: [u8; 3]) -> Oklch<f32> {
        rgb_to_oklch(&Rgb(c))
    }

    pub fn oklch_to_rgb(c: &Oklch<f32>) -> Rgb<u8> {
        let linear: palette::LinSrgb<f32> = (*c).into_color();
        let s: Srgb<f32> = linear.into_encoding();
        Rgb([
            (s.red * 255.0).round().clamp(0.0, 255.0) as u8,
            (s.green * 255.0).round().clamp(0.0, 255.0) as u8,
            (s.blue * 255.0).round().clamp(0.0, 255.0) as u8,
        ])
    }

    fn hue_to_ab(chroma: f32, hue: OklabHue<f32>) -> (f32, f32) {
        let r = hue.into_radians();
        (chroma * r.cos(), chroma * r.sin())
    }

    pub fn hue_dist(a: OklabHue<f32>, b: OklabHue<f32>) -> f32 {
        let diff = (a.into_degrees() - b.into_degrees()).abs() % 360.0;
        if diff > 180.0 {
            360.0 - diff
        } else {
            diff
        }
    }

    /// Degrees between two hues (used by the SVG module).
    pub fn hue_distance(a: f32, b: f32) -> f32 {
        let diff = (a - b).abs() % 360.0;
        if diff > 180.0 {
            360.0 - diff
        } else {
            diff
        }
    }

    fn oklch_dist(a: &Oklch<f32>, b: &Oklch<f32>) -> f32 {
        let (aa, ab) = hue_to_ab(a.chroma, a.hue);
        let (ba, bb) = hue_to_ab(b.chroma, b.hue);
        let dl = a.l - b.l;
        ((dl * dl) + (aa - ba).powi(2) + (ab - bb).powi(2)).sqrt()
    }

    /// Oklch -> linear sRGB with the standard Oklab matrices,
    /// WITHOUT any clamping. (palette 0.7 silently clamps
    /// negative linear channels in its Oklab -> LinSrgb
    /// conversion, so a gamut test built on it reports false
    /// passes; the matrix constants are the canonical ones,
    /// as in AKSprayPaint v0.0.140.)
    fn oklch_to_lin_srgb(c: &Oklch<f32>) -> (f32, f32, f32) {
        let (a, b) = hue_to_ab(c.chroma, c.hue);
        let l_ = c.l + 0.396_337_78 * a + 0.215_803_76 * b;
        let m_ = c.l - 0.105_561_35 * a - 0.063_854_17 * b;
        let s_ = c.l - 0.089_484_18 * a - 1.291_485_5 * b;
        let (l, m, s) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
        (
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_93 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        )
    }

    fn in_srgb_gamut(c: &Oklch<f32>) -> bool {
        let (r, g, b) = oklch_to_lin_srgb(c);
        [r, g, b].iter().all(|&v| (0.0..=1.0).contains(&v))
    }

    /// Reduce chroma until the color fits the sRGB gamut,
    /// keeping lightness and hue exact.
    fn gamut_clamp(c: Oklch<f32>) -> Oklch<f32> {
        if in_srgb_gamut(&c) {
            return c;
        }
        let (mut lo, mut hi) = (0.0f32, c.chroma);
        for _ in 0..16 {
            let mid = (lo + hi) / 2.0;
            if in_srgb_gamut(&Oklch { chroma: mid, ..c }) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Oklch { chroma: lo, ..c }
    }

    // -----------------------------------------------------------------
    // Source palette extraction: weighted k-means in Oklab
    // (AKSprayPaint v0.0.141 extract_source_palette)
    // -----------------------------------------------------------------

    /// Number of dominant colors extracted from the source image.
    const PALETTE_COLORS: usize = 14;
    /// Extraction works on a copy downscaled to at most this
    /// many pixels on its long edge — clustering does not need
    /// full resolution.
    const EXTRACT_MAX_DIM: u32 = 256;
    /// Oklab histogram quantization for clustering (bins per unit).
    const HISTOGRAM_BIN_SCALE: f32 = 48.0;
    const KMEANS_MAX_ITERS: usize = 100;

    /// A source color counts as neutral below this chroma, and
    /// may then only pair with a theme color below
    /// NEUTRAL_TARGET_CHROMA.
    const NEUTRAL_SOURCE_CHROMA: f32 = 0.03;
    const NEUTRAL_TARGET_CHROMA: f32 = 0.09;

    /// Pairing cost weights: lightness first (structure/role),
    /// chroma second, hue only as a gated tiebreak.
    const COST_W_LIGHTNESS: f32 = 1.0;
    const COST_W_CHROMA: f32 = 0.5;
    const COST_W_HUE: f32 = 0.3;

    /// Bounds on how far a target anchor's chroma may move
    /// relative to the source anchor's own chroma: out_chroma
    /// is clamped into [RATIO_MIN * src - MIN_SLACK,
    /// RATIO_MAX * src + SLACK].
    pub const CHROMA_RATIO_MAX: f32 = 1.6;
    pub const CHROMA_RATIO_SLACK: f32 = 0.015;
    const CHROMA_RATIO_MIN: f32 = 0.55;
    const CHROMA_RATIO_MIN_SLACK: f32 = 0.01;

    /// Displacement field shape: weight = 1 / (dist² + FIELD_RADIUS²)^SHARPNESS.
    const FIELD_RADIUS: f32 = 0.04;
    const FIELD_SHARPNESS: f32 = 2.0;

    #[derive(Debug, Clone, Copy)]
    pub struct PaletteColor {
        pub lab: Oklab<f32>,
        pub weight: f32,
    }

    /// Quantized Oklab histogram bins: bin -> (sum L, sum a, sum b, count).
    type HistogramBins = std::collections::BTreeMap<(i32, i32, i32), (f64, f64, f64, u64)>;

    /// Deterministic RNG (xorshift64*) so extraction — and
    /// therefore the recolor — is reproducible.
    struct Rng(u64);

    impl Rng {
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn next_f32(&mut self) -> f32 {
            (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
        }
    }

    pub fn rgb_to_oklab(p: &Rgb<u8>) -> Oklab<f32> {
        let s = Srgb::new(
            p[0] as f32 / 255.0,
            p[1] as f32 / 255.0,
            p[2] as f32 / 255.0,
        );
        Oklab::from_color(s.into_linear())
    }

    fn oklab_dist2(a: &Oklab<f32>, b: &Oklab<f32>) -> f32 {
        let dl = a.l - b.l;
        let da = a.a - b.a;
        let db = a.b - b.b;
        dl * dl + da * da + db * db
    }

    /// Extract the image's own dominant colors: weighted
    /// k-means in Oklab over a quantized color histogram of a
    /// downscaled copy — its darks, lights, neutrals, and
    /// saturated accents as they actually are.
    pub fn extract_source_palette(input: &RgbImage) -> Vec<PaletteColor> {
        let (w, h) = input.dimensions();
        let small = if w.max(h) > EXTRACT_MAX_DIM {
            let scale = EXTRACT_MAX_DIM as f32 / w.max(h) as f32;
            let nw = ((w as f32 * scale).round() as u32).max(1);
            let nh = ((h as f32 * scale).round() as u32).max(1);
            image::imageops::resize(input, nw, nh, image::imageops::FilterType::Triangle)
        } else {
            input.clone()
        };

        // Quantized Oklab histogram: bin -> (sum L, sum a, sum b, count).
        // BTreeMap keeps iteration order deterministic.
        let mut bins: HistogramBins = std::collections::BTreeMap::new();
        for pixel in small.pixels() {
            let lab = rgb_to_oklab(pixel);
            let key = (
                (lab.l * HISTOGRAM_BIN_SCALE).round() as i32,
                (lab.a * HISTOGRAM_BIN_SCALE).round() as i32,
                (lab.b * HISTOGRAM_BIN_SCALE).round() as i32,
            );
            let e = bins.entry(key).or_insert((0.0, 0.0, 0.0, 0));
            e.0 += lab.l as f64;
            e.1 += lab.a as f64;
            e.2 += lab.b as f64;
            e.3 += 1;
        }
        if bins.is_empty() {
            return Vec::new();
        }

        let pts: Vec<Oklab<f32>> = bins
            .values()
            .map(|&(sl, sa, sb, n)| {
                let n = n as f64;
                Oklab {
                    l: (sl / n) as f32,
                    a: (sa / n) as f32,
                    b: (sb / n) as f32,
                }
            })
            .collect();
        let wts: Vec<f64> = bins.values().map(|&(_, _, _, n)| n as f64).collect();
        let total: f64 = wts.iter().sum();

        let k = PALETTE_COLORS.min(pts.len());
        let mut rng = Rng(0x853c_49e6_748f_ea9b);

        // k-means++ seeding, weighted by bin counts.
        let pick_weighted = |rng: &mut Rng, weights: &[f64]| -> usize {
            let sum: f64 = weights.iter().sum();
            let mut roll = rng.next_f32() as f64 * sum;
            for (i, w) in weights.iter().enumerate() {
                roll -= w;
                if roll <= 0.0 {
                    return i;
                }
            }
            weights.len() - 1
        };

        let mut centers: Vec<Oklab<f32>> = Vec::with_capacity(k);
        let first = pick_weighted(&mut rng, &wts);
        centers.push(pts[first]);
        let mut d2: Vec<f64> = pts
            .iter()
            .map(|p| oklab_dist2(p, &pts[first]) as f64)
            .collect();
        while centers.len() < k {
            let probs: Vec<f64> = d2.iter().zip(&wts).map(|(d, w)| d * w).collect();
            if probs.iter().sum::<f64>() <= 0.0 {
                break;
            }
            let idx = pick_weighted(&mut rng, &probs);
            centers.push(pts[idx]);
            for (i, p) in pts.iter().enumerate() {
                d2[i] = d2[i].min(oklab_dist2(p, &pts[idx]) as f64);
            }
        }

        // Lloyd's iterations, weighted.
        let mut cluster_weight = vec![0f64; centers.len()];
        for _ in 0..KMEANS_MAX_ITERS {
            let mut sums = vec![(0f64, 0f64, 0f64, 0f64); centers.len()];
            for (p, w) in pts.iter().zip(&wts) {
                let mut best = 0usize;
                let mut best_d = f32::MAX;
                for (j, c) in centers.iter().enumerate() {
                    let d = oklab_dist2(p, c);
                    if d < best_d {
                        best_d = d;
                        best = j;
                    }
                }
                let s = &mut sums[best];
                s.0 += p.l as f64 * w;
                s.1 += p.a as f64 * w;
                s.2 += p.b as f64 * w;
                s.3 += w;
            }
            let mut max_shift = 0f32;
            for (j, s) in sums.iter().enumerate() {
                cluster_weight[j] = s.3;
                if s.3 > 0.0 {
                    let new = Oklab {
                        l: (s.0 / s.3) as f32,
                        a: (s.1 / s.3) as f32,
                        b: (s.2 / s.3) as f32,
                    };
                    max_shift = max_shift.max(oklab_dist2(&new, &centers[j]).sqrt());
                    centers[j] = new;
                }
            }
            if max_shift < 1e-5 {
                break;
            }
        }

        let mut palette: Vec<PaletteColor> = centers
            .into_iter()
            .zip(&cluster_weight)
            .filter(|&(_, &w)| w > 0.0)
            .map(|(lab, &w)| PaletteColor {
                lab,
                weight: (w / total) as f32,
            })
            .collect();
        palette.sort_by(|a, b| b.weight.partial_cmp(&a.weight).unwrap());
        palette
    }

    // -----------------------------------------------------------------
    // Pairing and anchor construction
    // -----------------------------------------------------------------

    /// The theme colors a source color may pair with, in slot order.
    fn theme_targets(theme: &NoctaliaTheme) -> Vec<(&'static str, Oklch<f32>)> {
        vec![
            ("primary", rgb_to_oklch(&Rgb(theme.primary))),
            ("on_primary", rgb_to_oklch(&Rgb(theme.on_primary))),
            ("surface", rgb_to_oklch(&Rgb(theme.surface))),
            ("on_surface", rgb_to_oklch(&Rgb(theme.on_surface))),
            ("surface_variant", rgb_to_oklch(&Rgb(theme.surface_variant))),
            (
                "on_surface_variant",
                rgb_to_oklch(&Rgb(theme.on_surface_variant)),
            ),
            ("error", rgb_to_oklch(&Rgb(theme.error))),
        ]
    }

    /// Pair one source color with its theme color by role:
    /// lightness (structure) dominates, chroma difference is
    /// next, hue proximity breaks ties. Near-neutral sources
    /// only consider the theme's low-chroma colors, so they
    /// land on theme neutrals.
    fn pair_target(src: &Oklch<f32>, targets: &[(&'static str, Oklch<f32>)]) -> usize {
        let src_c = src.chroma;
        let neutral_only = src_c < NEUTRAL_SOURCE_CHROMA
            && targets
                .iter()
                .any(|(_, t)| t.chroma < NEUTRAL_TARGET_CHROMA);

        let mut best_idx = 0;
        let mut best_cost = f32::MAX;
        for (i, (_, tgt)) in targets.iter().enumerate() {
            if neutral_only && tgt.chroma >= NEUTRAL_TARGET_CHROMA {
                continue;
            }
            let dh = hue_dist(src.hue, tgt.hue) / 180.0;
            let gate = (src_c / 0.08).min(1.0) * (tgt.chroma / 0.08).min(1.0);
            let cost = COST_W_LIGHTNESS * (src.l - tgt.l).abs()
                + COST_W_CHROMA * (src_c - tgt.chroma).abs()
                + COST_W_HUE * dh * gate;
            if cost < best_cost {
                best_cost = cost;
                best_idx = i;
            }
        }
        best_idx
    }

    /// Move a theme color to the source anchor's lightness,
    /// along the theme color's own hue: the anchor target is
    /// the theme color itself, at the source's tonal position.
    /// Chroma is the target's, bounded relative to the
    /// source's own chroma, then gamut-fitted.
    fn relight_target(tgt: &Oklch<f32>, src: &PaletteColor) -> Oklab<f32> {
        let src_lch = Oklch::from_color(src.lab);
        let hi = CHROMA_RATIO_MAX * src_lch.chroma + CHROMA_RATIO_SLACK;
        let lo = (CHROMA_RATIO_MIN * src_lch.chroma - CHROMA_RATIO_MIN_SLACK).max(0.0);
        let chroma = tgt.chroma.clamp(lo, hi);
        let fitted = gamut_clamp(Oklch {
            l: src_lch.l,
            chroma,
            hue: tgt.hue,
        });
        Oklab::from_color(fitted)
    }

    /// Build the (source, target) anchor pairs for an image:
    /// one per extracted cluster, plus synthetic black→black
    /// and white→white anchors pinning the extremes.
    pub fn build_anchors(
        clusters: &[PaletteColor],
        theme: &NoctaliaTheme,
    ) -> Vec<(Oklab<f32>, Oklab<f32>)> {
        let targets = theme_targets(theme);
        let mut anchors: Vec<(Oklab<f32>, Oklab<f32>)> = Vec::with_capacity(clusters.len() + 2);

        for cluster in clusters {
            let src_lch = Oklch::from_color(cluster.lab);
            let idx = pair_target(&src_lch, &targets);
            let (_, tgt) = &targets[idx];
            let target = relight_target(tgt, cluster);
            anchors.push((cluster.lab, target));
        }

        // Pin the extremes: black stays black, white stays white.
        let black = Oklab {
            l: 0.0,
            a: 0.0,
            b: 0.0,
        };
        let white = Oklab {
            l: 1.0,
            a: 0.0,
            b: 0.0,
        };
        anchors.push((black, black));
        anchors.push((white, white));
        anchors
    }

    // -----------------------------------------------------------------
    // Transfer
    // -----------------------------------------------------------------

    /// Displace one pixel by the anchors' blended (target −
    /// source) delta in Oklab. The pixel's offset from its
    /// local anchor blend — its shading and texture within
    /// the region — is preserved; the region's base color
    /// becomes the theme color. The field is a smooth rational
    /// function of the input color, so gradients map to
    /// gradients.
    pub fn transfer_pixel(orig: Oklab<f32>, anchors: &[(Oklab<f32>, Oklab<f32>)]) -> Rgb<u8> {
        let mut total_w = 0.0f32;
        let mut dl = 0.0f32;
        let mut da = 0.0f32;
        let mut db = 0.0f32;

        for (src, tgt) in anchors {
            let d2 = oklab_dist2(&orig, src);
            let w = 1.0 / (d2 + FIELD_RADIUS * FIELD_RADIUS).powf(FIELD_SHARPNESS);
            total_w += w;
            dl += w * (tgt.l - src.l);
            da += w * (tgt.a - src.a);
            db += w * (tgt.b - src.b);
        }

        if total_w <= EPSILON {
            return oklch_to_rgb(&gamut_clamp(Oklch::from_color(orig)));
        }

        let out = Oklab {
            l: orig.l + dl / total_w,
            a: orig.a + da / total_w,
            b: orig.b + db / total_w,
        };
        oklch_to_rgb(&gamut_clamp(Oklch::from_color(out)))
    }

    /// Whole-image recolor — AKSprayPaint v0.0.141's
    /// recolor_wallpaper: extract the source palette, build
    /// the anchors, remap every pixel. recolor_icon runs the
    /// same anchors per pixel over the RGBA image so alpha
    /// survives; this entry point serves the tests.
    #[cfg(test)]
    pub fn recolor_image(input: &RgbImage, theme: &NoctaliaTheme) -> RgbImage {
        let clusters = extract_source_palette(input);
        let anchors = build_anchors(&clusters, theme);

        let (width, height) = input.dimensions();
        let mut output = RgbImage::new(width, height);
        for (x, y, pixel) in input.enumerate_pixels() {
            let orig = rgb_to_oklab(pixel);
            output.put_pixel(x, y, transfer_pixel(orig, &anchors));
        }
        output
    }

    /// Minimum OKLCH lightness separation between an icon's
    /// glyph and the bar background for the glyph to read
    /// clearly at tray size.
    pub const MIN_GLYPH_BAR_DL: f32 = 0.30;

    /// Glyph-vs-bar contrast step (Gabriel's requirement):
    /// the recolored icon sits in the Noctalia top bar, whose
    /// background is the theme's surface color. If the
    /// recolored glyph would sit too close in lightness to
    /// that background (dark glyph on a dark bar, light glyph
    /// on a light bar), shift the GLYPH pixels' lightness —
    /// preserving each pixel's offset from the glyph mean,
    /// so the glyph's internal structure survives — until it
    /// reads clearly: light glyph for a dark bar, dark glyph
    /// for a light bar. The icon's tile/background pixels are
    /// not touched, so the tile treatment stays as the
    /// recolor made it. Returns true when it adjusted.
    ///
    /// The glyph is estimated as the opaque pixels that
    /// differ from the icon's background color (the corner
    /// color); for tile-less icons (transparent corners)
    /// every opaque pixel is glyph.
    pub fn ensure_glyph_contrast(img: &mut image::RgbaImage, theme: &super::NoctaliaTheme) -> bool {
        let bar_l = rgb_array_to_oklch(theme.surface).l;
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return false;
        }
        let corners = [
            *img.get_pixel(0, 0),
            *img.get_pixel(w - 1, 0),
            *img.get_pixel(0, h - 1),
            *img.get_pixel(w - 1, h - 1),
        ];
        let bg = if corners.iter().all(|c| c[3] < 128) {
            None // transparent background: all opaque px are glyph
        } else {
            let mut px = [0u32; 4];
            for c in &corners {
                for i in 0..4 {
                    px[i] += c[i] as u32;
                }
            }
            Some([(px[0] / 4) as u8, (px[1] / 4) as u8, (px[2] / 4) as u8])
        };
        let bg_lch = bg.map(rgb_array_to_oklch);
        let is_glyph = |p: &image::Rgba<u8>| -> bool {
            if p[3] < 128 {
                return false;
            }
            match bg_lch {
                None => true,
                Some(b) => oklch_dist(&rgb_to_oklch(&image::Rgb([p[0], p[1], p[2]])), &b) > 0.05,
            }
        };
        let mut sum_l = 0.0f32;
        let mut n = 0usize;
        for p in img.pixels() {
            if is_glyph(p) {
                sum_l += rgb_to_oklch(&image::Rgb([p[0], p[1], p[2]])).l;
                n += 1;
            }
        }
        if n == 0 {
            return false;
        }
        let mean_l = sum_l / n as f32;
        if (mean_l - bar_l).abs() >= MIN_GLYPH_BAR_DL {
            return false;
        }
        let target = if bar_l < 0.55 { 0.88 } else { 0.12 };
        let delta = target - mean_l;
        for p in img.pixels_mut() {
            if !is_glyph(p) {
                continue;
            }
            let lch = rgb_to_oklch(&image::Rgb([p[0], p[1], p[2]]));
            let shifted = Oklch {
                l: (lch.l + delta).clamp(0.03, 0.97),
                ..lch
            };
            let out = oklch_to_rgb(&gamut_clamp(shifted));
            p[0] = out[0];
            p[1] = out[1];
            p[2] = out[2];
        }
        true
    }

    /// Mean lightness of a set of colors (SVG contrast step).
    pub fn mean_lightness(colors: &[[u8; 3]]) -> f32 {
        if colors.is_empty() {
            return 0.0;
        }
        colors.iter().map(|&c| rgb_array_to_oklch(c).l).sum::<f32>() / colors.len() as f32
    }

    /// Shift a color's lightness by delta (SVG contrast step).
    pub fn shift_lightness(c: [u8; 3], delta: f32) -> [u8; 3] {
        let lch = rgb_array_to_oklch(c);
        let shifted = Oklch {
            l: (lch.l + delta).clamp(0.03, 0.97),
            ..lch
        };
        let out = oklch_to_rgb(&gamut_clamp(shifted));
        [out[0], out[1], out[2]]
    }
}

// ---------------------------------------------------------------------------
// SVG recolor — akspraypaint's SVG method (utils/icons.rs:
// palette extraction, nearest-slot anchor mapping, rewrite)
// ---------------------------------------------------------------------------

mod svg {
    use super::raster::hue_distance;
    use std::collections::HashMap;

    /// Parse an SVG color string into [r, g, b].
    pub fn parse_svg_color(s: &str) -> Option<[u8; 3]> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("none")
            || s.eq_ignore_ascii_case("transparent")
            || s.eq_ignore_ascii_case("currentcolor")
            || s.eq_ignore_ascii_case("inherit")
        {
            return None;
        }
        if let Some(hex) = s.strip_prefix('#') {
            match hex.len() {
                6 => {
                    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                    return Some([r, g, b]);
                }
                3 => {
                    let r = u8::from_str_radix(&hex[0..1].repeat(2), 16).ok()?;
                    let g = u8::from_str_radix(&hex[1..2].repeat(2), 16).ok()?;
                    let b = u8::from_str_radix(&hex[2..3].repeat(2), 16).ok()?;
                    return Some([r, g, b]);
                }
                _ => return None,
            }
        }
        if s.starts_with("rgb(") || s.starts_with("rgba(") {
            let inner = s
                .trim_start_matches("rgb(")
                .trim_start_matches("rgba(")
                .trim_end_matches(')');
            let parts: Vec<&str> = inner.split(',').collect();
            if parts.len() >= 3 {
                let r: u8 = parts[0].trim().parse().ok()?;
                let g: u8 = parts[1].trim().parse().ok()?;
                let b: u8 = parts[2].trim().parse().ok()?;
                return Some([r, g, b]);
            }
        }
        None
    }

    fn rgb_to_hex(c: [u8; 3]) -> String {
        format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
    }

    /// Extract all distinct colors used in an SVG document's
    /// color attributes.
    pub fn extract_svg_palette(content: &str) -> Vec<[u8; 3]> {
        use quick_xml::events::Event;
        use quick_xml::Reader;
        let mut reader = Reader::from_str(content);
        let mut colors = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut buf = Vec::new();
        let color_attrs = [
            "fill",
            "stroke",
            "stop-color",
            "flood-color",
            "lighting-color",
        ];

        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                    for attr in e.attributes().flatten() {
                        let key = String::from_utf8_lossy(attr.key.as_ref()).to_string();
                        let val = String::from_utf8_lossy(&attr.value).to_string();
                        if color_attrs.contains(&key.as_str()) {
                            if let Some(c) = parse_svg_color(&val) {
                                if seen.insert(c) {
                                    colors.push(c);
                                }
                            }
                        } else if key == "style" {
                            for part in val.split(';') {
                                let part = part.trim();
                                for attr_name in &color_attrs {
                                    if let Some(rest) = part.strip_prefix(attr_name) {
                                        let rest = rest.trim_start();
                                        if let Some(v) = rest.strip_prefix(':') {
                                            if let Some(c) = parse_svg_color(v.trim()) {
                                                if seen.insert(c) {
                                                    colors.push(c);
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(Event::Eof) => break,
                Err(_) => break,
                _ => {}
            }
            buf.clear();
        }
        colors
    }

    /// Build anchor mappings for SVG colors: each distinct
    /// source color maps to the single nearest theme slot in
    /// OKLCH distance.
    pub fn build_svg_anchor_mappings(
        svg_colors: &[[u8; 3]],
        theme_colors: &[[u8; 3]],
    ) -> HashMap<[u8; 3], [u8; 3]> {
        let theme_lch: Vec<([u8; 3], palette::Oklch)> = theme_colors
            .iter()
            .map(|&c| (c, super::raster::rgb_array_to_oklch(c)))
            .collect();
        let mut map = HashMap::new();
        for &src in svg_colors {
            let src_lch = super::raster::rgb_array_to_oklch(src);
            let mut best: Option<([u8; 3], f32)> = None;
            for &(tc, tlch) in &theme_lch {
                let dl = src_lch.l - tlch.l;
                let dc = src_lch.chroma - tlch.chroma;
                let dh = if src_lch.chroma > 0.02 && tlch.chroma > 0.02 {
                    hue_distance(
                        src_lch.hue.into_positive_degrees(),
                        tlch.hue.into_positive_degrees(),
                    ) / 180.0
                } else {
                    0.0
                };
                let dist = (dl * dl + dc * dc + dh * dh * 0.25).sqrt();
                if best.is_none() || dist < best.unwrap().1 {
                    best = Some((tc, dist));
                }
            }
            if let Some((target, _)) = best {
                map.insert(src, target);
            }
        }
        map
    }

    fn rewrite_style_value(style: &str, color_map: &HashMap<[u8; 3], [u8; 3]>) -> String {
        let color_attrs = [
            "fill",
            "stroke",
            "stop-color",
            "flood-color",
            "lighting-color",
        ];
        let mut result_parts = Vec::new();
        for part in style.split(';') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let mut replaced = false;
            for attr_name in &color_attrs {
                if let Some(rest) = part.strip_prefix(attr_name) {
                    let rest_trimmed = rest.trim_start();
                    if let Some(v) = rest_trimmed.strip_prefix(':') {
                        if let Some(c) = parse_svg_color(v.trim()) {
                            if let Some(&target) = color_map.get(&c) {
                                result_parts.push(format!("{}:{}", attr_name, rgb_to_hex(target)));
                                replaced = true;
                                break;
                            }
                        }
                    }
                }
            }
            if !replaced {
                result_parts.push(part.to_string());
            }
        }
        result_parts.join(";")
    }

    fn rewrite_element_attrs(
        e: &quick_xml::events::BytesStart,
        color_map: &HashMap<[u8; 3], [u8; 3]>,
    ) -> quick_xml::events::BytesStart<'static> {
        let mut new_elem = quick_xml::events::BytesStart::new(
            String::from_utf8_lossy(e.name().as_ref()).to_string(),
        );
        let color_attrs = [
            "fill",
            "stroke",
            "stop-color",
            "flood-color",
            "lighting-color",
        ];
        for attr in e.attributes().flatten() {
            let key = String::from_utf8_lossy(attr.key.as_ref()).to_string();
            let val = String::from_utf8_lossy(&attr.value).to_string();
            if color_attrs.contains(&key.as_str()) {
                if let Some(c) = parse_svg_color(&val) {
                    if let Some(&target) = color_map.get(&c) {
                        new_elem.push_attribute((key.as_str(), rgb_to_hex(target).as_str()));
                        continue;
                    }
                }
                new_elem.push_attribute((key.as_str(), val.as_str()));
            } else if key == "style" {
                let new_style = rewrite_style_value(&val, color_map);
                new_elem.push_attribute(("style", new_style.as_str()));
            } else {
                new_elem.push_attribute((key.as_str(), val.as_str()));
            }
        }
        new_elem
    }

    /// Rewrite an SVG document's colors through the anchor
    /// mapping.
    pub fn transfer_svg_colors(
        content: &str,
        color_map: &HashMap<[u8; 3], [u8; 3]>,
    ) -> Result<String, String> {
        use quick_xml::events::Event;
        use quick_xml::{Reader, Writer};
        use std::io::Cursor;

        let mut reader = Reader::from_str(content);
        let mut writer = Writer::new(Cursor::new(Vec::new()));
        let mut buf = Vec::new();

        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(ref e)) => {
                    let new_elem = rewrite_element_attrs(e, color_map);
                    writer
                        .write_event(Event::Start(new_elem))
                        .map_err(|e| format!("SVG write error: {}", e))?;
                }
                Ok(Event::Empty(ref e)) => {
                    let new_elem = rewrite_element_attrs(e, color_map);
                    writer
                        .write_event(Event::Empty(new_elem))
                        .map_err(|e| format!("SVG write error: {}", e))?;
                }
                Ok(Event::Eof) => break,
                Ok(event) => {
                    writer
                        .write_event(event)
                        .map_err(|e| format!("SVG write error: {}", e))?;
                }
                Err(e) => return Err(format!("SVG parse error: {}", e)),
            }
            buf.clear();
        }

        let bytes = writer.into_inner().into_inner();
        String::from_utf8(bytes).map_err(|e| format!("SVG output is not valid UTF-8: {}", e))
    }
}

// ---------------------------------------------------------------------------
// Recolor dispatch
// ---------------------------------------------------------------------------

/// Recolor icon bytes to the theme. SVG icons take the SVG
/// path; raster icons are decoded, transferred per pixel
/// (alpha preserved; fully transparent pixels untouched) and
/// re-encoded as PNG.
pub fn recolor_icon(
    bytes: &[u8],
    kind: &IconKind,
    theme: &NoctaliaTheme,
) -> Result<(Vec<u8>, IconKind), String> {
    if *kind == IconKind::Svg {
        let content = std::str::from_utf8(bytes).map_err(|e| format!("SVG is not UTF-8: {}", e))?;
        let palette = svg::extract_svg_palette(content);
        let theme_colors = theme.palette();
        let mut map = svg::build_svg_anchor_mappings(&palette, &theme_colors);
        // Glyph-vs-bar contrast, SVG form: if the mapped
        // colors' mean lightness sits too close to the bar
        // background's, shift every mapped color's lightness
        // by the same delta (structure preserved, tile and
        // glyph move together here because an SVG palette
        // does not say which color is the tile).
        let bar_l = raster::rgb_array_to_oklch(theme.surface).l;
        let targets: Vec<[u8; 3]> = map.values().copied().collect();
        let mean_l = raster::mean_lightness(&targets);
        if !targets.is_empty() && (mean_l - bar_l).abs() < raster::MIN_GLYPH_BAR_DL {
            let target = if bar_l < 0.55 { 0.88 } else { 0.12 };
            let delta = target - mean_l;
            for v in map.values_mut() {
                *v = raster::shift_lightness(*v, delta);
            }
        }
        let out = svg::transfer_svg_colors(content, &map)?;
        return Ok((out.into_bytes(), IconKind::Svg));
    }

    let img = image::load_from_memory(bytes).map_err(|e| format!("cannot decode icon: {}", e))?;
    let rgba = img.to_rgba8();
    // The k-means input is the opaque content only.
    let mut rgb_img = image::RgbImage::new(rgba.width(), rgba.height());
    let mut any_opaque = false;
    for (x, y, p) in rgba.enumerate_pixels() {
        if p[3] > 0 {
            any_opaque = true;
            rgb_img.put_pixel(x, y, image::Rgb([p[0], p[1], p[2]]));
        }
    }
    if !any_opaque {
        return Ok((bytes.to_vec(), kind.clone()));
    }
    let clusters = raster::extract_source_palette(&rgb_img);
    let anchors = raster::build_anchors(&clusters, theme);
    let mut out = rgba;
    for p in out.pixels_mut() {
        if p[3] == 0 {
            continue;
        }
        let orig = raster::rgb_to_oklab(&image::Rgb([p[0], p[1], p[2]]));
        let t = raster::transfer_pixel(orig, &anchors);
        p[0] = t[0];
        p[1] = t[1];
        p[2] = t[2];
    }
    // Glyph-vs-bar contrast: the recolored glyph must read
    // against the theme's bar background.
    raster::ensure_glyph_contrast(&mut out, theme);
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(out)
        .write_to(&mut buf, image::ImageFormat::Png)
        .map_err(|e| format!("cannot encode recolored icon: {}", e))?;
    Ok((buf.into_inner(), IconKind::Png))
}

/// Canonical stored form of an original: SVG bytes as-is,
/// raster icons re-encoded to PNG (pixel-identical), so the
/// original can always be reinstalled and re-recolored.
fn canonical_original(icon: &(Vec<u8>, IconKind)) -> Result<(Vec<u8>, IconKind), String> {
    if icon.1 == IconKind::Svg {
        return Ok(icon.clone());
    }
    let img = image::load_from_memory(&icon.0).map_err(|e| format!("cannot decode icon: {}", e))?;
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Png)
        .map_err(|e| format!("cannot encode icon: {}", e))?;
    Ok((buf.into_inner(), IconKind::Png))
}

// ---------------------------------------------------------------------------
// Capture / apply / restore
// ---------------------------------------------------------------------------

/// Capture `icon` as the app's original and return its
/// recolor to the current theme (used by create/update while
/// auto color is on). Never fails: any error returns the
/// icon unchanged, so an edit is never blocked by recoloring.
pub fn capture_and_recolor(slug: &str, icon: &(Vec<u8>, IconKind)) -> (Vec<u8>, IconKind) {
    match capture_and_recolor_inner(slug, icon) {
        Ok(recolored) => recolored,
        Err(e) => {
            eprintln!("ingot: auto color capture failed for {}: {}", slug, e);
            icon.clone()
        }
    }
}

fn capture_and_recolor_inner(
    slug: &str,
    icon: &(Vec<u8>, IconKind),
) -> Result<(Vec<u8>, IconKind), String> {
    let (original, kind) = canonical_original(icon)?;
    let theme = read_theme()?;
    let theme_name = current_theme_name()?;

    let dir = originals_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    let ext = kind_ext(&kind);
    std::fs::write(original_path(slug, ext), &original)
        .map_err(|e| format!("cannot store original icon: {}", e))?;

    let (recolored, _) = recolor_icon(&original, &kind, &theme)?;
    store_recolored(&theme_name, slug, ext, &recolored)?;

    let mut state = load_state();
    state.entries.insert(
        slug.to_string(),
        EntryState {
            original_sha: sha256_hex(&original),
            kind: ext.to_string(),
            applied_sha: Some(sha256_hex(&recolored)),
        },
    );
    state.applied_theme = Some(theme_name);
    save_state(&state)?;
    Ok((recolored, kind))
}

/// The full pass: recolor every installed app's icon to the
/// current theme and swap the recolors in everywhere the
/// icon lives (through core's icon writer, with one cache
/// refresh and one shell restart at the end). Returns a
/// human summary. This is what `ingot autocolor apply` runs
/// (from the systemd path unit, the GUI toggle, and GUI
/// startup catch-up).
pub fn apply() -> Result<String, String> {
    let mut state = load_state();
    if !state.enabled {
        return Err("auto color is not enabled".to_string());
    }
    let theme = read_theme()?;
    let theme_name = current_theme_name()?;
    let apps = core::list_apps();
    let mut swapped = 0usize;
    let mut kept = 0usize;

    for app in &apps {
        let Some(path) = current_icon_path(app) else {
            continue;
        };
        let current = match std::fs::read(&path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let current_sha = sha256_hex(&current);
        let kind = if path.extension().and_then(|e| e.to_str()) == Some("svg") {
            IconKind::Svg
        } else {
            IconKind::Png
        };

        // Resolve the original: the stored one, unless the
        // installed icon matches neither the stored original
        // nor our last recolor (a manual edit — it becomes
        // the new original).
        let entry = state.entries.get(&app.slug).cloned();
        let (original, okind) = match entry {
            Some(e) if current_sha == e.original_sha => (current.clone(), kind.clone()),
            Some(e)
                if e.applied_sha.as_deref() == Some(current_sha.as_str())
                    && original_path(&app.slug, &e.kind).is_file() =>
            {
                let bytes = std::fs::read(original_path(&app.slug, &e.kind))
                    .map_err(|err| format!("cannot read stored original: {}", err))?;
                let k = if e.kind == "svg" {
                    IconKind::Svg
                } else {
                    IconKind::Png
                };
                (bytes, k)
            }
            _ => match canonical_original(&(current.clone(), kind.clone())) {
                Ok(pair) => pair,
                Err(_) => continue,
            },
        };

        // (Re)store the original.
        let ext = kind_ext(&okind);
        let dir = originals_dir();
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
        std::fs::write(original_path(&app.slug, ext), &original)
            .map_err(|e| format!("cannot store original icon: {}", e))?;

        // Recolor and store the per-theme variant.
        let (recolored, _) = recolor_icon(&original, &okind, &theme)?;
        store_recolored(&theme_name, &app.slug, ext, &recolored)?;

        let recolored_sha = sha256_hex(&recolored);
        state.entries.insert(
            app.slug.clone(),
            EntryState {
                original_sha: sha256_hex(&original),
                kind: ext.to_string(),
                applied_sha: Some(recolored_sha.clone()),
            },
        );

        if recolored_sha != current_sha {
            core::install_icon_batched(&app.slug, &(recolored, okind))?;
            swapped += 1;
        } else {
            kept += 1;
        }
    }

    state.applied_theme = Some(theme_name.clone());
    save_state(&state)?;
    if swapped > 0 {
        core::refresh_icon_cache();
        core::restart_shell_for_icon_change();
    }
    Ok(format!(
        "Auto color: {} icon(s) recolored to {}, {} already current.",
        swapped, theme_name, kept
    ))
}

/// The file the app's icon currently lives in (from its
/// app.toml icon field).
fn current_icon_path(app: &core::WebApp) -> Option<PathBuf> {
    let cfg = core::AppConfig::load(&app.profile_dir).ok()?;
    let icon = cfg.icon?;
    Some(app.profile_dir.join(icon))
}

/// Restore every app's original icon (toggle off).
fn restore_originals() -> Result<String, String> {
    let mut state = load_state();
    let mut restored = 0usize;
    for (slug, entry) in state.entries.clone() {
        let path = original_path(&slug, &entry.kind);
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let kind = if entry.kind == "svg" {
            IconKind::Svg
        } else {
            IconKind::Png
        };
        if core::install_icon_batched(&slug, &(bytes, kind)).is_ok() {
            restored += 1;
        }
        if let Some(e) = state.entries.get_mut(&slug) {
            e.applied_sha = None;
        }
    }
    state.applied_theme = None;
    save_state(&state)?;
    if restored > 0 {
        core::refresh_icon_cache();
        core::restart_shell_for_icon_change();
    }
    Ok(format!(
        "Auto color off: {} original icon(s) restored.",
        restored
    ))
}

/// Drop an app's auto-color bookkeeping (app removed).
pub fn forget(slug: &str) {
    let mut state = load_state();
    if let Some(entry) = state.entries.remove(slug) {
        let _ = std::fs::remove_file(original_path(slug, &entry.kind));
        let _ = save_state(&state);
    }
    // Per-theme recolors of a gone app are stale weight.
    if let Ok(rd) = std::fs::read_dir(resources_dir().join("recolored")) {
        for theme_dir in rd.flatten() {
            for ext in ["png", "svg"] {
                let _ = std::fs::remove_file(theme_dir.path().join(format!("{}.{}", slug, ext)));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Toggle + systemd watcher units
// ---------------------------------------------------------------------------

fn systemd_user_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("systemd")
        .join("user")
}

/// The path the watcher unit should execute. current_exe
/// resolves through the Homebrew symlink into the VERSIONED
/// Cellar directory (…/Cellar/ingot/0.1.6/bin/ingot.bin),
/// which `brew upgrade` deletes — a unit written with it
/// dies at the next upgrade (this happened: 0.1.6 → 0.1.7
/// left the service failing with "No such file or
/// directory"). When the exe lives under a Cellar dir, use
/// the prefix's stable bin/ingot symlink instead, which
/// brew repoints on every upgrade.
fn stable_exe_path(exe: &std::path::Path) -> PathBuf {
    let s = exe.to_string_lossy();
    if let Some(idx) = s.find("/Cellar/") {
        let stable = PathBuf::from(&s[..idx]).join("bin").join("ingot");
        if stable.exists() {
            return stable;
        }
    }
    exe.to_path_buf()
}

fn write_units() -> Result<(), String> {
    let exe = stable_exe_path(
        &std::env::current_exe().map_err(|e| format!("cannot locate ingot binary: {}", e))?,
    );
    let dir = systemd_user_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    let service = format!(
        "[Unit]\nDescription=Ingot auto color: recolor web app icons to the Noctalia theme\n\n[Service]\nType=oneshot\nExecStart={} autocolor apply\n\n[Install]\nWantedBy=default.target\n",
        exe.display()
    );
    let path_unit = format!(
        "[Unit]\nDescription=Watch Noctalia theme changes for Ingot auto color\n\n[Path]\nPathChanged={}\nPathChanged={}\nUnit=ingot-autocolor.service\n\n[Install]\nWantedBy=default.target\n",
        colors_json_path().display(),
        noctalia_state_settings().display()
    );
    std::fs::write(dir.join("ingot-autocolor.service"), service)
        .map_err(|e| format!("cannot write service unit: {}", e))?;
    std::fs::write(dir.join("ingot-autocolor.path"), path_unit)
        .map_err(|e| format!("cannot write path unit: {}", e))?;
    Ok(())
}

fn systemctl(args: &[&str]) -> Result<(), String> {
    let status = std::process::Command::new("systemctl")
        .arg("--user")
        .args(args)
        .status()
        .map_err(|e| format!("cannot run systemctl --user: {}", e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "systemctl --user {} failed ({})",
            args.join(" "),
            status
        ))
    }
}

fn enable_units() -> Result<(), String> {
    write_units()?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--now", "ingot-autocolor.path"])
}

fn disable_units() {
    let _ = systemctl(&["disable", "--now", "ingot-autocolor.path"]);
    let dir = systemd_user_dir();
    let _ = std::fs::remove_file(dir.join("ingot-autocolor.path"));
    let _ = std::fs::remove_file(dir.join("ingot-autocolor.service"));
    let _ = systemctl(&["daemon-reload"]);
}

/// Refresh the watcher units in place (used at GUI start):
/// rewrites them from the current binary and re-enables the
/// path unit, so a unit written by an older build — e.g.
/// with a since-upgraded Cellar path — heals itself.
pub fn refresh_units() {
    if is_enabled() {
        let _ = enable_units();
    }
}

/// The toggle itself. On: persist the state, install and
/// enable the watcher units, and apply immediately. Off:
/// restore the original icons and remove the watcher.
pub fn set_enabled(on: bool) -> Result<String, String> {
    if on {
        if !noctalia_detected() {
            return Err("Noctalia was not detected on this system.".to_string());
        }
        let mut state = load_state();
        state.enabled = true;
        save_state(&state)?;
        enable_units()?;
        apply()
    } else {
        let summary = restore_originals()?;
        let mut state = load_state();
        state.enabled = false;
        save_state(&state)?;
        disable_units();
        Ok(summary)
    }
}

// ---------------------------------------------------------------------------
// Bundled icon pack
// ---------------------------------------------------------------------------

/// Make sure the bundled Niello Icons pack is present in
/// the resource dir. The Homebrew formula stages the pack
/// (a release asset) into share/ingot/icon-pack at install
/// time; on first run Ingot copies it into the resource dir
/// so it lives with the rest of Ingot's resources.
/// INGOT_ICON_PACK_DIR overrides the staged location (dev).
pub fn ensure_icon_pack() {
    let target = pack_dir();
    let looks_populated = std::fs::read_dir(&target)
        .map(|mut d| d.next().is_some())
        .unwrap_or(false);
    if looks_populated {
        return;
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(env_dir) = std::env::var("INGOT_ICON_PACK_DIR") {
        candidates.push(PathBuf::from(env_dir));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            candidates.push(bin_dir.join("../share/ingot/icon-pack"));
        }
    }
    for src in candidates {
        if src.is_dir() {
            let _ = std::fs::create_dir_all(&target);
            if copy_dir(&src, &target).is_ok() {
                return;
            }
        }
    }
}

fn copy_dir(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> NoctaliaTheme {
        NoctaliaTheme {
            primary: [0xA8, 0xE0, 0x00],
            on_primary: [0x0C, 0x07, 0x0D],
            surface: [0x1A, 0x12, 0x1E],
            on_surface: [0xE8, 0xE0, 0xF0],
            surface_variant: [0x2E, 0x21, 0x38],
            on_surface_variant: [0xC8, 0xB8, 0xD8],
            error: [0xFF, 0x55, 0x55],
        }
    }

    #[test]
    fn parse_theme_v5_dark() {
        let json = r##"{"dark":{"mPrimary":"#A8E000","mOnPrimary":"#0C070D","mSurface":"#1A121E","mOnSurface":"#E8E0F0","mSurfaceVariant":"#2E2138","mOnSurfaceVariant":"#C8B8D8","mError":"#FF5555"},"light":{"mPrimary":"#000000","mOnPrimary":"#000000","mSurface":"#000000","mOnSurface":"#000000","mSurfaceVariant":"#000000","mOnSurfaceVariant":"#000000","mError":"#000000"}}"##;
        let t = parse_theme(json).expect("theme");
        assert_eq!(t.primary, [0xA8, 0xE0, 0x00]);
        assert_eq!(t.surface, [0x1A, 0x12, 0x1E]);
    }

    #[test]
    fn theme_name_resolution_v5_sources() {
        // The [theme] table as Noctalia v5 actually writes it.
        let settings = |source: &str| {
            format!(
                "[theme]\nbuiltin = \"Rosé Pine\"\ncommunity_palette = \"Cream Autumn\"\ncustom_palette = \"Purple Haze\"\nsource = \"{}\"\n",
                source
            )
        };
        assert_eq!(
            theme_name_from_settings(&settings("community")),
            "Cream_Autumn"
        );
        assert_eq!(theme_name_from_settings(&settings("custom")), "Purple_Haze");
        assert_eq!(theme_name_from_settings(&settings("builtin")), "Rosé_Pine");
    }

    #[test]
    fn toml_string_extract() {
        let content = "source = \"custom_palette\"\ncustom_palette = \"Purple Haze\"\n";
        assert_eq!(
            extract_toml_string(content, "source").as_deref(),
            Some("custom_palette")
        );
        assert_eq!(
            extract_toml_string(content, "custom_palette").as_deref(),
            Some("Purple Haze")
        );
        assert_eq!(extract_toml_string(content, "builtin"), None);
    }

    #[test]
    fn svg_color_parse() {
        assert_eq!(svg::parse_svg_color("#A8E000"), Some([0xA8, 0xE0, 0x00]));
        assert_eq!(svg::parse_svg_color("#fff"), Some([255, 255, 255]));
        assert_eq!(svg::parse_svg_color("rgb(1, 2, 3)"), Some([1, 2, 3]));
        assert_eq!(svg::parse_svg_color("none"), None);
        assert_eq!(svg::parse_svg_color("currentColor"), None);
    }

    #[test]
    fn svg_recolor_rewrites_fill() {
        let input =
            r##"<svg xmlns="http://www.w3.org/2000/svg"><rect fill="#3366cc" width="10"/></svg>"##;
        let colors = svg::extract_svg_palette(input);
        assert_eq!(colors, vec![[0x33, 0x66, 0xcc]]);
        let map = svg::build_svg_anchor_mappings(&colors, &theme().palette());
        let out = svg::transfer_svg_colors(input, &map).expect("transfer");
        assert!(!out.contains("#3366cc"), "original color gone: {}", out);
    }

    #[test]
    fn raster_recolor_moves_toward_theme() {
        // A saturated blue square recolored to the Purple
        // Haze-ish test theme should come out nearer a theme
        // hue than the source blue, and stay opaque.
        let img = image::RgbaImage::from_pixel(16, 16, image::Rgba([40, 80, 200, 255]));
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        let (out, kind) =
            recolor_icon(&buf.into_inner(), &IconKind::Png, &theme()).expect("recolor");
        assert_eq!(kind, IconKind::Png);
        let decoded = image::load_from_memory(&out).unwrap().to_rgba8();
        let p = decoded.get_pixel(8, 8);
        assert_eq!(p[3], 255);
        assert_ne!([p[0], p[1], p[2]], [40, 80, 200], "pixel must change");
    }

    #[test]
    fn stable_exe_path_escapes_the_cellar() {
        // A Cellar path whose stable sibling does not exist
        // on THIS machine falls back to the exe itself.
        let cellar = PathBuf::from("/nonexistent/Cellar/ingot/9.9.9/bin/ingot.bin");
        assert_eq!(stable_exe_path(&cellar), cellar);
        // A non-Cellar path is used as-is.
        let plain = PathBuf::from("/usr/local/bin/ingot");
        assert_eq!(stable_exe_path(&plain), plain);
    }

    #[test]
    fn recolored_path_is_deterministic() {
        // One file per entry per theme, named from the entry
        // alone — the precondition for overwrite-in-place.
        let a = recolored_path("Purple_Haze", "gmail", "png");
        let b = recolored_path("Purple_Haze", "gmail", "png");
        assert_eq!(a, b);
        assert_eq!(a.file_name().unwrap(), "gmail.png");
        assert_ne!(a, recolored_path("Cream_Autumn", "gmail", "png"));
        assert_ne!(a, recolored_path("Purple_Haze", "gmail", "svg"));
    }

    #[test]
    fn glyph_contrast_flips_dark_glyph_on_dark_bar() {
        // Dark tile, near-black glyph, dark bar (theme
        // surface #141414-ish): the glyph must be lightened
        // until it reads against the bar.
        let mut img = image::RgbaImage::from_pixel(16, 16, image::Rgba([32, 32, 32, 255]));
        for x in 6..10 {
            for y in 6..10 {
                img.put_pixel(x, y, image::Rgba([8, 8, 8, 255]));
            }
        }
        let t = theme(); // surface [0x1A, 0x12, 0x1E] — dark bar
        let adjusted = raster::ensure_glyph_contrast(&mut img, &t);
        assert!(adjusted, "low-contrast glyph must be adjusted");
        let glyph = img.get_pixel(8, 8);
        let l = raster::rgb_to_oklch(&image::Rgb([glyph[0], glyph[1], glyph[2]])).l;
        assert!(l > 0.6, "glyph must end light, got L={}", l);
        // Tile pixels are not the glyph: corners keep the
        // recolored tile treatment.
        let corner = img.get_pixel(0, 0);
        assert_eq!([corner[0], corner[1], corner[2]], [32, 32, 32]);
    }

    #[test]
    fn glyph_contrast_flips_light_glyph_on_light_bar() {
        // Light tile, near-white glyph, light bar: glyph
        // must be darkened.
        let mut light_theme = theme();
        light_theme.surface = [0xEF, 0xED, 0xF0];
        let mut img = image::RgbaImage::from_pixel(16, 16, image::Rgba([225, 225, 225, 255]));
        for x in 6..10 {
            for y in 6..10 {
                img.put_pixel(x, y, image::Rgba([248, 248, 248, 255]));
            }
        }
        let adjusted = raster::ensure_glyph_contrast(&mut img, &light_theme);
        assert!(adjusted);
        let glyph = img.get_pixel(8, 8);
        let l = raster::rgb_to_oklch(&image::Rgb([glyph[0], glyph[1], glyph[2]])).l;
        assert!(l < 0.4, "glyph must end dark, got L={}", l);
    }

    #[test]
    fn glyph_contrast_leaves_clear_icons_alone() {
        // White glyph on a dark bar already reads: no change.
        let mut img = image::RgbaImage::from_pixel(16, 16, image::Rgba([24, 24, 24, 255]));
        for x in 6..10 {
            for y in 6..10 {
                img.put_pixel(x, y, image::Rgba([250, 250, 250, 255]));
            }
        }
        let before = img.clone();
        let adjusted = raster::ensure_glyph_contrast(&mut img, &theme());
        assert!(!adjusted);
        assert_eq!(img, before);
    }

    // -----------------------------------------------------------------
    // Raster recolor tests — ported from AKSprayPaint
    // v0.0.141's recolor suite (same fixtures, same bars).
    // -----------------------------------------------------------------

    /// Gabriel's Purple Haze (dark) — the scheme the Niello
    /// emblem is already painted in.
    fn purple_haze() -> NoctaliaTheme {
        NoctaliaTheme {
            primary: [168, 224, 0],
            on_primary: [12, 14, 0],
            surface: [11, 7, 13],
            on_surface: [173, 155, 187],
            surface_variant: [36, 19, 48],
            on_surface_variant: [152, 120, 192],
            error: [255, 60, 78],
        }
    }

    /// Rosé Pine (dark), Noctalia's slot mapping.
    fn rose_pine() -> NoctaliaTheme {
        NoctaliaTheme {
            primary: [235, 188, 186],
            on_primary: [25, 23, 36],
            surface: [25, 23, 36],
            on_surface: [224, 222, 244],
            surface_variant: [38, 35, 58],
            on_surface_variant: [144, 140, 170],
            error: [235, 111, 146],
        }
    }

    fn block_image(colors: &[[u8; 3]], block: u32) -> image::RgbImage {
        let n = colors.len() as u32;
        let mut img = image::RgbImage::new(block * n, block);
        for (i, c) in colors.iter().enumerate() {
            for x in i as u32 * block..(i as u32 + 1) * block {
                for y in 0..block {
                    img.put_pixel(x, y, image::Rgb(*c));
                }
            }
        }
        img
    }

    fn center_pixel(img: &image::RgbImage, idx: u32, block: u32) -> image::Rgb<u8> {
        *img.get_pixel(idx * block + block / 2, block / 2)
    }

    fn channel_sum_diff(a: image::Rgb<u8>, b: image::Rgb<u8>) -> i32 {
        (0..3).map(|i| (a[i] as i32 - b[i] as i32).abs()).sum()
    }

    #[test]
    fn extraction_is_deterministic_and_weighted() {
        // Four equal blocks: black, white, lime, purple.
        let img = block_image(
            &[[0, 0, 0], [255, 255, 255], [168, 224, 0], [107, 63, 160]],
            32,
        );
        let a = raster::extract_source_palette(&img);
        let b = raster::extract_source_palette(&img);
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.lab, y.lab);
            assert_eq!(x.weight, y.weight);
        }
        // Four dominant colors, each near a quarter of the image.
        assert!(a.len() >= 4, "expected >= 4 clusters, got {}", a.len());
        let total: f32 = a.iter().map(|c| c.weight).sum();
        assert!((total - 1.0).abs() < 0.01);
        for c in a.iter().take(4) {
            assert!(
                (c.weight - 0.25).abs() < 0.06,
                "top cluster weight {} not near 0.25",
                c.weight
            );
        }
    }

    #[test]
    fn identity_scheme_is_near_identity() {
        // The emblem's own colors recolored to Purple Haze —
        // the scheme they were drawn from. A palette-to-palette
        // recolor must leave an already-on-scheme image
        // essentially alone.
        let colors: [[u8; 3]; 7] = [
            [11, 7, 13],     // Purple Haze surface / emblem background
            [168, 224, 0],   // lime inlay
            [107, 63, 160],  // emblem purple
            [192, 192, 200], // silver
            [52, 84, 58],    // emblem filigree green (dark, muted)
            [0, 0, 0],
            [255, 255, 255],
        ];
        let img = block_image(&colors, 24);
        let out = raster::recolor_image(&img, &purple_haze());
        for (i, c) in colors.iter().enumerate() {
            let got = center_pixel(&out, i as u32, 24);
            let orig = image::Rgb(*c);
            let dl = (raster::rgb_to_oklch(&got).l - raster::rgb_to_oklch(&orig).l).abs();
            assert!(
                dl <= 0.025,
                "block {:?} lightness moved {} -> {} (dL {})",
                c,
                raster::rgb_to_oklch(&orig).l,
                raster::rgb_to_oklch(&got).l,
                dl
            );
            assert!(
                channel_sum_diff(got, orig) <= 40,
                "block {:?} changed too much under its own scheme: {:?}",
                c,
                got.0
            );
        }
    }

    #[test]
    fn cross_theme_recolor_moves_hue_and_keeps_structure() {
        // Emblem colors taken to Rosé Pine: a genuine recolor —
        // hues land in the new scheme — while extremes and
        // lightness hold.
        let purple = image::Rgb([107, 63, 160]);
        let lime = image::Rgb([168, 224, 0]);
        let img = block_image(&[purple.0, lime.0, [0, 0, 0], [255, 255, 255]], 24);
        let out = raster::recolor_image(&img, &rose_pine());

        let out_purple = raster::rgb_to_oklch(&center_pixel(&out, 0, 24));
        let in_purple = raster::rgb_to_oklch(&purple);
        assert!(
            raster::hue_dist(out_purple.hue, in_purple.hue) > 8.0,
            "purple hue barely moved: {:.0}° -> {:.0}°",
            in_purple.hue.into_positive_degrees(),
            out_purple.hue.into_positive_degrees()
        );
        assert!(
            (out_purple.l - in_purple.l).abs() <= 0.03,
            "purple lightness moved: {} -> {}",
            in_purple.l,
            out_purple.l
        );

        let out_lime = raster::rgb_to_oklch(&center_pixel(&out, 1, 24));
        let in_lime = raster::rgb_to_oklch(&lime);
        assert!(
            raster::hue_dist(out_lime.hue, in_lime.hue) > 40.0,
            "lime inlay should adopt the theme accent hue: {:.0}° -> {:.0}°",
            in_lime.hue.into_positive_degrees(),
            out_lime.hue.into_positive_degrees()
        );
        assert!((out_lime.l - in_lime.l).abs() <= 0.03);

        let out_black = center_pixel(&out, 2, 24);
        assert!(
            out_black.0.iter().all(|&v| v <= 16),
            "black did not stay black: {:?}",
            out_black.0
        );
        let out_white = center_pixel(&out, 3, 24);
        assert!(
            out_white.0.iter().all(|&v| v >= 240),
            "white did not stay white: {:?}",
            out_white.0
        );
    }

    #[test]
    fn muted_source_chroma_stays_bounded() {
        // Skin-tone-like muted warm color taken to Purple Haze,
        // whose only warm slot is the vivid error red. The pixel
        // must adopt the warm hue family without its chroma
        // exploding to the slot's full saturation.
        let skin = image::Rgb([198, 144, 112]);
        let img = block_image(&[skin.0], 24);
        let out = raster::recolor_image(&img, &purple_haze());
        let got = raster::rgb_to_oklch(&center_pixel(&out, 0, 24));
        let orig = raster::rgb_to_oklch(&skin);
        assert!(
            got.chroma
                <= raster::CHROMA_RATIO_MAX * orig.chroma + raster::CHROMA_RATIO_SLACK + 0.02,
            "chroma exploded: {} -> {}",
            orig.chroma,
            got.chroma
        );
        assert!(
            raster::hue_dist(got.hue, orig.hue) > 4.0,
            "hue should still move toward the theme: {:.0}° -> {:.0}°",
            orig.hue.into_positive_degrees(),
            got.hue.into_positive_degrees()
        );
        assert!((got.l - orig.l).abs() <= 0.03);
    }

    #[test]
    fn gray_ramp_stays_smooth_and_monotonic() {
        // A smooth ramp must not posterize under a foreign
        // theme: outputs stay monotonic in lightness and keep
        // their steps.
        let steps = 64u32;
        let mut img = image::RgbImage::new(steps * 4, 4);
        for i in 0..steps {
            let v = (i as f32 / (steps - 1) as f32 * 255.0).round() as u8;
            for x in i * 4..(i + 1) * 4 {
                for y in 0..4 {
                    img.put_pixel(x, y, image::Rgb([v, v, v]));
                }
            }
        }
        let out = raster::recolor_image(&img, &rose_pine());
        let mut prev_l = -1.0f32;
        let mut distinct = std::collections::HashSet::new();
        for i in 0..steps {
            let p = *out.get_pixel(i * 4 + 2, 2);
            let l = raster::rgb_to_oklch(&p).l;
            assert!(l >= prev_l - 0.005, "ramp not monotonic at step {}", i);
            prev_l = l;
            distinct.insert(p.0);
        }
        assert!(
            distinct.len() >= steps as usize - 4,
            "ramp collapsed: only {} distinct outputs",
            distinct.len()
        );
    }
}
