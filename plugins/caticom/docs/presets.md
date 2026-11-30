# Caticom: factory presets

Sixteen presets: eight classic chip instruments, then the same eight as modern versions
(wide, growling, sometimes crushed), in the same order. All of them were written for
Caticom, as tracker instruments are written; none is taken from a game.

Each preset is a set of param values (the defaults plus the ones listed) and four macros.
The DSP keeps the macros too, and uses them while the custom state holds none, so a
preset sounds right in an offline render and in a project whose UI was never opened.
Macro text: values separated by spaces, `|` the loop point, `/` after the value held
until note-off (DESIGN.md §5).

The classics are chip-exact in every voice: with Voices at Mono, one console plays them.

## 1. Cat Lead (Classic)

One 50 % pulse opening to 25 %, a volume macro that settles, a delayed vibrato. Chip-exact in every voice (Mono makes it one console).

| Macro | Sequence |
| --- | --- |
| Volume | `15 14 13 12 \| 11 / 9 7 5 3 1 0` |
| Arpeggio | (none) |
| Pitch | (none) |
| Duty | `2 2 2 1` |

Params: LFO 1 Pitch 20.

## 2. Tri Bass (Classic)

The triangle as the bass, a thin 12.5 % pulse on top for the attack. Chip-exact.

| Macro | Sequence |
| --- | --- |
| Volume | `15 13 11 10 \| 9 / 0` |
| Arpeggio | (none) |
| Pitch | (none) |
| Duty | `0` |

Params: P1 Level 4, P1 Duty 0, Triangle 1, Tri Octave 2, Release 0.05.

## 3. Chord Arp (Classic)

The one-channel chord: hold a chord and a single 25 % pulse cycles through its notes every tick. Chip-exact.

| Macro | Sequence |
| --- | --- |
| Volume | `15 14 13 12 \| 11 / 8 5 3 1 0` |
| Arpeggio | (none) |
| Pitch | (none) |
| Duty | `1` |

Params: Arp Mode 2, Arp Speed 1, P1 Duty 1.

## 4. Pulse Pluck (Classic)

A 12.5 % pulse struck and left to decay over a quarter of a second, opening to 25 %. Chip-exact.

| Macro | Sequence |
| --- | --- |
| Volume | `15 12 10 8 7 6 5 4 3 3 2 2 1 1 0` |
| Arpeggio | (none) |
| Pitch | (none) |
| Duty | `0 0 1` |

Params: Release 0.05.

## 5. Sweep Zap (Classic)

The hardware sweep: the period grows on every half frame until the chip mutes the pulse. Chip-exact.

| Macro | Sequence |
| --- | --- |
| Volume | `15 15 14 13 12 11 10 9 8 7 6 5 4 3 2 1 0` |
| Arpeggio | (none) |
| Pitch | (none) |
| Duty | `2` |

Params: Sweep 1, Sweep Period 1, Sweep Shift 2, Sweep Dir 0, Release 0.05.

## 6. Kick (Classic)

The triangle kick: an arpeggio drops the triangle over seven ticks under a burst of long noise. Play around C3. Chip-exact.

| Macro | Sequence |
| --- | --- |
| Volume | `15 15 13 10 6 0` |
| Arpeggio | `0 -5 -10 -14 -17 -19 -21` |
| Pitch | (none) |
| Duty | (none) |

Params: P1 Level 0, Triangle 1, Tri Octave 2, Noise Level 10, Noise Pitch 3, Vol Targets 12, Arp Targets 4, Release 0.02.

## 7. Snare (Classic)

Long noise decaying over ten ticks, the triangle dropping underneath. Chip-exact.

| Macro | Sequence |
| --- | --- |
| Volume | `15 14 12 10 8 6 5 4 3 2 1 0` |
| Arpeggio | `0 -4 -8 -12 -14` |
| Pitch | (none) |
| Duty | (none) |

Params: P1 Level 0, Triangle 1, Tri Octave 2, Noise Level 15, Noise Pitch 9, Vol Targets 12, Arp Targets 4, Release 0.02.

## 8. Hat (Classic)

Short (metallic) noise at the top of its range, four ticks. Chip-exact.

| Macro | Sequence |
| --- | --- |
| Volume | `12 8 4 2 0` |
| Arpeggio | (none) |
| Pitch | (none) |
| Duty | (none) |

Params: P1 Level 0, Noise Level 15, Noise Mode 1, Noise Pitch 14, Vol Targets 8, Release 0.02.

## 9. Dirty Wide Lead (Modern)

Cat Lead, modern: two detuned pulses split left and right, sliding in Mono, through the growl, a 7-bit crush and a resonant filter sweep.

| Macro | Sequence |
| --- | --- |
| Volume | `15 14 13 \| 12 / 8 4 2 0` |
| Arpeggio | `12 12 0` |
| Pitch | (none) |
| Duty | `1 1 0 0 1 \| 2 2 1 1` |

