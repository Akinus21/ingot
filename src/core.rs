//! Ingot's core: discovery, creation, and management of Iron web
//! apps. No GTK in this module — everything here is exercised by
//! the CLI paths and by unit tests.
//!
//! The on-disk contract (profile layout, app.toml schema, app-id
//! scheme) is shared with Iron's host mode and documented in
//! Iron's docs/webapps.md. Summary:
//!
//! - app id: `org.blueak.iron.webapp.<slug>` (GTK application id,
//!   .desktop basename, StartupWMClass, and icon name)
//! - profile: `~/.local/share/iron-webapps/<slug>/` holding
//!   app.toml, icon.png|svg, tray-icon.png
//! - launcher: `~/.local/share/applications/<app-id>.desktop`
//! - autostart: `~/.config/autostart/<app-id>.desktop`

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const APP_ID_PREFIX: &str = "org.blueak.iron.webapp";
pub const INGOT_APP_ID: &str = "com.akinus21.ingot";

/// Ingot's own icon artwork (the repo asset, also shipped in the
/// Homebrew formula), embedded so the GUI can self-install it.
const SELF_ICON_SVG: &[u8] = include_bytes!("../assets/com.akinus21.ingot.svg");

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

pub fn profiles_root() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("~/.local/share"))
        .join("iron-webapps")
}

pub fn applications_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("~/.local/share"))
        .join("applications")
}

pub fn icons_root() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("~/.local"))
        .join("icons")
        .join("hicolor")
}

pub fn autostart_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("autostart")
}

pub fn app_id_for_slug(slug: &str) -> String {
    format!("{}.{}", APP_ID_PREFIX, slug)
}

// ---------------------------------------------------------------------------
// app.toml (mirrors Iron's WebAppConfig schema exactly)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_schema")]
    pub schema: u32,
    pub name: String,
    pub start_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub close_to_tray: bool,
    #[serde(default)]
    pub autostart: bool,
    /// Present as a mobile browser (mobile user agent) so the
    /// site serves its mobile UI. Iron reads this at launch.
    #[serde(default)]
    pub force_mobile: bool,
}

fn default_schema() -> u32 {
    1
}

impl AppConfig {
    pub fn load(profile_dir: &std::path::Path) -> Result<AppConfig, String> {
        let text = std::fs::read_to_string(profile_dir.join("app.toml"))
            .map_err(|e| format!("cannot read app.toml: {}", e))?;
        toml::from_str(&text).map_err(|e| format!("cannot parse app.toml: {}", e))
    }

    pub fn save(&self, profile_dir: &std::path::Path) -> Result<(), String> {
        let text = toml::to_string_pretty(self)
            .map_err(|e| format!("cannot serialize app.toml: {}", e))?;
        std::fs::write(profile_dir.join("app.toml"), text)
            .map_err(|e| format!("cannot write app.toml: {}", e))
    }
}

// ---------------------------------------------------------------------------
// Installed apps
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct WebApp {
    pub slug: String,
    pub app_id: String,
    pub name: String,
    pub start_url: String,
    pub host: String,
    pub profile_dir: PathBuf,
    pub icon_file: Option<PathBuf>,
    pub close_to_tray: bool,
    pub autostart: bool,
    pub force_mobile: bool,
}

impl WebApp {
    fn from_profile(slug: &str, profile_dir: PathBuf) -> Option<WebApp> {
        let cfg = AppConfig::load(&profile_dir).ok()?;
        let icon_file = ["icon.png", "icon.svg"]
            .iter()
            .map(|f| profile_dir.join(f))
            .find(|p| p.exists());
        let host = url::Url::parse(&cfg.start_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default();
        Some(WebApp {
            slug: slug.to_string(),
            app_id: app_id_for_slug(slug),
            name: cfg.name,
            start_url: cfg.start_url,
            host,
            profile_dir,
            icon_file,
            close_to_tray: cfg.close_to_tray,
            autostart: cfg.autostart,
            force_mobile: cfg.force_mobile,
        })
    }
}

/// All installed web apps, sorted by name.
pub fn list_apps() -> Vec<WebApp> {
    let root = profiles_root();
    let mut apps = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let slug = entry.file_name().to_string_lossy().to_string();
            if let Some(app) = WebApp::from_profile(&slug, path) {
                apps.push(app);
            }
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

pub fn get_app(slug: &str) -> Result<WebApp, String> {
    let dir = profiles_root().join(slug);
    WebApp::from_profile(slug, dir).ok_or_else(|| format!("no web app named '{}'", slug))
}

/// "Excalidraw — draw & sketch" -> "excalidraw-draw-sketch".
/// Lowercase alphanumerics and single dashes; never empty
/// ("app" as the last resort).
pub fn slugify(name: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = true; // trims leading dashes too
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        "app".to_string()
    } else {
        slug
    }
}

/// First free slug for a name: base, base-2, base-3, …
fn unique_slug(name: &str) -> String {
    let base = slugify(name);
    let root = profiles_root();
    if !root.join(&base).exists() {
        return base;
    }
    for n in 2..100 {
        let candidate = format!("{}-{}", base, n);
        if !root.join(&candidate).exists() {
            return candidate;
        }
    }
    format!("{}-x", base)
}

// ---------------------------------------------------------------------------
// Discovery
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum IconKind {
    Png,
    Svg,
    Other,
}

#[derive(Debug, Clone)]
pub struct IconCandidate {
    pub url: String,
    /// (width, height) pairs from the sizes attribute / manifest.
    pub sizes: Vec<(u32, u32)>,
    pub scalable: bool,
    pub kind: IconKind,
    /// purpose contains "maskable" but not "any".
    pub maskable_only: bool,
}

impl IconCandidate {
    /// Largest min-dimension across declared sizes; scalable
    /// icons count as very large, undeclared as 0.
    fn effective_size(&self) -> u32 {
        if self.scalable {
            return 1024;
        }
        self.sizes
            .iter()
            .map(|(w, h)| (*w).min(*h))
            .max()
            .unwrap_or(0)
    }
}

/// Pick the best icon: a scalable SVG with purpose "any" wins;
/// otherwise prefer purpose-any PNGs, taking the smallest size
/// that is at least 192px, else the largest available.
pub fn pick_icon(candidates: &[IconCandidate]) -> Option<&IconCandidate> {
    if candidates.is_empty() {
        return None;
    }
    let svg = candidates
        .iter()
        .filter(|c| c.kind == IconKind::Svg)
        .min_by_key(|c| c.maskable_only);
    if let Some(svg) = svg {
        return Some(svg);
    }
    let mut ranked: Vec<&IconCandidate> = candidates.iter().collect();
    ranked.sort_by(|a, b| {
        a.maskable_only
            .cmp(&b.maskable_only)
            .then_with(|| (b.kind == IconKind::Png).cmp(&(a.kind == IconKind::Png)))
            .then_with(|| {
                let (sa, sb) = (a.effective_size(), b.effective_size());
                let a_ok = sa >= 192;
                let b_ok = sb >= 192;
                match (a_ok, b_ok) {
                    (true, true) => sa.cmp(&sb), // smallest adequate
                    (true, false) => std::cmp::Ordering::Less,
                    (false, true) => std::cmp::Ordering::Greater,
                    (false, false) => sb.cmp(&sa), // largest available
                }
            })
    });
    ranked.into_iter().next()
}

// final_url and theme_color are part of the discovery
// result even though the current UI does not display them.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct Discovered {
    /// The page URL after redirects — what the user typed, landed.
    pub final_url: String,
    pub suggested_name: String,
    pub start_url: String,
    pub theme_color: Option<String>,
    /// Downloaded bytes of the chosen icon, if any was usable.
    pub icon: Option<(Vec<u8>, IconKind)>,
}

