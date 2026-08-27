#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
qa_document="${repo_root}/docs/STEP_16_MANUAL_QA.md"
expect_startup_passed=false

while [[ $# -gt 0 ]]; do
  case "$1" in
    --expect-startup-passed)
      expect_startup_passed=true
      shift
      ;;
    --document)
      qa_document="${2:-}"
      shift 2
      ;;
    *)
      echo "usage: $0 [--expect-startup-passed] [--document PATH]" >&2
      exit 2
      ;;
  esac
done

if [[ ! -f "${qa_document}" ]]; then
  echo "Umark manual QA document is missing: ${qa_document}" >&2
  exit 1
fi

/usr/bin/python3 - "${qa_document}" "${expect_startup_passed}" <<'PY'
import pathlib
import re
import sys

path = pathlib.Path(sys.argv[1])
expect_startup_passed = sys.argv[2] == "true"
text = path.read_text(encoding="utf-8")

if "Automated = Passed" not in text or "Manual = Pending" not in text:
    raise SystemExit("manual QA document is missing the initial gate summary")

allowed = {"Pending", "Passed", "Failed", "Not Applicable"}
rows = []
for line_number, line in enumerate(text.splitlines(), start=1):
    if not re.match(r"^\|\s*\d+\s*\|", line):
        continue
    fields = [field.strip() for field in line.strip().strip("|").split("|")]
    if len(fields) != 4:
        raise SystemExit(f"QA row at line {line_number} must have four fields")
    item_id = int(fields[0])
    check = fields[1]
    status = fields[2]
    if not check:
        raise SystemExit(f"QA item {item_id} has no check description")
    if status not in allowed:
        raise SystemExit(f"QA item {item_id} has invalid status: {status}")
    rows.append((item_id, status))

ids = [item_id for item_id, _ in rows]
expected_ids = list(range(1, 151))
if ids != expected_ids:
    missing = sorted(set(expected_ids) - set(ids))
    duplicates = sorted({item_id for item_id in ids if ids.count(item_id) > 1})
    unexpected = sorted(set(ids) - set(expected_ids))
    raise SystemExit(
        "manual QA IDs must be exactly 1..150 in order; "
        f"missing={missing} duplicates={duplicates} unexpected={unexpected}"
    )

counts = {status: 0 for status in allowed}
for _, status in rows:
    counts[status] += 1
if expect_startup_passed:
    status_by_id = dict(rows)
    expected_counts = {
        "Pending": 149,
        "Passed": 1,
        "Failed": 0,
        "Not Applicable": 0,
    }
    if counts != expected_counts or status_by_id[8] != "Passed" or any(
        status != "Pending" for item_id, status in rows if item_id != 8
    ):
        raise SystemExit(
            "startup investigation baseline must have only item 8 Passed; "
            f"observed={counts}"
        )

print(
    "UmarkManualQAF1 "
    f"total={len(rows)} pending={counts['Pending']} passed={counts['Passed']} "
    f"failed={counts['Failed']} notApplicable={counts['Not Applicable']}"
)
PY
