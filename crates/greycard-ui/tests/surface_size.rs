//! The window's surface is configured at the window's own size, at every
//! scale (issue 848; our vendored renderer's `resize`).
//!
//! Slint's `Resized` event carries the size made logical and makes it
//! physical again for the renderer, which truncates: at 120% a window
//! 960 pixels high comes back 959. On Vulkan a surface a pixel off its
//! window can be suboptimal at every frame, and the window then stays
//! blank. Here the event is sent through a real Slint window, as its
//! winit backend sends one, to our renderer on a backend that only
//! notes the size it is told.

use std::cell::Cell;
use std::error::Error;
use std::num::NonZeroU32;
use std::rc::{Rc, Weak};

use i_slint_core::renderer::RendererSealed;
use i_slint_renderer_femtovg::wgpu::WGPUBackend;
use i_slint_renderer_femtovg::{
    BeginRendering, FemtoVGRenderer, FemtoVGRendererExt, GraphicsBackend,
};
use slint::PhysicalSize;
use slint::platform::{PlatformError, Renderer, WindowAdapter, WindowEvent};

thread_local! {
    /// The size the surface was last configured at.
    static CONFIGURED: Cell<Option<PhysicalSize>> = const { Cell::new(None) };
}

struct Noting;

impl GraphicsBackend for Noting {
    type Renderer = <WGPUBackend as GraphicsBackend>::Renderer;
    type WindowSurface = <WGPUBackend as GraphicsBackend>::WindowSurface;
    const NAME: &'static str = "noting";

    fn new_suspended() -> Self {
        Self
    }
    fn clear_graphics_context(&self) {}
    fn begin_surface_rendering(
        &self,
    ) -> Result<BeginRendering<Self::WindowSurface>, Box<dyn Error + Send + Sync>> {
        Err("nothing is drawn here".into())
    }
    fn submit_commands(&self, _: Option<greycard_gpu::wgpu::CommandBuffer>) {}
    fn present_surface(&self, _: Self::WindowSurface) -> Result<(), Box<dyn Error + Send + Sync>> {
        Ok(())
    }
    fn with_graphics_api<R>(
        &self,
        callback: impl FnOnce(Option<slint::GraphicsAPI<'_>>) -> R,
    ) -> Result<R, PlatformError> {
        Ok(callback(None))
    }
    fn resize(
        &self,
        width: NonZeroU32,
        height: NonZeroU32,
    ) -> Result<(), Box<dyn Error + Send + Sync>> {
        CONFIGURED.set(Some(PhysicalSize::new(width.get(), height.get())));
        Ok(())
    }
}

struct Adapter {
    window: slint::Window,
    renderer: FemtoVGRenderer<Noting>,
    size: Cell<PhysicalSize>,
}

impl WindowAdapter for Adapter {
    fn window(&self) -> &slint::Window {
        &self.window
    }
    fn size(&self) -> PhysicalSize {
        self.size.get()
    }
    fn renderer(&self) -> &dyn Renderer {
        &self.renderer
    }
}

/// The percentages: ours at a system scale of 1, and Windows' own.
const PERCENTS: [u32; 12] = [80, 90, 100, 110, 115, 120, 125, 150, 175, 200, 225, 300];

#[test]
fn the_surface_is_the_size_of_the_window_at_every_scale() {
    let adapter = Rc::new_cyclic(|weak: &Weak<Adapter>| Adapter {
        window: slint::Window::new(weak.clone() as Weak<dyn WindowAdapter>),
        renderer: FemtoVGRenderer::new_suspended(),
        size: Cell::default(),
    });
    // As Slint does when a window is given its component.
    adapter
        .renderer
        .set_window_adapter(&(adapter.clone() as Rc<dyn WindowAdapter>));
    // The backend's `resize_event`: the size noted, then the event.
    let resized = |scale: f32, size: PhysicalSize| {
        adapter.size.set(size);
        let size = size.to_logical(scale);
        adapter.window.dispatch_event(WindowEvent::Resized { size });
        CONFIGURED.take()
    };

    // What is lost without our `resize`: the first run's height and a
    // maximized window's width at 120%, and others elsewhere. Once
    // Slint rounds, this fails and the change can go.
    for (scale, lost) in [(1.1, 1440), (1.2, 960), (1.2, 1920), (1.75, 915)] {
        let back = PhysicalSize::new(lost, lost)
            .to_logical(scale)
            .to_physical(scale);
        assert_eq!(back.width, lost - 1, "{lost} at {scale}");
    }

    for percent in PERCENTS {
        let scale = percent as f32 / 100.0;
        adapter
            .window
            .dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        for n in 1..=8000 {
            let size = PhysicalSize::new(n, 8001 - n);
            assert_eq!(resized(scale, size), Some(size), "at {percent}%");
        }
    }
}
