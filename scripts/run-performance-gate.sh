#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd "$repo_root"
export PATH="$HOME/.cargo/bin:$PATH"

default_baseline_dir="$repo_root/benchmarks/baselines/step15d-paired-preview-batch"
baseline_dir="${UMARK_PERFORMANCE_BASELINE_DIR:-$default_baseline_dir}"
if [[ -z "$baseline_dir" || ! -f "$baseline_dir/summary.tsv" ]]; then
  printf 'Compatible paired performance baseline summary is required; set UMARK_PERFORMANCE_BASELINE_DIR.\n' >&2
  exit 1
fi

rust_release="$(rustup run 1.97.1 rustc --version | awk '{print $2}')"
host_triple="$(rustup run 1.97.1 rustc --version --verbose | awk '/^host:/ {print $2}')"
if [[ "$rust_release" != "1.97.1" || "$host_triple" != "aarch64-apple-darwin" ]]; then
  printf 'performance gate requires Rust 1.97.1 on aarch64-apple-darwin\n' >&2
  exit 1
fi

export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
export CARGO_NET_OFFLINE=true
export CARGO_TERM_COLOR=never

gate_root="$repo_root/target/performance-gate/$(date -u +%Y%m%dT%H%M%SZ)-$(git rev-parse --short=12 HEAD)"
mkdir -p "$gate_root"

specifications=(
  'umark-document:document_performance:document_insert_middle_10mb'
  'umark-markdown:markdown_performance:markdown_parse_10mb'
  'umark-markdown:markdown_performance:markdown_source_map_queries'
  'umark-source-editor:source_editor_performance:source_search_10mb'
  'umark-source-editor:source_editor_performance:source_highlight_10mb'
  'umark-rich-editor:rich_editor_performance:rich_projection_build_10mb'
  'umark-preview:preview_performance:preview_visible_blocks_batch_10mb'
  'umark-render-html:quicklook_performance:quicklook_payload_10mb'
)

benchmark_names=(
  'document/document_insert_middle_10mb'
  'markdown/markdown_parse_10mb'
  'markdown/markdown_source_map_queries'
  'source/source_search_10mb'
  'source/source_highlight_10mb'
  'rich/rich_projection_build_10mb'
  'preview/preview_visible_blocks_batch_10mb'
  'quicklook/quicklook_payload_10mb'
)

/usr/bin/python3 - "$baseline_dir/summary.tsv" "${benchmark_names[@]}" <<'PY'
import csv
import pathlib
import sys

path = pathlib.Path(sys.argv[1])
with path.open("r", encoding="utf-8", newline="") as handle:
    rows = {row["benchmark"]: row for row in csv.DictReader(handle, delimiter="\t")}
missing = [name for name in sys.argv[2:] if name not in rows]
if missing:
    raise SystemExit("baseline is missing key benchmark(s): " + ", ".join(missing))
for name in sys.argv[2:]:
    for field in ("estimate_ns", "estimate_lower_ns", "estimate_upper_ns"):
        try:
            value = float(rows[name][field])
        except (KeyError, TypeError, ValueError) as error:
            raise SystemExit(f"baseline {name} has invalid {field}: {error}") from error
        if value <= 0.0:
            raise SystemExit(f"baseline {name} has non-positive {field}")
PY

run_suite() {
  local target_dir="$1"
  local log="$2"
  mkdir -p "$target_dir"
  : > "$log"
  for specification in "${specifications[@]}"; do
    local crate="${specification%%:*}"
    local remainder="${specification#*:}"
    local bench="${remainder%%:*}"
    local filter="${remainder#*:}"
    printf 'Running %s / %s / %s\n' "$crate" "$bench" "$filter" | tee -a "$log"
    CARGO_TARGET_DIR="$target_dir" rustup run 1.97.1 cargo bench \
      -p "$crate" \
      --bench "$bench" \
      --locked \
      --offline \
      -- \
      "$filter" \
      --noplot \
      --warm-up-time 1 \
      --measurement-time 2 \
      --sample-size 20 2>&1 | tee -a "$log"
  done
}

