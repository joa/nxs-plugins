// How the bench's test script drives Nyan Vocalist (param ids from plugin.json).
const PHONEME = { AA: 0, EH: 1, EE: 2, OH: 3, OO: 4 }
const ENV = 16 // attack, decay, sustain, release, sync, ...
export default {
  // Measurement settings, matched to the v32 profile: Level 0 dB, no vibrato, jitter,
  // shimmer or breath, 25 ms attack, 85 % sustain, 220 ms release. Drive stays at its
  // default so the soft clip is in the measured path, as v32's limiter is in its.
  dry: ({ phoneme, legato }) => ({
    0: Number(process.env.VOL ?? 0), 1: PHONEME[phoneme], 3: 0, 4: 0, 5: 0, 7: 0,
    10: legato ? 0 : 0, 14: 0,
    [ENV]: 0.025, [ENV + 2]: 0.85, [ENV + 3]: 0.22,
  }),
  defaults: () => ({}),
  setTenseness: (p, t) => p.set(2, 2.7 * (0.3 / 2.7) ** t), // Rd 2.7 (breathy) .. 0.3 (pressed)
  setPhoneme: (p, ph) => p.set(1, PHONEME[ph]),
  cpu: (voices) => ({ 10: voices > 1 ? 2 : 0 }),
  phraseValues: () => ({ 14: 2, 3: 0, 7: 0 }),
  phraseState: (i) => ({ phrase: i % 2 ? ["NN-AA", "AA", "EE", "OO"] : ["AA", "EE", "OO", "NN-AA", "MM-OO", "OH"] }),
  readStep: (p) => p.buffer("voice")[16],
  randomize(p, rnd) {
    const ranges = [[1, 0, 10], [2, 0.3, 2.7], [3, 0, 1], [4, 0, 3], [5, 0, 10], [6, 4, 7], [7, 0, 100], [8, 5, 1000], [9, 0.75, 1.35], [10, 0, 2], [11, 10, 1000], [12, 0, 120], [13, 0, 1], [14, 0, 2], [15, 0, 31]]
    for (const [id, lo, hi] of ranges) if (rnd() < 0.3) p.set(id, lo + rnd() * (hi - lo))
  },
}
