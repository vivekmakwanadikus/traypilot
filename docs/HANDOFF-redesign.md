# Handoff: TrayPilot UI redesign ("Command" direction)

Status as of 2026-11-27: done. Part A signed off; Part B shipped in 0.1.3. User verified on Windows:
MySQL, MariaDB, Sophos, helper start/stop, and Quit. Port fixes found during testing: MySQL started with
`--no-monitor` (its Windows monitor process hid port ownership), timed-out starts stay stoppable,
Save shown top and bottom with a saved/failed note.

## Goal

Replace the current Bento UI in `src/main.rs` with the layout in `mockups/05-command.html`,
after three refinements below. Behavior stays identical: every existing `Message` variant keeps working.

## Source material

| File | What it is |
|---|---|
| `mockups/05-command.html` | Chosen design. Open in a browser over HTTP (see Testing). |
| `mockups/common.js` | Shared fake data + behavior for all mockups. Do not port; it only simulates the engine. |
| `mockups/01–04-*.html` | Rejected directions. Keep for reference; palettes reused as accent themes. |
| `mockups/index.html` | Index of all five. |
| `src/main.rs:350–640` | Current `view()`, `dashboard()`, `component()`, `card()`, `settings()`. Replace these. |
| `src/main.rs:643–655` | Current color constants. Become theme palettes. |
| `src/main.rs:687–702` | `shortcut()`. Extend for new keys. |

## Part A: mockup refinements (do first, in the HTML)

**Done 2026-11-27, signed off.** Playwright at 940×660: dashboard overflow 0px (also with force panel open),
no console errors, min font 12px, all keyboard flows pass. Implementation notes for the port:
- Header button is labeled "Start enabled" (primary), placed right after the running count.
- Padding trimmed to fit: `main` 14px vertical, filter 8px vertical + 10px bottom margin.
- Filtering also hides a group (label + list) when none of its rows match.
- Typing in the filter auto-highlights the first match, so filter + Enter runs it.
- The force-quit panel is a navigable row: "Failed?" opens it and moves the highlight onto it; Enter = Force quit.
- Highlight skips rows inside hidden groups, not only hidden rows.
- Ochre light darkened to `#975A16` (5.54:1); see table. Button text on accent: white (light), `#1A1C21` (dark).
- Writing page removed from the mockup (see Decisions). `common.js` `go()` ignores pages a mockup lacks.
- Known gap: the update row's Shift+Enter hint says "install" before an update is found (press is a no-op then).

### A1. Dashboard fits without scrolling (900×620)

Measured overflow: about 92px.
- Move "Start enabled components" into the header (primary button, right of the running count).
- Delete the "Start enabled components" row from the Actions list.
- Acceptance: `main.scrollHeight - main.clientHeight <= 0` on Dashboard at 900×620 with the force panel closed.
  The force panel may cause scroll; it already scrolls itself into view.

### A2. Real keyboard-first behavior

Iced 0.13 buttons take no keyboard focus (see comment at `src/main.rs:665`), so keyboard use
must come from the filter box plus a global key subscription, not Tab order.
- Ctrl+K or `/` focuses the filter box from anywhere on Dashboard.
- Up/Down moves a highlighted row through the visible (filtered) items; highlight is a visible
  background + left border, not color alone.
- Enter runs the row's primary action (Start / Log in / Check / Quit). Shift+Enter runs the secondary (Stop / Failed?).
- Esc clears the filter, then removes the highlight.
- Rows show their key hint on the highlighted row only (`Enter` start, `Shift Enter` stop).
- Acceptance: every dashboard action reachable without a mouse; highlight never lands on a hidden row.

### A3. Appearance section in Settings

New first group "Appearance":
- Mode: Light / Dark / Match Windows (radio). Default Match Windows.
- Accent: Oxide (default), Teal, Ochre, Indigo, Green. Swatch + name, radio semantics.
- Applies immediately (preview), persisted on Save like other settings.
- Remove the header "Theme" button; the setting replaces it.

Palettes (light / dark accent), taken from the five mockups:

| Accent | Light | Dark |
|---|---|---|
| Oxide | `#C2410C` | `#FB923C` |
| Teal | `#0F766E` | `#2DD4BF` |
| Ochre | `#975A16` (was `#B7791F`, 3.6:1) | `#E8A93E` |
| Indigo | `#4338CA` | `#A5B4FC` |
| Green | `#14532D` | `#86EFAC` |

Neutral base (from 05), shared by all accents:

| Token | Light | Dark |
|---|---|---|
| bg | `#F5F6F8` | `#1A1C21` |
| surface | `#FFFFFF` | `#22252B` |
| line | `#E1E4E9` | `#33373F` |
| ink | `#1D2026` | `#E7E9ED` |
| muted | `#5C6370` | `#9BA2AE` |
| live | `#15803D` | `#4ADE80` |
| idle | `#B6BCC6` | `#4D535D` |
| danger | `#B91C1C` | `#FCA5A5` |
| key (keycap bg) | `#EEF0F3` | `#2C3037` |

