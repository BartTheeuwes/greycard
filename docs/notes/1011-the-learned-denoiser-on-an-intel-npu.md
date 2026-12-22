# §1011. The learned denoiser on an Intel NPU

Issue #696 measured the learned denoiser on the NPU of an Intel Core
Ultra X7 358H, through OpenVINO called directly. On one 25 MP raw, the
fast tier took 1.8 s there against 6.4 s on WebGPU (the Arc B390
beside it) and 12.5 s on the CPU, the best tier 5.2 s against 20.7 s
and 42.4 s, and a frame took a sixth to a tenth of the GPU's energy.
The answer asked for three things: on by default, with the race
deciding on each machine, so the NPU is used only where it is quicker;
fetched only on machines that have an NPU, so other downloads stay the
size they are; and through ONNX Runtime's OpenVINO provider, so it is
one runtime and takes part in the race like the others. The review
added a fourth: the provider is offered as the other downloads are,
its license shown before anything comes. This is how.

## Intel's provider, a plugin

ONNX Runtime registers an execution provider from a library at run
time (`RegisterExecutionProviderLibrary`), and Intel publishes
OpenVINO's provider built that way: `onnxruntime-ep-openvino` on PyPI,
1.9.0, MIT, a wheel for Windows on x86-64 and one for Linux. It is
built against ONNX Runtime's plugin interface, not against one build
of it, so greycard's own ONNX Runtime, the one with WebGPU, loads it.
`registry::OPENVINO_NPU_WINDOWS_X64` pins the wheel by size and hash,
and the seven files greycard keeps of it, each by the size and hash
of its bytes in the archive: the plugin's library, OpenVINO's runtime,
its NPU plugin and ONNX frontend, TBB, the runtime's manifest, and
Intel's third-party notices. Intel signed the libraries after the
wheel's `RECORD` was written, so its sizes and hashes are those of the
unsigned files, 13,592 bytes short each; the archive's own bytes are
what is pinned. OpenVINO's CPU and GPU plugins, about half the wheel,
are left in it: the provider is asked for the NPU alone, and on the
prototype the files kept gave the same answer, bit for bit, as the
whole wheel. What is kept is 34 MB of the wheel's 78.

`Store::fetch_runtime` takes it as it takes Microsoft's CPU-only
runtime: the archive downloaded and checked, each kept file checked,
and a license note written beside them, now naming the publisher.
The provider is offered only when every kept file is there at its
size and hash (`Store::have_runtime_whole`), as the library is, since
they are code the library loads; that is asked once a process. A move
of the store carries it, and holds its fetch off meanwhile
(`registry::kept_runtimes`). It is not in `RUNTIMES`, which lists the
CPU-only runtimes, but in `registry::PLUGINS`, and the start's sweep of
old parts looks in its folder as in theirs (§986): a download of it
broken off and not asked for again goes after 30 days, as a model's
does. It is for Windows on x86-64 alone: `registry::openvino_npu`
names none elsewhere.

## Found, fetched, offered

`npu::found` asks Windows' device list for a started device of the
compute accelerator class from Intel's PCI vendor, without loading
anything of ONNX Runtime's, and reads its name and driver version.
The driver joins the provider record's adapter, so a new driver is
raced afresh.

