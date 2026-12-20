//! Dynamic theming (the house pattern).
//!
//! Ingot bakes in no colours. On any distro it uses the stock
//! libadwaita look. Where a user GTK CSS file exists at
//! `~/.config/gtk-4.0/gtk.css` — on Niello this is where Noctalia's
//! palette lands — Ingot loads it as an extra CssProvider and reloads
//! it whenever the file changes, so palette changes recolour Ingot
//! live. The watcher is inert where the file does not exist.

use gtk4::{gdk, gio, glib, prelude::*, CssProvider};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

fn user_gtk_css() -> Option<PathBuf> {
    let home = glib::home_dir();
    let path = home.join(".config").join("gtk-4.0").join("gtk.css");
    path.exists().then_some(path)
}

/// Start watching the user GTK CSS. Returns a handle that must be kept
/// alive for the watcher to keep running.
pub struct ThemeWatcher {
    _monitor: Option<gio::FileMonitor>,
    _provider: Rc<RefCell<Option<CssProvider>>>,
}

pub fn watch() -> ThemeWatcher {
    let provider: Rc<RefCell<Option<CssProvider>>> = Rc::new(RefCell::new(None));
    let Some(path) = user_gtk_css() else {
        return ThemeWatcher {
            _monitor: None,
            _provider: provider,
        };
    };

    let load = {
        let provider = provider.clone();
        let path = path.clone();
        move || {
            let css = CssProvider::new();
            css.load_from_path(&path);
            if let Some(display) = gdk::Display::default() {
                if let Some(old) = provider.borrow_mut().replace(css.clone()) {
                    gtk4::style_context_remove_provider_for_display(&display, &old);
                }
                gtk4::style_context_add_provider_for_display(
                    &display,
                    &css,
                    gtk4::STYLE_PROVIDER_PRIORITY_USER,
                );
            }
        }
    };
    load();

    let file = gio::File::for_path(&path);
    let monitor = file
        .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        .ok();
    if let Some(monitor) = &monitor {
        monitor.connect_changed(move |_, _, _, _| load());
    }
    ThemeWatcher {
        _monitor: monitor,
        _provider: provider,
    }
}
