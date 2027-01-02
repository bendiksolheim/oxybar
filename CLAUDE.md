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

- `crates/oxybar-core`: everything testable. A frame goes through these in order:
  - `lua`: the Lua API (`require("oxybar")`). `lua.rs` has `Program`: its state, `update`, subscriptions and view. `lua/element.rs` parses containers, texts and shapes.
  - `tree`: what a view returned as plain data (`Spec`), and the same with complete styles (`Node`): inheritance and hover are resolved here.
  - `anim`: transitions between styles, matched by `Id`.
  - `layout`: places a window's containers and texts, using Taffy (CSS flexbox).
  - `scene`: layouts → windows, layers and `DrawOp`s, plus diffing against the previous frame.
  - `panels`: opens and closes panels by moving and fading their windows. Keeps closing ones on screen after the view has dropped them.
  - `value`, `style`: the property system (dotted paths such as `background.color`), interpolation, and the style types.
  - `app`: the event loop. The platform calls `App::pump(now)` and sleeps until the deadline it returns.
  - `logging`: the `tracing` subscriber.
  - `ipc`, `cli`, `config`, `process`, `event`, `timers`: the socket protocol, CLI client, file lookup, child processes, event types and repeating timers.
- `crates/oxybar-macos`: the `Platform` implementation (`MacPlatform`), event sources and the Carbon run loop.
- `crates/oxybar`: `main.rs` only. It is a separate package because cargo forbids the cycle core ← macos ← core-binary.
- `examples/config`: a sample `init.lua`, a vertical bar in `vertical.lua`, and their shared `views`. Tests load both. Its `.luarc.json` points lua-language-server at `types`.
- `types/oxybar.lua`: the Lua API's types and docs for editors (LuaLS annotations). The bar never loads it. Update it with the API: a test fails if its functions or style properties differ from the real ones, but event data and other types are not checked. The Homebrew formula installs it in `share/oxybar/types`, with a `luarc.json` that points there for users to copy to their config.

## Settled design decisions

