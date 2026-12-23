# OxyBar

A macOS menu bar replacement in Rust, modelled on SketchyBar (see `NOTES-bar-architecture.md`), configured with Lua.

## Rules

- **100% line coverage is required.** CI fails below 100%. The only exemptions are:
  - `crates/oxybar/src/main.rs`, which may only parse arguments and wire things together. Any logic belongs in `oxybar-core`.
  - The `oxybar-macos` crate, which holds all FFI: private SkyLight and CAContext APIs, Objective-C, CoreGraphics, CoreText and Carbon. It can only run in a GUI session, so it is not unit-tested. **Keep it thin**: it converts OS events into `PlatformEvent`s and draws or applies what the core hands it. If you are writing a decision, a calculation or a data transformation there, move it into the core behind the `Platform` trait.
- Don't game coverage. Make code testable instead. An error branch that can never run should be restructured away (for example with `.expect` on an invariant, or by collecting results and applying `?` once), not hidden. Test-only `panic!` arms count as uncovered lines, so use one-line `let ... else { panic!() };`.
- Everything in the core runs on one thread with no locks. Other threads (IPC, child processes) only post `Event`s through `EventSender`.
- `cargo clippy --workspace --all-targets` must be clean (the workspace denies `clippy::all`), and `cargo fmt --all --check` must pass.
- Rust 1.100.1 (pinned in `rust-toolchain.toml`), edition 2024.

## Layout

- `crates/oxybar-core`: everything testable.
  - `value`, `style`, `model`: the property system (dotted paths such as `label.background.color`), styles, and the item list.
  - `layout`: SketchyBar's five-cursor placement, popups and groups. Pure functions.
  - `scene`: layouts → windows, layers and `DrawOp`s, plus diffing against the previous frame.
  - `anim`, `timers`, `world`: the animator, timers and shared mutable state.
  - `lua`: the Lua API (`require("oxybar")`). `lua/tree.rs` turns the declarative `rb.bar { ... }` tree of widgets and groups into the flat item list.
  - `app`: the event loop. The platform calls `App::pump(now)` and sleeps until the deadline it returns.
  - `logging`: the `tracing` subscriber.
  - `ipc`, `cli`, `config`, `process`, `event`: the socket protocol, CLI client, file lookup, child processes and event types.
- `crates/oxybar-macos`: the `Platform` implementation (`MacPlatform`), event sources and the Carbon run loop.
- `crates/oxybar`: `main.rs` only. It is a separate package because cargo forbids the cycle core ← macos ← core-binary.
- `examples/config`: a sample `init.lua` with plugins.

## Settled design decisions

- Private SkyLight windows, as SketchyBar uses, behind the `Platform` trait so an AppKit backend could be added later.
- One window per bar, with each item as a CALayer, plus one window per open popup. Hover works with one tracking rect per item, and the core hit-tests the cursor position on every enter or exit event, because macOS 27 doesn't deliver mouse-moved events and enter/exit events don't say which rect fired.
- Config and plugins are Lua (`mlua`, Lua 5.4, vendored). The config is `~/.config/<binary name>/init.lua` (or `$XDG_CONFIG_HOME`), hot-reloaded when any Lua file in its directory is edited, added or removed (`config::stamp` polls modification times once a second). A broken config keeps the previous bar.
- The CLI client is only for message passing and triggering events (`trigger`, `reload`, `exit`), over a Unix socket that carries one JSON line each way. It never changes the bar directly: outsiders `trigger` events and Lua handlers decide what changes. (A `set` command existed and was removed for this reason; don't add it or anything like it back. A read-only `query` command was also removed: Lua handlers read state directly.)
- Animations come from the core's own tween engine, stepped at 60 Hz while active. Core Animation's own animations are disabled.
- Logging is `tracing` + `tracing-subscriber`, to stderr (Homebrew sends it to `var/log/oxybar.log`). The level is `info` unless `RUST_LOG` says otherwise. Put data in fields (`info!(?elapsed, "config loaded")`), not in the message. `oxybar.log` in Lua logs at `info` with the target `lua`. CLI errors stay plain `eprintln!`. In tests, `testutil::logs` captures the output.
- Scope for the first version: items, groups and popups. Popups exist in the core but are kept out of the Lua API until it stabilizes; they will be added back. Graphs, sliders and menu-bar aliases are deferred.

## Commands

```sh
export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"   # rustup is keg-only on this machine
just check        # fmt, clippy (-D warnings), tests and the coverage gate; CI runs the same, split in two:
just check-core   # what doesn't need macOS, on a Linux runner
just check-macos  # clippy for oxybar-macos and oxybar, on a macOS runner
just cov          # only the coverage gate, listing missed lines (`just cov-html` for a report)
just run          # the bar with examples/config/init.lua; must run in a GUI session
just unreleased   # commits since the latest release
just release minor   # patch, minor, major or an exact X.Y.Z
```

## Releases

`just release` (`scripts/release.sh`, needs `gh` logged in) refuses a dirty tree or a HEAD that isn't `origin/main`. It bumps the version in `Cargo.toml`, pushes that commit to main, waits for its CI to go green, then pushes the tag `vX.Y.Z` and follows the release workflow. `DRY_RUN=1` only makes the checks. If CI is red after the bump, fix it and run `just release X.Y.Z` with the same version.

The tag runs `.github/workflows/release.yml`: a check that CI passed on main for that commit, an Apple Silicon binary, a GitHub release, and last the formula (generated by `scripts/homebrew-formula.sh`) in `bendiksolheim/homebrew-tap`. That needs the repository secret `HOMEBREW_TAP_TOKEN`: a fine-grained token with *Contents: read and write* on `homebrew-tap`.

macOS runners are scarce, so CI and the release use one macOS job each, on Intel runners that cross-compile to Apple Silicon. Put anything that can run on Linux in the `core` job. `oxybar-core` must therefore build and pass its tests on Linux.

Dependencies between the workspace crates carry no `version`, or a version bump would break them.
