# Boots & Cats Machine: sources, decisions and measurements

"Boots and cats" is what a mouth says to imitate a drum machine. The plugin
synthesises both ends for three drums (BOOTS kick, AND hat, CATS snare) and a Morph
knob per drum moves between them. This note gives every number the DSP uses and where
it comes from, the decisions the brief left open, and every measurement next to its
threshold. Code: `plugins/boots-and-cats-machine`; tests: `tests/sound.rs` (native) and
`test.mjs` (the packed wasm); measured results land in `target/budgets/`.

**Markers.** Each number is cited by a source key. **E** marks an estimate (no source
gives it; the reason is stated). **T** marks a value tuned until a sourced quantity was
met; the tuned value is not itself from a source. Nothing here comes from a recording,
and no recording ships.

## Sources

| Key | Source | Read at |
| --- | --- | --- |
| P | Proctor, Bresch, Byrd, Nayak & Narayanan, "Paralinguistic mechanisms of production in human 'beatboxing': a real-time magnetic resonance imaging study", JASA 133(2), 2013. One professional beatboxer; audio recorded in the scanner at 20 kHz, so nothing above 10 kHz. | https://pmc.ncbi.nlm.nih.gov/articles/PMC3574116/ |
| Pa | Paroni et al., "Vocal drum sounds in human beatboxing: an acoustic and articulatory exploration using electromagnetic articulography", JASA 149(1), 2021. One amateur beatboxer. | https://hal.science/hal-03107358/document |
| D | Dehais Underdown, Buchman & Demolin, "Acoustico-physiological coordination in the human beatbox: a pilot study on the beatboxed classic kick drum", ICPhS 2019. One beatboxer, recorded through a face mask. | https://hal.science/hal-02284132/document |
| S | Stowell, *Making music through real-time voice timbre analysis*, PhD thesis, QMUL 2010, pp. 27–28, 85. (The 2008 Stowell & Plumbley report named in the brief was not found online; the thesis is its successor.) | https://theses.eurasip.org/wp-content/uploads/stowell-dan-making-music-through-real-time-voice-timbre-analysis-machine-learning-and-timbral-control.pdf |
| J | Jongman, Wayland & Wong, "Acoustic characteristics of English fricatives", JASA 108(3), 2000. | https://kuscholarworks.ku.edu/server/api/core/bitstreams/9d82b21d-4d9d-434e-a233-43d0f2472146/content |
| QS | Stevens & Nakata, MIT RLE Quarterly Progress Report 50, 1958, §X-D (fricative synthesis). | https://dspace.mit.edu/server/api/core/bitstreams/541221bb-7749-4e1c-b147-2cc3085734c6/content |
| M | Massey, MIT SM thesis supervised by K. N. Stevens, 1994 (stop and affricate bursts). | https://dspace.mit.edu/server/api/core/bitstreams/9d265ab7-3d06-45c3-aa1c-b80960613c02/content |
| K | Klatt, MIT RLE QPR 109, 1973 (the report version of "Voice onset time, frication, and aspiration in word-initial consonant clusters", JSHR 1975). | https://dspace.mit.edu/server/api/core/bitstreams/45a66661-c0c2-4ec2-b7fe-de11abc84ac2/content |
| W-BD | Werner, Abel & Smith, "A physically-informed, circuit-bendable, digital model of the Roland TR-808 bass drum circuit", DAFx-14. | https://dafx14.fau.de/papers/dafx14_kurt_james_werner_a_physically_informed,_ci.pdf |
| W-CY | Werner, Abel & Smith, "The TR-808 cymbal: a physically-informed, circuit-bendable, digital model", ICMC/SMC 2014. | https://speech.di.uoa.gr/ICMC-SMC-2014/images/VOL_2/1453.pdf |
| 808SN | Roland TR-808 Service Notes, 1981 ("Checking voices" table and circuit description). | https://archive.org/download/roland_Roland_TR-808_Service_Manual/Roland_TR-808_Service_Manual_djvu.txt |
| 909SN | Roland TR-909 Service Notes, 1984. | https://archive.org/download/roland_Roland_TR-909_Service_Manual/Roland_TR-909_Service_Manual.pdf |
| C | The NXS author's contract (`nxs-plugin` skill, `references/contract.md`), §3 and §4. | local |
| B | Brandt, "Hard sync without aliasing", ICMC 2001 (MinBLEP). | (method only, no numbers) |

