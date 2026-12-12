# FilePorter backend

Rust core and Tauri v2 command layer for FilePorter, a local-first desktop app for macOS and Windows that organises files safely and sends files between nearby computers.

- Plan: [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md)
- Contract with the UI: [docs/contracts](docs/contracts) · fixtures in [fixtures](fixtures) · generated TS types in [bindings](bindings)

## Layout

| Path | What |
|---|---|
| `crates/fp-core` | DTOs, `AppError` + error codes, IDs, event names. No IO. Source of the TS bindings. |
| `crates/fp-store` | SQLite database (bundled), migrations, repositories |
| `crates/fp-fs` | Filesystem: scan, metadata, hashing, file ops, trash *(M2–4)* |
| `crates/fp-organize` | Plans, executor, journal, undo, rules *(M3–5)* |
| `crates/fp-net` | Discovery, pairing, transfer *(M6–7)* |
| `src-tauri` | Tauri app: commands, events, job registry, logging |
| `ui-dev` | Developer harness page for calling commands. Replaced by Developer 2's UI. |

## Prerequisites

- Rust stable (see `rust-toolchain.toml`), installed with [rustup](https://rustup.rs)
- macOS: Xcode Command Line Tools. Windows: Microsoft C++ Build Tools and WebView2 (preinstalled on Windows 11).
- Tauri CLI for running the app: `cargo install tauri-cli --version "^2" --locked`

## Common tasks

```bash
cargo test --workspace          # unit + contract tests; regenerates bindings/*.ts
cargo clippy --workspace --all-targets -- -D warnings
cargo tauri dev                 # run the app with the ui-dev harness (from repo root or src-tauri)
```

Logs: the OS app log directory (`~/Library/Logs/com.fileporter.desktop/` on macOS, `%LOCALAPPDATA%\com.fileporter.desktop\logs\` on Windows). Set `FILEPORTER_LOG=debug` for more detail.
Database: `fileporter.db` in the app data directory.
