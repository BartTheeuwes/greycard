# §1105. The gamut op's edge by a secant on the CPU (2026-12-28)

The gamut op (§735) finds the edge of the output along a color's ray by
20 halvings. On the CPU a secant now finds the same edge in fewer
looks. The shader keeps its halvings.

**Why the edge.** In a profile of the export's finish, the op was the
largest stage, and the search for the edge was its largest cost: each
halving evaluates three cubics and looks at where they turn. The curves of the roll and the bound, `powf` among them, were 2
to 4% of the op.

**Why a secant is safe here.** The edge is where the depth meets the
spring. The depth is held rising, so the sum climbs by `SPRING` at
least: there is one root, and a value of the sum is at most
`1 / SPRING` times itself away from it. So:

- The search starts at the chord, the straight line's way out. On two
  frames, over 99% of the colors searched took two to four looks.
- It stops where the sum is under 3e-7, which is 3e-6 of the way out at
  most.
- Each look is held between the nearest looks on either side. A step
  that would leave that stretch halves it, and so does every step after
  the eighth, so there are 28 looks at most.

**What moves.** The edge is the halvings' within 1e-5, in every output
and under each set of thresholds (`the_secants_edge_is_the_halvings`).
Neither is nearer to the definition worked in f64
(`the_edge_is_its_definition`): 2.9e-5 at most for both. In 18
exports as 16-bit TIFF, six raws with three edits, up to 2.2% of the
pixels moved, each by one step of 65,535. So this is not the same bits.

**Why the shader stays.** Its 20 halvings are a loop of a fixed count,
with no stop that depends on the data. The CPU is still the reference,
and `the_gamut_op_on_the_gpu_is_the_cpus_on_any_color` holds the shader
to it as before.

**What was tried first.** Two searches with the same bits as the
halvings: skipping the halvings whose side was known was slower, and
three halvings evaluated at once took 8 to 13% off the op, since each
round waits for the one before.