fn http_agent_no_redirect() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_global(Some(std::time::Duration::from_secs(20)))
        .build();
    ureq::Agent::new_with_config(config)
}

/// GET with manual redirect following (so the final URL is
/// known); returns (final_url, body capped at `cap` bytes).
fn fetch_follow(agent: &ureq::Agent, start: &str, cap: usize) -> Result<(String, Vec<u8>), String> {
    use std::io::Read;
    let mut current = start.to_string();
    for _ in 0..=8 {
        let mut resp = agent
            .get(&current)
            .call()
            .map_err(|e| format!("fetch {} failed: {}", current, e))?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            if let Some(loc) = resp.headers().get("location") {
                let loc = loc.to_str().unwrap_or("");
                let next = url::Url::parse(&current)
                    .and_then(|u| u.join(loc))
                    .map_err(|e| format!("bad redirect from {}: {}", current, e))?;
                current = next.to_string();
                continue;
            }
        }
        let mut buf = Vec::new();
        resp.body_mut()
            .as_reader()
            .take(cap as u64)
            .read_to_end(&mut buf)
            .map_err(|e| format!("read {} failed: {}", current, e))?;
        return Ok((current, buf));
    }
    Err(format!("too many redirects from {}", start))
}

/// Add https:// when the input has no scheme.
pub fn normalize_input_url(input: &str) -> Result<String, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("empty URL".to_string());
    }
    let with_scheme = if input.contains("://") {
        input.to_string()
    } else {
        format!("https://{}", input)
    };
    let parsed = url::Url::parse(&with_scheme).map_err(|e| format!("bad URL: {}", e))?;
    if parsed.host_str().is_none() {
        return Err(format!("URL has no host: {}", input));
    }
    Ok(parsed.to_string())
}

fn parse_sizes(s: &str) -> (Vec<(u32, u32)>, bool) {
    let mut sizes = Vec::new();
    let mut scalable = false;
    for part in s.split_whitespace() {
        if part.eq_ignore_ascii_case("any") {
            scalable = true;
            continue;
        }
        if let Some((w, h)) = part.split_once('x') {
            if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
                sizes.push((w, h));
            }
        }
    }
    (sizes, scalable)
}

fn kind_from(url: &str, type_hint: Option<&str>) -> IconKind {
    let t = type_hint.unwrap_or("");
    if t.contains("svg") || url.split('?').next().unwrap_or("").ends_with(".svg") {
        IconKind::Svg
    } else if t.contains("png") || url.split('?').next().unwrap_or("").ends_with(".png") {
        IconKind::Png
    } else {
        IconKind::Other
    }
}

/// Discover the web app at `input`: fetch the page, follow its
/// manifest when it declares one, fall back to the page title
/// and HTML icon links, and download the best icon.
pub fn discover(input: &str) -> Result<Discovered, String> {
    let start = normalize_input_url(input)?;
    let agent = http_agent_no_redirect();
    let (final_url, html_bytes) = fetch_follow(&agent, &start, 3_000_000)?;
    let html = String::from_utf8_lossy(&html_bytes);
    let doc = scraper::Html::parse_document(&html);
    let base = url::Url::parse(&final_url).map_err(|e| e.to_string())?;

    let link_sel = scraper::Selector::parse("link").unwrap();
    let mut manifest_href: Option<String> = None;
    let mut html_icons: Vec<IconCandidate> = Vec::new();
    for el in doc.select(&link_sel) {
        let v = el.value();
        let rel = v.attr("rel").unwrap_or("").to_lowercase();
        let tokens: Vec<&str> = rel.split_whitespace().collect();
        let href = v.attr("href").unwrap_or("");
        if href.is_empty() {
            continue;
        }
        if tokens.contains(&"manifest") {
            manifest_href = Some(href.to_string());
        } else if tokens.contains(&"apple-touch-icon")
            || tokens.contains(&"apple-touch-icon-precomposed")
            || tokens.contains(&"icon")
        {
            let resolved = base.join(href).map(|u| u.to_string()).unwrap_or_default();
            if resolved.is_empty() {
                continue;
            }
            let (sizes, scalable) = v
                .attr("sizes")
                .map(parse_sizes)
                .unwrap_or_else(|| (Vec::new(), false));
            html_icons.push(IconCandidate {
                kind: kind_from(&resolved, v.attr("type")),
                url: resolved,
                sizes,
                scalable,
                maskable_only: false,
            });
        }
    }

    let title_sel = scraper::Selector::parse("title").unwrap();
    let page_title = doc
        .select(&title_sel)
        .next()
        .map(|t| t.text().collect::<String>().trim().to_string())
        .filter(|t| !t.is_empty());

    let mut name: Option<String> = None;
    let mut start_url: Option<String> = None;
    let mut theme_color: Option<String> = None;
    let mut manifest_icons: Vec<IconCandidate> = Vec::new();

    if let Some(href) = manifest_href {
        if let Ok(manifest_url) = base.join(&href) {
            if let Ok((_, bytes)) = fetch_follow(&agent, manifest_url.as_str(), 512_000) {
                if let Ok(m) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                    name = m
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| {
                            m.get("short_name")
                                .and_then(|v| v.as_str())
                                .map(str::to_string)
                        });
                    if let Some(su) = m.get("start_url").and_then(|v| v.as_str()) {
                        if let Ok(u) = manifest_url.join(su) {
                            start_url = Some(u.to_string());
                        }
                    }
                    theme_color = m
                        .get("theme_color")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    if let Some(icons) = m.get("icons").and_then(|v| v.as_array()) {
                        for icon in icons {
                            let src = icon.get("src").and_then(|v| v.as_str()).unwrap_or("");
                            if src.is_empty() {
                                continue;
                            }
                            let resolved = manifest_url
                                .join(src)
                                .map(|u| u.to_string())
                                .unwrap_or_default();
                            if resolved.is_empty() {
                                continue;
                            }
                            let (sizes, scalable) = icon
                                .get("sizes")
                                .and_then(|v| v.as_str())
                                .map(parse_sizes)
                                .unwrap_or_else(|| (Vec::new(), false));
                            let purpose = icon
                                .get("purpose")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_lowercase();
                            manifest_icons.push(IconCandidate {
                                kind: kind_from(
                                    &resolved,
                                    icon.get("type").and_then(|v| v.as_str()),
                                ),
                                url: resolved,
                                sizes,
                                scalable,
                                maskable_only: purpose.contains("maskable")
                                    && !purpose.contains("any"),
                            });
                        }
                    }
                }
            }
        }
    }

    // Favicon of last resort.
    if manifest_icons.is_empty() && html_icons.is_empty() {
        if let Ok(u) = base.join("/favicon.ico") {
            html_icons.push(IconCandidate {
                url: u.to_string(),
                sizes: Vec::new(),
                scalable: false,
                kind: IconKind::Other,
                maskable_only: false,
            });
        }
    }

    let candidates = if manifest_icons.is_empty() {
        html_icons
    } else {
        manifest_icons
    };
    let icon = pick_icon(&candidates).and_then(|chosen| {
        fetch_follow(&agent, &chosen.url, 8_000_000)
            .ok()
            .map(|(_, bytes)| (bytes, chosen.kind.clone()))
    });

    let host = base.host_str().unwrap_or("").to_string();
    Ok(Discovered {
        start_url: start_url.unwrap_or_else(|| final_url.clone()),
        suggested_name: name.or(page_title).unwrap_or_else(|| host.clone()),
        final_url,
        theme_color,
        icon,
    })
}

