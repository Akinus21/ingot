//! Ingot's GTK window: a list of installed web apps on the left,
//! the selected app's details and actions on the right, and a
//! create dialog (URL -> fetch -> name -> cast). Fully keyboard
//! operable: arrows move in the list and selection only shows
//! the app's details — launching happens solely through the
//! Launch button. Ctrl+N starts a new app, Ctrl+E edits the
//! selected one, Delete asks to uninstall.

use crate::core::{self, Discovered, WebApp};
use gtk4::prelude::*;
use gtk4::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc::channel;

pub fn run(prefill: Option<String>) -> ExitCode {
    // First GUI run self-installs Ingot's own launcher and icon
    // into ~/.local so Ingot appears in the desktop's app
    // launcher even when the session's XDG_DATA_DIRS does not
    // include the install prefix. Best-effort: never block the
    // GUI on it.
    let _ = core::ensure_self_launcher();
    // First run also lands the bundled Niello Icons pack in
    // Ingot's resource dir (best-effort, like the launcher).
    crate::autocolor::ensure_icon_pack();
    // HANDLES_COMMAND_LINE so the URL argument Iron's hook passes
    // (`ingot <url>`) is not rejected by GApplication's own argv
    // parsing before activate fires.
    let app = adw::Application::new(
        Some(core::INGOT_APP_ID),
        gio::ApplicationFlags::HANDLES_COMMAND_LINE,
    );
    app.connect_command_line(|app, _cmdline| {
        app.activate();
        gtk4::glib::ExitCode::SUCCESS
    });
    let prefill = RefCell::new(prefill);
    app.connect_activate(move |app| {
        let prefill = prefill.borrow_mut().take();
        build_window(app, prefill);
    });
    let code = app.run();
    if code == glib::ExitCode::SUCCESS {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

struct State {
    apps: RefCell<Vec<WebApp>>,
    selected: RefCell<Option<String>>,
    syncing: Cell<bool>,
    list_box: gtk4::ListBox,
    detail_name: gtk4::Label,
    detail_url: gtk4::Label,
    detail_icon: gtk4::Image,
    tray_switch: gtk4::Switch,
    autostart_switch: gtk4::Switch,
    mobile_switch: gtk4::Switch,
    toasts: adw::ToastOverlay,
    window: adw::ApplicationWindow,
    _theme: crate::theme::ThemeWatcher,
}

fn build_window(app: &adw::Application, prefill: Option<String>) {
    let theme = crate::theme::watch();

    let window = adw::ApplicationWindow::new(app);
    window.set_title(Some("Ingot"));
    window.set_default_size(900, 560);

    let header = adw::HeaderBar::new();
    let new_btn = gtk4::Button::with_label("New Web App");
    new_btn.set_icon_name("list-add-symbolic");
    new_btn.add_css_class("suggested-action");
    header.pack_end(&new_btn);
    let title = adw::WindowTitle::new("Ingot", "Web apps for Iron");
    header.set_title_widget(Some(&title));

    let list_box = gtk4::ListBox::new();
    list_box.set_selection_mode(gtk4::SelectionMode::Single);
    list_box.add_css_class("navigation-sidebar");
    let scrolled = gtk4::ScrolledWindow::new();
    scrolled.set_child(Some(&list_box));
    scrolled.set_size_request(300, -1);
    scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);

    // Detail pane.
    let detail_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    detail_box.set_margin_start(24);
    detail_box.set_margin_end(24);
    detail_box.set_margin_top(24);
    detail_box.set_margin_bottom(24);

    let detail_icon = gtk4::Image::new();
    detail_icon.set_pixel_size(96);
    detail_icon.set_halign(gtk4::Align::Start);
    let detail_name = gtk4::Label::new(None);
    detail_name.add_css_class("title-1");
    detail_name.set_halign(gtk4::Align::Start);
    detail_name.set_selectable(true);
    let detail_url = gtk4::Label::new(None);
    detail_url.add_css_class("dim-label");
    detail_url.set_halign(gtk4::Align::Start);
    detail_url.set_selectable(true);
    detail_url.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    detail_box.append(&detail_icon);
    detail_box.append(&detail_name);
    detail_box.append(&detail_url);

    let tray_row = switch_row(
        "Close to tray",
        "Closing the window keeps the app running in the tray",
    );
    let tray_switch = tray_row.1;
    detail_box.append(&tray_row.0);
    let autostart_row = switch_row(
        "Start at login",
        "Launch hidden in the tray when you log in",
    );
    let autostart_switch = autostart_row.1;
    detail_box.append(&autostart_row.0);
    let mobile_row = switch_row(
        "Force mobile site",
        "Present as a phone browser so the site serves its mobile UI; applies on next launch",
    );
    let mobile_switch = mobile_row.1;
    detail_box.append(&mobile_row.0);

    let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    actions.set_margin_top(12);
    let launch_btn = gtk4::Button::with_label("Launch");
    launch_btn.add_css_class("suggested-action");
    let edit_btn = gtk4::Button::with_label("Edit");
    let uninstall_btn = gtk4::Button::with_label("Uninstall");
    uninstall_btn.add_css_class("destructive-action");
    actions.append(&launch_btn);
    actions.append(&edit_btn);
    actions.append(&uninstall_btn);
    detail_box.append(&actions);

    let placeholder = gtk4::Label::new(Some(
        "Select a web app on the left,\nor press Ctrl+N to cast a new one.",
    ));
    placeholder.add_css_class("dim-label");
    placeholder.set_vexpand(true);
    placeholder.set_valign(gtk4::Align::Center);
    placeholder.set_halign(gtk4::Align::Center);

    let detail_stack = gtk4::Stack::new();
    detail_stack.add_named(&placeholder, Some("placeholder"));
    let detail_scroll = gtk4::ScrolledWindow::new();
    detail_scroll.set_child(Some(&detail_box));
    detail_stack.add_named(&detail_scroll, Some("detail"));
    detail_stack.set_hexpand(true);

    // Left column: the app list, plus — only when Noctalia
    // is detected — the auto color toggle at the bottom
    // (src/autocolor.rs).
    let left_col = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    scrolled.set_vexpand(true);
    left_col.append(&scrolled);
    let mut autocolor_switch: Option<gtk4::Switch> = None;
    if crate::autocolor::noctalia_detected() {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        row.set_margin_start(12);
        row.set_margin_end(12);
        row.set_margin_top(10);
        row.set_margin_bottom(10);
        let label = gtk4::Label::new(Some("Auto color icons with Noctalia"));
        label.set_halign(gtk4::Align::Start);
        label.set_hexpand(true);
        label.set_wrap(true);
        let sw = gtk4::Switch::new();
        sw.set_valign(gtk4::Align::Center);
        sw.set_active(crate::autocolor::is_enabled());
        row.append(&label);
        row.append(&sw);
        left_col.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        left_col.append(&row);
        autocolor_switch = Some(sw);
    }

    let panes = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    panes.append(&left_col);
    panes.append(&gtk4::Separator::new(gtk4::Orientation::Vertical));
    panes.append(&detail_stack);

    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&panes));

    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    vbox.append(&header);
    vbox.append(&toasts);
    window.set_content(Some(&vbox));

    let state = Rc::new(State {
        apps: RefCell::new(Vec::new()),
        selected: RefCell::new(None),
        syncing: Cell::new(false),
        list_box: list_box.clone(),
        detail_name,
        detail_url,
        detail_icon,
        tray_switch,
        autostart_switch,
        mobile_switch,
        toasts,
        window: window.clone(),
        _theme: theme,
    });
    // Keep the stack reachable for refresh_detail.
    let stack = detail_stack.clone();

    // --- signals -------------------------------------------------
    {
        let st = state.clone();
        let stack = stack.clone();
        list_box.connect_row_selected(move |_, row| {
            let slug = row.map(|r| r.widget_name().to_string());
            *st.selected.borrow_mut() = slug.filter(|s| !s.is_empty());
            refresh_detail(&st, &stack);
        });
    }
    // Deliberately no connect_row_activated: activating a row
    // (double-click, Enter, Space) must not launch the app.
    // Selection shows the details; the Launch button is the
    // only launch path in the window.
    {
        let st = state.clone();
        state.tray_switch.connect_active_notify(move |sw| {
            if st.syncing.get() {
                return;
            }
            if let Some(slug) = st.selected.borrow().clone() {
                apply_flag(&st, &slug, "close_to_tray", sw.is_active());
            }
        });
    }
    {
        let st = state.clone();
        state.autostart_switch.connect_active_notify(move |sw| {
            if st.syncing.get() {
                return;
            }
            if let Some(slug) = st.selected.borrow().clone() {
                apply_flag(&st, &slug, "autostart", sw.is_active());
            }
        });
    }
    {
        let st = state.clone();
        state.mobile_switch.connect_active_notify(move |sw| {
            if st.syncing.get() {
                return;
            }
            if let Some(slug) = st.selected.borrow().clone() {
                apply_flag(&st, &slug, "force_mobile", sw.is_active());
            }
        });
    }
    {
        let st = state.clone();
        launch_btn.connect_clicked(move |_| {
            if let Some(slug) = st.selected.borrow().clone() {
                launch(&st, &slug);
            }
        });
    }
    {
        let st = state.clone();
        let stack = stack.clone();
        edit_btn.connect_clicked(move |_| {
            if let Some(slug) = st.selected.borrow().clone() {
                show_edit_dialog(&st, &stack, &slug);
            }
        });
    }
    {
        let st = state.clone();
        let stack = stack.clone();
        uninstall_btn.connect_clicked(move |_| {
            if let Some(slug) = st.selected.borrow().clone() {
                confirm_uninstall(&st, &stack, &slug);
            }
        });
    }
    {
        let st = state.clone();
        let stack = stack.clone();
        new_btn.connect_clicked(move |_| {
            show_create_dialog(&st, &stack, None);
        });
    }
    // Keyboard: Ctrl+N new, Delete uninstall.
    {
        let st = state.clone();
        let stack = stack.clone();
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, mods| {
            let ctrl = mods.contains(gtk4::gdk::ModifierType::CONTROL_MASK);
            if ctrl && key == gtk4::gdk::Key::n {
                show_create_dialog(&st, &stack, None);
                return glib::Propagation::Stop;
            }
            if ctrl && key == gtk4::gdk::Key::e {
                if let Some(slug) = st.selected.borrow().clone() {
                    show_edit_dialog(&st, &stack, &slug);
                    return glib::Propagation::Stop;
                }
            }
            if key == gtk4::gdk::Key::Delete {
                if let Some(slug) = st.selected.borrow().clone() {
                    confirm_uninstall(&st, &stack, &slug);
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
    }

    // Auto color toggle wiring (the switch exists only when
    // Noctalia was detected).
    if let Some(sw) = &autocolor_switch {
        let st = state.clone();
        let stack = stack.clone();
        sw.connect_active_notify(move |sw| {
            if st.syncing.get() {
                return;
            }
            let on = sw.is_active();
            match crate::autocolor::set_enabled(on) {
                Ok(msg) => {
                    toast(&st, &msg);
                    // Bind the selection first: passing
                    // st.selected.borrow() inline would hold
                    // the RefCell borrow across refresh_list,
                    // whose row rebuild re-enters the
                    // row_selected handler (which borrow_muts
                    // selected) and panics.
                    let sel = st.selected.borrow().clone();
                    refresh_list(&st, &stack, sel.as_deref());
                }
                Err(e) => {
                    toast(&st, &format!("Auto color failed: {}", e));
                    // Reflect reality on the switch, without
                    // re-entering this handler.
                    let actual = crate::autocolor::is_enabled();
                    if sw.is_active() != actual {
                        st.syncing.set(true);
                        sw.set_active(actual);
                        st.syncing.set(false);
                    }
                }
            }
        });
    }

    refresh_list(&state, &stack, None);
    window.present();
    state.list_box.grab_focus();

    // Auto color catch-up: if the theme changed while Ingot
    // was closed (and the watcher missed it), apply now.
    // Also refresh the watcher units, so one written by an
    // older build (e.g. pointing into a since-upgraded
    // Homebrew Cellar dir) heals itself.
    if crate::autocolor::is_enabled() {
        crate::autocolor::refresh_units();
        let applied = crate::autocolor::load_state().applied_theme;
        if let Ok(current) = crate::autocolor::current_theme_name() {
            if applied.as_deref() != Some(current.as_str()) {
                match crate::autocolor::apply() {
                    Ok(msg) => {
                        toast(&state, &msg);
                        refresh_list(&state, &stack, None);
                    }
                    Err(e) => eprintln!("ingot: auto color catch-up failed: {}", e),
                }
            }
        }
    }

    if let Some(url) = prefill {
        show_create_dialog(&state, &stack, Some(url));
    }
}

fn switch_row(title: &str, subtitle: &str) -> (gtk4::Box, gtk4::Switch) {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    let texts = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    let t = gtk4::Label::new(Some(title));
    t.set_halign(gtk4::Align::Start);
    let s = gtk4::Label::new(Some(subtitle));
    s.add_css_class("dim-label");
    s.add_css_class("caption");
    s.set_halign(gtk4::Align::Start);
    texts.append(&t);
    texts.append(&s);
    texts.set_hexpand(true);
    let sw = gtk4::Switch::new();
    sw.set_valign(gtk4::Align::Center);
    row.append(&texts);
    row.append(&sw);
    (row, sw)
}

fn toast(state: &State, msg: &str) {
    state.toasts.add_toast(adw::Toast::new(msg));
}

fn refresh_list(state: &Rc<State>, stack: &gtk4::Stack, select_slug: Option<&str>) {
    while let Some(child) = state.list_box.first_child() {
        state.list_box.remove(&child);
    }
    let apps = core::list_apps();
    let target = select_slug
        .map(str::to_string)
        .or_else(|| state.selected.borrow().clone());
    let mut select_row: Option<gtk4::ListBoxRow> = None;
    for app in &apps {
        let row = gtk4::ListBoxRow::new();
        row.set_widget_name(&app.slug);
        let hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        hbox.set_margin_start(10);
        hbox.set_margin_end(10);
        hbox.set_margin_top(8);
        hbox.set_margin_bottom(8);
        let icon = match &app.icon_file {
            Some(path) => gtk4::Image::from_file(path),
            None => gtk4::Image::from_icon_name(&app.app_id),
        };
        icon.set_pixel_size(32);
        let texts = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let name = gtk4::Label::new(Some(&app.name));
        name.set_halign(gtk4::Align::Start);
        let host = gtk4::Label::new(Some(&app.host));
        host.add_css_class("dim-label");
        host.add_css_class("caption");
        host.set_halign(gtk4::Align::Start);
        texts.append(&name);
        texts.append(&host);
        hbox.append(&icon);
        hbox.append(&texts);
        row.set_child(Some(&hbox));
        state.list_box.append(&row);
        if target.as_deref() == Some(app.slug.as_str()) {
            select_row = Some(row);
        }
    }
    *state.apps.borrow_mut() = apps;
    if let Some(row) = select_row {
        state.list_box.select_row(Some(&row));
    } else if state.apps.borrow().is_empty() {
        *state.selected.borrow_mut() = None;
        refresh_detail(state, stack);
    } else if state.selected.borrow().is_none() {
        // Nothing selected (fresh start): select the first app so
        // the detail pane is never a dead end.
        if let Some(first) = state.list_box.row_at_index(0) {
            state.list_box.select_row(Some(&first));
        }
    }
}

fn refresh_detail(state: &Rc<State>, stack: &gtk4::Stack) {
    let apps = state.apps.borrow();
    let selected = state.selected.borrow().clone();
    let app = selected.and_then(|slug| apps.iter().find(|a| a.slug == slug).cloned());
    match app {
        None => {
            stack.set_visible_child_name("placeholder");
        }
        Some(app) => {
            stack.set_visible_child_name("detail");
            state.detail_name.set_text(&app.name);
            state.detail_url.set_text(&app.start_url);
            match &app.icon_file {
                Some(path) => state.detail_icon.set_from_file(Some(path)),
                None => state.detail_icon.set_icon_name(Some(&app.app_id)),
            }
            state.syncing.set(true);
            state.tray_switch.set_active(app.close_to_tray);
            state.autostart_switch.set_active(app.autostart);
            state.mobile_switch.set_active(app.force_mobile);
            state.syncing.set(false);
        }
    }
}

fn apply_flag(state: &Rc<State>, slug: &str, flag: &str, value: bool) {
    match core::set_flag(slug, flag, value) {
        Ok(_) => {
            if let Some(app) = state.apps.borrow_mut().iter_mut().find(|a| a.slug == slug) {
                match flag {
                    "close_to_tray" => app.close_to_tray = value,
                    "autostart" => app.autostart = value,
                    "force_mobile" => app.force_mobile = value,
                    _ => {}
                }
            }
        }
        Err(e) => toast(state, &format!("Could not save: {}", e)),
    }
}

fn launch(state: &Rc<State>, slug: &str) {
    if let Err(e) = core::launch_app(slug) {
        toast(state, &format!("Launch failed: {}", e));
    }
}

fn confirm_uninstall(state: &Rc<State>, stack: &gtk4::Stack, slug: &str) {
    let name = state
        .apps
        .borrow()
        .iter()
        .find(|a| a.slug == slug)
        .map(|a| a.name.clone())
        .unwrap_or_else(|| slug.to_string());
    let dialog = adw::AlertDialog::new(
        Some(&format!("Uninstall {}?", name)),
        Some("This stops the app if it is running, removes its launcher, autostart entry, and icons, and deletes all of the app's local data (logins, storage, settings)."),
    );
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("uninstall", "Uninstall");
    dialog.set_response_appearance("uninstall", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let st = state.clone();
    let stack = stack.clone();
    let slug = slug.to_string();
    dialog.connect_response(None, move |_, response| {
        if response == "uninstall" {
            match core::remove_app(&slug) {
                Ok(()) => {
                    *st.selected.borrow_mut() = None;
                    refresh_list(&st, &stack, None);
                    toast(&st, &format!("{} uninstalled", name));
                }
                Err(e) => toast(&st, &format!("Uninstall failed: {}", e)),
            }
        }
    });
    dialog.present(Some(&state.window));
}

// ---------------------------------------------------------------------------
// Create dialog
// ---------------------------------------------------------------------------

fn show_create_dialog(state: &Rc<State>, stack: &gtk4::Stack, prefill: Option<String>) {
    let dialog = gtk4::Window::new();
    dialog.set_transient_for(Some(&state.window));
    dialog.set_modal(true);
    dialog.set_title(Some("New Web App"));
    dialog.set_default_size(480, -1);

    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    vbox.set_margin_start(20);
    vbox.set_margin_end(20);
    vbox.set_margin_top(20);
    vbox.set_margin_bottom(20);

    let url_label = gtk4::Label::new(Some("Site URL"));
    url_label.set_halign(gtk4::Align::Start);
    let url_entry = gtk4::Entry::new();
    url_entry.set_placeholder_text(Some("https://example.com"));
    url_entry.set_text(prefill.as_deref().unwrap_or(""));
    let fetch_btn = gtk4::Button::with_label("Fetch");
    fetch_btn.add_css_class("suggested-action");
    let url_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    url_entry.set_hexpand(true);
    url_row.append(&url_entry);
    url_row.append(&fetch_btn);

    let status = gtk4::Label::new(Some(""));
    status.add_css_class("dim-label");
    status.set_halign(gtk4::Align::Start);
    status.set_wrap(true);

    let name_label = gtk4::Label::new(Some("Name"));
    name_label.set_halign(gtk4::Align::Start);
    let name_entry = gtk4::Entry::new();
    name_entry.set_placeholder_text(Some("Filled in from the site; edit if you like"));

    let tray_check =
        gtk4::CheckButton::with_label("Close to tray (keep running when the window closes)");
    let autostart_check = gtk4::CheckButton::with_label("Start at login (hidden in the tray)");
    let mobile_check =
        gtk4::CheckButton::with_label("Force mobile site (present as a phone browser)");

    let buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    buttons.set_halign(gtk4::Align::End);
    buttons.set_margin_top(6);
    let cancel_btn = gtk4::Button::with_label("Cancel");
    let create_btn = gtk4::Button::with_label("Create App");
    create_btn.add_css_class("suggested-action");
    create_btn.set_sensitive(false);
    buttons.append(&cancel_btn);
    buttons.append(&create_btn);

    vbox.append(&url_label);
    vbox.append(&url_row);
    vbox.append(&status);
    vbox.append(&name_label);
    vbox.append(&name_entry);
    vbox.append(&tray_check);
    vbox.append(&autostart_check);
    vbox.append(&mobile_check);
    vbox.append(&buttons);
    dialog.set_child(Some(&vbox));

    let discovered: Rc<RefCell<Option<Discovered>>> = Rc::new(RefCell::new(None));
    let (tx, rx) = channel::<Result<Discovered, String>>();
    let rx = Rc::new(RefCell::new(rx));

    // Drain discovery results on the main loop.
    {
        let status = status.clone();
        let name_entry = name_entry.clone();
        let create_btn = create_btn.clone();
        let fetch_btn = fetch_btn.clone();
        let discovered = discovered.clone();
        let rx = rx.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
            let pending = rx.borrow().try_recv();
            match pending {
                Ok(Ok(d)) => {
                    status.set_text(&format!("Found: {} — {}", d.suggested_name, d.start_url));
                    name_entry.set_text(&d.suggested_name);
                    *discovered.borrow_mut() = Some(d);
                    create_btn.set_sensitive(true);
                    fetch_btn.set_sensitive(true);
                    glib::ControlFlow::Continue
                }
                Ok(Err(e)) => {
                    status.set_text(&format!("Could not fetch: {}", e));
                    fetch_btn.set_sensitive(true);
                    glib::ControlFlow::Continue
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                // The dialog is gone; stop draining.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            }
        });
    }

    {
        let status = status.clone();
        let url_entry = url_entry.clone();
        let fetch_btn2 = fetch_btn.clone();
        let tx = tx.clone();
        let discovered = discovered.clone();
        fetch_btn.connect_clicked(move |_| {
            let url = url_entry.text().to_string();
            if url.trim().is_empty() {
                status.set_text("Enter a URL first.");
                return;
            }
            *discovered.borrow_mut() = None;
            fetch_btn2.set_sensitive(false);
            status.set_text("Fetching…");
            let tx = tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(core::discover(&url));
            });
        });
    }
    {
        let dialog2 = dialog.clone();
        cancel_btn.connect_clicked(move |_| dialog2.close());
    }
    {
        let st = state.clone();
        let stack = stack.clone();
        let dialog2 = dialog.clone();
        let name_entry = name_entry.clone();
        let discovered = discovered.clone();
        create_btn.connect_clicked(move |_| {
            let Some(d) = discovered.borrow().clone() else {
                return;
            };
            let name = {
                let n = name_entry.text().to_string();
                if n.trim().is_empty() {
                    d.suggested_name.clone()
                } else {
                    n.trim().to_string()
                }
            };
            let spec = core::CreateSpec {
                name,
                start_url: d.start_url.clone(),
                icon: d.icon.clone(),
                close_to_tray: tray_check.is_active(),
                autostart: autostart_check.is_active(),
                force_mobile: mobile_check.is_active(),
            };
            match core::create_app(spec) {
                Ok(app) => {
                    let slug = app.slug.clone();
                    dialog2.close();
                    refresh_list(&st, &stack, Some(&slug));
                    toast(&st, &format!("{} installed", app.name));
                }
                Err(e) => toast(&st, &format!("Create failed: {}", e)),
            }
        });
    }

    dialog.present();
    url_entry.grab_focus();
    if prefill.is_some() {
        fetch_btn.emit_clicked();
    }
}

// ---------------------------------------------------------------------------
// Edit dialog
// ---------------------------------------------------------------------------

/// Show icon bytes in the edit dialog's preview, via a temp
/// file (gdk-pixbuf sniffs the real format from the bytes).
fn preview_icon_bytes(image: &gtk4::Image, bytes: &[u8], kind: &core::IconKind) {
    let ext = if *kind == core::IconKind::Svg {
        "svg"
    } else {
        "png"
    };
    let path = std::env::temp_dir().join(format!("ingot-edit-icon-preview.{}", ext));
    if std::fs::write(&path, bytes).is_ok() {
        image.set_from_file(Some(&path));
    }
}

/// Edit an installed app in place: the create dialog's fields
/// (name, URL, icon, close-to-tray, start at login) prefilled
/// with the app's current values. The icon can be re-fetched
/// from the site (the create flow's source) or replaced with
/// a local image file; leaving it alone keeps the current
/// icon. Saving goes through core::update_app, which applies
/// create's validation and keeps the app's slug, profile, and
/// data.
fn show_edit_dialog(state: &Rc<State>, stack: &gtk4::Stack, slug: &str) {
    let Some(app) = state.apps.borrow().iter().find(|a| a.slug == slug).cloned() else {
        return;
    };

    let dialog = gtk4::Window::new();
    dialog.set_transient_for(Some(&state.window));
    dialog.set_modal(true);
    dialog.set_title(Some(&format!("Edit {}", app.name)));
    dialog.set_default_size(480, -1);

    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    vbox.set_margin_start(20);
    vbox.set_margin_end(20);
    vbox.set_margin_top(20);
    vbox.set_margin_bottom(20);

    let name_label = gtk4::Label::new(Some("Name"));
    name_label.set_halign(gtk4::Align::Start);
    let name_entry = gtk4::Entry::new();
    name_entry.set_text(&app.name);

    let url_label = gtk4::Label::new(Some("Site URL"));
    url_label.set_halign(gtk4::Align::Start);
    let url_entry = gtk4::Entry::new();
    url_entry.set_text(&app.start_url);

    let icon_label = gtk4::Label::new(Some("Icon"));
    icon_label.set_halign(gtk4::Align::Start);
    let icon_image = gtk4::Image::new();
    icon_image.set_pixel_size(64);
    icon_image.set_valign(gtk4::Align::Start);
    match &app.icon_file {
        Some(path) => icon_image.set_from_file(Some(path)),
        None => icon_image.set_icon_name(Some(&app.app_id)),
    }
    let fetch_icon_btn = gtk4::Button::with_label("Fetch icon from site");
    fetch_icon_btn.set_halign(gtk4::Align::Start);
    let choose_icon_btn = gtk4::Button::with_label("Choose image file…");
    choose_icon_btn.set_halign(gtk4::Align::Start);
    // The bundled Niello Icons pack, when installed, is one
    // click away from the same picker (it opens there).
    let pack_icon_btn = gtk4::Button::with_label("Choose from Niello Icons…");
    pack_icon_btn.set_halign(gtk4::Align::Start);
    let pack_available = crate::autocolor::pack_dir().is_dir();
    let icon_buttons = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    icon_buttons.append(&fetch_icon_btn);
    icon_buttons.append(&choose_icon_btn);
    if pack_available {
        icon_buttons.append(&pack_icon_btn);
    }
    let icon_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    icon_row.append(&icon_image);
    icon_row.append(&icon_buttons);

    let status = gtk4::Label::new(Some(""));
    status.add_css_class("dim-label");
    status.set_halign(gtk4::Align::Start);
    status.set_wrap(true);

    let tray_check =
        gtk4::CheckButton::with_label("Close to tray (keep running when the window closes)");
    tray_check.set_active(app.close_to_tray);
    let autostart_check = gtk4::CheckButton::with_label("Start at login (hidden in the tray)");
    autostart_check.set_active(app.autostart);
    let mobile_check =
        gtk4::CheckButton::with_label("Force mobile site (present as a phone browser)");
    mobile_check.set_active(app.force_mobile);

    let buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    buttons.set_halign(gtk4::Align::End);
    buttons.set_margin_top(6);
    let cancel_btn = gtk4::Button::with_label("Cancel");
    let save_btn = gtk4::Button::with_label("Save Changes");
    save_btn.add_css_class("suggested-action");
    buttons.append(&cancel_btn);
    buttons.append(&save_btn);

    vbox.append(&name_label);
    vbox.append(&name_entry);
    vbox.append(&url_label);
    vbox.append(&url_entry);
    vbox.append(&icon_label);
    vbox.append(&icon_row);
    vbox.append(&status);
    vbox.append(&tray_check);
    vbox.append(&autostart_check);
    vbox.append(&mobile_check);
    vbox.append(&buttons);
    dialog.set_child(Some(&vbox));

    // Replacement icon chosen in this dialog; None on save
    // keeps the app's current icon.
    type PendingIcon = Rc<RefCell<Option<(Vec<u8>, core::IconKind)>>>;
    let pending_icon: PendingIcon = Rc::new(RefCell::new(None));
    let (tx, rx) = channel::<Result<Discovered, String>>();
    let rx = Rc::new(RefCell::new(rx));

    // Drain icon-fetch results on the main loop (same pattern
    // as the create dialog's discovery).
    {
        let status = status.clone();
        let icon_image = icon_image.clone();
        let fetch_icon_btn = fetch_icon_btn.clone();
        let pending_icon = pending_icon.clone();
        let rx = rx.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
            let pending = rx.borrow().try_recv();
            match pending {
                Ok(Ok(d)) => {
                    fetch_icon_btn.set_sensitive(true);
                    match &d.icon {
                        Some(icon) => {
                            preview_icon_bytes(&icon_image, &icon.0, &icon.1);
                            *pending_icon.borrow_mut() = Some(icon.clone());
                            status.set_text("Icon fetched from the site — Save to use it.");
                        }
                        None => {
                            status.set_text(
                                "The site offered no usable icon; the current icon stays.",
                            );
                        }
                    }
                    glib::ControlFlow::Continue
                }
                Ok(Err(e)) => {
                    status.set_text(&format!("Could not fetch: {}", e));
                    fetch_icon_btn.set_sensitive(true);
                    glib::ControlFlow::Continue
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                // The dialog is gone; stop draining.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            }
        });
    }

    {
        let status = status.clone();
        let url_entry = url_entry.clone();
        let fetch_btn2 = fetch_icon_btn.clone();
        let pending_icon = pending_icon.clone();
        fetch_icon_btn.connect_clicked(move |_| {
            let url = url_entry.text().to_string();
            if url.trim().is_empty() {
                status.set_text("Enter a URL first.");
                return;
            }
            *pending_icon.borrow_mut() = None;
            fetch_btn2.set_sensitive(false);
            status.set_text("Fetching…");
            let tx = tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(core::discover(&url));
            });
        });
    }
    {
        let dialog2 = dialog.clone();
        let status = status.clone();
        let icon_image = icon_image.clone();
        let pending_icon = pending_icon.clone();
        choose_icon_btn.connect_clicked(move |_| {
            let picker = gtk4::FileDialog::new();
            picker.set_title("Choose an icon image");
            let filter = gtk4::FileFilter::new();
            filter.set_name(Some("Images"));
            for pat in [
                "*.png", "*.svg", "*.jpg", "*.jpeg", "*.webp", "*.ico", "*.gif",
            ] {
                filter.add_pattern(pat);
            }
            let filters = gio::ListStore::new::<gtk4::FileFilter>();
            filters.append(&filter);
            picker.set_filters(Some(&filters));
            picker.set_default_filter(Some(&filter));
            let status = status.clone();
            let icon_image = icon_image.clone();
            let pending_icon = pending_icon.clone();
            picker.open(Some(&dialog2), gio::Cancellable::NONE, move |result| {
                let Ok(file) = result else {
                    return;
                };
                let Some(path) = file.path() else {
                    return;
                };
                match core::load_icon_file(&path) {
                    Ok(icon) => {
                        *pending_icon.borrow_mut() = Some(icon);
                        icon_image.set_from_file(Some(&path));
                        status.set_text("Icon chosen — Save to use it.");
                    }
                    Err(e) => status.set_text(&e),
                }
            });
        });
    }
    if pack_available {
        let dialog2 = dialog.clone();
        let status = status.clone();
        let icon_image = icon_image.clone();
        let pending_icon = pending_icon.clone();
        pack_icon_btn.connect_clicked(move |_| {
            let picker = gtk4::FileDialog::new();
            picker.set_title("Choose an icon from the Niello Icons pack");
            picker.set_initial_folder(Some(&gio::File::for_path(crate::autocolor::pack_dir())));
            let filter = gtk4::FileFilter::new();
            filter.set_name(Some("Images"));
            for pat in ["*.png", "*.svg"] {
                filter.add_pattern(pat);
            }
            let filters = gio::ListStore::new::<gtk4::FileFilter>();
            filters.append(&filter);
            picker.set_filters(Some(&filters));
            picker.set_default_filter(Some(&filter));
            let status = status.clone();
            let icon_image = icon_image.clone();
            let pending_icon = pending_icon.clone();
            picker.open(Some(&dialog2), gio::Cancellable::NONE, move |result| {
                let Ok(file) = result else {
                    return;
                };
                let Some(path) = file.path() else {
                    return;
                };
                match core::load_icon_file(&path) {
                    Ok(icon) => {
                        *pending_icon.borrow_mut() = Some(icon);
                        icon_image.set_from_file(Some(&path));
                        status.set_text("Icon chosen — Save to use it.");
                    }
                    Err(e) => status.set_text(&e),
                }
            });
        });
    }
    {
        let dialog2 = dialog.clone();
        cancel_btn.connect_clicked(move |_| dialog2.close());
    }
    {
        let st = state.clone();
        let stack = stack.clone();
        let dialog2 = dialog.clone();
        let status = status.clone();
        let name_entry = name_entry.clone();
        let url_entry = url_entry.clone();
        let pending_icon = pending_icon.clone();
        let slug = app.slug.clone();
        save_btn.connect_clicked(move |_| {
            let spec = core::EditSpec {
                name: name_entry.text().to_string(),
                start_url: url_entry.text().to_string(),
                icon: pending_icon.borrow().clone(),
                close_to_tray: tray_check.is_active(),
                autostart: autostart_check.is_active(),
                force_mobile: mobile_check.is_active(),
            };
            match core::update_app(&slug, spec) {
                Ok(updated) => {
                    let name = updated.name.clone();
                    dialog2.close();
                    refresh_list(&st, &stack, Some(&slug));
                    toast(&st, &format!("{} updated", name));
                }
                Err(e) => {
                    status.set_text(&e);
                    toast(&st, &format!("Save failed: {}", e));
                }
            }
        });
    }

    dialog.present();
    name_entry.grab_focus();
}
