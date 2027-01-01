# §1168. The card's free memory from DXGI on Windows (2026-12-31)

The guard of §578 asks whether a card has room before a model runs. On
Windows it could answer from a figure that left the models out. wgpu
takes its Vulkan backend there, so `runtime::webgpu_free_memory` read
`VK_EXT_memory_budget`, while ONNX Runtime's WebGPU provider runs on
D3D12 (§431). On an RX 9070 XT, Vulkan's figure stayed at 16168480768
bytes free through a denoise that took over 3 GiB: AMD's driver counts
its own allocations there, not the process's. A second model could
then be let start on a card the first had filled.

## DXGI's figure

On Windows the budget and the use are DXGI's (`QueryVideoMemoryInfo`,
the local segment), whichever backend wgpu took. The card is found once,
with the adapter's probe, by the LUID Vulkan gives for it
(`VkPhysicalDeviceIDProperties`), so two cards of one model are not
mixed up. Where the driver gives no LUID, DXGI has no such card, or the
query fails, Vulkan's figure is read as before. Linux reads Vulkan's,
where the models run on Vulkan too.

DXGI's use is the process's by every API: 1 GiB of Vulkan buffers took
1.00 GiB off the free figure, so the window's own textures are still
counted. The budget is the same number Vulkan gave.

`denoise_tiles` on a 24 MP frame, the best tier, now says a peak of
4.07 GiB at a tile of 1024, where it said 0.00. The guard's 4.35 GiB
for that run, measured on another card under Vulkan, covers it.

## A denoise again

With the models in the figure, a denoiser kept from its last run is in
it too, and the guard asks a whole run's room on top. So on an 8 GB card
the second of two denoises can be short, and the models are dropped and
loaded again, about 0.6 s for the denoiser: §578's limit, which Windows
now has as Linux does.

Asking less for a run again at the same tile was tried and taken out.
What one takes is not steady. This process's use on an RX 9070 XT over
what it held before the run, whole Bayer frames of 24 MP and ten tiles
of an X-Trans one, at a tile of 1024:

| Network | Runs again | Takes |
|---|---|---|
| Bayer, best | 6 | 0.00 to 2.93 GiB |
| Bayer, balanced | 9 | 0.17 to 1.96 |
| X-Trans, best | 5 | 0.52 |

On an RTX 5070 Ti under Linux the X-Trans best took 2.06 to 2.09 again.
The likely cause is that ONNX Runtime's WebGPU provider frees its largest
buffers after each use, and those made in their place are counted beside
them until the driver has let the old ones go. The last run's figure does
not say the next one's, and a fixed figure that held for all of these
would be most of the whole ask. The whole covers them.

## The other checks

The checks compare the free figure with a model's need, and take what
the process holds as the budget less what is free. None adds a loaded
session's size on top; `session_held` is for unified memory alone, where
no free figure is read. A removal's allowance for what its own graphs
left on the card (`taken_since`) comes from the same figures, and was
nothing on Windows while they did not move.

## Limits

- Measured on one AMD card. Another vendor's Vulkan driver may have
  counted D3D12's use already; DXGI's figure holds either way.
- On a machine with two GPUs the adapter is still wgpu's choice, which
  may not be ONNX Runtime's (§97).