Stevens' *Acoustic Phonetics* itself could not be read online; its numbers come in
through QS and M, both from his lab. Blumstein & Stevens 1979 and Fant were not read.

## Mouth: the beatboxed drums

All three are glottalic or pulmonic egressive sounds: the kick is a bilabial ejective
("all produced as bilabial ejectives", P, Table I; also D), the closed and open hats are
pulmonic "ts" affricates (P), and the snare is either a labial affricate ejective ("pf",
P) or a pulmonic "k" plus a palatal/postalveolar fricative ("meshed" [kçː], P). The
plugin uses "k" + "sh"; "pf" is not built.

| Drum | Quantity | Value in the DSP | Source |
| --- | --- | --- | --- |
| Kick | Burst length | 14 ms | D Table 2: burst 14 (15) ms |
| Kick | Release noise after the burst | 41 ms | D Table 2: release noise 41 (12) ms |
| Kick | Whole puff | 0.3 × Boom, kept in 65..300 ms (150 ms at the default Boom) | D Table 1: 65 (9) ms plain; P: 152–160 ms. The scaling by Boom is **E**: the Boom knob has to mean something at the mouth end. |
| Kick | Target: centre of gravity, 0–65 ms | 209 ± 35 Hz | D text: "The CoG is 209(35) Hz" |
| Kick | Target: centre of gravity of the burst | 243 ± 44 Hz | D Table 2 |
| Kick | Lip resonance (low-pass, bandwidth = its frequency) | 270 Hz at Pitch 45, moving with Pitch | **T** to the two CoG targets above |
| Kick | Body ("chest") resonance | 2 × Pitch (90 Hz at default), ringing for the puff's length | **E**. No source measures a body resonance; S attributes the beatbox kick's bass to holding the mic 1–2 cm from the mouth (proximity). Weight 0.6 against the lip noise **T** to the CoG targets. |
| Hat | "t" release transient | 3 ms | M: stop transients last "1-3 ms" |
| Hat | Hiss lower edge | 1600 Hz (two one-pole high-passes) | P: energy "from 1600 Hz up to the Nyquist frequency" (closed and open) |
| Hat | Closed hiss peaks | 3794, 4937 Hz | P (closed T) |
| Hat | Open hiss peaks | 4883, 8289 Hz | P (open T) |
| Hat | Peak bandwidth | 0.35 × the peak frequency | **E**, between QS's 400 Hz at 2.5 kHz and 1500 Hz at 8 kHz |
| Hat | Closed length | 94 ms at the default Decay (50 ms): 1.88 × Decay | P: closed T 94 ms |
| Hat | Open length | 410 ms at the default: × 410/94 | P: open T 410 ms |
| Hat | (speech reference, not used) /s/ peak | 6839 Hz | J. The beatboxed hats in P peak lower; the plugin follows P. |
| Snare | "k" burst length | 37 ms | K Table VII-3: /k/ burst 37 ms |
| Snare | "k" burst peak | 1650 Hz (bandwidth 0.8 × peak) | M: /k/ burst peak "between 1.5 kHz and 1.8 kHz" before /a/. Bandwidth **E**. |
| Snare | "sh" peak | 3820 Hz | J: /ʃ,ʒ/ spectral peak 3820 Hz |
| Snare | "sh" bandwidth, lower edge | 0.6 × peak, 1 kHz | **E** |
| Snare | Length | 174 ms at the default Decay (0.2 s): 0.87 × Decay | Pa Table I: power snare 174 (15) ms |
| Snare | Target: mostly above 1 kHz | ≥ 80 % of the power | S: the snare "fills out ... above ~1 kHz". The 80 % floor is **E**. |
| All | Envelope of a hiss | 10^(−3·(t/T)²): −2.6 dB at T/3, −15 dB at T/2, −60 dB at T | **E**: a held fricative, then an end (not a plucked decay) |