The denoiser alone is offered the NPU: the NPU compiles a graph for
shapes fixed at the load, as Core ML does, and the other models take
shapes that change with each use, or have not been tried on it. It is
offered (`denoise::npu_on_offer`) where an NPU is found,
`GREYCARD_NPU_OFF` does not keep it off, the provider has not failed
to register nor the NPU a tile this run (below), fp16 is refused
neither by `GREYCARD_DENOISE_FP32` nor in the process (the NPU computes
at fp16 whatever the file, so its answers get the checks the fp16
files' do, §508), and the models run off the CPU: not on the CPU-only
runtime, nor under `GREYCARD_MODELS_CPU`. `npu::first` then puts it
ahead of the providers the denoiser is given, for a tier from the
store; a file named by path (`--ai-denoise <path>`) loads as before.

greycard shows a download's license before it fetches anything, and
the provider is a new publisher's under a license no other download
shows, so it is never fetched unasked: not as a tier's fp16 file is
(§508), whose license is the tier's, shown when the tier came. Where
it would be offered and the store lacks it, the model sheet offers it
after a develop the learned denoiser answered, whether it ran, was
read back from the disk cache, or was kept from the develop before
(`assets::offer_npu_once`): what it does here, its download and kept
sizes, its host, Intel's license and its page, and the folder it goes
in, as the CPU-only runtime's offer says them. Not over another sheet,
a download under way, or a batch run, which hold it off to the next
such develop; once a session, Not now keeping the denoiser where it
ran. Download fetches it as **Download
all** does (below), its line and its job by percent. Until it is here
the denoiser runs where it ran before; the editor loads the tier again
at the first develop after it arrives, and the log says once a process
where an NPU waits on it (`npu::wanted`). A machine without an NPU is
offered nothing, and nothing else it downloads grew. The command line
never fetches it unasked either: `greycard models --fetch npu` prints
its license and fetches it on any machine, to carry to another, and
says when it will not be used here; `--fetch all` takes it where it
would be offered.

**Download all** in Settings takes it too, first, as it takes the
CPU-only runtime where that is what the machine lacks: the machine's
probe says whether the denoiser would be offered the NPU
(`Here::npu`), and the store whether a file of the provider is
missing at its size. Its download is counted in the button's size,
its name and license are in the offer's words, and it has a line of
its own in the list, the last under Denoise, as `greycard models`
lists it: where it would be offered or the store has it, with its
download's size, and standing as a model's line does, by percent
while it comes and with why when it fails. Nothing waits on it there
either: failing, the models come all the same. The two are never both
wanted, the NPU being offered only where the models run off the CPU,
and the worker's fetch of a runtime loads the CPU-only runtime but not
the provider, which the next load of a tier registers.

## Registered, and the CPU asked for by name

`Denoiser::from_store` registers the provider from the store it loads
from, at the first load offered the NPU (`npu::register`), once a
process. A provider that will not register is said in the log, the
load goes on without the NPU, nothing of it is written to the
provider record, and it is not tried again that run.

Registering it changed where the CPU's sessions ran. `ort` asks ONNX
Runtime to choose the device of a session handed no provider, the
most efficient one, and its CPU provider only sets the arena, handing
none. With Intel's provider registered, ONNX Runtime put such a
session on the NPU, which failed to compile its free shapes: every
session on the CPU opened after it in that process failed, any
model's, the denoiser's fallback among them. `runtime::build_session`
now asks for the CPU by name (`AutoDevicePolicy::PreferCPU`).

## In the race

`Provider::Npu` is raced as Core ML is (§466): opened, warmed, timed
on one run against the first provider after it that is not the CPU,
the faster kept and both runs recorded, and a later load of the same
file at the same shape, adapter and build opens the winner alone.
Its session is built at the basic graph optimizations only, as
Intel's notes for the provider advise; on the shipped tiers this
changed nothing measured, the NPU being handed the same graph at the
full optimizations and running it as fast.

The two sides do not run the same tile. The NPU's session is compiled
for one, `denoise::NPU_TILE`; a GPU runs its own, from `tile_on`: the
default on a discrete card, 512 or 384 on an integrated one. A race at
one tile would hold the GPU to a tile it does not run, or the
integrated GPU to one its watchdog may not let it finish. So with the
NPU on offer, each side warms up on the whole tile it would run, and
`runtime::open_raced` weighs each timed run by the area of its tile's
core, without the margin: what is compared (`runtime::quicker`), and
recorded, is the time for the default tile's area, not for one tile.
The GPU's run is measured at its own tile, not modelled from a smaller
one: the times are then what each side does, and a GPU that wins has
compiled its shaders for the tile it runs. Core ML's race is
unchanged, both sides at its tile.

The off-card record (§712) keys a card by the provider list without
the NPU, which no card holds, so the gate that reads it sees the same
key. The denoise cache keys an answer made on the NPU as fp16, at its
tile (§940).

The NPU's sessions take no turn at the gate on WebGPU's device
(`runtime::Gated`), which is WebGPU's alone: the NPU is a device of
its own. A race is still fair to the GPU, whose session is built,
warmed and timed inside its turn, so a wait for another thread's model
on the card is not counted against it.

## The NPU's tile

`NPU_TILE` is 512, at every tier. A 6-megapixel frame on this NPU,
each session compiled before:

| Tier | 512 | 768 | 1024 |
|---|---|---|---|
| Fast, a frame | 0.42 s | 0.40 s | 0.34 s |
| Fast, first compile | 4.7 s | 7.7 s | 11.5 s |
| Best, a frame | 1.27 s | 1.52 s | does not compile |
| Best, first compile | 6.5 s | 15.8 s | |

A tile for each tier was weighed and not taken. Only the fast tier
gains from a larger one: 15 to 20 percent at 1024, some 0.3 s on the
25 MP frame below, for a first compile of 11.5 s rather than 4.7.
The best tier is quickest at 512 and does not compile at 1024, and an
older NPU may refuse a larger tile at a tier that compiles here; a
tier that will not compile is kept off the NPU until a new driver,
plugin or build (When the NPU fails). 512 compiles at every tier, and
soonest.

## The first load of a tier

The NPU's driver keeps each graph it compiles, for each program by its
path (`%LOCALAPPDATA%\Intel\NPU`). The first load of a tier in a
program compiles it, 4.6 s for the fast tier, 6.0 s for the balanced
and 6.3 s for the best here; every later load of it by that program,
in any process, took 0.1 to 0.3 s. The editor and the command line
each compile a tier once. The race runs at that first load too, a
second or so more; its winner is kept, and later loads open it alone.
A load without the NPU on offer (`GREYCARD_NPU_OFF`, fp16 off) records
the GPU's side again without a time, so the next load with it races
once more.

The compile is not started ahead, as Core ML's is warmed after
**Download all**: it comes once a tier, and the develop it holds is not
much slower than the GPU's, or quicker. In the window that develop
took 8.0 s at the fast tier and 13.1 s at the best, where the GPU took
8.3 s and 27.9 s; 11.7 s at the balanced, where the GPU took 9.7 to
10.9 s in the command line (Measured). Compiling ahead would spend
those seconds while the user edits, and race the GPU their develops
use, to save them once.

## When the NPU fails

A tile whose answer is refused at fp16 is run again at fp32 on the
CPU: a few tiles a frame at most, not worth a GPU's session beside
the NPU's. Three in one run turn fp16 off for the process, as §508
lets the fp16 file go, and the denoiser lets the NPU go
(`Denoiser::leave_npu`): the tier's own file opens on the providers
after it, as a load without the NPU would have, its tile chosen again
for the one it opens on, and on WebGPU its runs held on the card as
that load's would be.

A run that fails on the NPU lets it go at once, the same way: that
tile and the rest are answered on the providers after it, and the
frame is not lost. No later load that run is offered the NPU
(`npu::let_go`). That is not written to the provider record, as a
load's failure is: a tile can fail for a passing cause (the NPU
waking, its driver restarting), and the record would keep the NPU off
until a new driver, plugin or build.

