# Mu UI Playground

Standalone local UI component playground for **μ (Mu)**, built as a Cargo example so buttons, menus, composer states, surface themes, accents, and motion transitions can be refined independently of engine, provider, or session work.

## Usage

```powershell
cargo run --example playground
```

Run tests:

```powershell
cargo test --example playground
```

Build release executable (Windows GUI subsystem):

```powershell
cargo build --release --example playground --features gui-subsystem
```

## Confirmed Scope

- **First screen:** Working local composer mockup with realistic sample conversation fragment, editable multiline GPUI input (`Ask anything, @ for files, / for commands`), anchored inline `@` sample file mention and `/` local slash command autocomplete (`/plan`, `/build`, `/model`, `/review`, `/explain`, `/test`) shared across Composer and Layout (with `Up`/`Down`, `Tab`/`Enter`/click acceptance without auto-submit, `Esc`/outside-click dismissal, overlay exclusivity, and `Ctrl+K` precedence), `Build` / `Plan` switch, anchored mock model menu, local simulated `Send` (`Ctrl+Enter` / `Enter`, disabled when blank), `Stop` while running, and `Reset`.
- **Activity tab:** Deterministic offline Agent Activity Preview continuing the seeded webhook retry scenario, featuring a collapsible synchronized checklist & native horizontal timeline (`Steps · N/4` derived from Lead thinking/synthesizing/streaming + parallel `Implementation` and `Tests` workers on distinct models) with click-to-seek/pause and Reduced/Instant milestone snapping, progressive expandable mock tool calls (`Read`, `Edit`, `Test`), chunked streaming reply, explicit `Pause`/`Resume`, `Prev`/`Next` event stepping (`Space`, `Left`/`Right`), `Replay`, and Reduced/Instant discrete-step motion support.
- **Conversation tab:** Single vertical coding conversation continuing the webhook retry scenario (3 total attempts / 2 backoffs), with folded earlier turns, individual turn fold/expand controls, a realistically long syntax-highlighted collapsible Rust code block (`src/webhook/retry.rs`) with explicit-click `Copy` (works even when collapsed), compact inline diff with `+/-` gutters, auto-streaming newest assistant Markdown via GPUI `TextView::markdown` using the selected lead model, inline simulated `cargo test webhook_retry` `Approve`/`Deny` branching + `Replay`, smooth `Earlier`/`Latest`/`Decision` navigation (respecting Reduced/Instant motion), near-bottom-only auto-follow, and a nested offline **Changes review** (`Changes` button, inline diff `Review` link, `Ctrl+D`, or `Ctrl+K` → `Review changes` / `Back to conversation`). Changes review uses the full stage width (hiding the Appearance rail while keeping the titlebar), pauses/restores active transcript streaming cleanly, returns via `Back`/`Esc`/`Ctrl+D` to the same transcript scroll position, and pairs a compact changed-file list (`src/webhook/retry.rs` + `tests/webhook_retry.rs` with derived `+`/`-` totals, reversible `Mark reviewed` toggle, `n/2` progress, and completed state preserved across tab switches until global `Reset`) with a dominant Unified/Split diff viewer (automatic Unified fallback at constrained widths, horizontal scrolling for long lines, and `Prev`/`Next` + `K`/`J` hunk navigation).
- **Components tab:** Interactive gallery built directly on Mu's shared `ui/primitives.rs` (`action_button`, `icon_button`, `chrome_pill`, anchored menu, `status_badge`, `kbd_chip`, `empty_state_hint`) with live local feedback.
- **Layout tab:** Full-width 3-pane Layout Studio (replaces the Appearance & Motion rail on Layout only while preserving shared theme and motion), featuring a slim toolbar for `Sessions` (`Ctrl+B`) and `Inspector` (`Ctrl+I`) toggles, local `Compact` / `Default` / `Relaxed` density (`UiDensity`, adjusting spacing without shrinking fonts), `Focus` mode (`Esc` exits after closing open menus, restoring previous visibility, widths, draft, and density), and local `Restore layout` distinct from global `Reset`. Includes date-grouped sample sessions on the left with `All`/`Pinned` filtering (pins preserved by `Restore layout` and cleared by global `Reset`), the live local composer stage in the center (draft, model menu, `Send`/`Stop`, autoscroll, `Ctrl+Enter`), a read-only inspector on the right (sample project/branch + live selected model and message count), and real drag-resizable dividers with resize cursor, effective px readout, `+/-` step controls, and narrow-window clamping that restores preferred widths on grow.
- **Theme tab:** Full-width Theme Studio (replaces the Appearance & Motion rail on Theme only) with a compact left editor (all 7 named `ACCENT_PRESETS` swatches, strict 6-digit `#RRGGBB` hex input with live swatch and inline validation that preserves the last valid preview while disabling Apply/Copy, and visual RGB sliders with `+/-` steppers) beside a dominant live comparison of all 4 Mu surfaces (`Void`, `Obsidian`, `Midnight`, `Paper`) using real `OledPalette::from_appearance` tokens (including Paper Monochrome `#F3F2EE` → `#18181B` remap). Each surface renders an aligned miniature webhook retry specimen with labeled numeric WCAG 4.5:1 normal-text contrast checks (`Accent text / base`, `Selected pill / fill` over alpha-blended `signal_soft`, and `Primary text / base`) and explicit `Pass`/`Low` labels. Maintains a separate draft with explicit `Apply to playground` (mutating only `theme` and `accent_hex` across all tabs and reflecting `Custom` in the Appearance rail), `Revert to current`, sync after external rail selections and global `Reset`, and explicit-click `Copy settings` copying exactly two serialized TOML assignment lines for `[appearance]` without saving to disk.
- **Global Command Palette (`Ctrl+K`):** Instant opaque upper-center search modal accessible from all 6 playground tabs via `Ctrl+K` (even when Composer or Theme inputs are focused) or the compact titlebar search cue near `Reset`. Features deterministic case-insensitive multi-token and punctuation-tolerant matching (e.g. `astra 63`, `6.3 astra`, provider/model IDs, and aliases), empty-query prioritization of current-tab contextual actions and tab navigation, keyboard `Up`/`Down` scrolling into view, single-trigger `Enter` or click execution, `Esc`/`Ctrl+K`/outside-click dismissal without click-through, and modal focus isolation (never alters drafts, submits, triggers underlying tab shortcuts, stops runs, or exits Focus). Exposes only genuinely functional local actions (all 6 tabs, local models including `GPT-6.3 Astra`, surface themes while preserving custom accent and protecting dirty Theme Studio drafts, motion feel/reduced motion, and scoped contextual actions) with high-contrast selected-row text across all surfaces and accents.
- **Persistent Appearance & Motion rail:** All 4 real `SurfaceTheme` presets (`Void`, `Obsidian`, `Midnight`, `Paper`), all 7 `ACCENT_PRESETS` swatches, `AnimationFeel` (`Instant`, `Fluid`), reduced motion honoring OS (`detect_system_reduced_motion`), and live `MotionSpec`-based Popover / Drawer transition replay with timing readout (shown on Composer, Activity, Conversation, and Components tabs).

## Constraints

- **Self-contained example:** All source changes live under `examples/playground/` with zero edits to `src/`, `Cargo.toml`, or settings, and no new dependencies.
- **Shared tokens & assets:** Reuses Mu's actual `src/ui/{assets,motion,palette,primitives}.rs` and pure types from `src/{config,model,storage}.rs`.
- **Local state only:** No engine calls, no real prompts, no CLI/provider/network calls, no persistence, and no access to user session data.
- **Platform:** Native Windows desktop GPUI application.