## Machine: the analog-style drums

| Drum | Quantity | Value in the DSP | Source |
| --- | --- | --- | --- |
| Kick | Shape | a sine whose pitch falls exponentially onto Pitch, then decays over Boom; a click on top | brief; 909SN block diagram (VCO + CV generator + VCA) |
| Kick | Pitch range, default | 30–90 Hz, 45 Hz | 808SN gives 56 Hz "typical and variable"; W-BD's model 49.5 Hz; the brief asks for a sweep down to about 30 Hz. The range spans these; 45 Hz is **E**. |
| Kick | Sweep length | 95 % done in 20 ms (time constant 6.7 ms) | 909SN: the pitch bend "continuously changes for about 20ms" (stated for the snare; the bass drum works "basically in the same manner") |
| Kick | Sweep start | 4 × Pitch (two octaves) | **E**. No source gives the 909's start frequency in Hz; W-BD reports the 808's attack jump as "more than an octave". |
| Kick | Boom range, default | 0.05–2 s, 0.5 s | 808SN BD decay 50 / 300 / 800 ms (short/mid/long); range extended for techno **E** |
| Kick | Click | a 1 ms raised half-sine + a 3 ms tick of band-passed noise | W-BD: "the resulting 1-ms long pulse"; the noise tick **E** (909SN mixes low-passed noise into the attack) |
| Hat | Six oscillators | 205.3, 304.4, 369.6, 522.7, 540, 800 Hz | W-CY: "205.3, 369.6, 304.4, 522.7, 359.4–1149.9, and 254.3–627.2 Hz ... factory tuning to ... 800 and 540 Hz" |
| Hat | Duty cycle | 47.98 % | W-CY |
| Hat | Band-pass | 7100 Hz, bandwidth 0.7 × centre | W-CY: band-pass "around 7100 Hz". Bandwidth **E** (W-CY gives no Q). |
| Hat | High-pass after it | two one-pole high-passes at 6 kHz | **E** (808SN names the filter transistors, not their corners) |
| Hat | Closed decay (default) | 50 ms | 808SN CH decay 50 ms |
| Hat | Open decay | 9 × closed (450 ms at the default) | 808SN OH 90 / 450 / 600 ms; 450/50 = 9 |
| Hat | Choke | a closed hit cuts an open one | 808SN: when CH is triggered "the decay time of the OH circuit terminates" |
| Hat | Tone | moves the filters 0.66× to 1.5× | **E** |
| Snare | Body | two sines, 238 and 476 Hz, the upper at half level | 808SN: SD L 4.2 ms (238 Hz), SD H 2.1 ms (476 Hz). The mix **E** (808SN: set by trimmer VR8). |
| Snare | Body decay | 0.3 × Decay (60 ms at the default 0.2 s) | 808SN SD decay 60 ms |
| Snare | Attack bend | starts 1.25 × sharp, 95 % settled in 20 ms | 909SN "about 20ms"; amount **E** |
| Snare | Wires | white noise, two one-pole high-passes at 1.5 kHz (× 1 + Snap), low-pass 9 kHz, decay = Decay | **E** (909SN: high-passed noise mixed with low-passed noise; no frequencies) |
| Snare | Tone | ± half an octave on the body (machine) and the "sh" (mouth) | **E** |

## Contract facts the sequencer relies on (C)