// ---------------------------------------------------------------------------
// Create / remove / settings
// ---------------------------------------------------------------------------

pub struct CreateSpec {
    pub name: String,
    pub start_url: String,
    pub icon: Option<(Vec<u8>, IconKind)>,
    pub close_to_tray: bool,
    pub autostart: bool,
    pub force_mobile: bool,
}

/// Cast a new web app: profile dir + app.toml + icons + launcher.
/// Returns the installed app.
pub fn create_app(spec: CreateSpec) -> Result<WebApp, String> {
    let slug = unique_slug(&spec.name);
    let app_id = app_id_for_slug(&slug);
    let profile = profiles_root().join(&slug);
    std::fs::create_dir_all(&profile).map_err(|e| format!("cannot create profile: {}", e))?;

    // Auto color (src/autocolor.rs): when it is on, a new
    // app's icon is captured as the app's original and the
    // recolored variant is what gets installed.
    let recolored;
    let icon_ref = match &spec.icon {
        Some(icon) if crate::autocolor::is_enabled() => {
            recolored = crate::autocolor::capture_and_recolor(&slug, icon);
            Some(&recolored)
        }
        other => other.as_ref(),
    };

    // Icon into the profile.
    let icon_field = write_icon_files(&profile, &app_id, &spec.name, icon_ref)?;

    let cfg = AppConfig {
        schema: 1,
        name: spec.name.clone(),
        start_url: spec.start_url.clone(),
        icon: icon_field,
        close_to_tray: spec.close_to_tray,
        autostart: spec.autostart,
        force_mobile: spec.force_mobile,
    };
    cfg.save(&profile)?;

    write_launcher(&slug, &cfg, false)?;
    if spec.autostart {
        write_launcher(&slug, &cfg, true)?;
    }
    validate_desktop(&applications_dir().join(format!("{}.desktop", app_id)));
    // A fresh install can reuse a slug whose icon texture the
    // shell still holds from a previous install (see
    // restart_shell_for_icon_change).
    restart_shell_for_icon_change();

    get_app(&slug)
}

/// Write an icon into a profile and the hicolor theme,
/// exactly as create does: an SVG stays an SVG; anything else
/// is decoded, stored as icon.png, and gets a tray copy and
/// the hicolor PNG set. `None` generates the placeholder.
/// Returns the app.toml icon field. Callers replacing an
/// existing icon clear the old files first (see
/// clear_icon_files and remove_hicolor_icons) so a format
/// change never leaves a stale file behind.
fn write_icon_files(
    profile: &std::path::Path,
    app_id: &str,
    name: &str,
    icon: Option<&(Vec<u8>, IconKind)>,
) -> Result<Option<String>, String> {
    let (icon_field, raster) = match icon {
        Some((bytes, IconKind::Svg)) => {
            std::fs::write(profile.join("icon.svg"), bytes)
                .map_err(|e| format!("cannot write icon.svg: {}", e))?;
            (Some("icon.svg".to_string()), None)
        }
        Some((bytes, _)) => {
            let img = decode_icon(bytes)?;
            write_png(&img, &profile.join("icon.png"))?;
            (Some("icon.png".to_string()), Some(img))
        }
        None => {
            let img = placeholder_icon(name);
            write_png(&img, &profile.join("icon.png"))?;
            (Some("icon.png".to_string()), Some(img))
        }
    };

    if let Some(img) = &raster {
        // Tray copy at ~128px and the hicolor set.
        let tray = resize_to(img, 128);
        write_png(&tray, &profile.join("tray-icon.png"))?;
        install_hicolor_png(img, app_id)?;
    } else {
        install_hicolor_svg(&profile.join("icon.svg"), app_id)?;
    }
    Ok(icon_field)
}

/// Remove an app's icon files from its profile (icon + tray
/// copy), before a replacement icon is written.
fn clear_icon_files(profile: &std::path::Path) {
    for f in ["icon.png", "icon.svg", "tray-icon.png"] {
        let _ = std::fs::remove_file(profile.join(f));
    }
}

/// Remove an app's icons from the hicolor theme (every size
/// directory, png and svg).
fn remove_hicolor_icons(app_id: &str) {
    if let Ok(sizes) = std::fs::read_dir(icons_root()) {
        for size_dir in sizes.flatten() {
            let apps = size_dir.path().join("apps");
            let _ = std::fs::remove_file(apps.join(format!("{}.png", app_id)));
            let _ = std::fs::remove_file(apps.join(format!("{}.svg", app_id)));
        }
    }
}

/// The icon kind for a user-picked image file: SVG by
/// extension, raster otherwise (validated by decoding when
/// the icon is loaded or written).
pub fn icon_kind_for_path(path: &std::path::Path) -> IconKind {
    match path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .as_deref()
    {
        Some("svg") => IconKind::Svg,
        _ => IconKind::Other,
    }
}

