#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd "$repo_root"

label="${1:-benchmark}"
if [[ ! "$label" =~ ^[A-Za-z0-9._-]+$ ]]; then
  printf 'invalid performance run label: %s\n' "$label" >&2
  exit 2
fi

rustc_release="$(rustup run 1.97.1 rustc --version | awk '{print $2}')"
if [[ "$rustc_release" != "1.97.1" ]]; then
  printf 'Rust 1.97.1 is required, found %s\n' "$rustc_release" >&2
  exit 1
fi

host_triple="$(rustup run 1.97.1 rustc --version --verbose | awk '/^host:/ {print $2}')"
if [[ "$host_triple" != "aarch64-apple-darwin" ]]; then
  printf 'aarch64-apple-darwin is required, found %s\n' "$host_triple" >&2
  exit 1
fi

export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
export CARGO_NET_OFFLINE=true
export CARGO_TERM_COLOR=never

commit_sha="$(git rev-parse HEAD)"
short_sha="$(git rev-parse --short=12 HEAD)"
timestamp="$(date -u +%Y%m%dT%H%M%SZ)"
run_id="${timestamp}-${short_sha}-${label}"
performance_root="$repo_root/target/performance"
results_root="$repo_root/target/performance-results"
target_dir="$performance_root/$run_id"
result_dir="$results_root/$run_id"
mkdir -p "$performance_root" "$results_root"
mkdir "$target_dir" "$result_dir"
export CARGO_TARGET_DIR="$target_dir"

macos_version="$(sw_vers -productVersion)"
mac_model="$(sysctl -n hw.model)"
cpu="$(sysctl -n machdep.cpu.brand_string 2>/dev/null || sysctl -n hw.machine)"
physical_memory="$(sysctl -n hw.memsize)"
cargo_version="$(rustup run 1.97.1 cargo --version)"
rustc_verbose="$(rustup run 1.97.1 rustc --version --verbose)"
working_tree="clean"
if [[ -n "$(git status --short)" ]]; then
  working_tree="dirty-step-candidate"
fi
diff_sha="$(git diff --binary | shasum -a 256 | awk '{print $1}')"

{
  printf 'run_id=%s\n' "$run_id"
  printf 'label=%s\n' "$label"
  printf 'commit_sha=%s\n' "$commit_sha"
  printf 'working_tree=%s\n' "$working_tree"
  printf 'working_tree_diff_sha256=%s\n' "$diff_sha"
  printf 'fixture_seed=0x554d41524b140001\n'
  printf 'profile=bench (optimized, release assertions disabled)\n'
  printf 'target=%s\n' "$host_triple"
  printf 'deployment_target=%s\n' "$MACOSX_DEPLOYMENT_TARGET"
  printf 'macos_version=%s\n' "$macos_version"
  printf 'mac_model=%s\n' "$mac_model"
  printf 'cpu=%s\n' "$cpu"
  printf 'physical_memory_bytes=%s\n' "$physical_memory"
  printf 'cargo=%s\n' "$cargo_version"
  printf 'sdkroot=%s\n' "$SDKROOT"
  printf '%s\n' "$rustc_verbose"
} > "$result_dir/metadata.txt"

system_profiler SPHardwareDataType -json > "$result_dir/hardware.json"
if pmset -g custom > "$result_dir/power-mode.txt" 2>/dev/null; then
  :
else
  printf 'power mode unavailable\n' > "$result_dir/power-mode.txt"
fi

benchmarks=(
  "umark-document:document_performance"
  "umark-markdown:markdown_performance"
  "umark-source-editor:source_editor_performance"
  "umark-rich-editor:rich_editor_performance"
  "umark-preview:preview_performance"
  "umark-workspace:workspace_performance"
  "umark-render-html:quicklook_performance"
)

printf 'Performance run %s\n' "$run_id" | tee "$result_dir/run.log"
for specification in "${benchmarks[@]}"; do
  crate="${specification%%:*}"
  bench="${specification#*:}"
  printf 'Running %s / %s\n' "$crate" "$bench" | tee -a "$result_dir/run.log"
  rustup run 1.97.1 cargo bench \
    -p "$crate" \
    --bench "$bench" \
    --locked \
    --offline \
    -- \
    --noplot 2>&1 | tee -a "$result_dir/run.log"
done

criterion_root="$target_dir/criterion"
if [[ ! -d "$criterion_root" ]]; then
  printf 'Criterion produced no result directory\n' >&2
  exit 1
fi
ditto "$criterion_root" "$result_dir/criterion"

/usr/bin/python3 - "$result_dir/criterion" "$result_dir/summary.tsv" <<'PY'
import csv
import json
import pathlib
import sys

root = pathlib.Path(sys.argv[1])
output = pathlib.Path(sys.argv[2])
rows = []
for estimates_path in sorted(root.rglob("new/estimates.json")):
    relative = estimates_path.relative_to(root)
    benchmark = "/".join(relative.parts[:-2])
    with estimates_path.open("r", encoding="utf-8") as handle:
        estimates = json.load(handle)
    benchmark_path = estimates_path.parent / "benchmark.json"
    benchmark_data = {}
    if benchmark_path.is_file():
        with benchmark_path.open("r", encoding="utf-8") as handle:
            benchmark_data = json.load(handle)
    mean = estimates["mean"]
    median = estimates["median"]
    mean_ci = mean["confidence_interval"]
    median_ci = median["confidence_interval"]
    throughput = benchmark_data.get("throughput")
    throughput_bytes = ""
    bytes_per_second = ""
    throughput_elements = ""
    elements_per_second = ""
    if isinstance(throughput, dict) and "Bytes" in throughput:
        throughput_bytes = int(throughput["Bytes"])
        bytes_per_second = throughput_bytes * 1_000_000_000 / mean["point_estimate"]
    elif isinstance(throughput, dict) and "Elements" in throughput:
        throughput_elements = int(throughput["Elements"])
        elements_per_second = throughput_elements * 1_000_000_000 / mean["point_estimate"]
    rows.append([
        benchmark,
        median["point_estimate"],
        median_ci["lower_bound"],
        median_ci["upper_bound"],
        mean["point_estimate"],
        mean_ci["lower_bound"],
        mean_ci["upper_bound"],
        throughput_bytes,
        bytes_per_second,
        throughput_elements,
        elements_per_second,
    ])

if not rows:
    raise SystemExit("Criterion produced no estimates.json files")

with output.open("x", encoding="utf-8", newline="") as handle:
    writer = csv.writer(handle, delimiter="\t")
    writer.writerow([
        "benchmark",
        "p50_ns",
        "p50_lower_ns",
        "p50_upper_ns",
        "estimate_ns",
        "estimate_lower_ns",
        "estimate_upper_ns",
        "throughput_bytes",
        "throughput_bytes_per_second",
        "throughput_elements",
        "throughput_elements_per_second",
    ])
    writer.writerows(rows)
print(len(rows))
PY

benchmark_count="$(($(wc -l < "$result_dir/summary.tsv") - 1))"
if (( benchmark_count < 72 )); then
  printf 'expected at least 72 benchmark estimates, found %s\n' "$benchmark_count" >&2
  exit 1
fi
printf 'benchmark_count=%s\n' "$benchmark_count" >> "$result_dir/metadata.txt"
printf 'PERFORMANCE_RESULT_DIR=%s\n' "$result_dir"
