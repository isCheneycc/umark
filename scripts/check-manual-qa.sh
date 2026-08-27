#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
qa_document="${repo_root}/docs/STEP_16_MANUAL_QA.md"
expect_all_pending=false

while [[ $# -gt 0 ]]; do
  case "$1" in
    --expect-all-pending)
      expect_all_pending=true
      shift
      ;;
    --document)
      qa_document="${2:-}"
      shift 2
      ;;
    *)
      echo "usage: $0 [--expect-all-pending] [--document PATH]" >&2
      exit 2
      ;;
  esac
done

if [[ ! -f "${qa_document}" ]]; then
  echo "Umark manual QA document is missing: ${qa_document}" >&2
  exit 1
fi

/usr/bin/python3 - "${qa_document}" "${expect_all_pending}" <<'PY'
import pathlib
import re
import sys

path = pathlib.Path(sys.argv[1])
expect_all_pending = sys.argv[2] == "true"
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
if expect_all_pending and counts["Pending"] != 150:
    raise SystemExit(
        "initial manual QA gate must have 150 Pending items; "
        f"observed={counts['Pending']}"
    )

print(
    "UmarkManualQAF1 "
    f"total={len(rows)} pending={counts['Pending']} passed={counts['Passed']} "
    f"failed={counts['Failed']} notApplicable={counts['Not Applicable']}"
)
PY