| Address / rule | Meaning |
| --- | --- |
| 66056, f64 | Song position in quarter notes at the block's first sample; only valid while 66104 ≠ 0 |
| 66072, f64 | Samples per quarter note; always valid |
| 66104, i32 | Playing flag |
| §4 Notes | Note events arrive before `process` and act at block start: no sample offsets |
| §4 `reset()` | Called when the transport stops and around offline renders, never on play |
| §4 Transport | No time signature: the pattern length is a param |

## Decisions

**The shared ADSR applies.** AGENTS.md: "every plugin that generates voices
(instruments, or anything that starts sounds on notes) must have an ADSR envelope, and
it must be the shared one". A drum hit starts a sound on a note, so the rule applies;
the brief asked to decide, and AGENTS.md wins where they disagree. It is satisfied as
**Shape**: one shared block (ids 20–27), one `nxs_dsp::Envelope` per drum slot, an
`EnvelopeView` (`env-20`, one slot per drum), and the kit's envelope in the Shape tab.
It multiplies each hit. Its gate opens on the hit and closes on key up (played notes)
or at the lane's next hit (sequenced ones), so its defaults (sustain 100 %, release
20 s) leave every drum as synthesised, apart from the attack floor below; a short decay and low sustain give
gated drums. The drums' own Boom and Decay remain the synthesis. Cost: the shared
attack's 1 ms floor softens the first millisecond of every hit; measured on the
machine kick at Punch 100 %, the click's peak is **1.9 dB** lower than without it.

**Show modulation on the knob.** The kick's pitch sweep moves the Pitch knob's actual
frequency, so the plugin exposes `modulation` = [6, Hz now] while a machine kick
sounds. The sweep lasts about 40 ms, so the arc is brief.

