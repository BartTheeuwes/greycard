# §1111. A fill short of shared memory (2026-12-29)

On a Mac of 24 GB, a Best fill on a 102 MP raw with the learned
denoiser on left greycard at 19 GB with 7.8 GB of swap. The log had
the fill 4.62 GiB short, 3.29 GiB let go, and it ran anyway. Running
short was the designed fallback; the account in the code gives the
4.62 exactly, and 1.33 still short with the whole shelf gone.

Two things stayed held that need not have: the remove's UNet, and the
open frame's learned pair, 2.27 GiB at that size, which is there only
with the denoiser on and was never weighed.

So where the GPU shares the machine's memory, and only when a fill is
short: the pair is let go first (it is remade from its kept file),
then the shelf, and then the fill runs one model session at a time,
with the other WebGPU sessions let go. If it is still short it runs
as before, and the log says by how much: waiting frees nothing more,
and a refusal would want words. With room, and on a discrete card,
nothing changes and nothing is let go.

Reckoned for the reported case: 19.6 GiB held before, 15.2 to 16.0
after. The cost is the UNet's reload at each such fill; §482 has it
at 1.4 s warm on an M5 and §961 at about 9 s, so 1.5 to 10 s, and the
log's `loads` figure will say.

A review found a 512 removal short of room could leave a 1024 UNet,
opened ahead, held beside its own; that is fixed with it.

Not yet run: a Mac, a real GPU, the real models. Open: a session's
first fill may load the UNet twice; an export on a Mac gets no room
figure; machines of 16 GB let the pair go but do not yet run one
session at a time.
