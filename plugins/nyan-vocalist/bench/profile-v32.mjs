// How the test script drives Nyan Vocalist v32 (param ids from its metadata).
const PHONEME = { AA: 0, EE: 1, OO: 2 }
export default {
  // Measurement settings: no vibrato, flutter, breath or reverb; neutral tract; legato mode.
  dry: ({ phoneme, legato }) => ({
    0: Number(process.env.VOL ?? 0), 10: 0, 1: PHONEME[phoneme], 2: 50, 4: 0, 5: 0, 6: 0, 17: 0, 11: legato ? 0 : 0,
    13: 25, 15: 85, 16: 220,
  }),
  defaults: () => ({}),
  phraseValues: () => ({ 10: 1, 5: 0, 6: 0, 17: 0, 4: 0 }),
  phraseState: (i) => ({ rawText: "NYA AA EE OO", stepIndex: i % 4, phraseStepCsv: i % 2 ? "6,0,1,2" : "0,1,2,6,5,4" }),
  readStep: (p) => p.buffer("phrase_telemetry")[0],
  setTenseness: (p, t) => p.set(7, 100 * t), // Tenseness 0..100 %
  setPhoneme: (p, ph) => p.set(1, PHONEME[ph]),
  cpu: (voices) => ({ 11: voices > 1 ? 1 : 0, 10: 0, ...(process.env.REVERB ? { 17: Number(process.env.REVERB) } : {}) }),
  randomize(p, rnd) {
    for (const [id, lo, hi] of [[1, 0, 15], [10, 0, 1], [2, 0, 100], [3, 2, 9], [4, 0, 100], [5, 0, 100], [6, 0, 100], [7, 0, 100], [8, 0, 100], [9, 5, 800], [11, 0, 2], [12, 10, 1000], [17, 0, 100]]) {
      if (rnd() < 0.3) p.set(id, lo + rnd() * (hi - lo))
    }
  },
}