Contrast verified (button text on accent, light / dark): Oxide 5.18 / 7.53, Teal 5.47 / 9.16,
Ochre 5.54 / 8.26, Indigo 7.90 / 8.55, Green 9.11 / 12.14.

## Part B: Iced port

### Order

1. **Theme struct.** Replace constants at `src/main.rs:643–655` with `struct Palette { bg, surface, line, ink, muted, accent, accent_ink, live, idle, danger, key }`
   and `fn palette(mode: Mode, accent: Accent, system_dark: bool) -> Palette`. Every style closure reads from it.
2. **Config.** Add to `src/config.rs` `Config`: `mode: String` ("system" | "light" | "dark") and `accent: String`
   (default "oxide"). `#[serde(default)]` already on the struct, so old settings files load.
   New `Message::Mode(..)`, `Message::Accent(..)` update `draft` and live preview.
3. **Header.** Brand, `N/4 running`, page nav with keycaps (`container` with border + 2px bottom border), Start enabled button.
4. **Dashboard.** `text_input` filter on top; two-column row: left `column` (Components list, Actions list),
   right fixed 280px "Latest activity" panel showing the last 7 log lines.
   List rows: 8px status dot, title + muted meta (`:3306 · PID 11842`), muted status line, buttons right-aligned.
5. **Filtering + highlight.** New state `filter: String`, `highlight: Option<usize>`. Filter matches row title text,
   case-insensitive. Keys handled in the existing keyboard subscription next to `shortcut()`.
6. **Disabled states.** Stop disabled when component not active; Start disabled when active (not for Sophos — Log in
   always allowed). In Iced: `button.on_press_maybe(..)` with `None` when disabled, styled at 40% opacity.
7. **Logs page.** Full-width list: time, source, message columns.
8. **Settings page.** Grouped sections, label left (240px) / input right; Appearance first.
   Keep every existing field and checkbox (`settings()` at `src/main.rs:570`) — same `Message::Field` keys.
9. **Remove the Write page.** Delete `Page::Writing`, `Message::ToggleFocus`, `focus_target()`, `previous_page`,
   the Ctrl+Shift+F and Ctrl+4 shortcuts, the Write nav entry, and their tests
   (`focus_toggle_returns_to_previous_page`, the Ctrl+Shift+F case in the shortcut test). Update the README shortcut line.
10. **Delete** hover-lift card motion (`cards`, `HoverCard`, `Frame`, `CardMotion`) and `brand_hovered`/`HoverBrand`
    if the new layout no longer uses them. Remove their tests only if the code is gone.

### Data the mockup faked — check before building

- Mockup status lines say "Since 09:13". The engine's real status strings look like `"Running (PID 42)"`,
  `"Logged in (portal returned LIVE)"`, `"Port already in use (not managed)"` (see tests at `src/main.rs:709`).
  There is no start timestamp today. **Decided: engine change.** Add a start time to `Event` in `src/engine.rs`
  (set when a component starts or logs in) and show "Since HH:MM" in the UI. Keep the engine's status string
  for non-running states (e.g. "Port already in use (not managed)").
- Mockup shows PID as a separate field. Engine embeds it in the status string. Parse it out only if
  needed for the meta line; otherwise show the status string and drop the separate PID.
- Log lines in the mockup have source + time columns. Check the real `logs: VecDeque<String>` format before
  splitting; if it is a single string, show it as-is.

### Must not change

- `is_active()`, engine commands, force-quit two-step confirmation, tray behavior, single-instance logic.
- Force-quit warning copy meaning: abrupt termination of app-owned DB processes, possible data loss.
- Ctrl+1–3. (Ctrl+4 and Ctrl+Shift+F go away with the Write page, by user decision.)

## Testing

- `cargo test` — existing tests must pass, minus the Write-page ones removed in step 9. Add:
  - `palette()` returns distinct accents and dark ≠ light for each accent.
  - filter: "maria" keeps only the MariaDB row; empty filter keeps all.
  - highlight clamps to visible rows after filtering.
  - new shortcuts (Ctrl+K, Esc) in `shortcut()` test.
- Mockup testing: serve the folder (`python -m http.server 8765 --directory mockups`), then Playwright
  at 940×660: run every flow, check no page errors, dashboard has no overflow, min font ≥ 12px.
- Manual on Windows: run both modes × 5 accents, keyboard-only pass through Dashboard, Settings save + restart keeps theme.

## Decisions (user, 2026-11-27)

1. Default accent: **Oxide**.
2. Start time: **engine change** (see "Data the mockup faked").
3. Write page: **removed** entirely. It has been there since v0.1.1 with no recorded reason in the repo.
