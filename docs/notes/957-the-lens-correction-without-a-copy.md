# §957. The lens correction without a copy

On the CPU, a lens correction that moves no pixel only changes the
vignetting. The lens stage still copied the working picture for it,
once or twice (#693). `owned` copied it when something else held it
too, as the learned denoiser's picture is held at full strength by the
kept pair. `correct` then copied its input again and changed the gain
of the copy in a second pass.

Now the stage takes the picture out of its `Arc` only when nothing else
holds it, and hands it to `correct_owned`, which changes the gain in
place. When something else holds it, `correct` reads it where it lies
and writes the corrected values into its new picture in one pass. A
correction that moves pixels reads it where it lies as before, but
without the copy `owned` made when the picture had a second holder.

On a 45 MP Canon EOS R5 frame with a Sigma 50mm f/1.4 DG HSM | A,
whose correction is vignetting only, the stage took 0.049 s instead of
0.275 s with the learned denoiser, and 0.029 s instead of 0.126 s
without it, at 24 threads. With two holders its peak memory was one
picture lower. The numbers come from a prototype with the same path,
at `95a50a8c`; #693 has the runs.

The output's bits do not change. The vignetting is the same product per
sample, whether written in place, into a new picture, or into a copy.
`the_vignetting_in_one_pass_or_in_place_is_a_copy_vignetted` holds both
paths to a copy vignetted in place, bit for bit, on six sizes and five
vignetting sets.
