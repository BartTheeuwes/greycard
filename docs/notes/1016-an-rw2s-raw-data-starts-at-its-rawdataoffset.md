# §1016. An RW2's raw data starts at its RawDataOffset

Every raw of a Panasonic DC-S1R was refused as half-copied (issue 865).
The half-copy check finds where a TIFF-based raw's data ends from its
strips' offsets and byte counts, and refuses a file whose data ends
well past the file. A DC-S1R writes 0xFFFFFFFF as its StripOffsets, a
placeholder, beside a real StripByteCounts, so its data seemed to end
past 4 GB. Older bodies' counts are 0, which names no data, so they
never met the check.

**RawDataOffset first.** In an RW2 the walk takes the start of the raw
data from RawDataOffset (0x0118) when the file has it, as rawler does
when it decodes, and from StripOffsets when it has not. We could have
passed over an offset of 0xFFFFFFFF instead, which leaves the file's
tail to decide, but a DC-S1R's file cut short would then no longer be
refused up front.

**Only in an RW2.** The tag is MinSampleValue in any other TIFF, so it
is read only under an RW2's header (`IIU\0`), and only in the chain's
own directories.
