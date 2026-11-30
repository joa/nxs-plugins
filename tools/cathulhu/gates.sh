#!/bin/sh
# Runs every held-out Phase B gate in turn; logs go next to the results in ~/data.
# Needs dist/cathulhu.fmx (make) and the NSynth test split in ~/data/cathulhu.
out="$HOME/data/cathulhu/results"
mkdir -p "$out"
for gate in notes velocity mallets "chords 40" hits loops; do
  name=${gate%% *}
  node tools/cathulhu/eval.mjs $gate > "$out/$name.log" 2>&1
done
node tools/cathulhu/tiers.mjs held 6 > "$out/tiers-held.log" 2>&1
echo done
