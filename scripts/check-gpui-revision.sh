#!/bin/sh
set -eu

PROJECT_ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
DEPENDENCIES_DOC="$PROJECT_ROOT/docs/DEPENDENCIES.md"
LOCKFILE="$PROJECT_ROOT/Cargo.lock"

fail() {
    printf 'GPUI revision check failed: %s\n' "$1" >&2
    exit 1
}

read_expected_commit() {
    key=$1
    value=$(sed -n "s/^${key} = \"\([0-9a-f][0-9a-f]*\)\"$/\1/p" "$DEPENDENCIES_DOC")
    printf '%s\n' "$value"
}

validate_commit() {
    label=$1
    value=$2
    printf '%s\n' "$value" | grep -Eq '^[0-9a-f]{40}$' || fail "$label is not a full 40-character commit SHA: $value"
}

lock_sources_for() {
    target=$1
    awk -v target="$target" '
        function emit() {
            if (package_name == target && package_source != "") {
                print package_source
            }
        }
        /^\[\[package\]\]$/ {
            emit()
            package_name = ""
            package_source = ""
            next
        }
        /^name = "/ {
            value = $0
            sub(/^name = "/, "", value)
            sub(/"$/, "", value)
            package_name = value
            next
        }
        /^source = "/ {
            value = $0
            sub(/^source = "/, "", value)
            sub(/"$/, "", value)
            package_source = value
            next
        }
        END { emit() }
    ' "$LOCKFILE"
}

source_count() {
    printf '%s\n' "$1" | sed '/^$/d' | wc -l | tr -d '[:space:]'
}

single_lock_source() {
    package_name=$1
    sources=$(lock_sources_for "$package_name" | LC_ALL=C sort -u)
    count=$(source_count "$sources")
    if [ "$count" -ne 1 ]; then
        fail "$package_name resolved to $count sources: $sources"
    fi
    printf '%s\n' "$sources"
}

source_commit() {
    source=$1
    case "$source" in
        *'#'*) printf '%s\n' "${source##*#}" ;;
        *) fail "source has no locked commit fragment: $source" ;;
    esac
}

[ -f "$DEPENDENCIES_DOC" ] || fail "missing $DEPENDENCIES_DOC"
[ -f "$LOCKFILE" ] || fail "missing $LOCKFILE"

expected_component=$(read_expected_commit gpui_component_commit)
expected_base=$(read_expected_commit gpui_base_commit)
expected_zed=$(read_expected_commit zed_gpui_commit)
validate_commit gpui_component_commit "$expected_component"
validate_commit gpui_base_commit "$expected_base"
validate_commit zed_gpui_commit "$expected_zed"
[ "$expected_component" = "$expected_base" ] || fail "documented gpui-component and gpui-base commits differ"

cd "$PROJECT_ROOT"
cargo metadata --format-version 1 --locked >/dev/null

if ! gpui_tree=$(cargo tree -i gpui --locked 2>&1); then
    fail "cargo tree found an ambiguous or invalid gpui package:\n$gpui_tree"
fi
if ! platform_tree=$(cargo tree -i gpui_platform --locked 2>&1); then
    fail "cargo tree found an ambiguous or invalid gpui_platform package:\n$platform_tree"
fi

component_source=$(single_lock_source gpui-component)
base_source=$(single_lock_source gpui-base)
[ "$component_source" = "$base_source" ] || fail "gpui-component and gpui-base use different sources: $component_source / $base_source"

actual_component=$(source_commit "$component_source")
actual_base=$(source_commit "$base_source")
[ "$actual_component" = "$expected_component" ] || fail "gpui-component commit is $actual_component, expected $expected_component"
[ "$actual_base" = "$expected_base" ] || fail "gpui-base commit is $actual_base, expected $expected_base"

gpui_source=$(single_lock_source gpui)
platform_source=$(single_lock_source gpui_platform)
expected_zed_source="git+https://github.com/zed-industries/zed#$expected_zed"
[ "$gpui_source" = "$expected_zed_source" ] || fail "gpui source is $gpui_source, expected $expected_zed_source"
[ "$platform_source" = "$expected_zed_source" ] || fail "gpui_platform source is $platform_source, expected $expected_zed_source"

for package_name in gpui_macros gpui_apple gpui_macos gpui_linux gpui_windows gpui_web gpui_wgpu gpui_shared_string gpui_util; do
    package_sources=$(lock_sources_for "$package_name" | LC_ALL=C sort -u)
    count=$(source_count "$package_sources")
    if [ "$count" -eq 0 ]; then
        continue
    fi
    if [ "$count" -ne 1 ]; then
        fail "$package_name resolved to $count sources: $package_sources"
    fi
    [ "$package_sources" = "$expected_zed_source" ] || fail "$package_name source is $package_sources, expected $expected_zed_source"
done

printf 'gpui-component commit: %s\n' "$actual_component"
printf 'gpui-base commit:      %s\n' "$actual_base"
printf 'Zed GPUI commit:       %s\n' "$(source_commit "$gpui_source")"
printf 'gpui inverse root:      %s\n' "$(printf '%s\n' "$gpui_tree" | sed -n '1p')"
printf 'platform inverse root:  %s\n' "$(printf '%s\n' "$platform_tree" | sed -n '1p')"
printf 'single-source checks:   passed\n'
