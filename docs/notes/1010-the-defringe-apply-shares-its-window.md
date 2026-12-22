# §1010. The defringe's apply shares its window

**The defringe's apply.** As §819 had it, each pixel the apply replaced
made its window's chroma itself: 441 taps at radius 5, each three
texture loads, a matrix and three cube roots, one after another while
the rest of its workgroup waited on it. Now a workgroup first asks
whether any of its pixels is replaced, and if one is, all 256
invocations make the chroma of the tile and the window's reach around
it once, 36 by 36 at the widest, into workgroup memory, which every
replaced pixel's window reads. A workgroup that replaces nothing does
no more than before. The sums run in the same order over the same
values, so the picture is the same to the bit. The window's widest
half-width, 11, is held on the host as the blur's widest is, and with
the sums' 4 KB the tile's two planes come to 14.1 KB of the 16 KB
every device gives. Nothing is added on the device outside the
workgroup. At 40 MP on an AMD Radeon RX 9070 XT (Vulkan), radius 5 and a threshold of 0
went from 236 to 204 ms a run with its upload and read back; the
defaults, which replace few pixels, are unchanged.
