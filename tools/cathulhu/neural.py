"""E5: one small neural decoder per note, at the parametric model's byte count.

An MLP maps time (16 Fourier features plus t) through two hidden layers to the
analyser's frame vector (f0 in cents, K harmonic levels and 20 noise bands, all dB).
Its hidden width is the largest whose weights, at 8 bits each, fit in the bytes the
parametric model took for the same note. Trained with Adam on the full-rate table,
then quantised; the quantised net's output is what gets rendered (neural.mjs score).

    python tools/cathulhu/neural.py
"""

import json
import os

import numpy as np

DIR = os.path.join(os.path.expanduser("~"), "data", "cathulhu", "results")


def features(t):
    k = 2.0 ** np.arange(8)
    angles = np.pi * t[:, None] * k[None, :]
    return np.concatenate([t[:, None], np.sin(angles), np.cos(angles)], axis=1)


def width_for(bytes_, inputs, outputs):
    best = 4
    for h in range(4, 512):
        params = inputs * h + h + h * h + h + h * outputs + outputs
        if params <= bytes_:
            best = h
    return best


def train(x, y, h, steps=4000, seed=0):
    rng = np.random.default_rng(seed)
    sizes = [x.shape[1], h, h, y.shape[1]]
    weights = [rng.normal(0, np.sqrt(2 / a), (a, b)) for a, b in zip(sizes[:-1], sizes[1:])]
    biases = [np.zeros(b) for b in sizes[1:]]
    mean, scale = y.mean(0), y.std(0) + 1e-3
    target = (y - mean) / scale
    params = weights + biases
    m = [np.zeros_like(p) for p in params]
    v = [np.zeros_like(p) for p in params]
    lr = 3e-3
    for step in range(1, steps + 1):
        # Forward.
        acts = [x]
        for i, (w, b) in enumerate(zip(weights, biases)):
            z = acts[-1] @ w + b
            acts.append(np.maximum(z, 0.01 * z) if i < len(weights) - 1 else z)
        error = acts[-1] - target
        # Backward (mean squared error).
        grad = 2 * error / len(x)
        gw = [None] * len(weights)
        gb = [None] * len(biases)
        for i in reversed(range(len(weights))):
            gw[i] = acts[i].T @ grad
            gb[i] = grad.sum(0)
            if i:
                grad = grad @ weights[i].T
                grad = grad * np.where(acts[i] > 0, 1, 0.01)
        grads = gw + gb
        for j, (p, g) in enumerate(zip(params, grads)):
            m[j] = 0.9 * m[j] + 0.1 * g
            v[j] = 0.999 * v[j] + 0.001 * g * g
            p -= lr * (m[j] / (1 - 0.9**step)) / (np.sqrt(v[j] / (1 - 0.999**step)) + 1e-8)
        if step == steps // 2:
            lr /= 3
    return weights, biases, mean, scale


def quantise(arrays):
    out = []
    for a in arrays:
        s = np.abs(a).max() / 127 if np.abs(a).max() > 0 else 1
        out.append(np.round(a / s) * s)
    return out


def run(weights, biases, x):
    act = x
    for i, (w, b) in enumerate(zip(weights, biases)):
        z = act @ w + b
        act = np.maximum(z, 0.01 * z) if i < len(weights) - 1 else z
    return act


def main():
    with open(os.path.join(DIR, "neural-input.json")) as f:
        notes = json.load(f)
    out = []
    for note in notes:
        y = np.array(note["table"], dtype=np.float64)
        t = np.array(note["times"]) / max(note["duration"], 1e-3)
        x = features(t)
        # The per-output mean and scale are stored too (4 bytes each), out of the budget.
        budget = note["bytes"] - 8 * y.shape[1]
        h = width_for(budget, x.shape[1], y.shape[1])
        weights, biases, mean, scale = train(x, y, h)
        weights, biases = quantise(weights), quantise(biases)
        table = run(weights, biases, x) * scale + mean
        params = sum(w.size for w in weights) + sum(b.size for b in biases)
        out.append({"name": note["name"], "params": int(params), "hidden": h, "table": np.round(table, 3).tolist()})
        print(note["name"], "bytes", note["bytes"], "hidden", h, "params", params)
    with open(os.path.join(DIR, "neural-output.json"), "w") as f:
        json.dump(out, f)


if __name__ == "__main__":
    main()
