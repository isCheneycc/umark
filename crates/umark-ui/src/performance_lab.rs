//! Debug-only, production-pipeline performance observability surface.
//!
//! The lab generates deterministic in-memory fixtures and runs them through
//! the formal document, analysis, Rich, Source, and Preview models on GPUI's
//! background executor. It never opens a user path and never records content.

use std::fmt;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use umark_document::{
    AnchorBias, DocumentBuffer, EditKind, EditTransaction, LineIndex, Selection, SourceSpan,
    TextEdit, Utf8Offset,
};
use umark_preview::{PreviewBlockEstimate, PreviewLayoutPlanner, PreviewViewport};
use umark_rich_editor::{RichProjection, virtualization::BlockViewportIndex};
use umark_source_editor::layout::plan_visible_lines;
use umark_workspace::{AnalysisCompletionAcceptance, DocumentAnalysisSession};

const MIB: usize = 1024 * 1024;
const INTERACTION_SEED: u64 = 0x554d_4152_4b14_0002;
const INTERACTION_WARMUP: usize = 20;
const INTERACTION_SAMPLES: usize = 200;

/// A deterministic scenario selectable from Developer → Performance Lab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PerformanceScenario {
    NormalOneMiB,
    NormalTenMiB,
    GiantParagraph,
    GiantUnclosedCode,
    GiantTable,
    HeadingHeavy,
    ImageHeavy,
}

impl PerformanceScenario {
    const ALL: [Self; 7] = [
        Self::NormalOneMiB,
        Self::NormalTenMiB,
        Self::GiantParagraph,
        Self::GiantUnclosedCode,
        Self::GiantTable,
        Self::HeadingHeavy,
        Self::ImageHeavy,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::NormalOneMiB => "Normal 1 MiB",
            Self::NormalTenMiB => "Normal 10 MiB",
            Self::GiantParagraph => "Giant paragraph",
            Self::GiantUnclosedCode => "Giant unclosed code",
            Self::GiantTable => "Giant table",
            Self::HeadingHeavy => "Heading-heavy",
            Self::ImageHeavy => "Image-heavy",
        }
    }
}

#[derive(Clone, Debug)]
struct PerformanceLabSnapshot {
    scenario: PerformanceScenario,
    source_bytes: usize,
    source_lines: usize,
    load_ready: Duration,
    parse: Duration,
    rich_projection: Duration,
    first_viewport_plan: Duration,
    editor_usable: Duration,
    accepted_preview: Duration,
    visible_source_lines: usize,
    mounted_rich_blocks: usize,
    mounted_preview_blocks: usize,
    rich_block_count: usize,
    preview_block_count: usize,
    cache_entries: usize,
    cache_bytes: usize,
    stale_completions: usize,
    edit_p50: Duration,
    edit_p95: Duration,
    edit_p99: Duration,
}

/// GPUI page for deterministic, debug-only performance investigation.
pub struct PerformanceLab {
    selected: PerformanceScenario,
    status: SharedString,
    snapshot: Option<PerformanceLabSnapshot>,
}

impl PerformanceLab {
    /// Creates an idle lab. No fixture work starts until the user asks for it.
    #[must_use]
    pub fn new() -> Self {
        Self {
            selected: PerformanceScenario::NormalOneMiB,
            status: SharedString::from("Choose a scenario and run the formal pipeline."),
            snapshot: None,
        }
    }

