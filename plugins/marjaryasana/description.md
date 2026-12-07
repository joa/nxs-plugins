# Marjaryasana

Keeps your tracks in time. Some effects make a track play a little late: Floof by
about 53 ms, Final Cat Pro by about 3 ms. That's fine on its own, but when you layer
an effected copy with a dry one (a parallel chain, a doubled vocal, a drum bus
beside its dry drums), the two no longer line up, and the sound smears or flams.
Audiotool can't fix this for you, because the effects have no way to tell it. Marjaryasana does: put it on the dry track, and
it waits exactly as long as the effect does, to the sample.

It changes nothing else. No colour, no level, no filtering. With the right setting,
the two copies line up perfectly.

## How to use it

- **Match** sets it up for you: pick **Floof**, **Final Cat Pro** or **Cat-a-pult**
  and Marjaryasana waits exactly as long as that effect, at whatever sample rate
  your project runs. The cards show how long each one is.
- For anything else, **type the delay** into the big field: `54 ms`, `2 s`,
  `2400 smp` (samples), or a plain number in the unit you've chosen. The arrow keys
  and the mouse wheel nudge it by one sample, or a tenth of a millisecond (hold
  Shift for ten times that).
- **Time / Samples** chooses how the delay is kept. A time stays the same time if
  the project's sample rate changes; a number of samples stays that number of
  samples. The display shows the other unit, so you always see both.
- **Bypass** takes the delay out, with a short fade so it never clicks.

Changing the delay while the song plays fades smoothly from the old timing to the
new one: no click, no stutter. The longest delay is 2 seconds.

## Try first

- Put Floof on a copy of your chords and Marjaryasana (Match: **Floof**) on the dry
  chords. Blend the two: the dry attack and the melting tail now start together.
- Running drums through Cat-a-pult on a parallel track? Match **Cat-a-pult** on the
  clean drums, and the kick stays one punchy kick instead of two.
- To check a setting by ear, flip the polarity of one copy of the same sound: when
  the timing is exact, the two cancel to silence.
