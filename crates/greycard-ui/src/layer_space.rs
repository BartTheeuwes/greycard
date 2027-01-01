//! A Mac's window tagged with the space the viewport's values are in,
//! and the interface re-encoded for it.
//!
//! macOS color-matches every layer from the color space it is tagged
//! with to the display it is on. Since wgpu-hal 30.0.2 the Metal
//! surface's `configure` tags its `CAMetalLayer` sRGB on every call
//! (30.0.1 left it untagged, which macOS passes through unmatched).
//! The viewport's values are already the monitor's, through the
//! display table, so on a wide-gamut display the window server took
//! them for sRGB and converted them a second time: a flatter picture
//! than the export in Preview, unless the monitor was sRGB.
//!
//! We tag the layer with the monitor profile the table is built for
//! (the MONITOR section's choice, `monitor_settings`) instead. On that
//! display ColorSync's conversion is the identity, so the picture is
//! converted once and keeps the display's gamut; moved to another
//! display it is converted from that profile to the new one, as any
//! tagged picture is. sRGB is tagged sRGB, as wgpu has it. A chosen
//! ICC file that differs from macOS's own profile for the display is
//! now converted by ColorSync from that file to the display's profile,
//! where before 30.0.2 its values were shown as they were.
//!
//! Slint draws the interface into the same layer, as sRGB values, which
//! the tag would have read through the monitor's profile: under Adobe
//! RGB's 2.2 curve a dark grey 0.65 stop darker, and under either wide
//! profile every color stronger. So the renderer re-encodes all it
//! draws for the tag first (`i_slint_renderer_femtovg::
//! set_interface_colors`, our vendored copy): every color, gradient
//! stop, and shadow, the text, and every pixel buffer (icons, the
//! thumbnails, the scopes, the wheels), relative colorimetric from sRGB
//! (`Reencode`, a matrix and tables, in place and in one pass), and the
//! window server shows them as an sRGB window does, within the rounding
//! to the monitor's 8-bit levels. A profile that changes no value, as
//! System's on an sRGB display, sets nothing. The picture comes as a
//! texture, already the monitor's, and is drawn as it is; so is the
//! navigator's, by the same road (`navigator`). The two
//! interface colors the viewport's shader writes itself, the canvas
//! past the frame and focus peaking's paint, are re-encoded here
//! (`interface_rgb`). Blending and gradients are worked in the tag's
//! encoding rather than sRGB's, which moves an edge's or a midpoint's
//! value by a little.
//!
//! The re-encoding is set as the renderer is set up, before the first
//! frame's clear is worked out, at any change of the choice
//! (`display-changed`), and checked before each frame; once a second,
//! while one is set, the log says what the buffers cost. wgpu tags the layer again at every
//! `configure` (a resize, an outdated surface), so the tag is checked
//! after each frame is drawn and before it is presented, when every
//! `configure` for that frame is done. Both follow the choice from the
//! first frame, whether or not a picture is open.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use greycard_gpu::wgpu;
use greycard_viewport::display::Reencode;
use objc2::rc::Retained;
use objc2_core_foundation::{CFData, CFRetained, CFString};
use objc2_core_graphics::{
    CGColorSpace, CGColorSpaceModel, kCGColorSpaceAdobeRGB1998, kCGColorSpaceDisplayP3,
    kCGColorSpaceSRGB,
};
use objc2_quartz_core::{CALayer, CAMetalLayer};
use slint::SharedString;
use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::display::{Lut3d, Monitor, MonitorProfile};
use crate::{App, export};
use anyhow::Result;

/// The MONITOR section's choice as the panel has it: the choice, the
/// monitor named for System, the file, and the window's monitor, which
/// two monitors of one model are told apart by.
type Choice = (SharedString, SharedString, SharedString, SharedString);

