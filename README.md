# Universal Music Player add-ons

This repository holds the add-ons for [Universal Music Player](https://github.com/SU2H1/Universal-Music-Player): their source code, their built files (under [Releases](https://github.com/SU2H1/Universal-Music-Player-Addons/releases)) and the list that the player's add-on browser reads. Each add-on has its own version, so it can be updated without a new version of the player.

## Installing an add-on

Open **Settings → Add-ons → Browse add-ons…** in the player and press **Install**. The player downloads the file for your computer, checks it against the list in this repository, tries it in a separate process and switches it on. When a newer version is listed, the same window offers **Update to …**. The Android app has the same list (**Settings → Add-ons → Browse add-ons…**), with the add-ons that are made for a phone too. The browser reads this repository in the versions of the player after 2.40.0; an add-on that needs a newer player than yours says so there.

You can also download a file from [Releases](https://github.com/SU2H1/Universal-Music-Player-Addons/releases) and install it with **Settings → Add-ons → Install from file…**. An add-on runs inside the player with the player's rights, so it can read and change your files. Install only add-ons you trust.

## What is in this repository

| Path | What it is |
| --- | --- |
| `addons/<name>/` | One add-on: a Rust crate with its source, and its changes in `CHANGES.md`. |
| `index.json` | The list the player reads. The workflow writes it, so do not edit it by hand. |
| `tools/addon.py` | Runs the add-ons' `prepare.py`, checks the built files, publishes them and writes the list. |
| `.github/workflows/build.yml` | Tests and builds every add-on, and publishes new versions. |

The interface between the player and its add-ons stays in the player's repository. [docs/components.md](https://github.com/SU2H1/Universal-Music-Player/blob/main/docs/components.md#add-ons) describes it, and [`addon-example`](https://github.com/SU2H1/Universal-Music-Player/tree/main/rust/crates/addon-example) is a small complete add-on to start from.

## Adding an add-on

Make a folder `addons/<name>/` with a `cdylib` crate. Its name has only lower-case letters, digits and hyphens. This is its `Cargo.toml`:

```toml
[package]
name = "ump-addon-<name>"
description = "What it does, in one sentence."
version = "1.0.0"
license.workspace = true
repository.workspace = true
edition.workspace = true
rust-version.workspace = true
publish = false

[package.metadata.addon]
player = "2.41.0"   # the oldest version of the player it works in
# platforms = ["windows-x64"]   # only when it is not made for all four kinds of computer
# phone = "1.17.0"   # only when it is made for the Android app too: the oldest version of the app it works in

[lib]
name = "ump_<name>"
crate-type = ["cdylib"]

[dependencies]
ump-addon.workspace = true
```

The `version` in the add-on's own description (`info`) must be the same as in `Cargo.toml`, which `env!("CARGO_PKG_VERSION")` takes care of. Its `id` must never change, because the player recognises an installed add-on by it. `CHANGES.md` has a heading such as `## 1.0.0` for each version, and the release page shows the text under it.

An add-on that carries files too big for this repository has a `prepare.py` (Python's standard library only) that fetches them, checks their SHA-256 and leaves them in a folder its `.gitignore` names. The workflow runs it before the tests and the build, and `python3 tools/addon.py prepare` does it on your computer.

An add-on with a screen suits a phone when it keeps to [A stage on a phone](https://github.com/SU2H1/Universal-Music-Player/blob/main/docs/components.md#a-stage-on-a-phone-android-app-117). With `phone` in its `Cargo.toml` the workflow builds it for Android as well, and the app's list offers it from that version of the app on. The desktop version `player` counts on the phone too, because each version of the app is made from one.

Run `cargo test --release` and `cargo build --release`, try the library from `target/release` with **Install from file…**, commit `Cargo.lock` with your change and open a pull request. `cargo update -p ump-addon` moves the kit to the newest one in the player's `main` branch.

## Publishing a version

Raise `version` in the add-on's `Cargo.toml` and merge it into `main`. When every build has passed, the workflow publishes a release with the tag `<name>-v<version>` and writes the new version into `index.json`. The files are for Windows x64, macOS on Apple Silicon (12 or newer), and Linux x64 and arm64 (glibc 2.28 or newer), as the player's own packages are, and with `phone` also for Android (8.0 or newer, 64-bit ARM). Android's system libraries are all that such a file may need, and the workflow checks that. A file can be at most 192 MB, and above 64 MB the add-on needs player 2.50.0 or later, since older players leave it out. A change without a new version is tested but not published.

## Licence

The add-ons are under the GNU General Public License, version 3 ([LICENSE](LICENSE)), like the player.
