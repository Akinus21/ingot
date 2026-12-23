//! Ingot — cast web pages into standalone apps.
//!
//! Ingot is the manager half of the Iron web-apps system: it
//! discovers a site's web app manifest, casts it into a profile +
//! launcher under the shared contract, and manages the installed
//! set. Iron is only the runtime (see Iron's docs/webapps.md).
//!
//! Usage:
//!   ingot                      open the manager window
//!   ingot <url>                open the manager with the create
//!                              flow prefilled (Iron's :install-app
//!                              hook calls it this way)
//!   ingot add <url> [--name N] [--close-to-tray] [--autostart]
//!                              [--mobile] create without the GUI
//!   ingot list                 list installed web apps
//!   ingot launch <slug>        launch an installed web app
//!   ingot set <slug> close_to_tray=true|false
//!   ingot set <slug> autostart=true|false
//!   ingot set <slug> force_mobile=true|false
//!   ingot edit <slug> [--name N] [--url U] [--icon PATH]
//!                     [--mobile|--no-mobile]
//!   ingot autocolor apply      recolor icons to the Noctalia
//!                              theme (auto color must be on)
//!   ingot remove <slug> --yes  uninstall (deletes app data)
//!   ingot --version

mod autocolor;
mod core;
mod theme;
mod ui;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        None => ui::run(None),
        Some("--version") | Some("-V") => {
            println!("ingot {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("--help") | Some("-h") => {
            print_usage();
            ExitCode::SUCCESS
        }
        Some("add") => cli_add(&args[1..]),
        Some("list") => cli_list(),
        Some("launch") => match args.get(1) {
            Some(slug) => run_result(core::launch_app(slug)),
            None => usage_error("launch needs a slug (see `ingot list`)"),
        },
        Some("remove") => cli_remove(&args[1..]),
        Some("set") => cli_set(&args[1..]),
        Some("edit") => cli_edit(&args[1..]),
        Some("autocolor") => cli_autocolor(&args[1..]),
        Some(url) if looks_like_url(url) => ui::run(Some(url.to_string())),
        Some(other) => usage_error(&format!("unknown argument '{}'", other)),
    }
}

fn looks_like_url(s: &str) -> bool {
    s.starts_with("http://")
        || s.starts_with("https://")
        || (s.contains('.') && !s.chars().any(char::is_whitespace))
}

/// `ingot autocolor apply` — the headless entry point that
/// Noctalia's theme-change hooks reach (via the SprayPaint
/// orchestrator script) when the theme changes. Applies
/// the current theme's recolor to every app (only when
/// auto color is enabled; see src/autocolor.rs).
fn cli_autocolor(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("apply") => match autocolor::apply() {
            Ok(msg) => {
                println!("{}", msg);
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("ingot: {}", e);
                ExitCode::FAILURE
            }
        },
        _ => usage_error("usage: ingot autocolor apply"),
    }
}

fn print_usage() {
    println!(
        "ingot — cast web pages into standalone apps (Iron is the runtime)\n\n\
         USAGE:\n\
         \x20 ingot                      open the manager window\n\
         \x20 ingot <url>                create flow prefilled with a URL\n\
         \x20 ingot add <url> [flags]    create without the GUI\n\
         \x20     --name NAME            app name (default: from the site)\n\
         \x20     --close-to-tray        closing the window hides to the tray\n\
         \x20     --autostart            start hidden at login\n\
         \x20     --mobile               present as a mobile browser\n\
         \x20 ingot list                 list installed web apps\n\
         \x20 ingot launch <slug>        launch an installed web app\n\
         \x20 ingot set <slug> k=v       close_to_tray / autostart / force_mobile, true|false\n\
         \x20 ingot edit <slug> [flags]  edit an installed app in place\n\
         \x20     --name NAME            new name\n\
         \x20     --url URL              new start URL\n\
         \x20     --icon PATH            new icon image (png, svg, jpg, ...)\n\
         \x20     --mobile/--no-mobile   present as a mobile browser, or not\n\
         \x20 ingot autocolor apply      recolor icons to the Noctalia theme\n\
         \x20 ingot remove <slug> --yes  uninstall (deletes app data)\n\
         \x20 ingot --version"
    );
}

fn usage_error(msg: &str) -> ExitCode {
    eprintln!("ingot: {}", msg);
    eprintln!("run `ingot --help` for usage");
    ExitCode::from(2)
}

fn run_result(r: Result<impl std::fmt::Debug, String>) -> ExitCode {
    match r {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ingot: {}", e);
            ExitCode::FAILURE
        }
    }
}

