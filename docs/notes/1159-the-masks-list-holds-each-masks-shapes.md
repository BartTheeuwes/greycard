# §1159. The Masks list holds each mask's shapes (2026-12-30)

The Masks tab used to split each mask across two places. The list at the top showed only mask names, while the MASK section below held the selected mask's name, toggles, shape rows, join-mode selector, and shape-creation buttons, so a mask's shapes could scroll far below the row that selected it. Each mask's shapes are now directly under its row in the list. The MASK section keeps the whole mask's controls (Invert, Opacity, Refine edge) and the selected shape's settings.

## The list

Each mask row shows its name, and reveals More (ellipsis icon) and visibility eye buttons when the mask is selected or hovered. When a mask is hidden, its eye-off icon stays visible without hover or selection. Clicking More or right-clicking a row opens the mask context menu.

Neither button selects its mask. Selecting unfolds the mask's shapes and folds the last one's, which would move the rows under the pointer. More opens the menu on its row's mask as it is. An entry that works on the selected mask or ends with its mask selected (**Rename**, **Intersect with**, **Duplicate mask**, and **Duplicate and invert**) selects it when picked, which also puts down any dropper or tool in use on the other mask. A right-click selects its row first. The row has no remove button, since **Remove mask** is in the menu and **Delete** removes the selected mask.

Under the selected mask are its shapes, each with a More menu button and an eye toggle, followed by **Add**, **Subtract**, and **Intersect**. **Show overlay** sits below the list.

A mask can be selected apart from its shapes. Clicking its row selects the mask itself, with no shape selected (`component` is -1). Clicking the row again, or its arrow at any time, folds or unfolds its shapes. **Ctrl+I** inverts and **Delete** removes whichever is selected, the mask or the shape. Each removal is its own step in the history, so one Undo brings back one mask or shape. A half-filled circle marks an inverted shape's row whether or not it is selected. A mask with only one shape still shows that shape's settings and handles while the mask is selected, so the common case takes no extra click.

Both the overlay toggle and the View menu item are renamed from **Show mask** to **Show overlay** to avoid colliding with **Hide mask** / **Show mask** in the mask menu.

**New mask** in the list header opens a shape menu and creates the mask with its first shape immediately, so it is named after that shape (e.g. "Subject 3") rather than a placeholder. The menu bar's **New mask** still creates an empty mask and focuses its name field. The Quick Brushes, which had a button beside the old **+ Mask**, are a **Quick Brush** submenu at the foot of this menu and a button in the empty tab's picker.

When a frame has no masks, the tab shows a shape picker (and **Paste mask** if a mask is on the clipboard) instead of an empty list.

## Global is not a row

Global is no longer the first row of the masks list, because its sliders belong on the Edit tab. The Masks tab keeps a mask selected whenever one exists. If a delete, undo, or frame change clears `target`, a short timer re-selects the mask last selected (clamped to the remaining count). Re-selecting a mask this way leaves **Show overlay** as it was.

**Esc** dismisses any active placement tool first, then hides handles, and then switches to the Edit tab. Pressing **Delete** with no masks does nothing and never deletes the frame.

## Inline renaming

**Rename** in a mask's context menu replaces the row's label with a focused, pre-selected text field. **Enter**, **Esc**, or focus loss commits and closes it.

- Because the field mounts already focused, `changed has-focus` does not fire on creation. It registers with the keyboard-focus guard on `init` and unregisters on destroy (including when switching masks).
- Opening the field's own context menu temporarily moves focus out of the field, so the field stays open while `menu-shown` is true.
- Renaming updates the list model in place rather than rebuilding rows, which would recreate the field on every keystroke.

## Invert

**Invert** is a toggle button (`ToggleButton` in the kit) at the right of the MASK header, filled while the mask is inverted. The selected shape's settings have the same button in their heading, for that shape alone. Its tooltip shows the bound shortcut. The window takes the keyboard focus back when a focused button disappears with its shape or mask. A screen reader hears which one it is, as "Invert mask" or "Invert Linear mask". Shapes with no other setting, such as Subject and Brush, get a settings card for it.

## Joining shapes

The separate join-mode row is removed. **Add** adds a shape, **Subtract** subtracts one, and **Intersect** limits the mask to where it and the shape overlap. Subtract and Intersect are shown once the mask has at least one shape. **Intersect with** is also a submenu of the mask's menu and of each shape's, which appends the picked shape to limit the whole mask. Each always makes a new shape, even when a Brush, Object, or Sky is selected.

The three buttons share one row. They show their words while all three fit and their icons alone when they do not, with the word at the pointer. The row compares its width to the width the three words take in the language and font in use, so no width is written down and a new translation needs no change.

More strokes or clicks go into an existing shape through the shape itself. Selecting a Brush shape puts the brush in hand. Selecting its mask does not, even when the brush is its only shape, so a drag never paints before a brush is chosen, such as after stepping to another frame. Choosing a Quick Brush already on the frame from its menu selects its brush shape, or starts one when the mask has none. A selected Object or Sky has a **Pick** button in its settings, filled while its clicks are taken. Selecting another shape puts either tool down, so clicks never land in a shape that is no longer selected.

Each shape's context menu provides **Invert**, **Intersect with**, **Hide**, and **Remove**.

## Shapes still being made

A learned shape's row shows a turning ring while its model runs ([a mask that is not made yet](1020-a-mask-that-is-not-made-yet.md)). The mask's own row shows the ring only when its shapes are folded or another mask is selected, avoiding two rings stacked together.

## List height

The list allocates space for mask rows plus the selected mask's shape block (all shapes when they fit, or at least three shapes plus **Add** when scrolled), capping the automatic mask-row count so the slider sections below keep at least 214 px. Height is updated imperatively when available room, user drag height, shape count, or fold state changes, avoiding a reactive layout cycle with the parent container.

## Deferred

The eye icon is a standard toggle. A press-and-hold solo/bypass preview is left for later.
