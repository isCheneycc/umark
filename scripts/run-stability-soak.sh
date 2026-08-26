#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd "$repo_root"
export PATH="$HOME/.cargo/bin:$PATH"

mode="quick"
seed="6074588837589286915"
while [[ "$#" -gt 0 ]]; do
  case "$1" in
    --quick)
      mode="quick"
      shift
      ;;
    --full)
      mode="full"
      shift
      ;;
    --seed)
      if [[ "$#" -lt 2 || ! "$2" =~ ^[0-9]+$ ]]; then
        printf '%s\n' '--seed requires one unsigned decimal integer' >&2
        exit 2
      fi
      seed="$2"
      shift 2
      ;;
    *)
      printf 'usage: %s [--quick|--full] [--seed <u64>]\n' "$0" >&2
      exit 2
      ;;
  esac
done

if ! /usr/bin/python3 - "$seed" <<'PY'
import sys
value = int(sys.argv[1])
raise SystemExit(0 if 0 <= value <= 2**64 - 1 else 1)
PY
then
  printf 'seed is outside the u64 range: %s\n' "$seed" >&2
  exit 2
fi

export UMARK_SOAK_MODE="$mode"
export UMARK_SOAK_SEED="$seed"
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
export CARGO_NET_OFFLINE=true
export CARGO_TERM_COLOR=never

printf 'Umark stability soak mode=%s seed=%s\n' "$mode" "$seed"

run_ignored() {
  local crate="$1"
  local filter="$2"
  rustup run 1.97.1 cargo test \
    -p "$crate" \
    --release \
    --locked \
    --offline \
    "$filter" \
    -- \
    --ignored \
    --nocapture
}

run_ignored umark-document deterministic_edit_soak
run_ignored umark-source-editor find_navigation_and_generation_soak
run_ignored umark-source-editor highlight_generation_soak_accepts_only_latest
run_ignored umark-ui mode_tab_and_outline_session_soak
run_ignored umark-ui image_ticket_generation_soak_accepts_only_latest
run_ignored umark-workspace parse_generation_soak_accepts_only_latest
run_ignored umark-workspace persistence_session_soak_uses_only_temporary_files
run_ignored umark-workspace save_generation_soak_retains_only_active_and_latest
run_ignored umark-workspace recovery_write_list_remove_soak
run_ignored umark-workspace rename_and_move_temporary_file_soak
run_ignored umark-workspace watcher_generation_soak_is_latest_only_and_queue_bounded
run_ignored umark-assets attachment_import_soak_is_bounded_and_collision_free
run_ignored umark-ffi quicklook_ffi_soak_releases_every_buffer

probe_repetitions=3
if [[ "$mode" == "full" ]]; then
  probe_repetitions=10
fi
probe_log_directory="$repo_root/target/stability-soak"
mkdir -p "$probe_log_directory"
for ((iteration = 1; iteration <= probe_repetitions; iteration += 1)); do
  printf 'Quick Look/FFI repetition %d/%d seed=%s\n' "$iteration" "$probe_repetitions" "$seed"
  probe_log="$probe_log_directory/probe-$iteration.log"
  if ! {
    ./scripts/test-ffi-spike.sh
    ./scripts/test-quicklook-payload.sh
    ./scripts/test-quicklook-core-probe.sh
    ./scripts/test-quicklook.sh
  } >"$probe_log" 2>&1; then
    printf 'Quick Look/FFI repetition %d failed; complete diagnostics follow:\n' "$iteration" >&2
    cat "$probe_log" >&2
    exit 1
  fi
  rg --no-line-number '^(F1|QLPayloadF1|QLCoreF1|QLFinderAutoF1)' "$probe_log"
done

printf 'StabilitySoakF1 seed=%s mode=%s edit=passed session=passed background=passed quicklook=passed repetitions=%d\n' \
  "$seed" "$mode" "$probe_repetitions"
