# CLAUDE.md

This repository holds the add-ons of Universal Music Player (`SU2H1/Universal-Music-Player`), and the list its Browse add-ons… window reads. `README.md` explains the layout, how to add an add-on and how a version is published. Keep it current in the same commit as any change to these.

- The player's side stays in the player's repository: the interface (`rust/crates/addon-api`), its documentation (`docs/components.md`), the example, and everything the player draws or does for an add-on. An add-on that needs something new from the player names the version that has it (`player` in its `Cargo.toml`), and is published only once that version is released.
- `index.json` is written by the publish job. Its format is read by installed players (`rust/crates/core/src/addonindex.rs` there), so never change its place or meaning, and never remove a release it links to.
- Never change an add-on's `id`: its settings and updates hang on it.
- A published version is never rebuilt. A fix is a new version, with its heading in the add-on's `CHANGES.md`.
- Commit `Cargo.lock`; the workflow builds with `--locked`.
- `python3 -m unittest discover -s tools` tests `tools/addon.py`. `collect` refuses a library that needs more than glibc 2.28 or macOS 12, so on a newer Linux it refuses a local build; the workflow builds on AlmaLinux 8.
- The Mac files are for Apple Silicon only but are built on an Intel Mac (`macos-15-intel`), because GitHub often has no Apple Silicon machine free and cancels the job. So nothing here runs them; `collect` checks their processor and signature.
- An add-on runs inside the player: `process` must be quick, `handle` must never hang, and nothing it does may lose or change the user's files without asking them.
