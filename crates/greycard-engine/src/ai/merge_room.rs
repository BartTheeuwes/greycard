//! The models' sessions let go for a merge short of the machine's
//! memory, after the open frame's learned pair and the shelf
//! ([`crate::worker::MergeMemory`]).

use super::Ai;
use super::card::give_back_lock;

impl Ai {
    /// Every session of these models and of `others`, the worker's, let
    /// go for a merge short of the machine's memory: with the WebGPU
    /// ones ONNX Runtime's context ([`Ai::let_go_context`]), as before a
    /// model short of it. Where the GPU does not share the memory
    /// (`shared`) and holds one, all stay: their memory is the card's.
    /// Nor does any go while another merge runs a denoiser on that
    /// context. What the models made is kept, and each loads again at
    /// its next use. True when any went.
    pub fn give_back_for_merge(&mut self, others: &mut [&mut Ai], shared: bool) -> bool {
        let all = || std::iter::once(&*self).chain(others.iter().map(|a| &**a));
        let webgpu = all()
            .any(|a| a.holds_webgpu() || a.elsewhere.iter().any(|e| e.holds_webgpu()))
            || greycard_ai::remove::unet_open();
        if !(webgpu || all().any(Ai::holds_session)) || (webgpu && !shared) {
            return false;
        }
        let Some(_hold) = give_back_lock() else {
            return false;
        };
        let mut busy = false;
        if webgpu {
            busy = self.let_go_context();
            for a in others.iter_mut() {
                busy |= a.let_go_context();
            }
            busy |= greycard_ai::remove::unet_open();
        }
        for a in std::iter::once(self).chain(others.iter_mut().map(|a| &mut **a)) {
            let ran = a.removes_ran;
            a.drop_sessions();
            // What a removal left stays while the context does.
            a.removes_ran = ran && busy;
        }
        greycard_ai::runtime::trim_heap();
        true
    }

    /// Whether any session is open, wherever it runs.
    fn holds_session(&self) -> bool {
        self.subject.is_some()
            || self.sam.is_some()
            || self.sky.is_some()
            || self.fill.is_some()
            || self.remove.is_some()
            || self.denoiser.is_some()
            || self.sam3.is_some()
            || self.depth_session.is_some()
    }
}
