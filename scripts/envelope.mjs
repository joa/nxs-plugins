// The shared ADSR param block (see crates/nxs/src/envelope.rs for the layout).
//
// A plugin that generates voices writes one entry in plugin.json:
//
//   "envelope": { "base": 2, "attack": 0.005, "decay": 0.25, "sustain": 0.8, "release": 0.15,
//                 "attackSync": "1/64", "decaySync": "1/8", "releaseSync": "1/8" }
//
// and the packer expands it into eight params with ids base..base+7. Every field except
// `base` is optional.

// Must match DIVISIONS in crates/nxs/src/envelope.rs (a Rust test checks this).
export const DIVISIONS = ["0", "1/64", "1/32", "1/16T", "1/16", "1/16D", "1/8T", "1/8", "1/8D", "1/4T", "1/4", "1/4D", "1/2", "1/2D", "1/1", "2/1", "4/1"]

const DEFAULTS = {
  attack: 0.005,
  decay: 0.25,
  sustain: 0.8,
  release: 0.15,
  sync: false,
  attackSync: "1/64",
  decaySync: "1/8",
  releaseSync: "1/8",
}

/** The eight params of an envelope block, in plain values. */
export function envelopeParams(envelope) {
  const settings = { ...DEFAULTS, ...envelope }
  const { base } = settings
  if (!Number.isInteger(base)) throw new Error("envelope.base must be an integer param id")

  // Times are exponential: as much knob travel for 1..10 ms as for 1..10 s.
  const time = (name, id, value, max) => ({
    id, name, min: 0.001, max, default: value, step: 0.001,
    curve: "exponential", unit: "seconds", label: "s",
  })
  const division = (name, id, label) => {
    const index = DIVISIONS.indexOf(label)
    if (index < 0) throw new Error(`envelope: unknown note length "${label}"`)
    return {
      id, name, min: 0, max: DIVISIONS.length - 1, default: index, step: 1,
      curve: "linear", stepped: true, choices: DIVISIONS, unit: "none", label: "",
    }
  }

  return [
    time("Attack", base, settings.attack, 10),
    time("Decay", base + 1, settings.decay, 10),
    { id: base + 2, name: "Sustain", min: 0, max: 1, default: settings.sustain, step: 0.01, curve: "linear", unit: "percent", label: "%" },
    time("Release", base + 3, settings.release, 20),
    {
      id: base + 4, name: "Sync", min: 0, max: 1, default: settings.sync ? 1 : 0, step: 1,
      curve: "linear", stepped: true, choices: ["Off", "On"], unit: "none", label: "",
    },
    division("Attack (sync)", base + 5, settings.attackSync),
    division("Decay (sync)", base + 6, settings.decaySync),
    division("Release (sync)", base + 7, settings.releaseSync),
  ]
}
