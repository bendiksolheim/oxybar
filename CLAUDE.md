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
  - `value`, `style`: the property system (dotted paths such as `background.color`), interpolation, and the style types.
  - `view`, `model`: what a widget's `view` returned as plain data, and the bar's items and groups.
  - `layout`: places each region of the bar as a row of widgets and groups (boxes around a row of their own), and popups. Pure functions.
  - `scene`: layouts → windows, layers and `DrawOp`s, plus diffing against the previous frame.
  - `anim`, `timers`, `world`: transitions between views, timers and shared mutable state.
  - `lua`: the Lua API (`require("oxybar")`). `lua/tree.rs` places the declarative `rb.bar { ... }` tree of widgets and groups, `lua/view.rs` parses styles and views, and `lua/tasks.rs` runs widgets: their state, event queues and coroutines.
  - `app`: the event loop. The platform calls `App::pump(now)` and sleeps until the deadline it returns.
  - `logging`: the `tracing` subscriber.
  - `ipc`, `cli`, `config`, `process`, `event`: the socket protocol, CLI client, file lookup, child processes and event types.
- `crates/oxybar-macos`: the `Platform` implementation (`MacPlatform`), event sources and the Carbon run loop.
- `crates/oxybar`: `main.rs` only. It is a separate package because cargo forbids the cycle core ← macos ← core-binary.
- `examples/config`: a sample `init.lua` with plugins. Its `.luarc.json` points lua-language-server at `types`.
- `types/oxybar.lua`: the Lua API's types and docs for editors (LuaLS annotations). The bar never loads it. Update it with the API: a test fails if its functions or style properties differ from the real ones, but event data and other types are not checked. The Homebrew formula installs it in `share/oxybar/types`, with a `luarc.json` that points there for users to copy to their config.

## Settled design decisions

- Private SkyLight windows, as SketchyBar uses, behind the `Platform` trait so an AppKit backend could be added later.
- One window per bar, with each item as a CALayer, plus one window per open popup. Hover works with one tracking rect per item and per container with a `key`, and the core hit-tests the cursor position on every enter or exit event, because macOS 27 doesn't deliver mouse-moved events and enter/exit events don't say which rect fired.
- Config and plugins are Lua (`mlua`, Lua 5.4, vendored). The config is `~/.config/<binary name>/init.lua` (or `$XDG_CONFIG_HOME`), hot-reloaded when any Lua file in its directory is edited, added or removed (`config::stamp` polls modification times once a second). A broken config keeps the previous bar.
- Widgets work like Elm programs. `state` is a value or a function returning the first one, `on` maps event names to handlers that take `(state, env)` and return the new state (`nil` keeps it), and `view(state, ctx)` returns everything the widget shows (`nil` or `false` hides it). Nothing else can change a widget: there is no `set`, and no `drawing` flag. `ctx.hovered`, and `ctx.selected` for widgets with a `space`, are tracked by the core so views and wrappers (`rb.map_view`) need no state for them.
- A widget is a container with content, given as positional values in the view. Content is strings, `rb.text`, `rb.container` and (nested) lists of them; an icon is a text in an icon font. Everything visual is in `style`: a widget's own for what never changes, the view's on top for what depends on state, and the second argument of `rb.text(string, style)` for a piece of content. Inheritance follows CSS: every box and text has only `style`, and of its properties only `font` and `color` are inherited (bar → group → widget → container → text). Everything else starts from its default. (A `widget_style` on the bar and groups set defaults for the widgets inside and was removed for this reason; shared values belong in Lua, such as `theme.lua`.)
- `rb.container { key, style, on, ...content }` is a box inside a view with its own layout and mouse events, nested to any depth. Groups arrange widgets, containers arrange content. A container has no state: its `on` takes only `mouse_clicked` and `mouse_scrolled`, and handlers take the widget's `(state, env)` and return its new state, through the widget's queue. The innermost container that handles an event gets it, or else the widget, and never both. `mouse_entered` and `mouse_exited` are for the whole widget; views ask `ctx.is_hovered(key)` instead. Transitions belong to the widget and match containers by `key`, or by position without one. Handlers are kept beside the view, not in it: they are new closures on every render, so comparing them would restart transitions.
- The bar, groups, widgets and containers are all boxes with the same style properties: `height`, `padding`, `margin`, `gap`, `y_offset`, `font`, `color` and `background`. The parent's `gap` spaces its children and their `margin` adds to it. A background always fills its box, and a box without a `height` is as high as what is around it.
- Colours are CSS strings (`#rrggbb`, `#rrggbbaa`) or `0xAARRGGBB` numbers.
- Events are `snake_case` in the past tense (`mouse_clicked`, `space_changed`, `battery_changed`), except `tick` and `system_will_sleep`. Mouse events and `tick` only go to widgets, so `rb.subscribe` refuses them.
- The bar and groups are static until a reload. Widget state is lost on reload.
- Handlers, `state` functions, subscribers and timers run as coroutines. `rb.exec` pauses the caller and returns the output and exit status, so Lua reads as synchronous while the bar never blocks. A widget handles one event at a time and queues the rest (at most one waiting `tick`), so a paused handler can't overwrite newer state. Commands are killed after 10 seconds unless given a `timeout`.
- `space_changed`, `front_app_changed` and `battery_changed` are also sent once after the config has loaded, so widgets get their first value.
- The CLI client is only for message passing and triggering events (`trigger`, `reload`, `exit`), over a Unix socket that carries one JSON line each way. It never changes the bar directly: outsiders `trigger` events and Lua handlers decide what changes. (A `set` command existed and was removed for this reason; don't add it or anything like it back. A read-only `query` command was also removed: Lua handlers get their state directly.)
- Animations come from the core's own tween engine: a view's `style.transition` moves the widget there from what is on screen, stepped at 60 Hz while active. Core Animation's own animations are disabled.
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

The tag runs `.github/workflows/release.yml`: a check that CI passed on main for that commit, an Apple Silicon binary, a GitHub release (the archive also holds `types`), and last the formula (generated by `scripts/homebrew-formula.sh`) in `bendiksolheim/homebrew-tap`. That needs the repository secret `HOMEBREW_TAP_TOKEN`: a fine-grained token with *Contents: read and write* on `homebrew-tap`.

macOS runners are scarce, so CI and the release use one macOS job each, on Intel runners that cross-compile to Apple Silicon. Put anything that can run on Linux in the `core` job. `oxybar-core` must therefore build and pass its tests on Linux.

Dependencies between the workspace crates carry no `version`, or a version bump would break them.
