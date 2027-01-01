# §1079. Quick Brushes (2026-12-26)

For [issue 458](https://github.com/jessolmstead/greycard/issues/458).
The twelve built-in brushes are done, a minus and a plus for each of six
local sliders; the user's own brushes and saved defaults are the design
they are the start of.

## Purpose

A quick brush combines a named set of local adjustment settings with
brush settings. A photographer chooses one and starts painting, rather
than creating a mask and setting its sliders each time. The resulting
mask and its settings remain editable.

Built-in and user-defined brushes use the same behavior. The intention is
to make common local edits quick without taking away control of the mask.

## Definition

A quick brush has a descriptive name, default brush properties, and
predefined values for one or more local editing tools. For example:

| Brush | Tool | Illustrative value |
|---|---|---|
| Highlights (recover) | Highlights | -100 |
| Highlights (recover) | Whites | -40 |
| Midtones (-) | Midtones | -2 EV |
| Midtones (+) | Midtones | +2 EV |

These are examples, not chosen defaults. Their names and values need to be
mapped to greycard's available local controls and their actual ranges.

## Activation and editing

On the first activation of a brush on an image, greycard:

1. Creates and selects a mask named for the brush.
2. Activates the brush with its default properties.
3. Initializes the mask's local editing tools from the brush defaults.
4. Records strokes in the mask as the user paints, applying its local
   adjustments immediately.

An image has at most one associated mask for each quick brush.
Reactivating that brush selects the existing mask and restores its
last-used brush properties and local settings. It never resets an
existing mask to the defaults.

When duplicating or pasting a mask would create a second association
with the same brush on an image, the copied mask is kept as an ordinary,
unassociated mask. Its painted area and adjustments are retained.

Brush properties and local settings can be changed at any time,
including while making a mask. Brush property changes affect subsequent
strokes; local setting changes affect the whole masked area, including
previous strokes. These changes belong to the current image, not the
brush defaults.

## Empty masks

Activation creates a mask immediately so its name and settings are
visible before painting. If the user switches away from a newly created
mask without having applied a brush stroke, greycard removes that empty
mask. This also discards any image-specific settings made on that
unused mask. The rule is for newly created quick-brush masks, not a
general rule to remove ordinary empty masks.

## Persistence and defaults

The associated mask, its local settings, and the last-used brush
properties persist per image.

| Settings | Scope |
|---|---|
| Factory defaults | Original settings supplied by greycard for a built-in brush |
| User defaults | Settings used to initialize a new mask for that brush |
| Image settings | Last-used settings of the associated mask on an image |

If a mask already exists, activating its brush restores the image
settings. Otherwise it uses the current defaults. **Save as Default**
saves the current brush properties and local settings as that brush's
user defaults. New defaults affect newly created masks only; existing
masks do not change.

For built-in brushes, **Reset to Factory Defaults** restores the
greycard-supplied defaults. User-defined brushes have the same editing,
activation, and persistence behavior, and can be created, modified, and
deleted. A user can also create a definition from the current brush
properties and local settings.

## Proposed built-in collection

The selection and settings remain to be decided.

**Color**

- Balance (Cool) = Kelvin 5000 (unclear what setting C1 changes for this brush)
- Balance (Warm) = Kelvin 5000 (unclear what setting C1 changes for this brush)

**Enhancements**

- Add Detail = Clarity +60, Detail +40
- Deep Sky = Contrast +14, Highlight -50, White +50, Blue Saturation -20
- Iris Enhance = Contrast +30, Saturation +10, Shadow +75, Clarity +50
- Red Skin Reduction = Red tone selected with Hue +25, Saturation -25 and Lightness +5
- Soft Flare = ??
- Whiten Teeth = Advanced color edit - select yellow tone, reduce saturation -30, Lightness +40.

**Light & Contrast**

- Midtones (-) = Midtones -2 EV, Midtones (+) = Midtones +2 EV
- Burn (darken) = Exposure -0.2, Dodge (brighten) = Exposure +0.2
- Contrast (-), Contrast -50, Contrast (+) = Contrast +50
- Haze (add) = Dehaze -50, Haze (remove) = Dehaze +50
- Highlights (brighten) = Highlights +100 and White -15, Highlights (recover) = Hightlights -100 and White -40
- Shadows (darken) = Shadows -20 and Black -50, Shadows (recover) = Shadows +100 and Black -15

## Interface and scope

All activation paths should select the associated mask and put the
brush in hand with the appropriate settings. The intended paths are a
dedicated toolbar at the top of the editor, configurable shortcuts for
individual brushes, and selection of an existing associated mask.

The work is proposed in two stages:

1. **Core:** definitions for built-in and user brushes; creation and
   reactivation; the one-mask rule; editable settings and per-image
   persistence; saving and restoring defaults; empty-mask cleanup; and a
   basic interface to manage and activate brushes.
2. **Interface enhancements:** the dedicated toolbar, individual icons,
   and configurable shortcuts for individual brushes.

The core behavior should not depend on which activation path invoked it.
The first stage still needs a discoverable way to choose and manage brushes.

### The built-in brushes

**Exposure**, **Highlights**, **Midtones**, **Shadows**, **Saturation**,
and **Clarity**, each with a minus and a plus, are activated from
**+ Quick Brush**, ahead of the user's own brushes and the management
interface. Each sets one local slider and leaves the others alone:

| Brushes | Start |
|---|---|
| Exposure (-) / (+) | -1 / +1 EV |
| Highlights (-) / (+) | -2 / +2 EV |
| Midtones (-) / (+) | -2 / +2 EV |
| Shadows (-) / (+) | -2 / +2 EV |
| Saturation (-) / (+) | -50% / +50% |
| Clarity (-) / (+) | -50 / +50 |

**Midtones** is measured in EV, and is not the same control or scale as
Capture One's Brightness. Shortcuts remain unassigned while available
keys are reviewed.

They create and return to the same mask, and keep its settings per
image. They are not the complete first stage: user-defined brushes,
default management, and a discoverable management interface remain to be
built. The toolbar and individual icons remain in the later interface
stage.

## The brush's settings are the hand's

A brush's Size, Feather, Opacity, and operation say what the next
stroke will be, and each stroke keeps its own. So they are kept with the
mask and written in the sidecar, and two edits that differ in them alone
are the same edit. Two things follow.

**Out of the develop key.** Neither the settings nor which brush made
the mask changes a pixel, so the develop key leaves out both, and the
pictures kept of a frame stand when a size moves. An export's
fingerprint and the edit written into the exported file leave them out
too, so an export after a change of size alone is still current.

**Out of the history.** The ordinary brush's size is no step, and this
one's is not either: a history of sizes tried buries the strokes, and an
Undo of a stroke that also put back the size would change the tool in
hand. A change to the settings is written onto the current state in
place, and an Undo, a Redo, a history row, or a snapshot restored carries
the live settings over to the mask it arrives at. A mask that an Undo
removed comes back with the settings it had when it went, and so does a
mask deleted: they are kept with it before it goes, since the save that
follows has no mask to keep them with. A state's id
does not cover the settings, since they change under it.

## Implementation considerations

These are starting points to investigate, not decisions:

- An existing local `Adjustment` already owns a `Mask` and a `Look`.
  A brush shape stores strokes, including each stroke's size, feather,
  opacity, and operation. The current brush controls describe the next
  stroke, so last-used properties need their own per-image persistence.
- An association needs a stable brush identity rather than a display
  name: names can change and different brushes can share a name.
  Existing masks and sidecars must continue to work, and any schema
  change needs an explicit compatibility and migration plan.
- User defaults need a persistent store separate from image settings;
  factory defaults need a stable definition. Creating a mask should
  copy values, not keep a live reference to defaults.
- Activation can reuse the existing mask, brush, and local adjustment
  paths. Check the existing limit of 16 masks before creating one and
  give a clear indication if creation is refused. No rendering change is
  assumed merely to apply existing local controls.
- Creation, cleanup, painting, and setting changes need to fit existing
  history, undo, redo, sidecar saving, and frame switching without
  losing work or creating unwanted history entries.

### Feasibility findings

The existing adjustment holds both the local look and the mask; the
existing brush records each stroke's properties. Activating a brush
reuses mask selection, shape placement, and the mask's own sliders,
with no new rendering operation.

The current brush controls live in the window and set the next stroke.
The last-used values therefore need to be recorded separately from
the strokes, including when a value changes without another stroke.
An association must use an identity independent of the mask's
editable name.

That information is in the adjustment's edit state, so virtual copies
carry it, under a level of its own in the sidecar's write floor (40).
Older builds that do not know that floor open affected sidecars
read-only rather than overwrite the new fields; ordinary edits keep
their existing serialization and floor. An id a build does not know is
kept and written back as it is.

The existing fresh-mask behavior is not this feature's empty-mask rule:
it protects an ordinary new mask once the user changes its settings,
whereas a newly activated quick brush is removed on switching away
without a stroke even if its settings changed, at a change of frame or
tab as well as of mask. A new mask given any shape is no longer
unused, and an unused one is never recorded, so it is in no history
state and no sidecar.

The keyboard dispatcher uses a shared binding table and a window handler.
Any shortcut should go through that path and respect its existing
focus and view guards.

## Open questions

- What does the panel show for an associated mask whose user-defined
  brush is renamed or deleted, or is not on this computer? The mask
  itself stays usable, and keeps its association.
- Which further built-in brushes and greycard-local tool settings are useful,
  and how should the management interface, toolbar, icons, and shortcuts
  work?
- In C1 there is a concept of a flow settings which allows a user to gradually
  build up the effect of a brush. greycard appears to have something similar
  with it's opacity setting, but the user would have to lift a brush and then
  brush again to get the same effect, which is not the same as how someone
  would e.g. use a charcoal to create a painting.

## Checks

Tests should cover creating and reactivating a brush without resetting
its edits; properties affecting only later strokes; local settings
affecting the painted mask; per-image save and reload; defaults and
factory reset without changing existing masks; the one-mask and
16-mask limits; and empty-mask cleanup. They also cover that a duplicate
or pasted mask that would collide is retained without an association,
that settings alone make no step and survive an Undo and a reload, that
an unknown id is kept, and that older builds are protected from
overwriting the new sidecar fields.
Manual testing should also cover choosing, painting, returning to a
brush, changing defaults, and switching images.
