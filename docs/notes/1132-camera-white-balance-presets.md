# §1132. The camera's own white balance presets (2026-12-29)

§636 gave Auto's menu six presets, one light each, the same on every
camera, and left the camera's own for later. A Canon raw carries them:
the gains the body would use for each of its presets, as its maker
calibrated that body. Where a file has them, the menu's six are now the
camera's.

## Decided

**The same six names.** The menu does not change. Daylight on a Canon
raw is the camera's Daylight, and on any other raw §636's 5500 K. A
second set of names beside the first would ask the user to choose
between two Daylights, and only one matches the camera's. Which was
used goes to the log.

**A preset at a time.** A file that carries five of the six gives
those, and the sixth is the fixed light.

**Nothing new is saved, and no saved edit moves.** A preset has never
been stored by name: a pick writes Temperature and Tint, and the edit
holds those two numbers. An edit made with §636's Daylight is 5500 K
and +0.003 and renders as it did. It changes only if the preset is
picked again. So there is no sidecar field and no feature level.

**Gains to sliders.** The camera's gains are read as a temperature and
tint through the profile the edit is converted through, as the Neutral
dropper reads its own, and the develop turns them back into the same
gains. The kelvin on the slider is ours, not the 5200 or 7000 the
camera prints: its scale and the profile's differ, as they already do
for As shot. Change the profile afterwards and the two numbers stand,
as any custom white's do.

**A pick waits for the decode.** Until a CR2 or CR3 is decoded we do
not know what it carries, and a pick that landed on one light or the
other by how fast it was made would be worse than a wait. It says
"wait for the develop", the words Neutral already uses. Other raws are
set at once.

**Pictures and masks** have no presets, as in §636.

## Reading them

The table is ColorData, tag 0x4001: in a CR3's CTMD record 8, in a
CR2's maker note. rawler takes the shot's own gains from it and drops
the rest, so we read the rest, behind the decoder. The better home is
rawler, beside its as-shot read; the reader here is small enough to
drop when that lands.

Canon moves the presets every few bodies. We keep no list of offsets.
Each white is four gains and its temperature, and the presets are the
one run of rows at 5200, 7000, 6000, and 3200 K, with Fluorescent
after them. No run, no presets: a layout we have not seen gives the
fixed six, not wrong gains.

Flash cannot be found so. Beside it sits the Kelvin row, at whatever
the owner last set, and the two change places between versions. It is
read on the versions whose order we know, and is the fixed light on the
rest. LibRaw 0.22's `raw-identify` prints the Kelvin row as Flash on an
R5 Mark II; darktable's measured presets agree with the row we take.

A reduced-size CR2 is left out: its samples are not the sensor's, and
we have no file to check it on. So is a multiple exposure in a CR2: the
camera has balanced it already, and its table does not say so.

## Checked

Every CR3 of our test set, 59 files, gives the table's six rows.

| Table version | Bodies read | Held against |
|---|---|---|
| 33 | EOS R5, R6 | two frames shot on Daylight: the as-shot gains are the Daylight row's |
| 48 | EOS R6 Mark II, R7 | eight frames shot on Flash: the as-shot gains are the Flash row's |
| 64 | EOS R5 Mark II | darktable's measured gains |

darktable's list has all five bodies, measured on other copies: its
six agree with ours within 4%. Two copies of the R5 in our own files
differ by up to 3%. As temperatures through our
profiles, Daylight comes out at 5055 to 5410 K, Shade 6605 to 7291 K,
Cloudy 5730 to 6223 K, Tungsten 3147 to 3209 K, Fluorescent 3766 to
3922 K and greener than §636's, and Flash 5788 to 6471 K, a warmer
picture than §636's 5500.

## Limits

- **Nikon is not read.** The Z6III's ColorBalance record, deciphered,
  holds the shot's gains and one constant pair that matches Direct
  Sunlight, and no others. A search of its other records, and of a
  D800's, for the gains darktable measured found only chance matches.
  Nikon likely computes its presets in the camera or its software. The
  Coolpix NRW may keep a table; we have no file to look at.
- The older Canon layouts are read by the same rule and are untested.
- A preset copied to another body by a paste or a sync is copied as its
  temperature and tint, not looked up again.
