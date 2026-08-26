# Umark Step 14A Performance Baseline

> **Machine-specific, not a cross-machine release guarantee.**

## Run Identity

| Field | Value |
|---|---|
| Result | `20260826T075134Z-b4d0a62298d7-baseline` |
| Baseline commit | `b4d0a62298d756bbbee4d784bfa5dddba91c296e` |
| Step candidate diff SHA-256 | `8927fd4d6f4190071afd115d49ce257db223e608571c3001076e437de6fd9882` |
| Fixture seed | `0x554d41524b140001` |
| Profile | Criterion bench, optimized, release assertions disabled |
| Target / minos | `aarch64-apple-darwin` / `14.0` |
| Host | Mac16,7; Apple M4 Pro; 24 GiB physical memory |
| Host OS | macOS 26.6.2 (25G83) |
| Rust / Cargo | 1.97.1 / 1.97.1 |
| SDK | macOS 26.5 SDK |
| Benchmark count | 72 |

The run was locked and offline. Raw Criterion `estimates.json`, median
confidence bounds, logs, hardware JSON, and power-mode output are retained in
the ignored result directory named above. Tables below show the P50 point and
the mean estimate with its default 95% confidence interval. The committed
runner's `summary.tsv` also retains lower/upper P50 confidence bounds as raw
nanoseconds.

## Fixture Mapping

| Scenario | Fixture |
|---|---|
| `*_1mb` | exact 1 MiB normal Markdown |
| `*_10mb` | exact 10 MiB normal Markdown |
| giant paragraph | exact 10 MiB single paragraph |
| giant code | at least 2 MiB, at least 20,000 lines, unclosed fence |
| giant table | 20,000 GFM rows with Chinese and long links |
| heading-heavy | 50,000 headings |
| medium tree | 25 directories × 99 Markdown files |
| 100k tree | 100 directories × 999 Markdown files plus root |
| attachment boundary | one exact 10 MiB encoded attachment |

## Results

### Document (14)

| Benchmark | P50 | Estimate (95% CI) | Throughput |
|---|---:|---:|---:|
| `document_construct_10mb` | 1.923 ms | 1.927 ms (1.921–1.933 ms) | 5.07 GiB/s |
| `document_construct_1mb` | 190.871 µs | 190.703 µs (190.400–191.000 µs) | 5.12 GiB/s |
| `document_delete_middle_10mb` | 284.022 µs | 288.473 µs (272.954–303.871 µs) | 429.93 KiB/s |
| `document_insert_end_10mb` | 250.678 µs | 250.281 µs (248.785–251.732 µs) | 39.02 KiB/s |
| `document_insert_middle_10mb` | 247.969 µs | 250.839 µs (246.588–257.141 µs) | 38.93 KiB/s |
| `document_insert_start_10mb` | 242.400 µs | 247.771 µs (241.407–258.724 µs) | 39.41 KiB/s |
| `document_line_lookup_10mb` | 210.47 ns | 210.80 ns (209.74–212.17 ns) | 4.74 Mops/s |
| `document_recovery_payload_10mb` | 65.683 ms | 65.901 ms (64.834–66.929 ms) | 151.74 MiB/s |
| `document_redo_10mb` | 269.725 µs | 271.385 µs (260.719–282.763 µs) | 28.79 KiB/s |
| `document_replace_middle_10mb` | 265.302 µs | 267.445 µs (257.580–277.977 µs) | 533.11 KiB/s |
| `document_save_snapshot_10mb` | 43.904 ms | 44.657 ms (43.194–46.752 ms) | 223.93 MiB/s |
| `document_snapshot_10mb` | 3.52 ns | 3.52 ns (3.51–3.52 ns) | 284.49 Mops/s |
| `document_undo_10mb` | 247.997 µs | 251.173 µs (247.855–255.171 µs) | 31.10 KiB/s |
| `document_utf8_utf16_middle_10mb` | 232.51 ns | 233.34 ns (232.06–235.01 ns) | 4.29 Mops/s |

