# §1103. jixel 0.6.1 writes a lossy JPEG XL faster (2026-12-28)

§1053 pins jixel to the patch, and a new version comes in only with the
round trips passing. 0.6.1 passes them with no change to our code.

**A lossy encode takes 28 to 36% less time** at the same settings. The
encoder alone, `Speed::Fast`, sRGB, on a Ryzen 9 5900X with 24 threads,
the median of five runs (three or four in two cells):

| Quality | 24 MP, 0.5.17 | 24 MP, 0.6.1 | 45 MP, 0.5.17 | 45 MP, 0.6.1 |
|---|---|---|---|---|
| 75 | 898 ms | 603 ms | 1,290 ms | 923 ms |
| 92 | 1,119 ms | 712 ms | 1,462 ms | 982 ms |
| 95 | 1,136 ms | 725 ms | 1,536 ms | 1,018 ms |

**The files are other bytes of the same quality.** Over five developed
frames at Quality 75 to 99 the size moves by -0.84 to -0.03% and
SSIMULACRA2 by -0.06 to +0.14. The curve in `distance` therefore stands.
At Quality 50 the size moves by -1.7 to +1.4% and the score by +0.1 to
+1.2.

**A lossless file** has the same size and the same samples, in about the
same time, on the one 24 MP and the one 45 MP frame tried.

The factors in `encoded_reckoning` still cover an sRGB file: a lossy
encode holds 4.3 times the pixels at most, of the 5 counted, and a
lossless one 11.4 of the 13. A lossy file in grey or in a space with a
profile holds more than the 5, as it did with 0.5.17: up to 14.6 times
the pixels in grey and 6.2 in Adobe RGB. That is a fix of its own.

**`Speed::Fastest` was measured and is not taken here.** It halves the time
again, to 349 and 501 ms at Quality 92, for files 3.5 to 4.2% larger
with SSIMULACRA2 lower by 0.11 at most. At 75 the files are 2.9 to 4.8%
larger and score 0.5 to 1.0 lower. No picture was compared by eye.
