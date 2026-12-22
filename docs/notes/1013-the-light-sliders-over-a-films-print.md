# §1013. The Light sliders over a film's print

**What was wrong.** With Film on, the finish gets the print, a picture
already rendered, and the Light sliders' tone shape still runs over it,
guided by the scene's region brightness taken before the film. The
film's exposure has taken the baseline and Exposure, so
`Source::baseline` gives them back as nothing for the picture; but the
region reading and the frame's span lost them too. Shadows' ramp sits
at fixed stops, so it read every region as darker than it was shown:
it reached into the mid-tones and did not follow Exposure. On a dark
frame at Exposure +1, a region Shadows moves by 1 level of 255 with
Film off moved by 61. The Whites pivot was the scene's median in
unexposed stops, held against the print's own luminance, another
scale: Whites moved the darkest wall of that frame by 76 levels where
it should not move it.

**The print says where it was exposed, and where its greys fall.**
`Source::Film` carries a `FilmPrint`: the stops the film was exposed at
(baseline, lift, and Exposure), and where the print puts eleven neutral
greys, from five stops under grey up to grey, read from the film model
the print was made with (`film::read_print`), without halation or
grain. The region reading and the span take the film's stops
(`Source::region_stops`), so Shadows, Midtones, and Highlights read a
region where they read it with Film off. The Whites pivot is the
scene's, carried through the grey table to where the print shows that
tone (`Source::whites_pivot`), and held to 0.8 stops over grey, under
which Whites at its lowest still keeps the tones in order. Outside the
table the ends hold. A scene or a rendered picture adds nothing and
takes the old pivot, so nothing without Film changes; twelve values
are pinned to say so.

**What moves.** A film edit with Shadows or Whites set renders a
little differently, so `key::FILM` goes to `"film-4"`. On a portrait
with Shadows +65, Whites +35, and Exposure −0.95, the mid-tones rose 2
to 4 levels, skin 1 to 2 with its hue and chroma where they were, and
the blacks stayed. Midtones and Highlights act where they did, but for
a mask that changes contrast and a frame with Shadows set too, where
they now agree with Film off.

**Left.** Midtones does not reach a face well over a dark frame's
median, with Film or without (§661's bell); Blacks' ramp still reads
the print's own luminance; Whites' target over a print is a rendered
picture's; and the droppers read the print's pixel. On the backlog.

**Testing.** The engine's test prints a dark-room frame through a made
pack and holds Shadows and Whites to the regions they move with Film
off; the finish's does the same over a stand-in print, and under a
mask's contrast; the walk's tests hold the source to the table an
independent lookup gives, on the CPU and the device; the viewport's
parity cases run over a film with its own stops and greys. Whites over
a real film's print was not tried by a test: the made pack prints too
flat to show it.