fn cli_add(args: &[String]) -> ExitCode {
    let mut url: Option<String> = None;
    let mut name: Option<String> = None;
    let mut close_to_tray = false;
    let mut autostart = false;
    let mut force_mobile = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--name" => {
                i += 1;
                match args.get(i) {
                    Some(v) => name = Some(v.clone()),
                    None => return usage_error("--name needs a value"),
                }
            }
            "--close-to-tray" => close_to_tray = true,
            "--autostart" => autostart = true,
            "--mobile" => force_mobile = true,
            other if !other.starts_with("--") && url.is_none() => url = Some(other.to_string()),
            other => return usage_error(&format!("unknown add argument '{}'", other)),
        }
        i += 1;
    }
    let Some(url) = url else {
        return usage_error("add needs a URL");
    };
    let discovered = match core::discover(&url) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("ingot: {}", e);
            return ExitCode::FAILURE;
        }
    };
    let spec = core::CreateSpec {
        name: name.unwrap_or(discovered.suggested_name.clone()),
        start_url: discovered.start_url.clone(),
        icon: discovered.icon.clone(),
        close_to_tray,
        autostart,
        force_mobile,
    };
    match core::create_app(spec) {
        Ok(app) => {
            println!(
                "Installed {} ({}) -> {}",
                app.name, app.app_id, app.start_url
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("ingot: {}", e);
            ExitCode::FAILURE
        }
    }
}

fn cli_list() -> ExitCode {
    let apps = core::list_apps();
    if apps.is_empty() {
        println!("No web apps installed.");
        return ExitCode::SUCCESS;
    }
    for app in apps {
        let mut flags = Vec::new();
        if app.close_to_tray {
            flags.push("close-to-tray");
        }
        if app.autostart {
            flags.push("autostart");
        }
        if app.force_mobile {
            flags.push("mobile");
        }
        println!(
            "{:<24} {:<28} {}{}",
            app.slug,
            app.name,
            app.start_url,
            if flags.is_empty() {
                String::new()
            } else {
                format!("  [{}]", flags.join(", "))
            }
        );
    }
    ExitCode::SUCCESS
}

fn cli_remove(args: &[String]) -> ExitCode {
    let slug = args.iter().find(|a| !a.starts_with("--"));
    let confirmed = args.iter().any(|a| a == "--yes");
    match slug {
        None => usage_error("remove needs a slug (see `ingot list`)"),
        Some(_) if !confirmed => usage_error(
            "remove deletes the app's local data; pass --yes to confirm (or use the GUI)",
        ),
        Some(slug) => run_result(core::remove_app(slug)),
    }
}

fn cli_edit(args: &[String]) -> ExitCode {
    let mut slug: Option<String> = None;
    let mut name: Option<String> = None;
    let mut url: Option<String> = None;
    let mut icon_path: Option<String> = None;
    let mut force_mobile: Option<bool> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--name" | "--url" | "--icon" => {
                let flag = args[i].clone();
                i += 1;
                match args.get(i) {
                    Some(v) => match flag.as_str() {
                        "--name" => name = Some(v.clone()),
                        "--url" => url = Some(v.clone()),
                        _ => icon_path = Some(v.clone()),
                    },
                    None => return usage_error(&format!("{} needs a value", flag)),
                }
            }
            "--mobile" => force_mobile = Some(true),
            "--no-mobile" => force_mobile = Some(false),
            other if !other.starts_with("--") && slug.is_none() => slug = Some(other.to_string()),
            other => return usage_error(&format!("unknown edit argument '{}'", other)),
        }
        i += 1;
    }
    let Some(slug) = slug else {
        return usage_error("edit needs a slug (see `ingot list`)");
    };
    if name.is_none() && url.is_none() && icon_path.is_none() && force_mobile.is_none() {
        return usage_error(
            "edit needs at least one of --name, --url, --icon, --mobile, --no-mobile",
        );
    }
    let app = match core::get_app(&slug) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("ingot: {}", e);
            return ExitCode::FAILURE;
        }
    };
    let icon = match &icon_path {
        Some(p) => match core::load_icon_file(std::path::Path::new(p)) {
            Ok(icon) => Some(icon),
            Err(e) => {
                eprintln!("ingot: {}", e);
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    let spec = core::EditSpec {
        name: name.unwrap_or(app.name.clone()),
        start_url: url.unwrap_or(app.start_url.clone()),
        icon,
        close_to_tray: app.close_to_tray,
        autostart: app.autostart,
        force_mobile: force_mobile.unwrap_or(app.force_mobile),
    };
    match core::update_app(&slug, spec) {
        Ok(app) => {
            println!("Updated {} ({}) -> {}", app.name, app.app_id, app.start_url);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("ingot: {}", e);
            ExitCode::FAILURE
        }
    }
}

fn cli_set(args: &[String]) -> ExitCode {
    let (Some(slug), Some(kv)) = (args.first(), args.get(1)) else {
        return usage_error("set needs a slug and a key=value pair");
    };
    let Some((key, value)) = kv.split_once('=') else {
        return usage_error("set expects key=value, e.g. close_to_tray=true");
    };
    let value = match value {
        "true" => true,
        "false" => false,
        other => return usage_error(&format!("value must be true or false, got '{}'", other)),
    };
    run_result(core::set_flag(slug, key, value))
}