/// The tag made for a choice, made once per change of it rather than
/// per frame. `space` is `None` for a layer left untagged.
struct Made {
    choice: Choice,
    monitor: MonitorProfile,
    space: Option<CFRetained<CGColorSpace>>,
    /// The interface's re-encoding for what `space` stands for; `None`
    /// where that changes nothing, or the layer was not found to tag.
    colors: Option<Rc<Reencode>>,
    /// Its way back to sRGB, for a picture already in the tag's space
    /// that has to go as a buffer.
    back: Option<Reencode>,
    /// Whether the log has said the layer took it.
    said: bool,
}

thread_local! {
    static MADE: RefCell<Option<Made>> = const { RefCell::new(None) };
    /// When the log last said what re-encoding the buffers cost.
    static SPENT_SAID: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn choice_of(app: &App) -> Choice {
    (
        app.get_display_profile(),
        app.get_display_monitor(),
        app.get_display_file(),
        app.get_window_monitor(),
    )
}

/// On the main thread, as the renderer is set up, at a change of the
/// MONITOR section's choice, and before each frame: the tag and the
/// interface's re-encoding for the choice, made anew when it moved, and
/// the re-encoding handed to the renderer.
pub(crate) fn prepare(app: &App, monitors: &[Monitor]) {
    let choice = choice_of(app);
    say_spent();
    MADE.with(|made| {
        let mut made = made.borrow_mut();
        if made.as_ref().is_some_and(|m| m.choice == choice) {
            return;
        }
        let (monitor, _) = crate::panel::startup::monitor_settings(app, monitors);
        let (space, shown) = space_for(&monitor);
        let made_for = |r: Result<Option<Reencode>>| {
            r.unwrap_or_else(|e| {
                tracing::warn!(
                    "the interface drawn as sRGB values in a window tagged {}: {e:#}",
                    shown.key()
                );
                None
            })
        };
        let colors = made_for(Reencode::srgb_to(&shown)).map(Rc::new);
        let back = colors
            .as_ref()
            .and_then(|_| made_for(Reencode::to_srgb(&shown)));
        match &colors {
            Some(c) => tracing::info!(
                "the interface re-encoded for {}{}",
                shown.key(),
                if c.by_tables() {
                    ""
                } else {
                    " (by Little CMS: not a matrix profile)"
                }
            ),
            None => tracing::info!("the interface drawn as sRGB values"),
        }
        hand_over(colors.clone());
        *made = Some(Made {
            choice,
            monitor,
            space,
            colors,
            back,
            said: false,
        });
        // The renderer empties its caches at the next frame: one drawn
        // whole under the new re-encoding, should nothing else ask.
        use slint::ComponentHandle;
        app.window().request_redraw();
    });
}

/// The re-encoding as the renderer takes it.
struct Interface(Rc<Reencode>);

impl i_slint_renderer_femtovg::Reencoder for Interface {
    fn straight(&self, px: &mut [u8], bytes_per_pixel: usize) {
        self.0.straight(px, bytes_per_pixel);
    }

    fn premultiplied(&self, px: &mut [u8]) {
        self.0.premultiplied(px);
    }
}

fn hand_over(colors: Option<Rc<Reencode>>) {
    i_slint_renderer_femtovg::set_interface_colors(colors.map(|c| {
        let reencode: i_slint_renderer_femtovg::Reencode = Rc::new(Interface(c));
        reencode
    }));
}

/// Once a second at most, while the interface is re-encoded: what the
/// renderer spent on pixel buffers since the last line, to the log.
fn say_spent() {
    let active = MADE.with(|m| m.borrow().as_ref().is_some_and(|m| m.colors.is_some()));
    let now = Instant::now();
    if !active {
        SPENT_SAID.set(None);
        return;
    }
    let Some(last) = SPENT_SAID.get() else {
        i_slint_renderer_femtovg::take_spent();
        SPENT_SAID.set(Some(now));
        return;
    };
    if now.duration_since(last).as_secs_f64() < 1.0 {
        return;
    }
    SPENT_SAID.set(Some(now));
    let (spent, pixels) = i_slint_renderer_femtovg::take_spent();
    if pixels > 0 {
        tracing::info!(
            "interface re-encoding: {pixels} px of buffers in {:.2} ms over the last {:.1} s",
            spent.as_secs_f64() * 1e3,
            now.duration_since(last).as_secs_f64()
        );
    }
}

/// Tags the window's Metal layer for the MONITOR section's choice
/// where it has another tag. Called on the main thread after each
/// frame is drawn.
pub(crate) fn follow(app: &App, monitors: &[Monitor]) {
    use slint::ComponentHandle;
    prepare(app, monitors);
    MADE.with(|made| {
        let mut made = made.borrow_mut();
        let Some(made) = made.as_mut() else {
            return;
        };
        let space = made.space.as_deref();
        let retagged = app.window().with_winit_window(|w| {
            let Ok(handle) = w.window_handle() else {
                return None;
            };
            let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                return None;
            };
            // SAFETY: winit's live NSView, borrowed for the
            // closure, asked on the main thread.
            let layer = unsafe { metal_layer(handle.ns_view.cast().as_ref()) }?;
            // By content (CFEqual): Core Animation may hand back
            // a copy of the space it was given.
            let same = match (layer.colorspace(), space) {
                (Some(current), Some(space)) => *current == *space,
                (None, None) => true,
                _ => false,
            };
            if !same {
                layer.setColorspace(space);
            }
            Some(!same)
        });
        let Some(Some(retagged)) = retagged else {
            // No layer to tag: it shows sRGB, as wgpu tagged it, so the
            // interface is drawn as it is.
            if made.colors.take().is_some() {
                tracing::warn!(
                    "window surface: no Metal layer found to tag; the interface drawn as \
                     sRGB values"
                );
                hand_over(None);
                app.window().request_redraw();
            }
            return;
        };
        let tag = if made.space.is_some() {
            made.monitor.key()
        } else {
            "nothing".to_string()
        };
        if retagged && !made.said {
            made.said = true;
            tracing::info!(
                "window surface tagged {tag} for the viewport's {}: ColorSync converts it to \
                 the display once",
                made.monitor.key()
            );
        } else if retagged {
            tracing::debug!("window surface tagged {tag} again");
        }
    });
}

