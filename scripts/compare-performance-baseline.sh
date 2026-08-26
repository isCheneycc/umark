#!/usr/bin/env bash
set -euo pipefail

if [[ "$#" -ne 2 ]]; then
  printf 'usage: %s <baseline-result-dir> <candidate-result-dir>\n' "$0" >&2
  exit 2
fi

baseline_dir="$1"
candidate_dir="$2"
baseline_summary="$baseline_dir/summary.tsv"
candidate_summary="$candidate_dir/summary.tsv"
if [[ ! -f "$baseline_summary" || ! -f "$candidate_summary" ]]; then
  printf 'both result directories must contain summary.tsv\n' >&2
  exit 1
fi

/usr/bin/python3 - "$baseline_summary" "$candidate_summary" <<'PY'
import csv
import pathlib
import sys

def load(path):
    with pathlib.Path(path).open("r", encoding="utf-8", newline="") as handle:
        return {row["benchmark"]: row for row in csv.DictReader(handle, delimiter="\t")}

baseline = load(sys.argv[1])
candidate = load(sys.argv[2])
missing = sorted(set(baseline) - set(candidate))
added = sorted(set(candidate) - set(baseline))
if missing:
    raise SystemExit("candidate is missing benchmarks: " + ", ".join(missing))

print("benchmark\tbaseline_estimate_ns\tcandidate_estimate_ns\tchange_percent")
comparisons = []
for name in sorted(set(baseline) & set(candidate)):
    before = float(baseline[name]["estimate_ns"])
    after = float(candidate[name]["estimate_ns"])
    change = ((after - before) / before * 100.0) if before else 0.0
    comparisons.append((abs(change), name, before, after, change))
for _, name, before, after, change in sorted(comparisons, reverse=True):
    print(f"{name}\t{before:.3f}\t{after:.3f}\t{change:+.2f}%")
if added:
    print("added benchmarks: " + ", ".join(added), file=sys.stderr)
PY