/// Read a user-picked icon image file for an edit: bytes plus
/// kind, with raster images validated by decoding (the same
/// check create applies to a downloaded icon).
pub fn load_icon_file(path: &std::path::Path) -> Result<(Vec<u8>, IconKind), String> {
    let bytes =
        std::fs::read(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    let kind = icon_kind_for_path(path);
    if kind != IconKind::Svg {
        decode_icon(&bytes)?;
    }
    Ok((bytes, kind))
}

fn decode_icon(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    image::load_from_memory(bytes).map_err(|e| format!("cannot decode icon: {}", e))
}

fn write_png(img: &image::DynamicImage, path: &std::path::Path) -> Result<(), String> {
    img.save_with_format(path, image::ImageFormat::Png)
        .map_err(|e| format!("cannot write {}: {}", path.display(), e))
}

fn resize_to(img: &image::DynamicImage, max: u32) -> image::DynamicImage {
    if img.width() <= max && img.height() <= max {
        return img.clone();
    }
    img.resize(max, max, image::imageops::FilterType::Lanczos3)
}

fn install_hicolor_png(img: &image::DynamicImage, app_id: &str) -> Result<(), String> {
    let native = img.width().min(img.height());
    let mut sizes: Vec<u32> = [512, 256, 192, 128, 96, 64, 48]
        .into_iter()
        .filter(|s| *s <= native)
        .collect();
    if sizes.is_empty() || (!sizes.contains(&native) && native >= 32) {
        sizes.push(native);
    }
    for size in sizes {
        let dir = icons_root().join(format!("{}x{}", size, size)).join("apps");
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
        let resized = resize_to(img, size);
        write_png(&resized, &dir.join(format!("{}.png", app_id)))?;
    }
    Ok(())
}

fn install_hicolor_svg(svg_path: &std::path::Path, app_id: &str) -> Result<(), String> {
    let dir = icons_root().join("scalable").join("apps");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    std::fs::copy(svg_path, dir.join(format!("{}.svg", app_id)))
        .map_err(|e| format!("cannot install icon: {}", e))?;
    Ok(())
}

/// A generated stand-in icon: deep Purple Haze background with a
/// lime ingot trapezoid. Used when a site offers no usable icon.
pub fn placeholder_icon(_name: &str) -> image::DynamicImage {
    let size = 512u32;
    let mut img = image::RgbaImage::new(size, size);
    let bg = image::Rgba([0x0C, 0x07, 0x0D, 0xFF]);
    let bar = image::Rgba([0xA8, 0xE0, 0x00, 0xFF]);
    let edge = image::Rgba([0x6B, 0x3F, 0xA0, 0xFF]);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = bg;
        // Ingot trapezoid: wide top, narrower bottom, mid band.
        let (cx, cy) = (x as f32 / size as f32, y as f32 / size as f32);
        let in_y = (0.36..=0.64).contains(&cy);
        let half = 0.30 - 0.10 * ((cy - 0.36) / 0.28).clamp(0.0, 1.0);
        if in_y && (cx - 0.5).abs() <= half {
            *px = bar;
        } else if (0.30..=0.70).contains(&cy) && (cx - 0.5).abs() <= half + 0.012 {
            *px = edge;
        }
    }
    image::DynamicImage::ImageRgba8(img)
}

/// Quote one Exec argument when it needs it (desktop-entry rules:
/// double quotes, backslash-escaped ", `, $, \).
fn exec_quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '/' | '.' | '-' | '_' | ':' | '@' | '%' | '+' | '=' | ',')
        })
    {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    for c in arg.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// Render the .desktop text for an app. `autostart` variants
/// launch the host hidden (tray mode) from ~/.config/autostart.
pub fn desktop_entry(slug: &str, cfg: &AppConfig, autostart: bool) -> String {
    let app_id = app_id_for_slug(slug);
    let profile = profiles_root().join(slug);
    let mut exec = format!(
        "iron --app-profile {} --app-id {}",
        exec_quote(&profile.to_string_lossy()),
        app_id
    );
    if autostart {
        exec.push_str(" --app-hidden");
    }
    exec.push(' ');
    exec.push_str(&exec_quote(&cfg.start_url));
    let host = url::Url::parse(&cfg.start_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default();
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={name}\n\
         Comment=Web app: {host}\n\
         Exec={exec}\n\
         Icon={app_id}\n\
         Terminal=false\n\
         Categories=Network;WebBrowser;\n\
         StartupWMClass={app_id}\n\
         X-Ingot-WebApp=true\n",
        name = cfg.name,
        host = host,
        exec = exec,
        app_id = app_id
    )
}

fn write_launcher(slug: &str, cfg: &AppConfig, autostart: bool) -> Result<(), String> {
    let app_id = app_id_for_slug(slug);
    let dir = if autostart {
        autostart_dir()
    } else {
        applications_dir()
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    let path = dir.join(format!("{}.desktop", app_id));
    std::fs::write(&path, desktop_entry(slug, cfg, autostart))
        .map_err(|e| format!("cannot write {}: {}", path.display(), e))
}

fn validate_desktop(path: &std::path::Path) {
    let _ = std::process::Command::new("desktop-file-validate")
        .arg(path)
        .output();
}

/// Update one setting in app.toml (and the autostart entry, for
/// the autostart flag). Returns the updated app.
pub fn set_flag(slug: &str, flag: &str, value: bool) -> Result<WebApp, String> {
    let profile = profiles_root().join(slug);
    let mut cfg = AppConfig::load(&profile)?;
    match flag {
        "close_to_tray" => cfg.close_to_tray = value,
        "autostart" => cfg.autostart = value,
        "force_mobile" => cfg.force_mobile = value,
        other => return Err(format!("unknown setting '{}'", other)),
    }
    cfg.save(&profile)?;
    if flag == "autostart" {
        let auto_path = autostart_dir().join(format!("{}.desktop", app_id_for_slug(slug)));
        if value {
            write_launcher(slug, &cfg, true)?;
        } else if auto_path.exists() {
            std::fs::remove_file(&auto_path)
                .map_err(|e| format!("cannot remove autostart entry: {}", e))?;
        }
    }
    get_app(slug)
}

pub struct EditSpec {
    pub name: String,
    pub start_url: String,
    /// Replacement icon (bytes + kind, as in CreateSpec);
    /// None keeps the app's current icon untouched.
    pub icon: Option<(Vec<u8>, IconKind)>,
    pub close_to_tray: bool,
    pub autostart: bool,
    pub force_mobile: bool,
}

/// Edit an installed app in place: every field the create
/// flow sets (name, start URL, icon, close-to-tray, start at
/// login) can change. The slug — and with it the app id, the
/// profile directory, and all of the app's local data — never
/// changes, so a new name or URL takes effect in the existing
/// profile and launchers without a reinstall. Validation
/// matches create: the name must be non-empty and the URL
/// must parse with a host (the same check discovery applies
/// to its input), and a replacement raster icon must decode.
/// Everything is validated before anything on disk changes.
pub fn update_app(slug: &str, spec: EditSpec) -> Result<WebApp, String> {
    let app = get_app(slug)?;
    let profile = app.profile_dir.clone();

    let name = spec.name.trim().to_string();
    if name.is_empty() {
        return Err("the name cannot be empty".to_string());
    }
    let start_url = normalize_input_url(&spec.start_url)?;
    if let Some((bytes, kind)) = &spec.icon {
        if *kind != IconKind::Svg {
            // Validate now; the write below decodes again.
            decode_icon(bytes)?;
        }
    }

    let mut cfg = AppConfig::load(&profile)?;
    cfg.name = name;
    cfg.start_url = start_url;
    cfg.close_to_tray = spec.close_to_tray;
    cfg.autostart = spec.autostart;
    cfg.force_mobile = spec.force_mobile;

    // Auto color: when it is on, a replacement icon becomes
    // the app's stored original and the recolored variant is
    // what gets installed.
    let recolored;
    let icon = match &spec.icon {
        Some(icon) if crate::autocolor::is_enabled() => {
            recolored = crate::autocolor::capture_and_recolor(slug, icon);
            Some(&recolored)
        }
        other => other.as_ref(),
    };
    if let Some(icon) = icon {
        clear_icon_files(&profile);
        remove_hicolor_icons(&app.app_id);
        cfg.icon = write_icon_files(&profile, &app.app_id, &cfg.name, Some(icon))?;
        refresh_icon_cache();
        restart_shell_for_icon_change();
    }
    cfg.save(&profile)?;

    // The launchers carry the name and the URL, so both are
    // rewritten; the autostart entry follows the flag, the
    // same rule set_flag applies.
    write_launcher(slug, &cfg, false)?;
    let auto_path = autostart_dir().join(format!("{}.desktop", app.app_id));
    if cfg.autostart {
        write_launcher(slug, &cfg, true)?;
    } else if auto_path.exists() {
        std::fs::remove_file(&auto_path)
            .map_err(|e| format!("cannot remove autostart entry: {}", e))?;
    }
    validate_desktop(&applications_dir().join(format!("{}.desktop", app.app_id)));

    get_app(slug)
}

/// True when a /proc cmdline is the Iron host process for one
/// specific web app: argv[0] is the iron binary and the argv
/// carries BOTH `--app-id <app_id>` and `--app-profile <profile>`
/// as exact arguments (the `--flag=value` form also counts).
/// Requiring both, exactly, means no unrelated process can match.
fn cmdline_is_host(args: &[String], app_id: &str, profile: &str) -> bool {
    let Some(prog) = args.first() else {
        return false;
    };
    let prog_name = std::path::Path::new(prog)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if prog_name != "iron" && prog_name != "iron.bin" {
        return false;
    }
    let has_pair = |flag: &str, value: &str| -> bool {
        args.windows(2).any(|w| w[0] == flag && w[1] == value)
            || args.iter().any(|a| a == &format!("{}={}", flag, value))
    };
    has_pair("--app-id", app_id) && has_pair("--app-profile", profile)
}

/// PIDs of running Iron host processes for this app (window open
/// or tray-resident), by strict /proc cmdline match.
fn host_pids(app: &WebApp) -> Vec<u32> {
    let profile = app.profile_dir.to_string_lossy().into_owned();
    let mut pids = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return pids;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        if pid == std::process::id() {
            continue;
        }
        let Ok(raw) = std::fs::read(format!("/proc/{}/cmdline", pid)) else {
            continue;
        };
        let args: Vec<String> = raw
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect();
        if cmdline_is_host(&args, &app.app_id, &profile) {
            pids.push(pid);
        }
    }
    pids
}

/// Stop this app's Iron host process if one is running. SIGTERM
/// first, up to ~3s to exit, then SIGKILL. Ok when nothing was
/// running or every matched process exited; Err when a matched
/// process could not be terminated, so the caller can report it
/// instead of deleting files from under a live app.
fn stop_host_process(app: &WebApp) -> Result<(), String> {
    let initial = host_pids(app);
    if initial.is_empty() {
        return Ok(());
    }
    for &pid in &initial {
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut survivors: Vec<u32> = initial.clone();
    while std::time::Instant::now() < deadline {
        let current = host_pids(app);
        survivors.retain(|pid| current.contains(pid));
        if survivors.is_empty() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let mut failures: Vec<String> = Vec::new();
    for &pid in &survivors {
        let rc = unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        if rc != 0 {
            failures.push(format!("pid {}: {}", pid, std::io::Error::last_os_error()));
        }
    }
    if !failures.is_empty() {
        return Err(format!(
            "could not stop the running {} app: {}",
            app.name,
            failures.join(", ")
        ));
    }
    // SIGKILL is not instantaneous; settle briefly, then verify.
    std::thread::sleep(std::time::Duration::from_millis(200));
    let current = host_pids(app);
    let still: Vec<u32> = initial
        .iter()
        .copied()
        .filter(|pid| current.contains(pid))
        .collect();
    if still.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "could not stop the running {} app: pid(s) {:?} still alive",
            app.name, still
        ))
    }
}