summarize() {
  local criterion_root="$1"
  local output="$2"
  /usr/bin/python3 - "$criterion_root" "$output" <<'PY'
import csv
import json
import pathlib
import sys

root = pathlib.Path(sys.argv[1])
rows = []
for path in sorted(root.rglob("new/estimates.json")):
    name = "/".join(path.relative_to(root).parts[:-2])
    with path.open("r", encoding="utf-8") as handle:
        estimates = json.load(handle)
    mean = estimates["mean"]
    interval = mean["confidence_interval"]
    rows.append((name, mean["point_estimate"], interval["lower_bound"], interval["upper_bound"]))
if len(rows) != 8:
    raise SystemExit(f"expected 8 key estimates, found {len(rows)}")
with pathlib.Path(sys.argv[2]).open("x", encoding="utf-8", newline="") as handle:
    writer = csv.writer(handle, delimiter="\t")
    writer.writerow(["benchmark", "estimate_ns", "estimate_lower_ns", "estimate_upper_ns"])
    writer.writerows(rows)
PY
}

analyze() {
  local candidate_summary="$1"
  local markdown_output="$2"
  local regressions_output="$3"
  local run_label="$4"
  /usr/bin/python3 - "$baseline_dir/summary.tsv" "$candidate_summary" "$markdown_output" "$regressions_output" "$run_label" <<'PY'
import csv
import pathlib
import sys

def load(path):
    with pathlib.Path(path).open("r", encoding="utf-8", newline="") as handle:
        return {row["benchmark"]: row for row in csv.DictReader(handle, delimiter="\t")}

baseline = load(sys.argv[1])
candidate = load(sys.argv[2])
rows = []
regressions = []
for name in sorted(candidate):
    if name not in baseline:
        raise SystemExit(f"baseline is missing key benchmark {name}")
    before = float(baseline[name]["estimate_ns"])
    before_upper = float(baseline[name]["estimate_upper_ns"])
    after = float(candidate[name]["estimate_ns"])
    after_lower = float(candidate[name]["estimate_lower_ns"])
    change = (after - before) / before * 100.0
    confidence_regression = after_lower > before_upper
    practical_regression = change > 15.0 and confidence_regression
    if practical_regression:
        regressions.append(name)
    classification = "regression" if practical_regression else ("noise" if abs(change) <= 2.0 else "accepted")
    rows.append((name, before, after, change, confidence_regression, classification))

with pathlib.Path(sys.argv[3]).open("w", encoding="utf-8") as handle:
    handle.write("# Performance Gate Summary\n\n")
    handle.write(f"Run: `{sys.argv[5]}`. A change within ±2% is noise. A timing failure requires >15% regression and non-overlapping mean confidence intervals; an initial failure is rerun before the gate fails.\n\n")
    handle.write("| Benchmark | Paired baseline ns | Candidate ns | Change | Regression CI separated | Result |\n")
    handle.write("|---|---:|---:|---:|---:|---|\n")
    for name, before, after, change, separated, classification in rows:
        handle.write(f"| {name} | {before:.3f} | {after:.3f} | {change:+.2f}% | {'Yes' if separated else 'No'} | {classification} |\n")
    handle.write(f"\nFinal timing classification: **{'FAIL' if regressions else 'PASS'}**.\n")
pathlib.Path(sys.argv[4]).write_text("\n".join(regressions), encoding="utf-8")
PY
}

rustup run 1.97.1 cargo test \
  -p umark-source-editor \
  -p umark-rich-editor \
  -p umark-preview \
  --release \
  --locked \
  --offline

first_target="$gate_root/first-target"
first_summary="$gate_root/first-summary.tsv"
run_suite "$first_target" "$gate_root/first.log"
summarize "$first_target/criterion" "$first_summary"
analyze "$first_summary" "$gate_root/summary.md" "$gate_root/regressions.txt" "initial"

if [[ -s "$gate_root/regressions.txt" ]]; then
  printf 'Initial practical regression detected; repeating the key suite.\n' | tee -a "$gate_root/first.log"
  repeat_target="$gate_root/repeat-target"
  repeat_summary="$gate_root/repeat-summary.tsv"
  run_suite "$repeat_target" "$gate_root/repeat.log"
  summarize "$repeat_target/criterion" "$repeat_summary"
  analyze "$repeat_summary" "$gate_root/summary.md" "$gate_root/regressions.txt" "repeat-confirmation"
fi

if [[ -s "$gate_root/regressions.txt" ]]; then
  printf 'confirmed performance regressions:\n' >&2
  cat "$gate_root/regressions.txt" >&2
  printf 'summary: %s\n' "$gate_root/summary.md" >&2
  exit 1
fi

printf 'PerformanceGateF1 keyBenchmarks=8 structuralBudgets=passed summary=%s\n' "$gate_root/summary.md"
