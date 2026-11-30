// The shared LFO param block (see crates/nxs/src/lfo.rs for the layout).
//
// Every LFO is one entry under "lfos" in plugin.json:
//
//   "lfos": [{ "base": 39, "title": "LFO", "prefix": "LFO ", "rate": 0.8, "min": 0.3, "max": 20,
//              "rateSync": "1/4", "shape": "triangle" }]
//
// and the packer expands it into ten params with ids base..base+9: Rate (Hz), Sync,
// Rate (sync) as a note length, Retrigger, Shape, then the "More" tab's Delay, Fade In,
// Phase, Smooth and Polarity. Every field except `base` is optional.

// Must match DIVISIONS in crates/nxs/src/lfo.rs (a Rust test checks this).
export const DIVISIONS = ["8/1", "4/1", "2/1", "1/1", "1/2D", "1/2", "1/4D", "1/4", "1/4T", "1/8D", "1/8", "1/8T", "1/16D", "1/16", "1/16T", "1/32"]

// Must match nxs_dsp::lfo::Shape::ALL.
export const SHAPES = ["Triangle", "Sine", "Square", "Saw Up", "Saw Down", "S&H"]

const DEFAULTS = {
  rate: 1, min: 0.1, max: 20, step: 0.01, sync: false, rateSync: "1/4", retrigger: false, prefix: "LFO ",
  shape: "triangle", delay: 0, fade: 0, phase: 0, smooth: 0, unipolar: false,
}
// plugin.json names a shape in any case, spaces and symbols ignored ("sawup", "S&H").
const plain = (name) => name.toLowerCase().replace(/[^a-z]/g, "")
const shapeIndex = (name) => SHAPES.findIndex((s) => plain(s) === plain(name))

/** The four params of an LFO block, in plain values. */
export function lfoParams(lfo) {
  const settings = { ...DEFAULTS, ...lfo }
  const { base, prefix } = settings
  if (!Number.isInteger(base)) throw new Error("lfos[].base must be an integer param id")
  const sync = DIVISIONS.indexOf(settings.rateSync)
  if (sync < 0) throw new Error(`lfo: unknown note length "${settings.rateSync}"`)
  const shape = shapeIndex(settings.shape)
  if (shape < 0) throw new Error(`lfo: unknown shape "${settings.shape}"`)
  const seconds = (id, name, value) => ({
    id, name, min: 0, max: 10, default: value, step: 0.001, curve: "squared", unit: "seconds", label: "s",
  })
  const onOff = (id, name, on) => ({
    id, name, min: 0, max: 1, default: on ? 1 : 0, step: 1,
    curve: "linear", stepped: true, choices: ["Off", "On"], unit: "none", label: "",
  })
  return [
    {
      id: base, name: "Rate", min: settings.min, max: settings.max, default: settings.rate, step: settings.step,
      curve: "exponential", unit: "none", label: "Hz",
    },
    onOff(base + 1, "Sync", settings.sync),
    {
      id: base + 2, name: "Rate (sync)", min: 0, max: DIVISIONS.length - 1, default: sync, step: 1,
      curve: "linear", stepped: true, choices: DIVISIONS, unit: "none", label: "",
    },
    onOff(base + 3, "Retrigger", settings.retrigger),
    {
      id: base + 4, name: "Shape", min: 0, max: SHAPES.length - 1, default: shape, step: 1,
      curve: "linear", stepped: true, choices: SHAPES, unit: "none", label: "",
    },
    seconds(base + 5, "Delay", settings.delay),
    seconds(base + 6, "Fade In", settings.fade),
    { id: base + 7, name: "Phase", min: 0, max: 360, default: settings.phase, step: 1, curve: "linear", unit: "none", label: "°" },
    { id: base + 8, name: "Smooth", min: 0, max: 1, default: settings.smooth, step: 0.01, curve: "linear", unit: "percent", label: "%" },
    {
      id: base + 9, name: "Polarity", min: 0, max: 1, default: settings.unipolar ? 1 : 0, step: 1,
      curve: "linear", stepped: true, choices: ["Bipolar", "Unipolar"], unit: "none", label: "",
    },
  ].map((p) => ({ ...p, name: prefix + p.name }))
}
