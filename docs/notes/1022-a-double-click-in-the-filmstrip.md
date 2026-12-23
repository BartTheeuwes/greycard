# §1022. A double-click in the filmstrip (2026-12-22)

**Problem.** Double-clicking a thumbnail in Library's grid opens the frame in Loupe or Develop according to **Settings > Double-click opens** (with Alt/Option inverting the choice). The filmstrip only handled single clicks, so double-clicking a filmstrip thumbnail in Library selected the frame and did nothing else.

**Change.** Double-clicking a filmstrip thumbnail in Library now triggers the same action as double-clicking in the grid, across Grid, Loupe, and Compare. The first click selects the frame and the second click opens it. In Develop, double-clicking still only selects the frame. Lightbox and open sheets ignore filmstrip double-clicks.

**Design.** `Filmstrip` stays module-agnostic and emits `frame-double-clicked(row, alt)` from `crates/greycard-slint/ui/panel/strip.slint`. `crates/greycard-slint/ui/app.slint` routes the gesture by active module in `strip-double-clicked(row, alt)`. Library delegates to `open-asked(alt)`—the same helper used by the grid—so the setting, Alt inversion, and queue-view lock live in one place. Future modules can add their own branch in `strip-double-clicked`, while unlisted modules keep single-click selection behavior.

**Unchanged.** Double-clicking with Ctrl or Shift held still runs the single-click selection logic first, matching the grid.

Test: `panel::browser::tests::a_double_click_in_the_filmstrip_opens_the_frame_as_the_grid_s_does`.
