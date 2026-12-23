# Ingot

Cast web pages into standalone apps. Ingot is the **manager** half
of the Iron web-apps system: it discovers a site's web app
manifest, casts it into a profile and a launcher, and manages the
installed set. [Iron](https://github.com/Akinus21/Iron) is only
the **runtime** — it hosts each app as its own chromeless window
with isolated storage, desktop notifications, and optional
tray/background mode.

> "Ingot" is a working name.

## How it works

For a given URL, Ingot fetches the page, follows its
`<link rel="manifest">`, and reads the manifest (name, start_url,
icons). With no manifest it falls back to the page title and the
best HTML icon (apple-touch-icon, favicon). The best icon is
chosen automatically: a scalable SVG or a purpose-"any" PNG at
192px or larger wins; if a site offers nothing usable, Ingot
generates a placeholder.

Creating an app writes:

| Piece | Location |
| --- | --- |
| Profile | `~/.local/share/iron-webapps/<slug>/` (`app.toml`, icons, WebKit data) |
| Launcher | `~/.local/share/applications/org.blueak.iron.webapp.<slug>.desktop` |
| Icons | `~/.local/share/icons/hicolor/<size>x<size>/apps/org.blueak.iron.webapp.<slug>.png` |
| Autostart (optional) | `~/.config/autostart/org.blueak.iron.webapp.<slug>.desktop` |

The app id `org.blueak.iron.webapp.<slug>` is used identically as
the GTK application id, the .desktop basename, the
StartupWMClass, and the icon name, so each app groups, raises,
and icons as its own program. The full contract lives in Iron's
`docs/webapps.md`.

## Usage

```text
ingot                      open the manager window
ingot <url>                create flow prefilled (Iron's :install-app calls this)
ingot add <url> [--name N] [--close-to-tray] [--autostart] [--mobile]
ingot list
ingot launch <slug>
ingot set <slug> close_to_tray=true|false
ingot set <slug> autostart=true|false
ingot set <slug> force_mobile=true|false
ingot edit <slug> [--name N] [--url U] [--icon PATH] [--mobile|--no-mobile]
ingot remove <slug> --yes  uninstall (deletes the app's local data)
```

In the window: arrows move through the list and selecting an
app only shows its details — the Launch button is the one
place that starts an app. Ctrl+N casts a new one, Ctrl+E (or
the Edit button) edits the selected one, Delete uninstalls
(with a confirmation). Per-app switches toggle close-to-tray,
start-at-login, and force-mobile.

Editing an app changes its name, start URL, icon (re-fetched
from the site or picked from a local image file), and the two
flags, in place: the app keeps its slug, profile, and local
data, and the updated values show up in the list and the
launchers immediately, with no reinstall.

Per-app settings live in the profile's `app.toml`
(`close_to_tray`, `autostart`, `force_mobile`); Iron reads
them at launch. `force_mobile` makes the app present as a
phone browser (mobile user agent), so the site serves its
mobile UI.

## Auto color with Noctalia

Ingot bundles the Niello Icons pack (184 icons): the
Homebrew formula stages it at install time and Ingot copies
it into `~/.local/share/ingot/icon-pack/` on first run,
where the edit dialog's "Choose from Niello Icons…" picker
opens.

When Noctalia is detected (its config dir and rendered
`colors.json` palette), a toggle appears at the bottom of
the app list: **Auto color icons with Noctalia**. While it
is on, every web app's icon is recolored to the active
Noctalia theme and swapped in everywhere the icon lives,
and a systemd user path unit watching Noctalia's palette
re-runs the recolor (`ingot autocolor apply`) whenever the
theme changes — even while Ingot is closed. The recolor
method is AKSprayPaint's (the SprayPaint plugin's engine):
OKLCH anchor transfer from the theme palette for raster
icons, nearest-slot mapping for SVGs. Recolored icons are
stored per theme in `~/.local/share/ingot/recolored/<Theme>/`;
each app's original icon is kept in
`~/.local/share/ingot/originals/` and restored when the
toggle is switched off.

## Build

```sh
cargo build --release   # needs GTK4 and libadwaita dev libraries
```

Releases are automated like Iron's and Dykem's: every push to
`main` bumps the patch version, publishes a GitHub release with
the raw binary, and updates the formula in
`Akinus21/homebrew-tap`:

```sh
brew install akinus21/tap/ingot
```
