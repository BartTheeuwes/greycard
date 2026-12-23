# §1018. The surface at the window's true size (2026-12-22)

On Windows at a display scale of 120% the window stayed white, or
hung (issue 848). The same happened here under X11 at 120%, 110%, and
175%, at some window sizes and not others.

**The cause.** When a window is resized, Slint's winit backend stores
the true size in pixels, turns it into a logical size, and sends that
on. The core then makes it physical again for the renderer's `resize`,
with a cast that cuts the fraction off. At a scale of 1.2 a width of
960 becomes 800 logical and comes back 959.99…, cut to 959. The loss
is never more than one pixel and the size never comes back larger.
Scales of 100, 125, 150, 200, and 250% lose nothing; 90, 110, 115,
120, 133, 175, 220, and 240% lose a pixel at some sizes: 207 widths
between 600 and 4000 at 120%, 106 at 110%, 114 at 175%.

Our copy of the femtovg renderer configured its surface with that
size. One pixel short of the window, a Vulkan surface reports itself
suboptimal; the renderer configures it again with the same size, and
again, and no frame is drawn. On a headless display at 120% and the
first run's size we counted about 1,200 configures in twenty seconds
and a blank window.

**The fix.** `resize` in `vendor/i-slint-renderer-femtovg` asks the
window's adapter for its size and configures the surface with that.
The adapter's size is the one the passed size was made from, so it is
never older. An adapter that is gone, or that reports a size of zero,
leaves the passed size in use. Where nothing was lost the two sizes
are equal and nothing changes. After it the same seven cases draw,
with two configures each.

`tests/surface_size.rs` sends resizes of 1 to 8000 pixels at twelve
scales through a real window's dispatch and checks the size our
`resize` settles on.

**Left.** It is not yet tried on Windows, and that the reporter's
driver loops the same way is our reading. A second "suboptimal" after
a configure still skips the frame and asks for another, so another
cause of a surface that stays suboptimal would still blank the window.
The Develop view's own texture takes its size through the same cast
and can be a pixel short, stretched to fit: it cannot blank the
window, but 1:1 may soften slightly there. A window dragged between
monitors of different scales that sticks (issue 839) is a separate
fault, in how we set the least size during the scale change.