/// An interface color the viewport's shader writes itself, encoded
/// sRGB: the canvas past the frame, which meets the panel's own behind
/// the viewport, and focus peaking's paint. Re-encoded as the renderer
/// re-encodes the panel's, to the same 8-bit value.
pub(crate) fn interface_rgb(rgb: [f32; 3]) -> [f32; 3] {
    MADE.with(|made| {
        let made = made.borrow();
        let Some(colors) = made.as_ref().and_then(|m| m.colors.as_ref()) else {
            return rgb;
        };
        let level = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let mut px = [level(rgb[0]), level(rgb[1]), level(rgb[2]), 255];
        colors.straight(&mut px, 4);
        [0, 1, 2].map(|k| f32::from(px[k]) / 255.0)
    })
}

/// The navigator's picture, the viewport's values and so the
/// monitor's already, where the interface is re-encoded: as a texture,
/// which the renderer draws as it is, or without the device as a buffer
/// taken back to sRGB, which the renderer then re-encodes (two
/// roundings, and the monitor's colors past sRGB clipped). `None` where
/// the interface is not re-encoded, and the buffer is drawn as it is.
pub(crate) fn navigator(
    api: &slint::GraphicsAPI<'_>,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Option<slint::Image> {
    if !MADE.with(|m| m.borrow().as_ref().is_some_and(|m| m.colors.is_some())) {
        return None;
    }
    let slint::GraphicsAPI::WGPU30 { device, queue, .. } = api else {
        let mut buffer =
            slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(rgba, width, height);
        MADE.with(|m| {
            if let Some(back) = m.borrow().as_ref().and_then(|m| m.back.as_ref()) {
                back.straight(buffer.make_mut_bytes(), 4);
            }
        });
        return Some(slint::Image::from_rgba8(buffer));
    };
    use wgpu::util::DeviceExt;
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("navigator"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            // Slint imports only a texture it could draw into.
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        rgba,
    );
    slint::Image::try_from(texture).ok()
}

