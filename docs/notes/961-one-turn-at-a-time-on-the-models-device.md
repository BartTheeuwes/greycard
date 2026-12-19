# §961. One turn at a time on the models' device

A release build on an Apple M5 crashed once during a generative remove
on a 102 MP frame: a null read inside Dawn, under ONNX Runtime, on the
worker thread, which was encoding a compute pass for the remove's VAE
encoder. At the same moment the thread that opens the remove's UNet
ahead was inside ONNX Runtime destroying a Dawn buffer. Five more
removes ran clean, and we could not reproduce the crash on Metal.

Every WebGPU session shares one ONNX Runtime context and so one Dawn
device, and nothing of ours ordered sessions on it across threads.
`held::Slot` covers only the UNet's own opens, and its slot is empty
while the encoder runs, so the open ahead went on beside the worker.
The thumbnail threads keep models of their own behind a lock that
guards only those, and ran them beside the worker's the same way.

We now give the device one turn at a time. `runtime::gate` is a
process-wide gate that a thread already holding it may take again, and
that serves waiting threads in the order they asked. `runtime::Gated`
wraps every session: its open (the build and the warm-up), each run,
and its drop take a turn when the session is on WebGPU. A session on
the CPU or Core ML never waits. Nothing is done in a turn but ONNX
Runtime's work, so the gate is the innermost lock, and the window
thread never takes it.

The cost is waiting. A removal holds the gate one run at a time, so a
mask click waits at most one UNet step. Opening the UNet ahead holds it
for the whole build, about 9 s on the M5, and a denoise or a mask that
starts then waits for it. We kept opening ahead: it moves that wait out
of the removal itself, and an open that runs beside another session is
what crashed.

What we can prove is on lavapipe, not Metal. With the gate off, a test
that opens and drops SAM and the denoiser on one thread while another
runs them crashed or failed three times of three; with it, five of
five pass. The gate's own tests fail with the gate or its ordering
taken out. On the RTX 5070 Ti the stress test and the model suite pass.