## Leaving

A process that runs its exit handlers with the provider registered
aborts as it ends: OpenVINO's provider is torn down after ONNX
Runtime's environment, by `ort`'s own exit hook. The editor and the
command line already end by `runtime::end` once ONNX Runtime is
loaded, which runs no exit handler, so neither ever reaches it. A test
drops its sessions and lets the provider go (`npu::unregister`).

## Measured

On the Core Ultra X7 358H (Intel NPU, driver 32.0.100.5600; Arc B390,
WebGPU on Vulkan, driver 101.9261), Windows 11, one 25 MP raw
(Panasonic GH6, 5776 by 4336), `greycard develop --ai-denoise <tier>
-v` with the disk cache emptied before each run, twice; the
denoiser's own times:

| Tier | NPU | WebGPU (`GREYCARD_NPU_OFF=1`) | CPU, in the issue |
|---|---|---|---|
| Fast | 1.9 s | 6.6 to 7.1 s | 12.5 s |
| Balanced | 3.7 s | 9.7 to 10.9 s | 23.1 s |
| Best | 5.9 s | 22.2 to 24.9 s | 42.4 s |

The race kept the NPU at every tier, a unit of work (the default
tile's area) taking 0.087 s there against 0.237 s on WebGPU at the
fast tier, 0.196 against 0.362 at the balanced, and 0.314 against
0.720 at the best. The NPU's times are 6 to 13 percent over the
prototype's in the issue, which called OpenVINO directly. The first
load of each tier in the command line, the compile and the race, took
6.8 to 7.1 s; a later one 0.8 to 1.1 s, a race again among it (the
runs without the NPU between, above).

In the editor's window, on the same raw with the provider in the
store, the first develop of each tier, its compile and race among it,
took 8.0 s at the fast tier, 11.7 s at the balanced and 13.1 s at the
best; a later load opened the NPU alone in 0.13 to 0.14 s, and the
denoiser took 4.2 s at the balanced and 5.9 s at the best. With
`GREYCARD_NPU_OFF=1` the GPU took 8.3 s at the fast tier and 27.9 s at
the best. With the provider not yet in the store, in a fresh profile
and a debug build: the first develop ran on WebGPU, under the first
launch's offer of every model, which names the provider; answered As
needed, the next develop that ran the denoiser opened the model
sheet's offer of the provider, and nothing was fetched before
Download, which brought it in about 20 s. The next load of the
balanced tier registered it, raced (0.17 s a unit on the NPU against
0.37 s on WebGPU) and kept the NPU. An earlier run, when the provider
still came in the background, raced the best tier at 0.24 s a unit on
the NPU against 0.83 s on WebGPU.

## Not done

- Linux. Intel publishes the provider for Linux too, but that wheel
  needs the NPU's user-space driver installed beside it, which greycard
  cannot install, and no Linux machine with an NPU was at hand: WSL
  does not see the NPU. `registry::openvino_npu` names no plugin there,
  so Linux runs as it did.
- An older NPU (Meteor Lake, Lunar Lake): none was at hand. The race
  decides there as here, a tier that will not compile is kept off it,
  and a tile that fails lets it go for the run.
- The other models. The remove's size and SAM's prompts change with
  each use, and the NPU compiles for fixed shapes, so a new one would
  wait for a compile; the rest have not been tried on it. Each would
  want its own checks against the CPU and its own race: a change of
  its own, a model at a time, where the NPU is quicker.