- Private SkyLight windows, as SketchyBar uses, behind the `Platform` trait so an AppKit backend could be added later.
- One window per outermost container, with a CALayer for each container and text that draws something. Hover works with one tracking rect for the window and one per container that cares (`hover`, `on_enter` or `on_exit`), and the core hit-tests the cursor position on every enter or exit event, because macOS 27 doesn't deliver mouse-moved events and enter/exit events don't say which rect fired.
- The config is Lua (`mlua`, Lua 5.4, vendored). The config is `~/.config/<binary name>/init.lua` (or `$XDG_CONFIG_HOME`), hot-reloaded when any Lua file in its directory is edited, added or removed (`config::stamp` polls modification times once a second). A broken config keeps the previous bar.
- The config returns one `rb.program { state, subscriptions, update, view }`, as in the Elm architecture. There is one state for everything. (Widgets with their own state and events, groups and a special `rb.bar` existed and were removed for this.) Plugins are plain Lua modules with functions that `init.lua` wires together, so everything that can happen is listed in one place.
- A message is data: a name in `update`, or `{ name, data }`. The handler gets `(state, [data,] event)` and returns the new state and optionally commands. Unknown names are errors when the config loads or the view runs. Views hold no closures, so they can be compared.
- The state is plain data and is kept in Rust. Handlers get a copy, so they can change it in place, and nothing has happened if they fail or forget to return it (which is logged).
- Handlers never wait. `rb.exec` only describes a command; `update` returns it and gets the result as a message. A string is run by `/bin/sh`; a list (`{ "open", "-a", app }`) is a program and its arguments, which the shell never interprets, so configs need no quoting (there is deliberately no quoting helper). If a command without a message fails, a warning is logged. Commands are killed after 10 seconds unless given a `timeout`. A timer doesn't start a command that is still running since an earlier tick, so slow ones can't pile up; clicks and other events always start theirs, since each may count. When equal commands (same command, message and timeout) overlap, all run but only the newest one's result is sent, so configs need no guard against results that arrive out of order.
- `view(state, display)` runs once per display and returns containers with a `window` table, which is what makes a container a window. The screen is like a container around it. `display` has what differs between displays, such as `space` and `notch_width`. The notch is a spacer in the middle.
- Everything on screen is a container or a text (`rb.text`, strings and numbers), and a text is always a leaf. Looks and layout are in `style`; `key`, `window`, `on_*` and the content are not. Only `font` and `color` are inherited.
- Shapes (only `rb.arc` so far) are plain data in a container's `draw`, drawn in its layer between the background and the content. They take no room and get no mouse events; the container has the size, clicks and hover. They are not content, because `{ rb.arc {}, "72%" }` would look like a ring next to a label. There is deliberately no drawing callback, which could not be compared or animated. Everything in a shape is looks, so there is no `style` in it. Angles are fractions of a turn, clockwise from the top, and are interpolated as such. An arc has no radius or position: nest containers for that. `color` and `transition` are inherited.
- A container with a `panel` table inside another container is a window of its own that opens from that container, away from the bar's edge. It is open when the view returns it; there is no open or close command. Its `Id` is within its container's, so hovering the panel, or the way there, also hovers the container (one `on_enter`/`on_exit` pair covers both). Clicks stay in the panel. Panels can be nested, and clicking outside doesn't close them yet.
- Panels slide and fade as whole windows and never change size while they do, since resizing a window every frame flickers.
- Layout properties are our own small vocabulary, not CSS's: `align_x` and `align_y` don't depend on `direction`, and `"fill"` shares what is left. Containers never shrink below their content; text is only cut off by a `width` or `max_width`.
- `style.hover` can only change `color`, `background` and `transition`: if hovering changed sizes, things could move away from the mouse and flicker. It is applied by the core without running Lua. `on_enter` and `on_exit` are for changing content.
- Clicks and scrolling go to the innermost container that has a message for them, and only that one. The mouse area is the container's own box.
- A `transition` moves its container and everything inside that has none of its own. Things are matched by `key`, or else by position; `nil` and `false` keep their position.
- The view reruns completely when the state or displays change, at most once per pump, and `scene::diff` finds what to draw. From message to draw ops took 0.12 ms for the example (December 2026), so there is no memoization.
- Colours are CSS strings (`#rrggbb`, `#rrggbbaa`) or `0xAARRGGBB` numbers.
- Events are `snake_case` in the past tense (`space_changed`, `battery_changed`), except `system_will_sleep`. `started`, `space_changed`, `front_app_changed`, `battery_changed`, `volume_changed` and `audio_apps_changed` are sent once after the config has loaded.
- The state is lost on reload.
- The CLI client is only for message passing and triggering events (`trigger`, `reload`, `exit`), over a Unix socket that carries one JSON line each way. It never changes the bar directly: outsiders `trigger` events, and the program decides what changes. (A `set` command existed and was removed for this reason; don't add it or anything like it back. A read-only `query` command was also removed: Lua handlers get the state directly.)
- Animations come from the core's own tween engine: a `transition` moves a style from what is on screen to the new one, stepped at 60 Hz while active. Core Animation's own animations are disabled.
- Logging is `tracing` + `tracing-subscriber`, to stderr (Homebrew sends it to `var/log/oxybar.log`). The level is `info` unless `RUST_LOG` says otherwise. Put data in fields (`info!(?elapsed, "config loaded")`), not in the message. `oxybar.log` in Lua logs at `info` with the target `lua`. CLI errors stay plain `eprintln!`. In tests, `testutil::logs` captures the output.
- Lines and paths (so also graphs), sliders, menu-bar aliases and rotated text are not supported yet.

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

The tag runs `.github/workflows/release.yml`: a check that CI passed on main for that commit, an Apple Silicon binary, a GitHub release (the archive also holds `types`), and last the formula (generated by `scripts/homebrew-formula.sh`) in `bendiksolheim/homebrew-tap`. That needs the repository secret `HOMEBREW_TAP_TOKEN`: a fine-grained token with *Contents: read and write* on `homebrew-tap`.

macOS runners are scarce, so CI and the release use one macOS job each, on Intel runners that cross-compile to Apple Silicon. Put anything that can run on Linux in the `core` job. `oxybar-core` must therefore build and pass its tests on Linux.

Dependencies between the workspace crates carry no `version`, or a version bump would break them.