/// The tag for `monitor`, and the profile it stands for, which the
/// interface is re-encoded for: a standard by its name, a file from its
/// ICC data. sRGB, said, where the display table falls back to sRGB
/// for it (`sync_display`), so the tag never names a profile the
/// values are not in. `None`, said, for a file the table is built from
/// but ColorSync makes no RGB space of: the layer is left untagged, and
/// macOS shows its values as they are, one conversion (ours) where the
/// file describes this display, rather than taking the file's values
/// for sRGB and converting them again; the interface is re-encoded for
/// the file all the same.
fn space_for(monitor: &MonitorProfile) -> (Option<CFRetained<CGColorSpace>>, MonitorProfile) {
    let named = |name: &CFString| CGColorSpace::with_name(Some(name));
    // SAFETY (each `unsafe` below that reads a `kCGColorSpace`):
    // CoreGraphics' constant names, read as the statics they are.
    let srgb = || (named(unsafe { kCGColorSpaceSRGB }), MonitorProfile::Srgb);
    let rgb =
        |s: &CFRetained<CGColorSpace>| CGColorSpace::model(Some(&**s)) == CGColorSpaceModel::RGB;
    let standard = |name: &CFString| match named(name) {
        Some(space) => (Some(space), monitor.clone()),
        None => srgb(),
    };
    match monitor {
        MonitorProfile::Srgb => srgb(),
        MonitorProfile::DisplayP3 => standard(unsafe { kCGColorSpaceDisplayP3 }),
        MonitorProfile::AdobeRgb => standard(unsafe { kCGColorSpaceAdobeRGB1998 }),
        MonitorProfile::File(path) => {
            if let Err(e) = Lut3d::build(export::Space::Srgb, monitor, None) {
                tracing::warn!(
                    "window surface tagged sRGB: the display table cannot use {}: {e:#}",
                    path.display()
                );
                return srgb();
            }
            let icc = match std::fs::read(path) {
                Ok(icc) => icc,
                Err(e) => {
                    tracing::warn!("window surface tagged sRGB: {}: {e}", path.display());
                    return srgb();
                }
            };
            let data = CFData::from_bytes(&icc);
            // SAFETY: the argument is a CFData, as the call takes.
            let space = unsafe { CGColorSpace::with_icc_data(Some(&data)) }.filter(rgb);
            if space.is_none() {
                tracing::warn!(
                    "window surface left untagged: ColorSync makes no RGB space of {}, \
                     which the display table uses; its values are shown as they are",
                    path.display()
                );
            }
            (space, monitor.clone())
        }
    }
}

/// The Metal layer wgpu draws the window into: the view's own layer
/// when that is one, else the sublayer it added (`raw-window-metal`),
/// the last added when there are more.
///
/// # Safety
///
/// `view` is a live NSView, and this runs on the main thread.
unsafe fn metal_layer(view: &objc2::runtime::AnyObject) -> Option<Retained<CAMetalLayer>> {
    let root: Option<Retained<CALayer>> = unsafe { objc2::msg_send![view, layer] };
    let root = root?;
    match root.downcast::<CAMetalLayer>() {
        Ok(layer) => Some(layer),
        Err(root) => {
            // SAFETY: read on the main thread, where the layers change.
            let sublayers = unsafe { root.sublayers() }?;
            sublayers
                .iter()
                .filter_map(|l| l.downcast::<CAMetalLayer>().ok())
                .last()
        }
    }
}
