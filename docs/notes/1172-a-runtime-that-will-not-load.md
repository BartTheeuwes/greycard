# §1172. A runtime that will not load (2026-12-31)

Issue 1264: Windows' Smart App Control refuses our `onnxruntime.dll`,
which nobody has signed, and every AI feature is off. Microsoft's
CPU-only build, which §358 fetches for a processor without AVX2, is
signed by Microsoft, so it should load where ours does not. We offer it
there too, for any failure to load ours and not a block alone: the
reasons differ and the cure is the same.

## Tried as part of the decision

§338 decides from the processor and the disk and loads nothing until
the first model. A file that is there and refused then looked fine until
that model, with the GPU's models offered and the providers listed as
though it would run them. So on Windows on x86-64 the decision loads
our library, if it is the one it would choose. Loaded, it stays, and the
first model finds it in the process. Refused, the decision goes on as
for a short processor: Microsoft's from the model store by its hash, or
off with the download offered. All the rest, the sheet, Settings, the
command line, and the load after the download, goes by what the decision
says and did not change.

It is tried once a process and the answer kept, for the decision is made
again after a download or a change of the models' folder. Ours is tried
first at every start, so once it is signed, or the policy is off, the
GPU comes back by itself.

A library named by `GREYCARD_ORT_DYLIB` is not tried early. On Linux and
a Mac nothing is: ours is taken to load, as before.

## Not through `ort`

`ort` 2.0.0-rc.13 cannot be asked twice. Its cell for the library runs
the load inside a `Once`, which counts as done though the load failed,
and the next `init_from`, for any path, answers that it succeeded with a
handle that was never written. We found it when a junk file "loaded"
after another had been refused. So the trial goes through
`ort::util::preload_dylib`, which asks the system's loader, keeps the
library in the process, and does not touch that cell; `init_from` is
never given a library of ours that was refused. A fetched one that
fails is the one failure it sees, and that ends the matter for the
process, as it did.

## What is said

A missing file keeps its line (issue 1246): greycard was moved away from
it, and a download is not the cure. A refused one says that Windows
blocked it, or could not load it, with no path or number; the log has
both, and Windows' reason. The number is read from the error's text,
libloading keeping it private. A block is 4551 and the reputation codes
beside it (4556 to 4559, 4580 to 4582), 577, and 1260; anything else, 126
for a missing DLL or 193 for a broken file, is a plain failure.

## The cost

One library load at the start on Windows, before the window. On Linux it
is 4 to 14 ms (§338). On Windows we have not measured it, and a virus
scanner adds to it; the log says how long it took. Were it slow, it could
be tried only where the registry says Smart App Control is on.

On the CPU library the models are slower and the generative remove is
off, as it needs WebGPU.

## Not verified

Nothing here has run on Windows. A refused library is now asked for at
every start, so Windows may show its own notice of the block each time,
where it did at the first model. Whether Smart App Control lets
Microsoft's DLL load from the model store, and which number it refuses
ours with, only a PC with it on can say; `docs/release-checks.md` has
the check. On Linux, with the early try switched on for the test, a junk
library beside the executable gave way to Microsoft's Linux build in the
store, and a session ran on it.