Params: Voices 1, Glide 2, Slide Speed 12, P1 Duty 1, P2 Level 15, P2 Duty 2, P2 Detune 3, Pulse Split 0.7, Width 1.4, Drive 0.45, Drive Bias 0.5, Crush 7, Filter 1, Cutoff 2500, Resonance 0.45, Env Range 3.5, LFO 1 Pitch 15, Duty Targets 1, Arp Targets 3, Release 0.2.

## 10. Growl Bass (Modern)

Tri Bass, modern: triangle and two pulses through the asymmetric growl and a resonant low-pass, sliding in Mono. The low end stays mono.

| Macro | Sequence |
| --- | --- |
| Volume | `15 14 13 \| 12 / 0` |
| Arpeggio | (none) |
| Pitch | (none) |
| Duty | `1` |

Params: Voices 1, Glide 2, Slide Speed 6, Triangle 1, Tri Octave 2, P1 Level 12, P1 Duty 1, P2 Level 10, P2 Duty 2, P2 Detune 2, Pulse Split 0.4, Drive 0.7, Drive Bias 0.7, Filter 1, Cutoff 700, Resonance 0.55, Env Range 3, Filter Decay 0.25, Filter Sustain 0.2, Mono Below 150, Release 0.08.

## 11. Wide Arp (Modern)

Chord Arp, modern: the chord cycles on two detuned pulses split wide, the pulse width breathing on LFO 1, a touch of growl.

| Macro | Sequence |
| --- | --- |
| Volume | `15 14 13 12 \| 11 / 8 5 3 1 0` |
| Arpeggio | (none) |
| Pitch | (none) |
| Duty | `1` |

Params: Arp Mode 2, Arp Speed 1, P1 Duty 1, P2 Level 13, P2 Duty 2, P2 Detune 5, Pulse Split 1, Width 1.4, Fine Pitch 1, PW Mode 1, Pulse Width 30, LFO 1 PW 0.6, LFO 1 Rate 0.7, LFO 1 Delay 0, LFO 1 Fade In 0, Drive 0.25.

## 12. Growl Pluck (Modern)

Pulse Pluck, modern: a detuned pair through the growl and a plucked filter envelope, voices spread across the field.

| Macro | Sequence |
| --- | --- |
| Volume | `15 12 10 8 7 6 5 4 3 3 2 2 1 1 0` |
| Arpeggio | (none) |
| Pitch | (none) |
| Duty | `0 0 1` |

Params: P2 Level 9, P2 Duty 1, P2 Detune -3, Pulse Split 0.6, Voice Spread 0.8, Width 1.3, Drive 0.6, Drive Bias 0.6, Filter 1, Cutoff 1500, Resonance 0.5, Env Range 4, Filter Decay 0.2, Filter Sustain 0, Release 0.1.

## 13. Laser Wide (Modern)

Sweep Zap, modern: both pulses sweep, detuned and split, through a 9-bit crush at half the rate.

| Macro | Sequence |
| --- | --- |
| Volume | `15 15 14 13 12 11 10 9 8 7 6 5 4 3 2 1 0` |
| Arpeggio | (none) |
| Pitch | (none) |
| Duty | `2` |

Params: Sweep 3, Sweep Period 1, Sweep Shift 2, Sweep Dir 0, P2 Level 15, P2 Detune 6, Pulse Split 1, Voice Spread 1, Width 1.5, Crush 9, Downsample 2, Release 0.05.

## 14. Growl Kick (Modern)

Kick, modern: the same triangle drop, driven hard into the asymmetric growl and a 10-bit crush.

| Macro | Sequence |
| --- | --- |
| Volume | `15 15 13 10 6 0` |
| Arpeggio | `0 -5 -10 -14 -17 -19 -21` |
| Pitch | (none) |
| Duty | (none) |

Params: P1 Level 0, Triangle 1, Tri Octave 2, Noise Level 10, Noise Pitch 3, Vol Targets 12, Arp Targets 4, Drive 0.85, Drive Bias 0.4, Crush 10, Release 0.02.

## 15. Crush Snare (Modern)

Snare, modern: crushed to 5 bits at a quarter of the rate, spread wide, with a little drive.

| Macro | Sequence |
| --- | --- |
| Volume | `15 14 12 10 8 6 5 4 3 2 1 0` |
| Arpeggio | `0 -4 -8 -12 -14` |
| Pitch | (none) |
| Duty | (none) |

Params: P1 Level 0, Triangle 1, Tri Octave 2, Noise Level 15, Noise Pitch 9, Vol Targets 12, Arp Targets 4, Crush 5, Downsample 4, Voice Spread 0.6, Width 1.3, Drive 0.3, Release 0.02.

## 16. Wide Hat (Modern)

Hat, modern: voices spread hard, high-passed and crushed to 8 bits.

| Macro | Sequence |
| --- | --- |
| Volume | `12 8 4 2 0` |
| Arpeggio | (none) |
| Pitch | (none) |
| Duty | (none) |

Params: P1 Level 0, Noise Level 15, Noise Mode 1, Noise Pitch 14, Vol Targets 8, Voice Spread 1, Width 1.6, Crush 8, Filter 3, Cutoff 2500, Resonance 0.2, Release 0.02.