/// Write a replacement icon into an app's profile and the
/// hicolor theme (clearing the old files first, through the
/// same writer create uses) and record it in app.toml. Does
/// NOT refresh the GTK cache or restart the shell — callers
/// decide (single installs do both; batch operations do them
/// once at the end).
fn swap_icon_files(app: &WebApp, icon: &(Vec<u8>, IconKind)) -> Result<(), String> {
    let mut cfg = AppConfig::load(&app.profile_dir)?;
    clear_icon_files(&app.profile_dir);
    remove_hicolor_icons(&app.app_id);
    cfg.icon = write_icon_files(&app.profile_dir, &app.app_id, &cfg.name, Some(icon))?;
    cfg.save(&app.profile_dir)
}

/// Install a replacement icon for an installed app, with the
/// cache refresh and shell restart that make it visible.
#[allow(dead_code)]
pub fn install_icon(slug: &str, icon: &(Vec<u8>, IconKind)) -> Result<WebApp, String> {
    let app = get_app(slug)?;
    swap_icon_files(&app, icon)?;
    refresh_icon_cache();
    restart_shell_for_icon_change();
    get_app(slug)
}

/// Install a replacement icon without the cache/shell
/// refresh; the caller performs them once after a batch.
pub fn install_icon_batched(slug: &str, icon: &(Vec<u8>, IconKind)) -> Result<WebApp, String> {
    let app = get_app(slug)?;
    swap_icon_files(&app, icon)?;
    get_app(slug)
}

/// Restart the Noctalia shell after an icon is installed or
/// replaced, so the bar picks the new icon up immediately.
///
/// Why this is needed: Noctalia's texture cache keys decoded
/// icons by (path, size, generation), and the generation for a
/// path only advances when one of its own Image widgets asks
/// for a reload — the tray widget never does. Rewriting an
/// icon at the same path (what an edit does: the icon name is
/// the app id, the size dirs are fixed) therefore leaves the
/// bar showing the old pixels indefinitely; the theme-change
/// reload re-resolves the same path and re-acquires the stale
/// texture. Verified live 2026-12-23 with a throwaway entry:
/// after an edit the bar kept the old icon through a window
/// close/reopen and even a full process restart, and only a
/// fresh shell (or an unrelated cache eviction) showed the
/// new one. A shell restart rebuilds the cache from disk.
///
/// Best-effort: only attempted when the noctalia user service
/// is active, and any failure is ignored (headless runs,
/// tests, other shells).
pub(crate) fn restart_shell_for_icon_change() {
    let active = std::process::Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", "noctalia.service"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if active {
        let _ = std::process::Command::new("systemctl")
            .args(["--user", "restart", "noctalia.service"])
            .output();
    }
}

