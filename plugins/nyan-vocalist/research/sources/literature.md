# Literature reference values for a singing-voice synthesizer

Collected 2026-11-29. Every value below was read from the source named next to it during this
session. No value was filled in from memory. The few inferences I made (for example the row labels
of OCR tables) are marked as such. Where a primary source could not be opened, the gap is marked
**MISSING** and left empty.

Source-quality labels:

- **[P]** Primary source: I read the paper itself, or the authors' own released data.
- **[S]** Secondary source: another publication, a course page or code that reproduces the value
  and cites the primary.
- **[D]** Derived: I computed it from [P] data. The computation is described next to it.

The downloaded sources (PDFs, data files, page renders) were kept locally while this was written and are not in the repository; every value cites where it can be found.

---

## 1. Peterson & Barney (1952)

Peterson, G. E. & Barney, H. L. (1952). Control methods used in a study of the vowels.
*J. Acoust. Soc. Am.* 24(2), 175–184. doi:10.1121/1.1906875

**I could not open the paper.** The PDF links I tried (scispace/typeset, PMC mirrors) returned
empty pages or bot checks. So Table II was not read directly. Two other routes were available:

### 1a. Table II values as reproduced in secondary sources [S]

Source: SFU Sonic Studio *Handbook for Acoustic Ecology*, "Formant",
<https://www.sfu.ca/sonic-studio-webdav/cmns/Handbook/Formant.html>. The table there is credited
"from Appleton and Perera, eds., *The Development and Practice of Electronic Music*,
Prentice-Hall, 1975, p. 42; after Peterson and Barney, JASA vol. 24, 1952, pp. 175–84". It covers
6 vowels and has no f0 row.

| Group | Formant | heed /i/ | head /ɛ/ | had /æ/ | hod /ɑ/ | hawed /ɔ/ | who'd /u/ |
|---|---|---|---|---|---|---|---|
| Men | F1 | 270 | 530 | 660 | 730 | 570 | 300 |
| Men | F2 | 2290 | 1840 | 1720 | 1090 | 840 | 870 |
| Men | F3 | 3010 | 2480 | 2410 | 2440 | 2410 | 2240 |
| Women | F1 | 310 | 610 | 860 | 850 | 590 | 370 |
| Women | F2 | 2790 | 2330 | 2050 | 1220 | 920 | 950 |
| Women | F3 | 3310 | 2990 | 2850 | 2810 | 2710 | 2670 |
| Children | F1 | 370 | 690 | 1010 | 1030 | 680 | 430 |
| Children | F2 | 3200 | 2610 | 2320 | 1370 | 1060 | 1170 |
| Children | F3 | 3730 | 3570 | 3320 | 3170 | 3180 | 3260 |

Men only, all 10 vowels [S]: Princeton COS 325 course page,
<https://www.cs.princeton.edu/courses/archive/spr99/cs325/formants.html>. It credits P&B 1952 as
reprinted in P. R. Cook (ed.), *Music, Cognition, and Computerized Sound* (MIT Press, 1999), ch. 11.

| Vowel | Word | F1 | F2 | F3 |
|---|---|---|---|---|
| /i/ | beet | 270 | 2290 | 3010 |
| /ɪ/ | bit | 390 | 1990 | 2550 |
| /ɛ/ | bet | 530 | 1840 | 2480 |
| /æ/ | bat | 660 | 1720 | 2410 |
| /ɑ/ | father | 730 | 1090 | 2440 |
| /ɔ/ | bought | 570 | 840 | 2410 |
| /ʊ/ | book | 440 | 1020 | 2240 |
| /u/ | boot | 300 | 870 | 2240 |
| /ʌ/ | but | 640 | 1190 | 2390 |
| /ɝ/ | bird | 490 | 1350 | 1690 |