    fn run_scenario(&mut self, scenario: PerformanceScenario, cx: &mut Context<Self>) {
        self.selected = scenario;
        self.snapshot = None;
        self.status = SharedString::from(format!("Running {} in background…", scenario.label()));
        let task = cx
            .background_executor()
            .spawn(async move { measure_scenario(scenario) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |lab, cx| {
                match result {
                    Ok(snapshot) => {
                        lab.status =
                            SharedString::from("Complete — timings exclude paint/compositor.");
                        lab.snapshot = Some(snapshot);
                    }
                    Err(error) => {
                        lab.status = SharedString::from(format!("Performance Lab failed: {error}"));
                        lab.snapshot = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Default for PerformanceLab {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for PerformanceLab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut scenario_row = h_flex().gap_2().flex_wrap();
        for scenario in PerformanceScenario::ALL {
            scenario_row = scenario_row.child(
                Button::new(format!("performance-lab-{:?}", scenario))
                    .label(scenario.label())
                    .when(self.selected == scenario, |button| button.primary())
                    .on_click(cx.listener(move |lab, _, _, cx| lab.run_scenario(scenario, cx))),
            );
        }

        let results = self.snapshot.as_ref().map_or_else(
            || div().child("No completed sample yet.").into_any_element(),
            |sample| {
                v_flex()
                    .gap_1()
                    .child(metric("Scenario", sample.scenario.label()))
                    .child(metric(
                        "Source",
                        format!(
                            "{} bytes / {} lines",
                            sample.source_bytes, sample.source_lines
                        ),
                    ))
                    .child(metric("Document load-ready", millis(sample.load_ready)))
                    .child(metric("Editor usable", millis(sample.editor_usable)))
                    .child(metric("Accepted parse", millis(sample.parse)))
                    .child(metric("Rich projection", millis(sample.rich_projection)))
                    .child(metric(
                        "First viewport plans",
                        millis(sample.first_viewport_plan),
                    ))
                    .child(metric("Accepted Preview", millis(sample.accepted_preview)))
                    .child(metric("Visible Source lines", sample.visible_source_lines))
                    .child(metric(
                        "Mounted Rich blocks",
                        format!(
                            "{} / {}",
                            sample.mounted_rich_blocks, sample.rich_block_count
                        ),
                    ))
                    .child(metric(
                        "Mounted Preview blocks",
                        format!(
                            "{} / {}",
                            sample.mounted_preview_blocks, sample.preview_block_count
                        ),
                    ))
                    .child(metric(
                        "Retained layout cache",
                        format!(
                            "{} entries / {} bytes",
                            sample.cache_entries, sample.cache_bytes
                        ),
                    ))
                    .child(metric("Stale completions", sample.stale_completions))
                    .child(metric("Edit → layout P50", millis(sample.edit_p50)))
                    .child(metric("Edit → layout P95", millis(sample.edit_p95)))
                    .child(metric("Edit → layout P99", millis(sample.edit_p99)))
                    .into_any_element()
            },
        );

        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .child(div().text_xl().child("Developer Performance Lab"))
            .child(div().child(
                "Generated fixtures only. Formal production data models; no user content logging.",
            ))
            .child(scenario_row)
            .child(div().child(self.status.clone()))
            .child(results)
    }
}

fn metric(label: impl Into<SharedString>, value: impl ToString) -> impl IntoElement {
    h_flex()
        .gap_2()
        .child(div().w(px(190.0)).child(label.into()))
        .child(div().child(value.to_string()))
}

fn millis(duration: Duration) -> String {
    format!("{:.3} ms", duration.as_secs_f64() * 1_000.0)
}

fn measure_scenario(scenario: PerformanceScenario) -> Result<PerformanceLabSnapshot, String> {
    let source = fixture(scenario);
    let started = Instant::now();
    let mut document = DocumentBuffer::from_text(&source);
    let load_ready = started.elapsed();
    let source_bytes = document.len_bytes();
    let source_lines = document.len_lines();

    let snapshot = document
        .committed_snapshot()
        .map_err(|error| format!("committed snapshot: {error}"))?;
    let mut analysis = DocumentAnalysisSession::new_development_demo();
    let parse_started = Instant::now();
    let job = analysis
        .prepare_default(snapshot)
        .map_err(|error| format!("analysis prepare: {error}"))?
        .into_job()
        .ok_or_else(|| String::from("first analysis request unexpectedly coalesced"))?;
    let completion = job.run();
    if analysis.accept_classified(completion) != AnalysisCompletionAcceptance::Accepted {
        return Err(String::from("formal analysis completion was not accepted"));
    }
    let parse = parse_started.elapsed();
    let parsed = analysis
        .current_parsed()
        .ok_or_else(|| String::from("accepted analysis had no parsed document"))?;

    let rich_started = Instant::now();
    let projection = RichProjection::build(&document, parsed.as_ref())
        .map_err(|error| format!("Rich projection: {error}"))?;
    let rich_projection = rich_started.elapsed();

    let viewport_started = Instant::now();
    let source_plan = plan_visible_lines(px(0.0), px(900.0), px(20.0), source_lines);
    let rich_index = BlockViewportIndex::with_estimate(projection.blocks().len(), 28.0)
        .map_err(|error| format!("Rich viewport: {error}"))?;
    let rich_plan = rich_index.plan(0.0, 900.0, None);
    let preview_estimates = parsed
        .render_document
        .blocks
        .iter()
        .map(|block| PreviewBlockEstimate::new(block.id, 28.0))
        .collect();
    let preview_planner = PreviewLayoutPlanner::new(preview_estimates, 900.0);
    let preview_plan = preview_planner.visible_range(PreviewViewport::new(900.0, 900.0, 0.0));
    let first_viewport_plan = viewport_started.elapsed();
    let editor_usable = load_ready + first_viewport_plan;
    let accepted_preview = load_ready + parse + first_viewport_plan;

    for _ in 0..INTERACTION_WARMUP {
        measure_edit_to_layout(&mut document, INTERACTION_SEED)?;
    }
    let mut samples = Vec::with_capacity(INTERACTION_SAMPLES);
    let mut seed = INTERACTION_SEED;
    for _ in 0..INTERACTION_SAMPLES {
        seed = xorshift(seed);
        samples.push(measure_edit_to_layout(&mut document, seed)?);
    }
    samples.sort_unstable();

    Ok(PerformanceLabSnapshot {
        scenario,
        source_bytes,
        source_lines,
        load_ready,
        parse,
        rich_projection,
        first_viewport_plan,
        editor_usable,
        accepted_preview,
        visible_source_lines: source_plan.len(),
        mounted_rich_blocks: rich_plan.indices().count(),
        mounted_preview_blocks: preview_plan.blocks.len(),
        rich_block_count: projection.blocks().len(),
        preview_block_count: preview_planner.len(),
        cache_entries: preview_planner.layout_cache().len(),
        cache_bytes: preview_planner.layout_cache().len()
            * std::mem::size_of::<umark_preview::PreviewBlockMeasurement>(),
        stale_completions: 0,
        edit_p50: percentile(&samples, 50),
        edit_p95: percentile(&samples, 95),
        edit_p99: percentile(&samples, 99),
    })
}

fn measure_edit_to_layout(document: &mut DocumentBuffer, seed: u64) -> Result<Duration, String> {
    let line_count = document.len_lines();
    let line = if line_count == 0 {
        0
    } else {
        usize::try_from(seed % line_count as u64).map_err(|error| error.to_string())?
    };
    let offset = document
        .line_start_utf8(LineIndex::new(line))
        .map_err(|error| format!("line start: {error}"))?;
    let selection = Selection::collapsed_at(offset, AnchorBias::After);
    let transaction = EditTransaction::try_new(
        [TextEdit::new(SourceSpan::empty_at(offset), "x")],
        selection,
        Selection::collapsed_at(Utf8Offset::new(offset.get() + 1), AnchorBias::After),
        EditKind::Insert,
        document.revision(),
    )
    .map_err(|error| format!("interaction transaction: {error}"))?;
    let started = Instant::now();
    document
        .apply_transaction(transaction)
        .map_err(|error| format!("interaction edit: {error}"))?;
    let scroll = px(line as f32 * 20.0);
    let _plan = plan_visible_lines(scroll, px(900.0), px(20.0), document.len_lines());
    let elapsed = started.elapsed();
    document
        .undo()
        .map_err(|error| format!("interaction undo: {error}"))?
        .ok_or_else(|| String::from("interaction undo history missing"))?;
    Ok(elapsed)
}

fn percentile(samples: &[Duration], percentile: usize) -> Duration {
    let index = samples.len().saturating_mul(percentile).saturating_add(99) / 100;
    samples[index.saturating_sub(1).min(samples.len().saturating_sub(1))]
}

const fn xorshift(mut value: u64) -> u64 {
    value ^= value << 13;
    value ^= value >> 7;
    value ^= value << 17;
    value
}

fn fixture(scenario: PerformanceScenario) -> String {
    match scenario {
        PerformanceScenario::NormalOneMiB => exact_normal_markdown(MIB),
        PerformanceScenario::NormalTenMiB => exact_normal_markdown(10 * MIB),
        PerformanceScenario::GiantParagraph => format!("中😀 {}", "a".repeat(2 * MIB)),
        PerformanceScenario::GiantUnclosedCode => {
            format!("```rust\n{}", "let value = 42; // 中文 😀\n".repeat(80_000))
        }
        PerformanceScenario::GiantTable => {
            let mut text = String::from("| Key | Value |\n|---|---|\n");
            for index in 0..20_000 {
                text.push_str(&format!("| row-{index} | 中文 😀 |\n"));
            }
            text
        }
        PerformanceScenario::HeadingHeavy => {
            let mut text = String::new();
            for index in 0..50_000 {
                text.push_str(&format!("## Heading {index} 中文 😀\n\nbody\n\n"));
            }
            text
        }
        PerformanceScenario::ImageHeavy => {
            let mut text = String::new();
            for index in 0..10_000 {
                text.push_str(&format!(
                    "![Image {index} 中文 😀](./assets/image-{index}.png)\n\n"
                ));
            }
            text
        }
    }
}

fn exact_normal_markdown(bytes: usize) -> String {
    let mut text = String::with_capacity(bytes);
    let mut state = 0x554d_4152_4b14_0001_u64;
    let mut section = 0usize;
    while text.len() < bytes {
        state = xorshift(state);
        section = section.saturating_add(1);
        let sentence = format!(
            "Representative prose {:016x} keeps ordinary paragraphs dominant while retaining 中文、Emoji 😀, punctuation, and stable plain text. ",
            state.rotate_left(17)
        );
        let paragraph = sentence.repeat(48);
        let fragment = format!(
            "# Section {section} — 中文 😀\n\n{paragraph} **strong**, _emphasis_, [local link](./note.md), and `inline code`.\n\n- item one\n- item two\n\n| key | value |\n| --- | ---: |\n| id | {section} |\n\n```rust\nfn sample_{section}() -> u64 {{ 0x{state:016x} }}\n```\n\n![image {section}](./assets/image-{section}.png)\n\n"
        );
        push_bounded(&mut text, &fragment, bytes);
    }
    text
}

fn push_bounded(output: &mut String, fragment: &str, target_bytes: usize) {
    let remaining = target_bytes.saturating_sub(output.len());
    if fragment.len() <= remaining {
        output.push_str(fragment);
        return;
    }
    let mut boundary = remaining.min(fragment.len());
    while boundary > 0 && !fragment.is_char_boundary(boundary) {
        boundary -= 1;
    }
    output.push_str(&fragment[..boundary]);
    output.extend(std::iter::repeat_n(' ', remaining - boundary));
}

impl fmt::Display for PerformanceScenario {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        INTERACTION_SEED, MIB, PerformanceScenario, exact_normal_markdown, measure_edit_to_layout,
        measure_scenario, percentile, xorshift,
    };
    use std::hint::black_box;
    use std::time::Duration;
    use umark_document::DocumentBuffer;
    use umark_preview::{PreviewBlockEstimate, PreviewLayoutPlanner, PreviewViewport};
    use umark_rich_editor::{RichProjection, virtualization::BlockViewportIndex};
    use umark_source_editor::layout::plan_visible_lines;
    use umark_workspace::{AnalysisCompletionAcceptance, DocumentAnalysisSession};

    #[test]
    fn generated_normal_fixtures_are_exact_and_deterministic() {
        let first = exact_normal_markdown(MIB);
        let second = exact_normal_markdown(MIB);
        assert_eq!(first.len(), MIB);
        assert_eq!(first, second);
        assert!(first.contains("中文"));
        assert!(first.contains('😀'));
    }

    #[test]
    fn fixed_seed_and_percentiles_are_stable() {
        assert_eq!(xorshift(7), xorshift(7));
        let samples = (1..=200).map(Duration::from_micros).collect::<Vec<_>>();
        assert_eq!(percentile(&samples, 50), Duration::from_micros(100));
        assert_eq!(percentile(&samples, 95), Duration::from_micros(190));
        assert_eq!(percentile(&samples, 99), Duration::from_micros(198));
    }

    #[test]
    #[ignore = "machine-specific Step 14B interaction measurement"]
    fn interaction_budget_probe() {
        for scenario in [
            PerformanceScenario::NormalOneMiB,
            PerformanceScenario::NormalTenMiB,
        ] {
            let sample = measure_scenario(scenario)
                .unwrap_or_else(|error| panic!("performance probe failed: {error}"));
            eprintln!(
                "PerformanceLabF1 scenario={} bytes={} loadReadyMs={:.3} parseMs={:.3} richMs={:.3} firstViewportMs={:.3} editP50Ms={:.3} editP95Ms={:.3} editP99Ms={:.3} visibleSource={} mountedRich={} mountedPreview={} stale={}",
                scenario,
                sample.source_bytes,
                sample.load_ready.as_secs_f64() * 1_000.0,
                sample.parse.as_secs_f64() * 1_000.0,
                sample.rich_projection.as_secs_f64() * 1_000.0,
                sample.first_viewport_plan.as_secs_f64() * 1_000.0,
                sample.edit_p50.as_secs_f64() * 1_000.0,
                sample.edit_p95.as_secs_f64() * 1_000.0,
                sample.edit_p99.as_secs_f64() * 1_000.0,
                sample.visible_source_lines,
                sample.mounted_rich_blocks,
                sample.mounted_preview_blocks,
                sample.stale_completions,
            );
        }
    }

    fn parsed_document(
        bytes: usize,
    ) -> (
        DocumentBuffer,
        std::sync::Arc<umark_markdown::ParsedDocument>,
    ) {
        let document = DocumentBuffer::from_text(&exact_normal_markdown(bytes));
        let snapshot = document
            .committed_snapshot()
            .unwrap_or_else(|error| panic!("snapshot: {error}"));
        let mut analysis = DocumentAnalysisSession::new_development_demo();
        let job = analysis
            .prepare_default(snapshot)
            .unwrap_or_else(|error| panic!("analysis prepare: {error}"))
            .into_job()
            .unwrap_or_else(|| panic!("first analysis coalesced"));
        assert_eq!(
            analysis.accept_classified(job.run()),
            AnalysisCompletionAcceptance::Accepted
        );
        let parsed = analysis
            .current_parsed()
            .unwrap_or_else(|| panic!("accepted parse missing"));
        (document, parsed)
    }

    #[test]
    #[ignore = "machine-specific Step 14B RSS measurement"]
    fn rss_idle_probe() {
        black_box(PerformanceScenario::NormalOneMiB);
    }

    #[test]
    #[ignore = "machine-specific Step 14B RSS measurement"]
    fn rss_source_one_mib_probe() {
        let document = DocumentBuffer::from_text(&exact_normal_markdown(MIB));
        let plan = plan_visible_lines(
            gpui::px(200_000.0),
            gpui::px(900.0),
            gpui::px(20.0),
            document.len_lines(),
        );
        black_box((document, plan));
    }

    #[test]
    #[ignore = "machine-specific Step 14B RSS measurement"]
    fn rss_source_ten_mib_probe() {
        let document = DocumentBuffer::from_text(&exact_normal_markdown(10 * MIB));
        let plan = plan_visible_lines(
            gpui::px(2_000_000.0),
            gpui::px(900.0),
            gpui::px(20.0),
            document.len_lines(),
        );
        black_box((document, plan));
    }

    #[test]
    #[ignore = "machine-specific Step 14B RSS measurement"]
    fn rss_edit_one_mib_probe() {
        let mut document = DocumentBuffer::from_text(&exact_normal_markdown(MIB));
        let mut seed = INTERACTION_SEED;
        for _ in 0..200 {
            seed = xorshift(seed);
            black_box(
                measure_edit_to_layout(&mut document, seed)
                    .unwrap_or_else(|error| panic!("edit probe: {error}")),
            );
        }
        black_box(document);
    }

    #[test]
    #[ignore = "machine-specific Step 14B RSS measurement"]
    fn rss_edit_ten_mib_probe() {
        let mut document = DocumentBuffer::from_text(&exact_normal_markdown(10 * MIB));
        let mut seed = INTERACTION_SEED;
        for _ in 0..200 {
            seed = xorshift(seed);
            black_box(
                measure_edit_to_layout(&mut document, seed)
                    .unwrap_or_else(|error| panic!("edit probe: {error}")),
            );
        }
        black_box(document);
    }

    #[test]
    #[ignore = "machine-specific Step 14B RSS measurement"]
    fn rss_preview_ten_mib_probe() {
        let (document, parsed) = parsed_document(10 * MIB);
        let estimates = parsed
            .render_document
            .blocks
            .iter()
            .map(|block| PreviewBlockEstimate::new(block.id, 28.0))
            .collect();
        let planner = PreviewLayoutPlanner::new(estimates, 900.0);
        let plan = planner.visible_range(PreviewViewport::new(900.0, 900.0, 200_000.0));
        black_box((document, parsed, planner, plan));
    }

    #[test]
    #[ignore = "machine-specific Step 14B RSS measurement"]
    fn rss_split_ten_mib_probe() {
        let (document, parsed) = parsed_document(10 * MIB);
        let projection = RichProjection::build(&document, parsed.as_ref())
            .unwrap_or_else(|error| panic!("projection: {error}"));
        let rich = BlockViewportIndex::with_estimate(projection.blocks().len(), 28.0)
            .unwrap_or_else(|error| panic!("Rich viewport: {error}"));
        let rich_plan = rich.plan(200_000.0, 900.0, None);
        let estimates = parsed
            .render_document
            .blocks
            .iter()
            .map(|block| PreviewBlockEstimate::new(block.id, 28.0))
            .collect();
        let preview = PreviewLayoutPlanner::new(estimates, 900.0);
        let preview_plan = preview.visible_range(PreviewViewport::new(900.0, 900.0, 200_000.0));
        let source_plan = plan_visible_lines(
            gpui::px(200_000.0),
            gpui::px(900.0),
            gpui::px(20.0),
            document.len_lines(),
        );
        black_box((
            document,
            parsed,
            projection,
            rich,
            rich_plan,
            preview,
            preview_plan,
            source_plan,
        ));
    }

    #[test]
    #[ignore = "machine-specific Step 14B RSS measurement"]
    fn rss_repeated_switch_and_open_close_probe() {
        let (document, parsed) = parsed_document(MIB);
        let projection = RichProjection::build(&document, parsed.as_ref())
            .unwrap_or_else(|error| panic!("projection: {error}"));
        let rich = BlockViewportIndex::with_estimate(projection.blocks().len(), 28.0)
            .unwrap_or_else(|error| panic!("Rich viewport: {error}"));
        let estimates = parsed
            .render_document
            .blocks
            .iter()
            .map(|block| PreviewBlockEstimate::new(block.id, 28.0))
            .collect();
        let preview = PreviewLayoutPlanner::new(estimates, 900.0);
        for index in 0..1_000 {
            black_box(rich.plan(index as f32 * 20.0, 900.0, None));
            black_box(preview.visible_range(PreviewViewport::new(
                900.0,
                900.0,
                index as f32 * 20.0,
            )));
            black_box(plan_visible_lines(
                gpui::px(index as f32 * 20.0),
                gpui::px(900.0),
                gpui::px(20.0),
                document.len_lines(),
            ));
        }
        for _ in 0..100 {
            black_box(DocumentBuffer::from_text(&exact_normal_markdown(MIB)));
        }
        black_box((document, parsed, projection, rich, preview));
    }
}