Byte throughput for edits uses edited bytes, not the 10 MiB fixture size.
Snapshot and positional lookup therefore report operations per second.

### Markdown (11)

| Benchmark | P50 | Estimate (95% CI) |
|---|---:|---:|
| `markdown_marker_queries` | 8.151 ms | 8.184 ms (8.100–8.274 ms) |
| `markdown_outline_10mb` | 1.453 µs | 1.456 µs (1.443–1.470 µs) |
| `markdown_parse_10mb` | 467.594 ms | 470.215 ms (464.752–476.369 ms) |
| `markdown_parse_1mb` | 12.120 ms | 12.067 ms (11.892–12.250 ms) |
| `markdown_parse_giant_code` | 1.954 ms | 1.961 ms (1.949–1.975 ms) |
| `markdown_parse_giant_table` | 2.631 s | 2.651 s (2.626–2.685 s) |
| `markdown_parse_heading_heavy` | 1.110 s | 1.109 s (1.093–1.125 s) |
| `markdown_render_model_10mb` | 467.810 ms | 468.374 ms (463.635–473.479 ms) |
| `markdown_source_map_queries` | 250.775 ms | 253.925 ms (249.160–259.626 ms) |
| `parse_service_job_10mb` | 460.725 ms | 466.257 ms (460.591–475.482 ms) |
| `parse_service_stale_rejection` | 4.20 ns | 4.20 ns (4.19–4.21 ns) |

### Source Editor (9)

| Benchmark | P50 | Estimate (95% CI) |
|---|---:|---:|
| `source_grapheme_middle_10mb` | 92.19 ns | 93.09 ns (92.06–94.17 ns) |
| `source_highlight_10mb` | 20.960 s | 20.997 s (20.759–21.251 s) |
| `source_highlight_stale_rejection` | 1.01 ns | 1.01 ns (1.01–1.01 ns) |
| `source_horizontal_scroll_giant_line` | 6.76 ns | 6.76 ns (6.68–6.85 ns) |
| `source_layout_visible_lines` | 18.950 µs | 18.986 µs (18.770–19.216 µs) |
| `source_replace_current_10mb` | 259.362 µs | 261.683 µs (257.977–266.705 µs) |
| `source_search_10mb` | 21.690 ms | 21.716 ms (21.682–21.759 ms) |
| `source_selection_geometry` | 125.15 ns | 124.94 ns (124.61–125.22 ns) |
| `source_visible_line_plan_10mb` | 3.88 ns | 3.87 ns (3.82–3.92 ns) |

### Rich Editor (13)

| Benchmark | P50 | Estimate (95% CI) |
|---|---:|---:|
| `rich_giant_code_fallback` | 2.985 µs | 2.984 µs (2.978–2.990 µs) |
| `rich_giant_paragraph_fallback` | 561.748 µs | 561.897 µs (558.790–565.074 µs) |
| `rich_giant_table_fallback` | 6.560 µs | 6.555 µs (6.488–6.622 µs) |
| `rich_heading_input_rule` | 1.83 ns | 1.85 ns (1.81–1.88 ns) |
| `rich_inline_format_plan` | 3.117 µs | 3.114 µs (3.107–3.120 µs) |
| `rich_list_enter_plan` | 70.19 ns | 70.33 ns (69.72–70.98 ns) |
| `rich_projection_build_10mb` | 289.832 ms | 289.968 ms (288.914–291.027 ms) |
| `rich_projection_build_1mb` | 4.705 ms | 4.739 ms (4.692–4.792 ms) |
| `rich_reconcile_same_structure` | 288.805 ms | 289.279 ms (288.219–290.352 ms) |
| `rich_reconcile_structure_change` | 3.241 µs | 3.240 µs (3.230–3.249 µs) |
| `rich_source_visual_mapping` | 218.77 ns | 219.64 ns (218.06–221.39 ns) |
| `rich_visible_block_plan_10mb` | 19.79 ns | 19.78 ns (19.71–19.84 ns) |
| `rich_visual_utf16_mapping` | 307.22 ns | 306.86 ns (305.95–307.68 ns) |