(The Stanford CCRMA page <https://ccrma.stanford.edu/~kglee/m220c/formant.html> has a similar
table, but its female and child rows for /æ/ and /ɑ/ disagree with SFU, so I didn't use it.)

Per-vowel average f0, men and women, for 4 vowels [S]: MIT OCW 6.541J *Speech Communication*
handout dated 2/19/04, PDF page 8, Table 6.2,
<https://ocw.mit.edu/courses/6-541j-speech-communication-spring-2004/764792e5deae0aeabf7ca55d1257e919_6541j_02_19_04.pdf>.
The handout says its images are "courtesy of MIT Press". The table note says "Data for the vowels
/i æ ɑ u/ are taken from Peterson and Barney (1952)". I read it from the rendered page image.

| Vowel | Women F1 / F2 / F3 / f0 | Men F1 / F2 / F3 / f0 |
|---|---|---|
| /i/ | 310 / 2790 / 3310 / **235** | 270 / 2290 / 3010 / **136** |
| /æ/ | 860 / 2050 / 2850 / **220** | 660 / 1720 / 2410 / **127** |
| /ɑ/ | 850 / 1220 / 2810 / **212** | 730 / 1090 / 2440 / **124** |
| /u/ | 370 / 950 / 2670 / **232** | 300 / 870 / 2240 / **137** |

These formants agree exactly with the SFU table.

**MISSING:** the women and children values for /ɪ/, /ʊ/, /ʌ/ and /ɝ/, the children's f0, and the f0
for the other vowels, as printed in Table II. I found no reproduction I could read. Section 1b has
raw-data means for those cells.

### 1b. Means computed from the P&B raw data [D]

Data: `verified_pb.data`, the Peterson & Barney database (33 men, 28 women, 15 children, 10 vowels,
2 repetitions each, 1520 tokens). Columns are group, speaker, vowel, F0, F1, F2, F3. The file comes
from the CMU AI Repository, <https://www.cs.cmu.edu/Groups/AI/util/areas/speech/database/pb/pb.tgz>.
Its README says the file is the one documented in Watrous, *JASA* 89 (1991), first distributed by
UPenn and then by Bellcore.

I averaged all tokens, including the ones marked `*` (not identified unanimously by listeners).
These means come close to the Table II reproductions in 1a but are **not identical**. For men's
/i/, F3 is 2937 here against 3010 in 1a, and for men's /ɑ/, F1 is 718 against 730. If you need
Table II exactly, use 1a. These means are only for the cells 1a leaves empty.

| Vowel | Men F0 / F1 / F2 / F3 | Women F0 / F1 / F2 / F3 | Children F0 / F1 / F2 / F3 |
|---|---|---|---|
| /i/ IY | 136 / 267 / 2294 / 2937 | 231 / 310 / 2783 / 3312 | 270 / 360 / 3178 / 3763 |
| /ɪ/ IH | 136 / 392 / 1993 / 2569 | 232 / 441 / 2474 / 3063 | 270 / 534 / 2744 / 3604 |
| /ɛ/ EH | 128 / 526 / 1854 / 2481 | 220 / 608 / 2334 / 2999 | 259 / 700 / 2616 / 3564 |
| /æ/ AE | 125 / 664 / 1727 / 2420 | 208 / 863 / 2049 / 2832 | 248 / 1017 / 2334 / 3366 |
| /ʌ/ AH | 129 / 631 / 1192 / 2377 | 223 / 758 / 1409 / 2768 | 263 / 855 / 1592 / 3328 |
| /ɑ/ AA | 124 / 718 / 1091 / 2442 | 212 / 864 / 1229 / 2783 | 258 / 1030 / 1383 / 3188 |
| /ɔ/ AO | 127 / 568 / 836 / 2403 | 217 / 587 / 915 / 2736 | 259 / 694 / 1064 / 3263 |
| /ʊ/ UH | 136 / 437 / 1023 / 2245 | 234 / 469 / 1162 / 2685 | 273 / 560 / 1402 / 3332 |
| /u/ UW | 139 / 307 / 876 / 2239 | 235 / 378 / 961 / 2666 | 278 / 432 / 1193 / 3250 |
| /ɝ/ ER | 133 / 489 / 1360 / 1709 | 219 / 503 / 1641 / 1977 | 264 / 569 / 1806 / 2194 |

Average f0 per group over all vowels [D]: **men 131.3 Hz, women 223.0 Hz, children 264.2 Hz**
(n = 660, 560 and 300 tokens).

---

## 2. Hillenbrand, Getty, Clark & Wheeler (1995)

Hillenbrand, J., Getty, L. A., Clark, M. J. & Wheeler, K. (1995). Acoustic characteristics of
American English vowels. *J. Acoust. Soc. Am.* 97(5), 3099–3111. doi:10.1121/1.411872

I could not open the paper itself, so **Table V was not read**. I used the authors' released
dataset instead [P]. The file is `vowdata.ds` ("Descriptive statistics for acoustic measurements")
inside `h95-alldata.zip` in the repository
<https://github.com/santiagobarreda/hillenbrand_et_al_1995>, which redistributes Hillenbrand's
original files. Formants were measured at the **steady state**. The values below are its MEAN
column, rounded to 1 Hz, so a value may differ by ±1 Hz from the printed Table V. The file says N varies slightly because some tokens had merged or
unmeasurable formants.

The data are steady-state means. They should match Table V, but I could not check that against
the printed table.

**Men (45 talkers)**

| Vowel (word) | f0 | F1 | F2 | F3 | F4 | Duration (ms) |
|---|---|---|---|---|---|---|
| /i/ heed | 139 | 343 | 2323 | 3001 | 3658 | 244 |
| /ɪ/ hid | 136 | 429 | 2034 | 2687 | 3628 | 193 |
| /e/ hayed | 129 | 476 | 2090 | 2692 | 3649 | 267 |
| /ɛ/ head | 127 | 588 | 1803 | 2604 | 3699 | 196 |
| /æ/ had | 126 | 591 | 1930 | 2595 | 3642 | 272 |
| /ɑ/ hod | 127 | 756 | 1309 | 2535 | 3684 | 261 |
| /ɔ/ hawed | 125 | 656 | 1023 | 2521 | 3520 | 275 |
| /o/ hoed | 130 | 498 | 910 | 2459 | 3384 | 266 |
| /ʊ/ hood | 133 | 469 | 1123 | 2435 | 3401 | 193 |
| /u/ who'd | 144 | 380 | 992 | 2355 | 3378 | 237 |
| /ʌ/ hud | 129 | 621 | 1181 | 2548 | 3564 | 194 |
| /ɝ/ heard | 131 | 475 | 1379 | 1711 | 3335 | 263 |

**Women (48 talkers)**

| Vowel (word) | f0 | F1 | F2 | F3 | F4 | Duration (ms) |
|---|---|---|---|---|---|---|
| /i/ heed | 227 | 437 | 2761 | 3373 | 4353 | 307 |
| /ɪ/ hid | 225 | 484 | 2369 | 3057 | 4333 | 241 |
| /e/ hayed | 220 | 535 | 2526 | 3050 | 4308 | 321 |
| /ɛ/ head | 213 | 727 | 2063 | 2953 | 4312 | 252 |
| /æ/ had | 214 | 676 | 2335 | 2973 | 4315 | 334 |
| /ɑ/ hod | 212 | 921 | 1526 | 2832 | 4291 | 324 |
| /ɔ/ hawed | 214 | 804 | 1188 | 2824 | 3946 | 351 |
| /o/ hoed | 218 | 555 | 1036 | 2828 | 3928 | 327 |
| /ʊ/ hood | 230 | 519 | 1229 | 2829 | 4061 | 249 |
| /u/ who'd | 236 | 460 | 1106 | 2735 | 4116 | 304 |
| /ʌ/ hud | 219 | 760 | 1416 | 2901 | 4133 | 237 |
| /ɝ/ heard | 218 | 524 | 1588 | 1930 | 3914 | 322 |

The same file also has children (boys and girls pooled, 46 talkers). For example, /i/ is
f0 246, F1 452, F2 3082, F3 3702, F4 4572, and /ɑ/ is f0 231, F1 992, F2 1689, F3 2937, F4 4279.
The full file is at `research/dl/h95/vowdata.ds`.

For the diphthongized /e/ and /o/, `vowdata.dat` and `bigdata.dat` hold formants at 20/50/80% and
at every 10% of the vowel's duration, if you want onset-to-offset trajectories. I did not tabulate
those.

---

## 3. Klatt (1980)

Klatt, D. H. (1980). Software for a cascade/parallel formant synthesizer. *J. Acoust. Soc. Am.*
67(3), 971–995. doi:10.1121/1.383940. [P] Scanned copy:
<https://www.fon.hum.uva.nl/david/ba_shs/2009/klatt-1980.pdf>

I checked Tables II and III (pp. 986–987) against rendered page images. Every number and row
label below matches the printed tables. Table I (p. 976) I read from the OCR text only.

### 3a. Table II: vowels (p. 986)

Caption: "Parameter values for the synthesis of selected vowels. If two values are given, the
vowel is diphthongized or has a schwa-like offglide in the speech of the author." Where a vowel
has two rows, the first is the onset target and the second the offglide target. The printed labels
are [iʸ] [ɪᵊ] [eʸ] [ɛᵊ] [æᵊ] [ɑ] [ɔᵊ] [ʌ] [oʷ] [ʊᵊ] [uʷ] [ɝ] [aʸ] [aʷ] [oʸ].

| Vowel | F1 | F2 | F3 | B1 | B2 | B3 |
|---|---|---|---|---|---|---|
| [iʸ] onset | 310 | 2020 | 2960 | 45 | 200 | 400 |
| [iʸ] offglide | 290 | 2070 | 2960 | 60 | 200 | 400 |
| [ɪ] onset | 400 | 1800 | 2570 | 50 | 100 | 140 |
| [ɪ] offglide | 470 | 1600 | 2600 | 50 | 100 | 140 |
| [eʸ] onset | 480 | 1720 | 2520 | 70 | 100 | 200 |
| [eʸ] offglide | 330 | 2020 | 2600 | 55 | 100 | 200 |
| [ɛ] onset | 530 | 1680 | 2500 | 60 | 90 | 200 |
| [ɛ] offglide | 620 | 1530 | 2530 | 60 | 90 | 200 |
| [æ] onset | 620 | 1660 | 2430 | 70 | 150 | 320 |
| [æ] offglide | 650 | 1490 | 2470 | 70 | 100 | 320 |
| [ɑ] | 700 | 1220 | 2600 | 130 | 70 | 160 |
| [ɔ] onset | 600 | 990 | 2570 | 90 | 100 | 80 |
| [ɔ] offglide | 630 | 1040 | 2600 | 90 | 100 | 80 |
| [ʌ] | 620 | 1220 | 2550 | 80 | 50 | 140 |
| [oʷ] onset | 540 | 1100 | 2300 | 80 | 70 | 70 |
| [oʷ] offglide | 450 | 900 | 2300 | 80 | 70 | 70 |
| [ʊ] onset | 450 | 1100 | 2350 | 80 | 100 | 80 |
| [ʊ] offglide | 500 | 1180 | 2390 | 80 | 100 | 80 |
| [uʷ] onset | 350 | 1250 | 2200 | 65 | 110 | 140 |
| [uʷ] offglide | 320 | 900 | 2200 | 65 | 110 | 140 |
| [ɝ] onset | 470 | 1270 | 1540 | 100 | 60 | 110 |
| [ɝ] offglide | 420 | 1310 | 1540 | 100 | 60 | 110 |
| **[aʸ] /aɪ/ start** | 660 | 1200 | 2550 | 100 | 70 | 200 |
| **[aʸ] /aɪ/ end** | 400 | 1880 | 2500 | 70 | 100 | 200 |
| [aʷ] /aʊ/ start | 640 | 1230 | 2550 | 80 | 70 | 140 |
| [aʷ] /aʊ/ end | 420 | 940 | 2350 | 80 | 70 | 80 |
| **[oʸ] /ɔɪ/ start** | 550 | 960 | 2400 | 80 | 50 | 130 |
| **[oʸ] /ɔɪ/ end** | 360 | 1820 | 2450 | 60 | 50 | 160 |

So /aɪ/ and /ɔɪ/ targets *are* in Klatt (1980). I did not look at Klatt & Klatt (1990).

Notes from the text on p. 987:

- These are the author's own targets, from trial-and-error matching. Bandwidths are larger than
  closed-glottis values "to take into account ... glottal losses and irregularities in the voicing
  source".
- AV is about 60 dB for a stressed vowel. For an isolated vowel, F0 can be a linear fall, "e.g.,
  from 130 to 100 Hz".

### 3b. Table I: defaults for the fixed parameters (p. 976)

Table I gives min, max and a typical value for each parameter.

| Parameter | Typical value (Table I) | Range |
|---|---|---|
| F4 | 3300 Hz | 2500–4500 |
| B4 | 250 Hz | 100–500 |
| F5 | 3750 Hz | 3500–4900 |
| B5 | 200 Hz | 150–700 |
| F6 | 4900 Hz | 4000–4999 |
| B6 | 1000 Hz | 200–2000 |
| FNP (nasal pole) | 250 Hz | 200–500 |
| BNP | 100 Hz | 50–500 |
| FNZ (nasal zero) | 250 Hz | 200–700 |
| BNZ | 100 Hz | 50–500 |
| F1 / F2 / F3 | 450 / 1450 / 2450 Hz | – |
| B1 / B2 / B3 | 50 / 70 / 110 Hz | – |
| FGP / BGP (glottal resonator) | 0 / 100 Hz | – |
| FGZ / BGZ (glottal zero) | 1500 / 6000 Hz | – |
| BGS (glottal resonator 2 bandwidth) | 200 Hz | – |
| SR | 10 000 samples/s | – |
| NFC (number of cascade formants) | 5 | 4–6 |
| GO (overall gain) | 47 dB | – |

The text in Sec. II.E (p. 981) says FNP "can be set to a fixed value of about 270 Hz for all
time". FNZ is set to about 270 Hz during non-nasal sounds, which cancels the pole–zero pair, and
raised during nasals. For a nasalized vowel (p. 988, OCR text): "increasing F1 by about 100 Hz, and by setting the frequency of the
nasal zero to be the average of this new F1 value and 270 Hz".

### 3c. Table III: consonants before front vowels (p. 987)

**Nasals.** The printed column header is "Nasal FNP FNZ F1 F2 F3 B1 B2 B3":

| | FNP | FNZ | F1 | F2 | F3 | B1 | B2 | B3 |
|---|---|---|---|---|---|---|---|---|
| [m] | 270 | 450 | 480 | 1270 | 2130 | 40 | 200 | 200 |
| [n] | 270 | 450 | 480 | 1340 | 2470 | 40 | 300 | 300 |

Table III gives no BNP or BNZ for the nasals; the only values are the Table I defaults of
100/100 Hz.

**Fricatives.** Columns are F1, F2, F3, B1, B2, B3, then the parallel amplitudes A2, A3, A4, A5,
A6, AB in dB. The printed row labels are [f] [v] [θ] [ð] [s] [z] [š].

| | F1 | F2 | F3 | B1 | B2 | B3 | A2 | A3 | A4 | A5 | A6 | AB |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| [f] | 340 | 1100 | 2080 | 200 | 120 | 150 | 0 | 0 | 0 | 0 | 0 | 57 |
| **[v]** | 220 | 1100 | 2080 | 60 | 90 | 120 | 0 | 0 | 0 | 0 | 0 | 57 |
| [θ] | 320 | 1290 | 2540 | 200 | 90 | 200 | 0 | 0 | 0 | (blank) | 28 | 48 |
| [ð] | 270 | 1290 | 2540 | 60 | 80 | 170 | 0 | 0 | 0 | 0 | 28 | 48 |
| [s] | 320 | 1390 | 2530 | 200 | 80 | 200 | 0 | 0 | 0 | 0 | 52 | 0 |
| **[z]** | 240 | 1390 | 2530 | 70 | 60 | 180 | 0 | 0 | 0 | 0 | 52 | 0 |
| [ʃ] | 300 | 1840 | 2750 | 200 | 100 | 300 | 0 | 57 | 48 | 48 | 46 | 0 |

In the printed table the A5 cell for [θ] is blank. [ð] has 0 there.

Source amplitudes for fricatives (text, p. 987): voiceless **AF = 60, AV = 0, AVS = 0**. Voiced
(so /v/ and /z/) **AF = 50, AV = 47, AVS = 47**. A2 is 0 for all of these consonants before front
vowels; before non-front vowels it should be about 60 dB for velars. Values apply "only for
consonants before front vowels".

The sonorants are in the same table (F1 F2 F3 B1 B2 B3): [w] 290 610 2150 50 80 60;
[y] 260 2070 3020 40 250 500; [r] 310 1060 1380 70 100 120; [l] 310 1050 2880 50 100 280.
Affricates and plosive bursts are also in Table III; see the PDF.

---

## 4. Sundberg: singer's formant and formant tuning

### 4a. Singer's formant

Primary paper: Sundberg, J. (1974). Articulatory interpretation of the "singing formant".
*J. Acoust. Soc. Am.* 55(4), 838–844. doi:10.1121/1.1914609. I confirmed the citation through
PubMed (PMID 4833080). **I could not open the full text.** PubMed has no abstract for it, so I
could not read any numbers from the 1974 paper.

What I read instead [P, same author]: Sundberg, J. (1995). The singer's formant revisited.
*STL-QPSR* 36(2-3), 83–96. <https://www.speech.kth.se/qpsr/1995/1995_36_2-3_083-096.pdf>

- Abstract, p. 83: "a high spectrum envelope peak near 3 kHz typically occurring in voiced sounds
  produced by male singers and altos in western operatic singing."
- p. 83: Bartholomew (1934) "found a prominent spectrum envelope peak in the frequency range 2.4 to
  3.2 kHz in the spectra of singer's sung vowels."
- p. 83: the singer's formant "has been explained as a resonatory phenomenon arising from a
  clustering of F3, F4, and F5 (Sundberg, 1974)". F4 is tied to the larynx tube, which is about
  2 cm long and acts as a separate resonator if the area ratio to the pharynx is smaller than 1:6.
- p. 87: in MR-derived area functions of a baritone's sung [a:] and [i:], "the frequency separation
  of F5 and F3 is approximately 1000 Hz, i.e., F3, F4 and F5 appear as a cluster."
- p. 88, Fig. 5: a table of formants measured on an acoustic model (ACMOD) for one of these sung
  vowels: 519, 944, 2283, 2818, 3262 Hz (F1–F5). The figure covers both [a:] and [i:], and the OCR
  does not show which vowel the table belongs to. It is consistent with [a:], but treat that as
  unverified.
- p. 94: proposed criterion: a voice has a singer's formant if L3 is at least 6 dB above the level
  predicted from F1 and F2 (L_SF ≥ 6 dB).
- The level-prediction model on pp. 91–92 assumes speech-like F4 = 3.5 kHz and F5 = 4.5 kHz.

**MISSING:** a per-formant table (F3/F4/F5 in Hz) for male singers from Sundberg (1974) or from
*The Science of the Singing Voice* (1987). I could not access either.

### 4b. Formant (resonance) tuning in sopranos

Joliveau, E., Smith, J. & Wolfe, J. (2004). Vocal tract resonances in singing: The soprano voice.
*J. Acoust. Soc. Am.* 116(4), 2434–2439. doi:10.1121/1.1791717 [P]
<https://newt.phys.unsw.edu.au/jw/reprints/Joliveauetal.pdf>. Footnote a says this is the full
version of their *Nature* 427, 116 (2004) brief communication. I did not open the *Nature* paper.

- Abstract, p. 2434: "At low pitch, when ... R1 exceeded f0, ... R1 and R2 varied little with
  frequency and had values consistent with normal speech. At higher pitches, however, when f0
  exceeded the value of R1 observed at low pitch, R1 increased with f0 so that R1 was approximately
  equal to f0. R2 also increased ... R3 increased slightly but systematically".
- p. 2436: "The tuning line R1 = f0 lay within the standard deviations of the data in the
  approximate range 600 to 1000 Hz." The average R1 was "consistently slightly higher than f0".
  For rounded vowels (/ɔ/ hoard, /u/ who'd) "the data fall below the tuning line near 1 kHz".
- p. 2436, worked example (one singer, /u/ who'd): R1 was about 420 Hz around C4 (261 Hz). At C5
  (523 Hz), R1 was slightly above f0. At C6 (1046 Hz), R1 and f0 "coincide to within 20 Hz".
- p. 2436: no evidence of R1 being tuned to the 2nd harmonic between A3 (220 Hz) and A4 (440 Hz).
- Methods: nine sopranos (p. 2435), resolution about 11 Hz. Across-singer SD of reproducibility
  was 25 Hz for R1, 60 Hz for R2 and R3, and 90 Hz for R4.

**MISSING:** Sundberg (1975), "Formant technique in a professional female singer", *Acustica* 32.
I did not find an open copy and read no numbers from it.

---

## 5. LF model and the Rd parameter

### 5a. Fant (1995)

Fant, G. (1995). The LF-model revisited. Transformations and frequency domain analysis.
*STL-QPSR* 36(2-3), 119–156. [P]
<https://www.speech.kth.se/qpsr/1995/1995_36_2-3_119-156.pdf>. I read the formulas from rendered
page images.

Definitions (Fig. 1, p. 121):

- Ra = Ta / T0
- Rg = T0 / (2 Tp)
- Rk = (Te − Tp) / Tp
- OQ = Te / T0 = (1 + Rk) / (2 Rg)
- Fa = 1 / (2π Ta) = F0 / (2π Ra)
- The text gives the alternative OQ' = (1 + Rk)/(2 Rg) + Ra, which includes the return phase.

Rd parameter (p. 122):

- **Eq. 1:** Rd = (U0 / Ee)(F0 / 110). Equivalently Rd = (Td / T0)(1/110) with Td = U0/Ee in ms
  (Fig. 1). "Td is of the order of 0.5–1 ms for both male and female vowels."
- **Eq. 2:** Rap = (−1 + 4.8 Rd) / 100
- **Eq. 3:** Rkp = (22.4 + 11.8 Rd) / 100
- **Eq. 4:** Rd ≈ (1/0.11)(0.5 + 1.2 Rk)(Rk / (4 Rg) + Ra). "This approximation holds with an
  accuracy of 0.5 dB for Rd < 1.4 and with a maximum error of 1.7 dB at Rd = 2.7".
- **Rgp:** Fant gives no separate regression. He says (p. 122) "a better approach is to calculate
  Rgp from Rd given Rap and Rkp through Eqs. 2–4." Solving Eq. 4 for Rg [D, my algebra]:
  **Rgp = Rkp / (4 · (0.11 Rd / (0.5 + 1.2 Rkp) − Rap))**

The p subscript means "predicted". The ratios are fractions, so Rkp = 0.342 at Rd = 1. In Fig. 2,
Rk, Rg and OQ are plotted as percentages.

Ranges:

- p. 125: Fig. 5 spectra for "increasing Rd from 0.3 to 2.7 illustrate the variation from a
  medially compressed phonation with a small open quotient and a high Fa to a highly abducted
  phonation with a large open quotient and a low Fa."
- p. 144: "The main range for non-obstructed vowels is Rd = 0.5–1.5 for males and Rd = 1–2 for
  females." In the extreme range Rd > 2 are voiced [h] and vowels before aspirated stops.
- p. 152: "The main range is 0.4 < Rd < 2.7, whereas the domain Rd > 2.7 is essentially devoted to
  transitions into abducted termination of voicing." Fig. 2 (p. 122) labels 0–2.7 "Normal range"
  and above 2.7 "Abducted termination".
- p. 121, typical LF values: male vowels (Gobl 1988) Fa = 700 Hz, Rk = 0.30, Rg = 1.20. Female
  vowels (Karlsson 1988, 1990; Gobl & Karlsson 1991) Fa = 400 Hz, Rk = 0.30, Rg = 1. "A sonorous
  voice has a relatively high Fa of the order of 2000 Hz."

### 5b. Fant, Liljencrants & Lin (1985)

Fant, G., Liljencrants, J. & Lin, Q. (1985). A four-parameter model of glottal flow.
*STL-QPSR* 26(4), 1–13. [P]
<https://www.speech.kth.se/qpsr/1985/1985_26_4_001-013.pdf>. I read the formulas from rendered
page images.

- **Open phase**, Fig. 2 (p. 6), the differentiated glottal flow:
  E(t) = E0 · e^(αt) · sin(ωg t), for t < te
- **Return phase**, Eq. 11 (p. 5):
  E2(t) = −(Ee / (ε·ta)) · [e^(−ε(t−te)) − e^(−ε(tc−te))], for te < t < tc
- **Eq. 12** (p. 5): ε·ta = 1 − e^(−ε(tc−te)). "For a small ta, ε = 1/ta." The paper continues
  "In practice it is convenient to set tc = T0, i.e., the complete fundamental period."
- **Eq. 13** (p. 5): the residual flow at te is Ue = (Ee·ta/2)·Ka, with Ka = 2 when ta is small.
- p. 2: tp = 1/(2Fg), ωg = 2πFg (so ωg = π/tp), and **Eq. 5** Ee = −E0 e^(α te) sin(ωg te).
- Fig. 2 caption: "The four wave-shape parameters tp, te, ta, and Ee uniquely determine the pulse
  (tc = T0 = 1/F0)." The abstract says the parameters are tied by a net-flow-gain condition
  "usually set to zero".
- Fig. 2 prints the return-phase scale as −E0/(εta), while Eq. 11 has −Ee/(εta). Eq. 11 is the
  defining equation, and the figure label looks like a typo.
- **Name clash:** Eq. 6 (p. 2, read from a high-resolution crop) of the 1985 paper defines
  "R_d = 2α/ωg = −B/Fg", where B is the "negative bandwidth" of the exponent, and
  "Rk = (te−tp)/tp = tn/tp". The subscript looks like "d" in the scan. This 1985 "Rd" is an
  exponential growth-rate ratio and is **not** the 1995 shape parameter Rd = (U0/Ee)(F0/110). Use
  the 1995 definitions with the Rd regressions.

---

## 6. Jitter, shimmer and vibrato

### 6a. Jitter and shimmer pathology thresholds (MDVP, as quoted in the Praat manual) [S]

Boersma, P. & Weenink, D., Praat manual. Pages "Voice 2. Jitter"
(<https://www.fon.hum.uva.nl/praat/manual/Voice_2__Jitter.html>) and "Voice 3. Shimmer"
(<https://www.fon.hum.uva.nl/praat/manual/Voice_3__Shimmer.html>). Each page quotes the MDVP
(Kay) threshold for pathology:

| Measure | MDVP name | Threshold for pathology |
|---|---|---|
| Jitter (local) | Jitt | 1.040 % |
| Jitter (local, absolute) | Jita | 83.200 µs |
| Jitter (rap) | (not named on the page) | 0.680 % |
| Jitter (ppq5) | PPQ | 0.840 % |
| Shimmer (local) | Shim | 3.810 % |
| Shimmer (local, dB) | ShdB | 0.350 dB |
| Shimmer (apq11) | APQ | 3.070 % |

These are thresholds, not typical normal values. **MISSING:** a primary norms table of mean jitter
and shimmer for normal voices (the MDVP manual or a normative study). I did not open one. The
original MDVP documentation was not read.

### 6b. Vibrato rate and extent

**Primary sources not opened:** Prame, E. (1994). Measurements of the vibrato rate of ten singers.
*JASA* 96(4), 1979–1984. Prame, E. (1997). Vibrato extent and intonation in professional Western
lyric singing. *JASA* 102(1), 616–621. Neither is in PubMed, and I found no open copy. **No numbers
were read from either.**

Secondary sources that cite them [S]:

- Lester-Smith, R. A., Derrick, E. & Larson, C. R. (2024). Characterization of source-filter
  interactions in vocal vibrato using a neck-surface vibration sensor: a pilot study.
  *J. Voice* 38, 1–9. doi:10.1016/j.jvoice.2021.08.004 (PMC8995401). Introduction: "In
  classically-trained singers producing vibrato, the rate of fo modulation is 5-7 Hz, and the
  extent of fo modulation is 6-8%; while the rate of intensity modulation is about 5-10 Hz, and the
  extent of intensity modulation is 23-38%". It cites Prame 1994; Ramig & Shipp 1987; Seidner 1995;
  Shipp, Leanderson & Sundberg 1980; Sundberg 1995. Its Table 1 also gives measured extents for its
  own singers, for example 53.4 cents at 5.4 Hz and 66.0 cents at 4.6 Hz.
- Lester-Smith, R. A., Hilger, A., Dunne-Platero, K. E., Kim, J. H., Chan, C. L. & Larson, C. R.
  (2024). The effects of masked and delayed auditory feedback on fundamental frequency modulation
  in vocal vibrato. *J. Voice* 38, 1137–1148. doi:10.1016/j.jvoice.2022.01.029 (PMC9510150).
  Introduction: "The average extent of fo modulation in typical vibrato is 6–8%, or about 1
  semitone above and below the average fo ... the average rate of ... fo modulation in typical
  vibrato is 4–7 Hz". It says rates "slower than 5 Hz are perceived as 'unacceptably slow' and
  faster than 8 Hz are perceived as 'nervous'". It also cites singers with control rates of 5.3,
  5.7 and 5.8 Hz (Shipp, Sundberg & Doherty 1988).
- Bretos, J. & Sundberg, J. (2003). *J. Voice* 17(3), 343–352 (PubMed abstract, PMID 14513957).
  It confirms "Prame's observations that vibrato rate tends to increase exponentially toward the
  end of tones" and that extent often varies with sound level.

Unit check [D]: 6% above f0 is 1200·log2(1.06) ≈ 101 cents, so "6–8%" is about ±100–133 cents,
consistent with "about 1 semitone". Note that this is larger than the ±50–100 cents range in your
brief.

**MISSING:** a mean rate in Hz and a mean extent in cents from Prame (1994/1997) or from
Sundberg's (1995) "Acoustic and psychoacoustic aspects of vocal vibrato" chapter in Dejonckere,
Hirano & Sundberg (eds.), *Vibrato*. I opened none of these.

---

## 7. Formant bandwidth as a function of frequency

### 7a. Hawks & Miller (1995)

Hawks, J. W. & Miller, J. D. (1995). A formant bandwidth estimation procedure for vowel synthesis.
*J. Acoust. Soc. Am.* 97(2), 1343–1344. doi:10.1121/1.412986 (PMID 7876453).

- **[P] abstract (PubMed):** "regression equations are presented for the estimation of formant
  bandwidths based on measurements from natural speech which is based only on formant center
  frequency and independent of other formant values."
- **I could not open the paper.** The formula below is **[S]**. It comes from OpenSauce
  (`bandwidth_hawks_miller` in `opensauce/harmonics.py`,
  <https://github.com/voicesauce/opensauce-python/blob/master/opensauce/harmonics.py>), the Python
  port of VoiceSauce, which cites Hawks & Miller (1995):

```
S  = 1 + 0.25 * (F0 - 132) / 88          # f0 scaling, widens bandwidths for higher-pitched (female) voices
B  = S * sum_{k=0..5} C[k] * F^k         # F = formant frequency in Hz
C1 (F <  500 Hz) = [165.327516, -6.73636734e-1, 1.80874446e-3, -4.52201682e-6, 7.49514000e-9, -4.70219241e-12]
C2 (F >= 500 Hz) = [15.8146139,  8.10159009e-2, -9.79728215e-5, 5.28725064e-8, -1.07099364e-11, 7.91528509e-16]
```

  Weak corroboration only: a web-search summary of Khodai-Joopari & Clermont (2002) mentions "two
  different sets of coefficients ... below and above 500 Hz" and a scalar S. I could not open that
  paper (Cloudflare block). Hanna, Smith & Wolfe (2016), JASA 139(5), pp. 2934–2935 (figure caption and discussion,
  <https://newt.phys.unsw.edu.au/jw/reprints/HannaBandwidth.pdf>) confirm that Hawks & Miller use
  "different sets of parameters for low and high frequency" and that the equation depends on fo.
  Neither source gives the coefficients.

- Sample values from this formula at S = 1, i.e. f0 = 132 Hz [D]:

| F (Hz) | 250 | 300 | 400 | 500 | 700 | 1000 | 1500 | 2000 | 2500 | 3000 | 3500 | 4000 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| B (Hz) | 64.0 | 53.2 | 39.6 | 37.8 | 40.2 | 41.8 | 47.1 | 62.9 | 91.1 | 129.5 | 174.7 | 224.9 |

### 7b. Fant (1972)

Fant, G. (1972). Vocal tract wall effects, losses, and resonance bandwidths. *STL-QPSR* 13(2-3),
28–52. [P] <https://www.speech.kth.se/qpsr/1972/1972_13_2-3_028-052.pdf>. The `prod/publications`
mirror URL returns a server error; this one works. I read it from the rendered page images,
Sec. 6 "Prediction of bandwidths from resonance frequencies", pp. 46–47.

- **Eq. 56:** B1 = 15(500/F1)² + 20(F1/500)^(1/2) + 5(F1/500)² (Hz). "The three terms can be
  identified with the effects of cavity wall losses, classical surface losses, and radiation
  losses respectively."
- **Eq. 57:** B2 = 22 + 16(F1/500)² + 12000/(F3 − F2)
- **Eq. 58, as printed:** B3 = 25(F1/500)² + 4(F2/500)² + 10 F3(F4a − F3)
  - Taken literally, the last term gives values in the millions of Hz. It is almost certainly
    10·F3/(F4a − F3); for example, F3 = 2500 and F4a = 3400 give about 28 Hz. This reading is
    **my inference**: the scan shows no division sign.
- **F4a:** the speaker's average F4. It is 3400 Hz for the male group and 3700 Hz for the female
  group.
- **Female groups:** "the first term of B1 has been increased by 30 %".
- **Accuracy:** the mean prediction error is "close to 1 dB except for B3 of the male group where
  the mean error in estimates is 2 dB".
- **Example from the text:** for [i], B2 "can be as small as 30 Hz".

---

## Summary of gaps

| Item | Status |
|---|---|
| P&B Table II, as printed | Partial [S]: 6 vowels for all groups, 10 vowels for men, f0 for /i æ ɑ u/ (men and women). Women and children /ɪ ʊ ʌ ɝ/, the children's f0 and the f0 for the other 6 vowels come only from raw-data means [D]. |
| Hillenbrand Table V | Not read. Used the authors' released means instead (steady state, F1–F4, f0, duration) [P data]. |
| Klatt 1980 vowels, consonants, defaults, diphthongs | Read [P]. Tables II and III checked against page images; Table I from OCR text. |
| Klatt & Klatt 1990 | Not consulted. Diphthongs were already in Klatt 1980. |
| Sundberg 1974, 1975, 1987 | Not opened. Used Sundberg 1995 STL-QPSR [P] and Joliveau et al. 2004 JASA [P]. |
| Fant 1995 Rd and LF 1985 | Read [P]. |
| Jitter and shimmer | MDVP pathology thresholds via the Praat manual [S]. No normal-population means. |
| Vibrato | Only secondary ranges [S]. No primary Prame numbers. |
| Hawks & Miller | Formula from VoiceSauce/OpenSauce code [S], not checked against the paper. |
| Fant 1972 bandwidths | Read [P], Eqs. 56–58. The Eq. 58 last term is ambiguous as printed. |
