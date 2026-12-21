# RustyBar

A macOS menu bar replacement in Rust, modelled on SketchyBar (see `NOTES-bar-architecture.md`), configured with Lua.

## Rules

- **100% line coverage is required.** CI fails below 100%. The only exemptions are:
  - `crates/rustybar/src/main.rs`, which may only parse arguments and wire things together. Any logic belongs in `rustybar-core`.
  - The `rustybar-macos` crate, which holds all FFI: private SkyLight and CAContext APIs, Objective-C, CoreGraphics, CoreText and Carbon. It can only run in a GUI session, so it is not unit-tested. **Keep it thin**: it converts OS events into `PlatformEvent`s and draws or applies what the core hands it. If you are writing a decision, a calculation or a data transformation there, move it into the core behind the `Platform` trait.
- Don't game coverage. Make code testable instead. An error branch that can never run should be restructured away (for example with `.expect` on an invariant, or by collecting results and applying `?` once), not hidden. Test-only `panic!` arms count as uncovered lines, so use one-line `let ... else { panic!() };`.
- Everything in the core runs on one thread with no locks. Other threads (IPC, child processes) only post `Event`s through `EventSender`.
- `cargo clippy --workspace --all-targets` must be clean (the workspace denies `clippy::all`), and `cargo fmt --all --check` must pass.
- Rust 1.100.1 (pinned in `rust-toolchain.toml`), edition 2024.

## Layout

- `crates/rustybar-core`: everything testable.
  - `value`, `style`, `model`: the property system (dotted paths such as `label.background.color`), styles, and the item list.
  - `layout`: SketchyBar's five-cursor placement, popups and groups. Pure functions.
  - `scene`: layouts → windows, layers and `DrawOp`s, plus diffing against the previous frame.
  - `anim`, `timers`, `world`: the animator, timers and shared mutable state.
  - `lua`: the Lua API (`require("rustybar")`). `lua/tree.rs` turns the declarative `rb.bar { ... }` tree of widgets and groups into the flat item list.
  - `app`: the event loop. The platform calls `App::pump(now)` and sleeps until the deadline it returns.
  - `ipc`, `cli`, `config`, `process`, `event`: the socket protocol, CLI client, file lookup, child processes and event types.
- `crates/rustybar-macos`: the `Platform` implementation (`MacPlatform`), event sources and the Carbon run loop.
- `crates/rustybar`: `main.rs` only. It is a separate package because cargo forbids the cycle core ← macos ← core-binary.
- `examples/config`: a sample `init.lua` with plugins.

## Settled design decisions

- Private SkyLight windows, as SketchyBar uses, behind the `Platform` trait so an AppKit backend could be added later.
- One window per bar, with each item as a CALayer, plus one window per open popup. Hover works with one tracking rect per item, and the core hit-tests the cursor position on every enter or exit event, because macOS 27 doesn't deliver mouse-moved events and enter/exit events don't say which rect fired.
- Config and plugins are Lua (`mlua`, Lua 5.4, vendored). The config is `~/.config/<binary name>/init.lua` (or `$XDG_CONFIG_HOME`), hot-reloaded when its modification time changes. A broken config keeps the previous bar.
- The CLI client is only for message passing and triggering events (`trigger`, `reload`, `exit`), over a Unix socket that carries one JSON line each way. It never changes the bar directly: outsiders `trigger` events and Lua handlers decide what changes. (A `set` command existed and was removed for this reason; don't add it or anything like it back. A read-only `query` command was also removed: Lua handlers read state directly.)
- Animations come from the core's own tween engine, stepped at 60 Hz while active. Core Animation's own animations are disabled.
- Scope for the first version: items, groups and popups. Popups exist in the core but are kept out of the Lua API until it stabilizes; they will be added back. Graphs, sliders and menu-bar aliases are deferred.

## Commands

```sh
export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"   # rustup is keg-only on this machine
cargo test --workspace
cargo llvm-cov --workspace --exclude rustybar-macos --exclude rustybar --ignore-filename-regex 'src/main\.rs$' --fail-under-lines 100 --show-missing-lines
cargo clippy --workspace --all-targets && cargo fmt --all --check
cargo run -p rustybar -- --config examples/config/init.lua   # must run in a GUI session
```