The same-structure reconciliation uses a real plain-text edit and the accepted
next revision; it is not a duplicate parse of one revision.

### Preview (8)

| Benchmark | P50 | Estimate (95% CI) |
|---|---:|---:|
| `preview_giant_code_fallback` | 282.455 µs | 281.959 µs (280.071–283.747 µs) |
| `preview_giant_paragraph_fallback` | 511.56 ns | 512.17 ns (507.59–516.85 ns) |
| `preview_giant_table_fallback` | 49.577 µs | 49.599 µs (49.283–49.925 µs) |
| `preview_measurement_cache` | 2.770 ms | 2.764 ms (2.747–2.778 ms) |
| `preview_reveal_heading_heavy` | 5.84 ns | 5.84 ns (5.79–5.89 ns) |
| `preview_table_layout_planner` | 49.801 µs | 49.669 µs (49.416–49.908 µs) |
| `preview_theme_invalidation` | 95.439 µs | 95.530 µs (95.311–95.775 µs) |
| `preview_visible_blocks_10mb` | 38.14 ns | 38.06 ns (37.82–38.27 ns) |

### Workspace (10)

| Benchmark | P50 | Estimate (95% CI) |
|---|---:|---:|
| `attachment_import_10mb_boundary` | 46.378 ms | 45.768 ms (42.537–49.030 ms) |
| `workspace_conflict_classification` | 11.220 µs | 11.536 µs (10.939–12.172 µs) |
| `workspace_flatten_100k_nodes` | 1.368 ms | 1.367 ms (1.352–1.383 ms) |
| `workspace_path_reconciliation` | 23.026 µs | 22.525 µs (21.562–23.430 µs) |
| `workspace_recovery_10mb` | 18.973 ms | 19.710 ms (19.110–20.339 ms) |
| `workspace_save_10mb` | 45.906 ms | 45.661 ms (45.111–46.129 ms) |
| `workspace_scan_medium_tree` | 9.305 ms | 9.285 ms (9.180–9.384 ms) |
| `workspace_state_roundtrip` | 75.471 µs | 75.797 µs (74.163–77.586 µs) |
| `workspace_tab_dedupe` | 48.497 µs | 48.292 µs (47.656–48.862 µs) |
| `workspace_watcher_coalescing` | 679.468 µs | 679.674 µs (678.290–681.159 µs) |

### Quick Look (7)

| Benchmark | P50 | Estimate (95% CI) |
|---|---:|---:|
| `quicklook_html_10mb` | 30.922 ms | 31.033 ms (30.693–31.403 ms) |
| `quicklook_html_1mb` | 2.891 ms | 2.911 ms (2.852–2.975 ms) |
| `quicklook_html_giant_code` | 4.312 ms | 4.345 ms (4.299–4.400 ms) |
| `quicklook_html_giant_table` | 6.101 ms | 6.125 ms (6.086–6.178 ms) |
| `quicklook_payload_10mb` | 30.911 ms | 31.065 ms (30.750–31.401 ms) |
| `quicklook_payload_too_large` | 448.88 ps | 449.09 ps (446.13–452.39 ps) |
| `quicklook_repeated_render` | 28.572 ms | 28.674 ms (28.388–29.002 ms) |

The too-large case measures the constant-time pre-render length classification,
not parsing or FFI allocation. Finder is not launched by any benchmark.

## Top Five Measured Bottlenecks

Ordered by current-machine impact while collapsing duplicate views of the same
10 MiB parse operation:

1. Source Tree-sitter highlight, 10 MiB: **20.997 s**.
2. Comrak parse, 20,000-row giant table: **2.651 s**.
3. Comrak parse, 50,000 headings: **1.109 s**.
4. Comrak parse/Render Model, normal 10 MiB: **about 470 ms**.
5. Rich same-structure reconciliation/projection, normal 10 MiB: **about
   289 ms**.

Source-map 1,024-query lookup (253.925 ms) is the next distinct measured path.
UTF-8/UTF-16 conversion is 233 ns and is not a Step 14B optimization target.