/// Best-effort icon-cache refresh after icons are removed; a
/// missing gtk-update-icon-cache or a failed run is not an error.
pub(crate) fn refresh_icon_cache() {
    let _ = std::process::Command::new("gtk-update-icon-cache")
        .arg("--force")
        .arg("--ignore-theme-index")
        .arg(icons_root())
        .output();
}

/// Ingot's own icon, drawn in the same Purple Haze artwork as
/// the SVG asset: dark rounded tile, purple border, lime ingot
/// trapezoid with a lighter top facet, purple underline bar.
/// Coordinates are in the SVG's 512-space, scaled to `size`.
pub fn ingot_icon(size: u32) -> image::DynamicImage {
    let s = size as f32 / 512.0;
    let mut img = image::RgbaImage::new(size, size);
    let bg = image::Rgba([0x0C, 0x07, 0x0D, 0xFF]);
    let purple = image::Rgba([0x6B, 0x3F, 0xA0, 0xFF]);
    let lime = image::Rgba([0xA8, 0xE0, 0x00, 0xFF]);
    let lime_hi = image::Rgba([0xCD, 0xF2, 0x7D, 0xFF]);
    let transparent = image::Rgba([0, 0, 0, 0]);
    // Inside a rounded rect given by its box and corner radius.
    let in_rrect = |x: f32, y: f32, lo: f32, hi: f32, r: f32| -> bool {
        let cx = x.clamp(lo + r, hi - r);
        let cy = y.clamp(lo + r, hi - r);
        (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r
    };
    for (x, y, px) in img.enumerate_pixels_mut() {
        let (fx, fy) = (x as f32 / s, y as f32 / s);
        *px = transparent;
        if in_rrect(fx, fy, 16.0, 496.0, 88.0) {
            *px = if in_rrect(fx, fy, 26.0, 486.0, 78.0) {
                bg
            } else {
                purple // border ring
            };
        }
        // Ingot trapezoid: wide top (120..392 @ y190) tapering
        // to the base (172..340 @ y330).
        if (190.0..330.0).contains(&fy) {
            let t = (fy - 190.0) / 140.0;
            let left = 120.0 + 52.0 * t;
            let right = 392.0 - 52.0 * t;
            if (left..=right).contains(&fx) {
                *px = lime;
            }
            // Lighter top facet (120..392 @ y190 -> 140..372 @ y246).
            if fy < 246.0 {
                let t2 = (fy - 190.0) / 56.0;
                let fleft = 120.0 + 20.0 * t2;
                let fright = 392.0 - 20.0 * t2;
                if (fleft..=fright).contains(&fx) {
                    *px = lime_hi;
                }
            }
        }
        // Purple underline bar: rounded rect
        // (196,352)-(316,366) with radius 7.
        let bx = fx.clamp(203.0, 309.0);
        let by = fy.clamp(359.0, 359.0);
        if (fx - bx) * (fx - bx) + (fy - by) * (fy - by) <= 49.0 {
            *px = purple;
        }
    }
    image::DynamicImage::ImageRgba8(img)
}

fn write_if_changed(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    match std::fs::read(path) {
        Ok(existing) if existing == bytes => Ok(()),
        _ => std::fs::write(path, bytes)
            .map_err(|e| format!("cannot write {}: {}", path.display(), e)),
    }
}

/// Install Ingot's own icon into the user's hicolor theme:
/// the scalable SVG plus drawn PNGs at 128 and 256.
fn install_self_icons() -> Result<(), String> {
    let svg_dir = icons_root().join("scalable").join("apps");
    std::fs::create_dir_all(&svg_dir)
        .map_err(|e| format!("cannot create {}: {}", svg_dir.display(), e))?;
    write_if_changed(
        &svg_dir.join(format!("{}.svg", INGOT_APP_ID)),
        SELF_ICON_SVG,
    )?;
    for size in [128u32, 256] {
        let dir = icons_root().join(format!("{}x{}", size, size)).join("apps");
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
        let mut bytes = std::io::Cursor::new(Vec::new());
        ingot_icon(size)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .map_err(|e| format!("cannot encode icon: {}", e))?;
        write_if_changed(&dir.join(format!("{}.png", INGOT_APP_ID)), bytes.get_ref())?;
    }
    Ok(())
}

/// Decide the new contents of Ingot's own launcher file.
/// `exec_arg` is the already-quoted absolute path of the
/// running binary. Returns None when the file must be left
/// exactly as it is: Exec already points at this binary, or a
/// foreign file with no Exec line (never stomp hand edits).
/// When only the Exec path changed, just that line is replaced
/// and every other line is preserved verbatim.
fn self_launcher_update(existing: Option<&str>, exec_arg: &str) -> Option<String> {
    let exec_line = format!("Exec={}", exec_arg);
    match existing {
        None => Some(format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Ingot\n\
             Comment=Cast web pages into standalone apps for the Iron runtime\n\
             {exec_line}\n\
             Icon={INGOT_APP_ID}\n\
             Terminal=false\n\
             Categories=Utility;\n\
             StartupWMClass={INGOT_APP_ID}\n"
        )),
        Some(text) => {
            let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
            let pos = lines.iter().position(|l| l.starts_with("Exec="))?;
            if lines[pos] == exec_line {
                return None;
            }
            lines[pos] = exec_line;
            let mut out = lines.join("\n");
            out.push('\n');
            Some(out)
        }
    }
}

/// First-GUI-run self-install: Ingot's icon in the user's
/// hicolor theme and a launcher in ~/.local/share/applications
/// whose Exec is this binary's absolute path, so Ingot appears
/// in the desktop's app launcher even when the session's
/// XDG_DATA_DIRS does not include the install prefix (e.g. a
/// Homebrew prefix). Idempotent; see self_launcher_update for
/// the no-stomp rules.
pub fn ensure_self_launcher() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot locate own binary: {}", e))?;
    let exec_arg = exec_quote(&exe.to_string_lossy());
    install_self_icons()?;
    let dir = applications_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    let path = dir.join(format!("{}.desktop", INGOT_APP_ID));
    let existing = std::fs::read_to_string(&path).ok();
    if let Some(text) = self_launcher_update(existing.as_deref(), &exec_arg) {
        std::fs::write(&path, text)
            .map_err(|e| format!("cannot write {}: {}", path.display(), e))?;
        validate_desktop(&path);
    }
    refresh_icon_cache();
    Ok(())
}

