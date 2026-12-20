# §981. The Sony decode in the cache keys

Sony's M and S size raws now develop at the camera's white: their gains
are read from SR2 and taken as the analog balance. That moved every such
frame's picture, but no key moved with it, so a frame opened before kept
its old render, preview, mask bases, and fills.

**One version, for ARWs alone.** We key it as we key a DNG's decode.
`SONY_DECODE` (`sony-decode-1`) is taken into the key of whatever is kept
of a file `may_be_arw` says yes to: the pictures (`sony_decode_key`, in
`decode_key`), the mask bases' print, and the fills' slot, with an earlier
version's slots let go of as the DNG decode's are. Every other file's keys
are the bits they were, which a test holds. The raise is process 13,
named in `PROCESS_BY_SONY_DECODE`, so the engine's recipes stay put.

**Every ARW, not only the small ones.** A key is made from the file's
name, without a read. Whether an ARW is a reduced-size one is in its
samples per pixel, which only a decode says, so a full-size ARW's
pictures are made once more too, to the same bits. The SR2 and SRF
extensions are not raws we open, and only the ARW has an M or S size.

**The index.** `keys_made_under` takes the version in, as it takes the
DNG decode's: once, every row's develop key is settled again from its
sidecar, and only the ARWs' come out different.