**Sample-exact steps (`src/clock.rs`).** A step at song time t fires on sample
`ceil((t − p0)·spq)` of the block whose range holds it: the first sample at or after
the step. Every block recomputes from the host's position; nothing counts along on its
own. While the position runs on without a jump (block start within one sample of the
previous block's end), the clock remembers the last step it fired and fires every
later one due, so a step on a block boundary fires once and none is skipped. On a jump
it forgets, so a loop refires its first step. The host only reports the position at
block start, so a jump is seen at the block boundary, never inside a block. Swing is
the share of an eighth the first sixteenth of a pair gets (50 % straight, 75 % max).
Played notes (MIDI 36, 38, 42, 46) act at block start, as the contract allows nothing
else.

**MIDI keys.** C1 / D1 / F#1 are read as General MIDI drum keys 36 / 38 / 42
(the "C1 = 36" octave naming); A#1 (46) adds the open hat. That naming is an
assumption: hosts that call 36 "C2" show the same keys an octave up.

**MinBLEP instead of PolyBLEP for the hat.** The brief names PolyBLEP; its own
threshold rules it out. Measured on the held hat at 48 kHz, PolyBLEP leaves −36 dB of
off-grid power relative to the hat (and about −55 dB even at a 96 kHz host rate). 2×
oversampling would bring a 20-sample decimator latency, which moves every hat off its
computed sample. A minimum-phase band-limited step (B) has no latency and measures
−90 dB; on a single square at 1234.5 Hz it is −88.2 dB against PolyBLEP's −36.8 dB.
It lives in `crates/dsp/src/minblep.rs`.

**The hat's circuit runs before it sounds.** Six ±1 squares can sum to exactly zero,
and filters started from rest then output exact zeros for a few samples, which put
hats up to 6 samples late. On the circuit the oscillators and filters run all the
time and only the VCA opens; each hit runs them for 64 samples first.

**Master saturation is a memoryless cubic soft clip** (`y = (u − a·u³/3)·g^−0.6`,
flat beyond the knee where the slope reaches 0), exactly a wire at 0 dB. Oversampling
would add latency; antiderivative anti-aliasing would average neighbouring samples and
dull the hats by 2 dB at 10 kHz even at 0 dB. The makeup g^−0.6 holds the loudness:
driving it squashes the peaks (measured −2.1 → −17.6 dBFS from 0 to 24 dB on Four to
the Floor) while the RMS stays within 1.8 dB. Below the knee a cubic makes only the
third harmonic; peaks driven past the knee are clipped, which makes more. Boots Drive
is a tanh with antiderivative anti-aliasing and half-gain makeup.

**Morph laws.** Equal power for the hat and snare (the two ends are unrelated noise).
Linear for the kick: both ends peak together at the onset and add in phase, so equal
power overshot by 3 dB mid-way (+2.3 dBFS measured; −0.7 dBFS now).

**Rooms.** Rumble and Room are four-line feedback delay networks with a Hadamard
matrix (`crates/dsp/src/fdn.rs`), not Schroeder combs. Rumble: RT60 2.5 s, loop
low-pass 400 Hz, output low-pass 180 Hz, returned at 0.45, ducked to −26 dB about 9 ms
after each kick (a 3 ms time constant) and back with a 180 ms one (all **E**, voiced
for techno; the return is set so full send on a 2 s kick stays under 0 dBFS). Room: RT60 0.7 s, damping
6 kHz, lines 17–29 ms (**E**).

**Patterns.** Eight factory presets (param sets the UI applies; the .fmx format has
none): Boots and Cats (the phrase: kick 1, 9; hats 3, 7, 11, 15; snare 5, 13; all
mouth; the defaults), Four to the Floor (kick every beat, snare 5, 13, open hats on the
off-beats), Berlin Rumble, Beatbox Break, Minimal Techno, Main Stage (big-room
EDM), Hypnotic (dark, industrial) and Slow Spiral (slow, heavy half-time). A preset sets
params, not tempo: Slow Spiral is written as a half-time that sits around 100 BPM.

**Levels.** Each end of each drum is scaled so both peak at the same level at velocity
127: kick −3 dBFS, snare −6, closed hat −12 (**E**, a typical kit balance). Plain steps
play at 0.7, accents at 1.0 (**E**).

## Measurements

Every analyser was first checked on a signal with a known answer: spectral centroid,
smoothed peak, share above a frequency and zero-crossing frequency on sines, two-tone
mixes, white noise and resonant noise (`crates/analysis/src/spectral.rs`); the crossing
analyser on a synthetic sweep with a known end (52.5 Hz read to ±0.02 Hz); the click
detector on a hard cut (+29.3 dB); RT60 on noise with a known 1.5 s decay (±0.05 s);
MinBLEP against PolyBLEP on one square; `off_grid` in its own tests.

| Claim | Threshold | Measured |
| --- | --- | --- |
| Kick pitch ends on the knob (machine, 150–600 ms) | within ±1 Hz | 30 / 45 / 60 / 90 Hz → +0.001 / 0.000 / +0.001 / 0.000 Hz |
| Machine hat aliasing, 44.1 and 48 kHz, Tone 0 / 0.5 / 1 | off-grid power < −60 dB re the hat | −88.8 to −90.9 dB (loudest single component −101.7 to −105.2 dB) |
| Kick retrigger at full swing | switch adds < 1 dB above 8 kHz | +0.00 dB (detector: a hard cut reads +29.3 dB) |
| Mouth kick retrigger | < 1 dB | +0.00 dB |
| Closed hat chokes open hat, machine / mouth | < 1 dB | −0.45 / −0.54 dB |
| Snare voice steal (4 hits in 3 ms) | < 1 dB | −1.49 dB |
| Step onsets on the wasm: random blocks, blocks of 4096, blocks of 1 (133 BPM, swing 60 %) | every onset on its computed sample | all equal |
| Step onsets at the Mouth end (the default sound), random blocks | same | all equal |
| Step onsets across a tempo change 120 → 97 BPM | same | all equal |
| Step onsets across loop jumps (loop 2.5–6.5 q, three passes) | same, loop start refires | all equal |
| Silence while stopped; stop silences tails | exact zero | 0 |
| Mouth kick CoG 0–65 ms | 174–244 Hz (D: 209 ± 35) | 224 Hz |
| Mouth kick burst CoG 0–14 ms | 199–287 Hz (D: 243 ± 44) | 207 Hz |
| Mouth hats: power above 1600 Hz | ≥ 90 % (P) | closed 99.6 %, open 99.8 % |
| Mouth closed hat peak | 3415–5431 Hz (P's peaks ± 10 %, the ± 10 % is **E**) | 3681 Hz |
| Mouth open hat peak | 4395–9118 Hz (P ± 10 %) | 4786 Hz |
| Mouth snare "sh" peak | 3438–4202 Hz (J 3820 ± 10 %) | 3720 Hz |
| Mouth snare power above 1 kHz | ≥ 80 % (S; floor **E**) | 99.8 % |
| Saturate 0 / 6 / 12 / 24 dB, Four to the Floor | RMS within ±3 dB of 0 dB | 0.0 / +1.8 / +1.8 / −1.0 dB (peaks −2.1 / −4.1 / −9.5 / −17.6 dBFS) |
| Rumble 100 %, Boom 2 s, four on the floor | peak < 0 dBFS | −0.1 dBFS |
| Levels at velocity 127, each end | ± 1.5 dB of −3 / −6 / −12 dBFS | kick −3.1 / −3.0, snare −6.0 / −6.1, hat −11.8 / −12.1 |
| CPU, worst case (all 48 steps accented at 174 BPM, both ends of every drum, 9 s open hat, Rumble, Room, Drive, Saturate) | < 5 % at block 4096, < 15 % at block 1 | 2.02 % / 10.37 % |
| CPU, default pattern | same | 0.77 % / 9.36 % |
| UI layout check (`scripts/ui-layout-check.js`) at min/mid/max, Sync off/on | `{ ok: true }` | `{ ok: true }` |
| `make check` | VALID, all tests green | VALID; all green |
| Test host terminal | no faults or rule violations | clean (16 pages after init, buffers env-20 (9), club (6), modulation (2)) |

CPU numbers are from this development machine (Node V8); CI allows 5× (AGENTS.md).

## What fell short or wasn't done

- **The outside judge (a vocal-percussion classifier trained on the AVP dataset) was
  not run.** The mouth sounds are checked only against the spectral ranges above.
- **No source gives a number for the beatbox kick's "chest" resonance.** The body
  resonance (2 × Pitch) is an estimate; only the combined centre of gravity is
  checked against data.
- **The mouth kick burst's centre of gravity (207 Hz) sits low in its range**
  (243 ± 44 Hz); one lip resonance had to serve both targets.
- **The hat targets come from one beatboxer recorded at 20 kHz** (P), so nothing above
  10 kHz was measured; the open hat's 8289 Hz peak is near that limit. All beatbox
  sources measured a single performer.
- **Many machine filter values are estimates:** the hat band-pass Q and high-pass, the
  snare wire filters, the body mix and the bend amount. The service notes give
  component values, not corners, and weren't solved for them.
- **The 909 kick's sweep start in Hz is in no source read;** two octaves above Pitch
  is an estimate.
- **The shared ADSR softens the click by 1.9 dB** (its 1 ms attack floor). Changing
  the shared envelope was out of scope.
- **Hat aliasing is measured with Saturate at 0 dB (a wire) only.** Above 0 the
  saturator's products (intermodulation, and folding of what passes the knee) were
  not separated from aliasing or measured.
- **The Shape tab's curve is small** (the row layout of the kit's envelope in a
  322 × 140 px pane).
- **The "pf" snare** named in the brief as an alternative is not built.
- **The icon was checked by eye at 260 and 44 px;** there is no automated
  readability test.