/// Uninstall: stop the app's host process if it is running
/// (window open or tray-resident), then remove the launcher,
/// autostart entry, hicolor icons, and the profile directory
/// (all of the app's local data), and refresh the icon cache.
/// A host process that cannot be stopped aborts the uninstall
/// with an error rather than having its files deleted from
/// under it or surviving as an orphan tray entry.
pub fn remove_app(slug: &str) -> Result<(), String> {
    let app = get_app(slug)?;
    stop_host_process(&app)?;
    let launcher = applications_dir().join(format!("{}.desktop", app.app_id));
    let _ = std::fs::remove_file(&launcher);
    let auto = autostart_dir().join(format!("{}.desktop", app.app_id));
    let _ = std::fs::remove_file(&auto);
    // Hicolor icons at every size this app may have installed.
    remove_hicolor_icons(&app.app_id);
    refresh_icon_cache();
    std::fs::remove_dir_all(&app.profile_dir)
        .map_err(|e| format!("cannot remove profile: {}", e))?;
    // Drop the app's auto-color bookkeeping (original icon,
    // per-theme recolors), if any.
    crate::autocolor::forget(slug);
    Ok(())
}

/// Launch an installed app through its .desktop identity.
pub fn launch_app(slug: &str) -> Result<(), String> {
    let app = get_app(slug)?;
    std::process::Command::new("gtk-launch")
        .arg(&app.app_id)
        .spawn()
        .map_err(|e| format!("gtk-launch failed: {}", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_cases() {
        assert_eq!(slugify("Excalidraw"), "excalidraw");
        assert_eq!(slugify("Google  Calendar!"), "google-calendar");
        assert_eq!(slugify("  --Weird__Name-- "), "weird-name");
        assert_eq!(slugify("!!!"), "app");
        assert_eq!(slugify("Nx"), "nx");
    }

    #[test]
    fn normalize_adds_https() {
        assert_eq!(
            normalize_input_url("example.com").unwrap(),
            "https://example.com/"
        );
        assert_eq!(
            normalize_input_url("https://example.com/x").unwrap(),
            "https://example.com/x"
        );
        assert!(normalize_input_url("").is_err());
    }

    #[test]
    fn exec_quote_rules() {
        assert_eq!(exec_quote("https://example.com/"), "https://example.com/");
        assert_eq!(exec_quote("/home/a b/iron"), "\"/home/a b/iron\"");
    }

    #[test]
    fn cmdline_host_match_is_strict() {
        let profile = "/home/u/.local/share/iron-webapps/foo";
        let app_id = "org.blueak.iron.webapp.foo";
        let args: Vec<String> = [
            "/home/linuxbrew/.linuxbrew/bin/iron",
            "--app-profile",
            profile,
            "--app-id",
            app_id,
            "https://example.com/",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert!(cmdline_is_host(&args, app_id, profile));
        // A different app, or the same app id with another
        // profile, must not match.
        assert!(!cmdline_is_host(
            &args,
            "org.blueak.iron.webapp.bar",
            profile
        ));
        assert!(!cmdline_is_host(
            &args,
            app_id,
            "/home/u/.local/share/iron-webapps/bar"
        ));
        // The iron binary without host flags is not a host.
        let browser: Vec<String> = ["iron", "https://example.com/"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(!cmdline_is_host(&browser, app_id, profile));
        // The --flag=value form also counts.
        let eq: Vec<String> = [
            "iron.bin",
            "--app-id=org.blueak.iron.webapp.foo",
            "--app-profile=/p",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert!(cmdline_is_host(&eq, app_id, "/p"));
    }

    #[test]
    fn self_launcher_create_and_update_rules() {
        // Missing file: a full entry with the absolute Exec.
        let created = self_launcher_update(None, "/opt/bin/ingot.bin").unwrap();
        assert!(created.contains("Exec=/opt/bin/ingot.bin"));
        assert!(created.contains("Icon=com.akinus21.ingot"));
        assert!(created.contains("StartupWMClass=com.akinus21.ingot"));
        assert!(created.contains("Categories=Utility;"));
        // Same Exec: leave the file untouched.
        assert!(self_launcher_update(Some(&created), "/opt/bin/ingot.bin").is_none());
        // Changed Exec path: only the Exec line changes; a
        // user's other edits survive.
        let edited = created.replace("Name=Ingot", "Name=My Ingot");
        let updated = self_launcher_update(Some(&edited), "/new/bin/ingot.bin").unwrap();
        assert!(updated.contains("Exec=/new/bin/ingot.bin"));
        assert!(updated.contains("Name=My Ingot"));
        // Foreign file with no Exec line: never stomp it.
        assert!(
            self_launcher_update(Some("[Desktop Entry]\nName=X\n"), "/opt/bin/ingot.bin").is_none()
        );
    }

    #[test]
    fn pick_icon_prefers_adequate_png() {
        let cands = vec![
            IconCandidate {
                url: "a".into(),
                sizes: vec![(512, 512)],
                scalable: false,
                kind: IconKind::Png,
                maskable_only: true,
            },
            IconCandidate {
                url: "b".into(),
                sizes: vec![(192, 192)],
                scalable: false,
                kind: IconKind::Png,
                maskable_only: false,
            },
            IconCandidate {
                url: "c".into(),
                sizes: vec![(512, 512)],
                scalable: false,
                kind: IconKind::Png,
                maskable_only: false,
            },
        ];
        // purpose-any beats maskable; among purpose-any, the
        // smallest adequate (192) beats 512.
        assert_eq!(pick_icon(&cands).unwrap().url, "b");
    }

    #[test]
    fn pick_icon_svg_wins_and_fallback_largest() {
        let cands = vec![
            IconCandidate {
                url: "a".into(),
                sizes: vec![(512, 512)],
                scalable: false,
                kind: IconKind::Png,
                maskable_only: false,
            },
            IconCandidate {
                url: "s".into(),
                sizes: vec![],
                scalable: true,
                kind: IconKind::Svg,
                maskable_only: false,
            },
        ];
        assert_eq!(pick_icon(&cands).unwrap().url, "s");
        let small = vec![
            IconCandidate {
                url: "a".into(),
                sizes: vec![(48, 48)],
                scalable: false,
                kind: IconKind::Png,
                maskable_only: false,
            },
            IconCandidate {
                url: "b".into(),
                sizes: vec![(144, 144)],
                scalable: false,
                kind: IconKind::Png,
                maskable_only: false,
            },
        ];
        assert_eq!(pick_icon(&small).unwrap().url, "b");
        assert!(pick_icon(&[]).is_none());
    }

    #[test]
    fn desktop_entry_identity_is_consistent() {
        let cfg = AppConfig {
            schema: 1,
            name: "Excalidraw".into(),
            start_url: "https://excalidraw.com/".into(),
            icon: Some("icon.png".into()),
            close_to_tray: false,
            autostart: false,
            force_mobile: false,
        };
        let text = desktop_entry("excalidraw", &cfg, false);
        assert!(text.contains("Exec=iron --app-profile "));
        assert!(text.contains("--app-id org.blueak.iron.webapp.excalidraw"));
        assert!(text.contains("Icon=org.blueak.iron.webapp.excalidraw"));
        assert!(text.contains("StartupWMClass=org.blueak.iron.webapp.excalidraw"));
        let auto = desktop_entry("excalidraw", &cfg, true);
        assert!(auto.contains("--app-hidden"));
    }

    /// Filesystem tests point XDG_DATA_HOME / XDG_CONFIG_HOME
    /// at a temp dir; the env is process-global, so they hold
    /// this lock for their whole run.
    static FS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct TempHome {
        root: PathBuf,
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl TempHome {
        fn new(tag: &str) -> TempHome {
            let guard = FS_LOCK.lock().unwrap();
            let root =
                std::env::temp_dir().join(format!("ingot-test-{}-{}", tag, std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("data")).unwrap();
            std::fs::create_dir_all(root.join("config")).unwrap();
            std::env::set_var("XDG_DATA_HOME", root.join("data"));
            std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
            TempHome {
                root,
                _guard: guard,
            }
        }
    }

    impl Drop for TempHome {
        fn drop(&mut self) {
            std::env::remove_var("XDG_DATA_HOME");
            std::env::remove_var("XDG_CONFIG_HOME");
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn png_bytes() -> Vec<u8> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        placeholder_icon("Test")
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        cursor.into_inner()
    }

    #[test]
    fn update_app_edits_every_field_and_swaps_icon() {
        let home = TempHome::new("update");
        let created = create_app(CreateSpec {
            name: "Before".into(),
            start_url: "https://example.com/".into(),
            icon: Some((png_bytes(), IconKind::Other)),
            close_to_tray: false,
            autostart: false,
            force_mobile: false,
        })
        .unwrap();
        assert_eq!(created.slug, "before");
        assert!(!created.force_mobile);
        let profile = created.profile_dir.clone();
        assert!(profile.join("icon.png").exists());
        assert!(profile.join("tray-icon.png").exists());
        let hicolor_png = icons_root()
            .join("512x512")
            .join("apps")
            .join(format!("{}.png", created.app_id));
        assert!(hicolor_png.exists());

        // Edit everything at once, swapping the raster icon
        // for an SVG.
        let svg: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\"><rect width=\"64\" height=\"64\" fill=\"#A8E000\"/></svg>";
        let updated = update_app(
            "before",
            EditSpec {
                name: "After Name".into(),
                start_url: "example.org/some/page".into(),
                icon: Some((svg.to_vec(), IconKind::Svg)),
                close_to_tray: true,
                autostart: true,
                force_mobile: true,
            },
        )
        .unwrap();
        // Identity is stable: same slug, app id, and profile.
        assert_eq!(updated.slug, "before");
        assert_eq!(updated.app_id, created.app_id);
        assert_eq!(updated.profile_dir, profile);
        assert_eq!(updated.name, "After Name");
        assert_eq!(updated.start_url, "https://example.org/some/page");
        assert!(updated.close_to_tray);
        assert!(updated.autostart);
        assert!(updated.force_mobile);

        // The change is what is actually stored.
        let cfg = AppConfig::load(&profile).unwrap();
        assert_eq!(cfg.name, "After Name");
        assert_eq!(cfg.start_url, "https://example.org/some/page");
        assert_eq!(cfg.icon.as_deref(), Some("icon.svg"));
        assert!(cfg.force_mobile);

        // set_flag flips force_mobile on its own, like the
        // other flags.
        let flagged = set_flag("before", "force_mobile", false).unwrap();
        assert!(!flagged.force_mobile);
        assert!(!AppConfig::load(&profile).unwrap().force_mobile);
        assert!(
            set_flag("before", "force_mobile", true)
                .unwrap()
                .force_mobile
        );

        // Icon swap: new file in, old files (profile png, tray
        // copy, hicolor pngs) gone; hicolor svg installed.
        assert!(profile.join("icon.svg").exists());
        assert!(!profile.join("icon.png").exists());
        assert!(!profile.join("tray-icon.png").exists());
        assert!(!hicolor_png.exists());
        assert!(icons_root()
            .join("scalable")
            .join("apps")
            .join(format!("{}.svg", created.app_id))
            .exists());

        // Launchers carry the new name and URL; the autostart
        // entry now exists.
        let launcher =
            std::fs::read_to_string(applications_dir().join(format!("{}.desktop", created.app_id)))
                .unwrap();
        assert!(launcher.contains("Name=After Name"));
        assert!(launcher.contains("https://example.org/some/page"));
        assert!(autostart_dir()
            .join(format!("{}.desktop", created.app_id))
            .exists());

        // An edit that keeps the icon leaves it in place, and
        // turning autostart off removes its entry.
        let kept = update_app(
            "before",
            EditSpec {
                name: "After Name".into(),
                start_url: "https://example.org/some/page".into(),
                icon: None,
                close_to_tray: true,
                autostart: false,
                force_mobile: true,
            },
        )
        .unwrap();
        assert_eq!(kept.icon_file, Some(profile.join("icon.svg")));
        assert!(kept.force_mobile);
        assert!(!autostart_dir()
            .join(format!("{}.desktop", created.app_id))
            .exists());
        drop(home);
    }

    #[test]
    fn update_app_rejects_what_create_would_reject() {
        let _home = TempHome::new("update-invalid");
        create_app(CreateSpec {
            name: "Stable".into(),
            start_url: "https://example.com/".into(),
            icon: None,
            close_to_tray: false,
            autostart: false,
            force_mobile: false,
        })
        .unwrap();
        fn base_edit() -> EditSpec {
            EditSpec {
                name: "Stable".into(),
                start_url: "https://example.com/".into(),
                icon: None,
                close_to_tray: false,
                autostart: false,
                force_mobile: false,
            }
        }
        // Empty name.
        assert!(update_app(
            "stable",
            EditSpec {
                name: "   ".into(),
                ..base_edit()
            },
        )
        .is_err());
        // URL with no host.
        assert!(update_app(
            "stable",
            EditSpec {
                start_url: "https://".into(),
                ..base_edit()
            },
        )
        .is_err());
        // Undecodable replacement icon.
        assert!(update_app(
            "stable",
            EditSpec {
                icon: Some((b"not an image".to_vec(), IconKind::Other)),
                ..base_edit()
            },
        )
        .is_err());
        // None of the rejected edits touched the stored app.
        let cfg = AppConfig::load(&profiles_root().join("stable")).unwrap();
        assert_eq!(cfg.name, "Stable");
        assert_eq!(cfg.start_url, "https://example.com/");
        assert_eq!(cfg.icon.as_deref(), Some("icon.png"));
    }

    #[test]
    fn config_roundtrip() {
        let cfg = AppConfig {
            schema: 1,
            name: "Test".into(),
            start_url: "https://example.com/".into(),
            icon: Some("icon.png".into()),
            close_to_tray: true,
            autostart: false,
            force_mobile: true,
        };
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(text.contains("force_mobile = true"));
        let back: AppConfig = toml::from_str(&text).unwrap();
        assert_eq!(back.name, "Test");
        assert!(back.close_to_tray);
        assert!(back.force_mobile);
        // Older app.tomls without the field load with it off.
        let old: AppConfig =
            toml::from_str("schema = 1\nname = \"Old\"\nstart_url = \"https://example.com/\"\n")
                .unwrap();
        assert!(!old.force_mobile);
    }
}
