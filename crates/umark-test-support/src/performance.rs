//! Deterministic, dynamically generated performance fixtures.
//!
//! Large fixtures are never stored in Git. Every generator uses the fixed
//! [`PERFORMANCE_FIXTURE_SEED`] and returns owned bytes for the caller's
//! temporary benchmark lifetime.

/// Fixed seed recorded in benchmark metadata and handoff documents.
pub const PERFORMANCE_FIXTURE_SEED: u64 = 0x554d_4152_4b14_0001;
/// One mebibyte in bytes.
pub const MIB: usize = 1024 * 1024;

/// Stateful deterministic generator for callers that need to record an
/// explicit seed in external benchmark metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PerformanceFixtureGenerator {
    seed: u64,
}

impl PerformanceFixtureGenerator {
    /// Creates a generator using the caller-recorded seed.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self { seed }
    }

    /// Generates representative Markdown at an exact byte size.
    #[must_use]
    pub fn normal_markdown(self, target_bytes: usize) -> String {
        normal_markdown_with_seed(target_bytes, self.seed)
    }
}

/// Generates representative CommonMark/GFM with Unicode, tables, code, lists,
/// links, and images. The returned string is exactly `target_bytes` long.
#[must_use]
pub fn normal_markdown(target_bytes: usize) -> String {
    normal_markdown_with_seed(target_bytes, PERFORMANCE_FIXTURE_SEED)
}

/// Seed-explicit form of [`normal_markdown`].
#[must_use]
pub fn normal_markdown_with_seed(target_bytes: usize, seed: u64) -> String {
    let mut output = String::with_capacity(target_bytes);
    let mut state = seed;
    let mut section = 0usize;
    while output.len() < target_bytes {
        state = xorshift64(state);
        section = section.saturating_add(1);
        let sentence = format!(
            "Representative prose {:016x} keeps ordinary paragraphs dominant while retaining 中文、Emoji 😀, punctuation, and stable plain text. ",
            state.rotate_left(17)
        );
        let paragraph = sentence.repeat(48);
        let fragment = format!(
            "# Section {section} — 中文 😀\n\n{paragraph} **strong**, _emphasis_, [local link](./note.md), and `inline code`.\n\n- item one\n- item two\n\n| key | value |\n| --- | ---: |\n| id | {section} |\n\n```rust\nfn sample_{section}() -> u64 {{ 0x{state:016x} }}\n```\n\n![image {section}](./assets/image-{section}.png)\n\n"
        );
        push_bounded(&mut output, &fragment, target_bytes);
    }
    output
}

/// Generates one paragraph with no structural break, exactly `target_bytes`.
#[must_use]
pub fn giant_paragraph(target_bytes: usize) -> String {
    repeated_exact("Unicode正文😀 ", target_bytes)
}

/// Generates an intentionally unclosed fenced code block with at least the
/// requested literal bytes and line count.
#[must_use]
pub fn giant_unclosed_code(literal_bytes: usize, lines: usize) -> String {
    let mut output = String::with_capacity(literal_bytes.saturating_add(16));
    output.push_str("```text\n");
    let mut index = 0usize;
    while output.len() < literal_bytes || index < lines {
        let line = format!("line-{index:06} 中文 😀 payload\n");
        output.push_str(&line);
        index = index.saturating_add(1);
    }
    output
}

/// Generates a rectangular GFM table with `body_rows` rows.
#[must_use]
pub fn giant_table(body_rows: usize) -> String {
    let mut output = String::with_capacity(body_rows.saturating_mul(48));
    output.push_str("| id | title | value | link |\n| ---: | --- | ---: | --- |\n");
    for row in 0..body_rows {
        output.push_str(&format!(
            "| {row} | 中文 😀 row {row} | {} | [long link](https://example.invalid/table/row/{row}/deterministic-target) |\n",
            row % 997
        ));
    }
    output
}

/// Generates a heading-heavy document with stable hierarchy.
#[must_use]
pub fn heading_heavy(count: usize) -> String {
    let mut output = String::with_capacity(count.saturating_mul(32));
    for index in 0..count {
        let level = index % 6 + 1;
        output.push_str(&"#".repeat(level));
        output.push_str(&format!(" Heading {index} 中文 😀\n"));
    }
    output
}

/// Generates a nested-list fixture. `depth` is caller-bounded so this helper
/// never silently substitutes a shallower shape.
#[must_use]
pub fn nested_lists(depth: usize, items_per_level: usize) -> String {
    let mut output = String::new();
    for level in 0..depth {
        for item in 0..items_per_level {
            output.push_str(&"  ".repeat(level));
            output.push_str(&format!("- level {level} item {item} 中文 😀\n"));
        }
    }
    output
}

/// Generates local, missing, remote, and traversal image references.
#[must_use]
pub fn image_references(local: usize, missing: usize, remote: usize, traversal: usize) -> String {
    let mut output = String::new();
    for index in 0..local {
        output.push_str(&format!("![local {index}](./assets/image-{index}.png)\n"));
    }
    for index in 0..missing {
        output.push_str(&format!(
            "![missing {index}](./assets/missing-{index}.png)\n"
        ));
    }
    for index in 0..remote {
        output.push_str(&format!(
            "![remote {index}](https://example.invalid/{index}.png)\n"
        ));
    }
    for index in 0..traversal {
        output.push_str(&format!("![traversal {index}](../../secret-{index}.png)\n"));
    }
    output
}

fn repeated_exact(fragment: &str, target_bytes: usize) -> String {
    let mut output = String::with_capacity(target_bytes);
    while output.len() < target_bytes {
        push_bounded(&mut output, fragment, target_bytes);
    }
    output
}

fn push_bounded(output: &mut String, fragment: &str, target_bytes: usize) {
    let remaining = target_bytes.saturating_sub(output.len());
    if fragment.len() <= remaining {
        output.push_str(fragment);
        return;
    }
    let mut boundary = remaining;
    while boundary > 0 && !fragment.is_char_boundary(boundary) {
        boundary -= 1;
    }
    output.push_str(&fragment[..boundary]);
    output.extend(std::iter::repeat_n(' ', remaining.saturating_sub(boundary)));
}

fn xorshift64(mut value: u64) -> u64 {
    value ^= value << 13;
    value ^= value >> 7;
    value ^= value << 17;
    value
}

#[cfg(test)]
mod tests {
    use super::{
        MIB, PERFORMANCE_FIXTURE_SEED, PerformanceFixtureGenerator, giant_paragraph, heading_heavy,
        image_references, normal_markdown,
    };

    #[test]
    fn byte_sized_fixtures_are_exact_and_deterministic() {
        let first = normal_markdown(MIB);
        let second = normal_markdown(MIB);
        assert_eq!(first.len(), MIB);
        assert_eq!(first, second);
        assert_eq!(giant_paragraph(MIB).len(), MIB);
        assert_eq!(
            PerformanceFixtureGenerator::new(PERFORMANCE_FIXTURE_SEED).normal_markdown(MIB),
            first
        );
    }

    #[test]
    fn structural_fixtures_retain_unicode_and_hostile_image_classes() {
        assert!(heading_heavy(10).contains("中文 😀"));
        let images = image_references(1, 1, 1, 1);
        assert!(images.contains("./assets/image-0.png"));
        assert!(images.contains("https://example.invalid/0.png"));
        assert!(images.contains("../../secret-0.png"));
    }
}
