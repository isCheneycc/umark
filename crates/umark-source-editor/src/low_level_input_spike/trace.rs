use std::{collections::VecDeque, fmt, ops::Range, time::Instant};

use gpui::{Bounds, Pixels};

use super::offset::Utf8Range;

pub const MAX_IME_TRACE_EVENTS: usize = 100;
const MAX_TEXT_SUMMARY_CHARS: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImeTraceEventKind {
    ReplaceText,
    ReplaceAndMarkText,
    UnmarkText,
    TextRequested,
    SelectionRequested,
    SelectionUpdated,
    MarkedRangeRequested,
    BoundsRequested,
    PointIndexRequested,
    FocusGained,
    FocusLost,
    Undo,
    Redo,
}

impl ImeTraceEventKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::ReplaceText => "replace_text",
            Self::ReplaceAndMarkText => "replace_and_mark_text",
            Self::UnmarkText => "unmark_text",
            Self::TextRequested => "text_requested",
            Self::SelectionRequested => "selection_requested",
            Self::SelectionUpdated => "selection_updated",
            Self::MarkedRangeRequested => "marked_range_requested",
            Self::BoundsRequested => "bounds_requested",
            Self::PointIndexRequested => "point_index_requested",
            Self::FocusGained => "focus_gained",
            Self::FocusLost => "focus_lost",
            Self::Undo => "undo",
            Self::Redo => "redo",
        }
    }
}

impl fmt::Display for ImeTraceEventKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

#[derive(Clone, Debug)]
pub struct ImeTraceSnapshot {
    pub composition_state: String,
    pub selection_utf8: String,
    pub selection_utf16: String,
    pub marked_utf8: String,
    pub marked_utf16: String,
    pub undo_stack: usize,
    pub redo_stack: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ImeTracePayload {
    pub requested_utf16_range: Option<Range<usize>>,
    pub resolved_utf8_range: Option<Utf8Range>,
    pub replacement_utf8_bytes: usize,
    pub replacement_utf16_units: usize,
    pub replacement_summary: Option<String>,
    pub caret_bounds: Option<Bounds<Pixels>>,
    pub note: Option<String>,
}

impl ImeTracePayload {
    pub fn with_replacement(mut self, text: &str) -> Self {
        self.replacement_utf8_bytes = text.len();
        self.replacement_utf16_units = text.encode_utf16().count();
        self.replacement_summary = (!text.is_empty()).then(|| text_summary(text));
        self
    }
}

#[derive(Clone, Debug)]
pub struct ImeTraceEvent {
    pub sequence: u64,
    pub elapsed_micros: u128,
    pub kind: ImeTraceEventKind,
    pub before: ImeTraceSnapshot,
    pub after: ImeTraceSnapshot,
    pub payload: ImeTracePayload,
}

impl fmt::Display for ImeTraceEvent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let requested = format_optional_std_range(self.payload.requested_utf16_range.as_ref());
        let resolved = format_optional_utf8_range(self.payload.resolved_utf8_range);
        let marked = &self.after.marked_utf8;
        let note = self
            .payload
            .note
            .as_deref()
            .map_or(String::new(), |note| format!(" | {note}"));
        write!(
            formatter,
            "#{} +{}us {} | state {} -> {} | UTF-16 {} | UTF-8 {} | replacement {} B / {} u16 | selection {} | marked {} | undo {} -> {} / redo {}{}",
            self.sequence,
            self.elapsed_micros,
            self.kind,
            self.before.composition_state,
            self.after.composition_state,
            requested,
            resolved,
            self.payload.replacement_utf8_bytes,
            self.payload.replacement_utf16_units,
            self.after.selection_utf8,
            marked,
            self.before.undo_stack,
            self.after.undo_stack,
            self.after.redo_stack,
            note,
        )
    }
}

pub struct ImeTrace {
    started_at: Instant,
    next_sequence: u64,
    events: VecDeque<ImeTraceEvent>,
}

impl Default for ImeTrace {
    fn default() -> Self {
        Self {
            started_at: Instant::now(),
            next_sequence: 1,
            events: VecDeque::with_capacity(MAX_IME_TRACE_EVENTS),
        }
    }
}

impl ImeTrace {
    pub fn push(
        &mut self,
        kind: ImeTraceEventKind,
        before: ImeTraceSnapshot,
        after: ImeTraceSnapshot,
        payload: ImeTracePayload,
    ) {
        let event = ImeTraceEvent {
            sequence: self.next_sequence,
            elapsed_micros: self.started_at.elapsed().as_micros(),
            kind,
            before,
            after,
            payload,
        };
        self.next_sequence = self.next_sequence.saturating_add(1);
        self.events.push_back(event);
        if self.events.len() > MAX_IME_TRACE_EVENTS {
            self.events.pop_front();
        }
    }

    pub fn clear(&mut self) {
        self.started_at = Instant::now();
        self.next_sequence = 1;
        self.events.clear();
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn last(&self) -> Option<&ImeTraceEvent> {
        self.events.back()
    }

    pub fn resolve_latest_action_source(&mut self, kind: ImeTraceEventKind, source: &str) {
        let Some(event) = self
            .events
            .iter_mut()
            .rev()
            .find(|event| event.kind == kind)
        else {
            return;
        };
        let detail = event
            .payload
            .note
            .as_deref()
            .and_then(|note| note.split_once("; ").map(|(_, detail)| detail));
        event.payload.note = Some(detail.map_or_else(
            || format!("source={source}"),
            |detail| format!("source={source}; {detail}"),
        ));
    }

    pub fn display_rows(&self) -> Vec<String> {
        self.events.iter().map(ToString::to_string).collect()
    }

    pub fn as_json(&self) -> String {
        let mut json = String::from("{\n  \"schema\": \"umark-ime-trace-v1\",\n  \"events\": [");
        for (index, event) in self.events.iter().enumerate() {
            if index > 0 {
                json.push(',');
            }
            json.push_str("\n    {");
            push_json_number(&mut json, "sequence", event.sequence as u128, true);
            push_json_number(&mut json, "elapsed_micros", event.elapsed_micros, true);
            push_json_string(&mut json, "event_kind", event.kind.label(), true);
            push_json_string(
                &mut json,
                "composition_before",
                &event.before.composition_state,
                true,
            );
            push_json_string(
                &mut json,
                "composition_after",
                &event.after.composition_state,
                true,
            );
            push_json_optional_range(
                &mut json,
                "replacement_range_utf16",
                event.payload.requested_utf16_range.as_ref(),
                true,
            );
            push_json_optional_utf8_range(
                &mut json,
                "replacement_range_utf8",
                event.payload.resolved_utf8_range,
                true,
            );
            push_json_number(
                &mut json,
                "replacement_utf8_bytes",
                event.payload.replacement_utf8_bytes as u128,
                true,
            );
            push_json_number(
                &mut json,
                "replacement_utf16_units",
                event.payload.replacement_utf16_units as u128,
                true,
            );
            push_json_optional_string(
                &mut json,
                "replacement_summary_max_24_chars",
                event.payload.replacement_summary.as_deref(),
                true,
            );
            push_json_string(
                &mut json,
                "selection_before_utf8",
                &event.before.selection_utf8,
                true,
            );
            push_json_string(
                &mut json,
                "selection_after_utf8",
                &event.after.selection_utf8,
                true,
            );
            push_json_string(
                &mut json,
                "selection_before_utf16",
                &event.before.selection_utf16,
                true,
            );
            push_json_string(
                &mut json,
                "selection_after_utf16",
                &event.after.selection_utf16,
                true,
            );
            push_json_string(
                &mut json,
                "marked_before_utf8",
                &event.before.marked_utf8,
                true,
            );
            push_json_string(
                &mut json,
                "marked_after_utf8",
                &event.after.marked_utf8,
                true,
            );
            push_json_string(
                &mut json,
                "marked_before_utf16",
                &event.before.marked_utf16,
                true,
            );
            push_json_string(
                &mut json,
                "marked_after_utf16",
                &event.after.marked_utf16,
                true,
            );
            push_json_number(
                &mut json,
                "undo_before",
                event.before.undo_stack as u128,
                true,
            );
            push_json_number(
                &mut json,
                "undo_after",
                event.after.undo_stack as u128,
                true,
            );
            push_json_number(
                &mut json,
                "redo_before",
                event.before.redo_stack as u128,
                true,
            );
            push_json_number(
                &mut json,
                "redo_after",
                event.after.redo_stack as u128,
                true,
            );
            push_json_optional_bounds(
                &mut json,
                "caret_bounds_window",
                event.payload.caret_bounds,
                true,
            );
            push_json_optional_string(&mut json, "note", event.payload.note.as_deref(), false);
            json.push_str("\n    }");
        }
        json.push_str("\n  ]\n}\n");
        json
    }
}

fn text_summary(text: &str) -> String {
    let mut summary: String = text.chars().take(MAX_TEXT_SUMMARY_CHARS).collect();
    if text.chars().count() > MAX_TEXT_SUMMARY_CHARS {
        summary.push('…');
    }
    summary
}

fn format_optional_std_range(range: Option<&Range<usize>>) -> String {
    range.map_or_else(
        || "implicit".to_string(),
        |range| format!("{}..{}", range.start, range.end),
    )
}

fn format_optional_utf8_range(range: Option<Utf8Range>) -> String {
    range.map_or_else(
        || "unresolved".to_string(),
        |range| format!("{}..{}", range.start.get(), range.end.get()),
    )
}

fn push_json_key(json: &mut String, key: &str, _comma: bool) {
    json.push_str("\n      \"");
    json.push_str(key);
    json.push_str("\": ");
}

fn push_json_number(json: &mut String, key: &str, value: u128, comma: bool) {
    push_json_key(json, key, comma);
    json.push_str(&value.to_string());
    if comma {
        json.push(',');
    }
}

fn push_json_string(json: &mut String, key: &str, value: &str, comma: bool) {
    push_json_key(json, key, comma);
    push_escaped_json_string(json, value);
    if comma {
        json.push(',');
    }
}

fn push_json_optional_string(json: &mut String, key: &str, value: Option<&str>, comma: bool) {
    push_json_key(json, key, comma);
    if let Some(value) = value {
        push_escaped_json_string(json, value);
    } else {
        json.push_str("null");
    }
    if comma {
        json.push(',');
    }
}

fn push_json_optional_range(
    json: &mut String,
    key: &str,
    range: Option<&Range<usize>>,
    comma: bool,
) {
    push_json_key(json, key, comma);
    if let Some(range) = range {
        json.push_str(&format!("[{}, {}]", range.start, range.end));
    } else {
        json.push_str("null");
    }
    if comma {
        json.push(',');
    }
}

fn push_json_optional_utf8_range(
    json: &mut String,
    key: &str,
    range: Option<Utf8Range>,
    comma: bool,
) {
    push_json_key(json, key, comma);
    if let Some(range) = range {
        json.push_str(&format!("[{}, {}]", range.start.get(), range.end.get()));
    } else {
        json.push_str("null");
    }
    if comma {
        json.push(',');
    }
}

fn push_json_optional_bounds(
    json: &mut String,
    key: &str,
    bounds: Option<Bounds<Pixels>>,
    comma: bool,
) {
    push_json_key(json, key, comma);
    if let Some(bounds) = bounds {
        json.push_str(&format!(
            "{{\"x\": {:.3}, \"y\": {:.3}, \"width\": {:.3}, \"height\": {:.3}}}",
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ));
    } else {
        json.push_str("null");
    }
    if comma {
        json.push(',');
    }
}

fn push_escaped_json_string(json: &mut String, value: &str) {
    json.push('"');
    for character in value.chars() {
        match character {
            '"' => json.push_str("\\\""),
            '\\' => json.push_str("\\\\"),
            '\n' => json.push_str("\\n"),
            '\r' => json.push_str("\\r"),
            '\t' => json.push_str("\\t"),
            character if character.is_control() => {
                json.push_str(&format!("\\u{:04x}", u32::from(character)));
            }
            character => json.push(character),
        }
    }
    json.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> ImeTraceSnapshot {
        ImeTraceSnapshot {
            composition_state: "Idle".to_string(),
            selection_utf8: "0..0".to_string(),
            selection_utf16: "0..0".to_string(),
            marked_utf8: "None".to_string(),
            marked_utf16: "None".to_string(),
            undo_stack: 0,
            redo_stack: 0,
        }
    }

    #[test]
    fn trace_ring_retains_only_latest_hundred_events() {
        let mut trace = ImeTrace::default();
        for _ in 0..105 {
            trace.push(
                ImeTraceEventKind::SelectionRequested,
                snapshot(),
                snapshot(),
                ImeTracePayload::default(),
            );
        }

        assert_eq!(trace.len(), MAX_IME_TRACE_EVENTS);
        assert_eq!(trace.events.front().map(|event| event.sequence), Some(6));
    }

    #[test]
    fn json_contains_lengths_and_only_truncated_replacement_summary() {
        let mut trace = ImeTrace::default();
        let long_text = "abcdefghijklmnopqrstuvwxyz中文";
        trace.push(
            ImeTraceEventKind::ReplaceText,
            snapshot(),
            snapshot(),
            ImeTracePayload::default().with_replacement(long_text),
        );

        let json = trace.as_json();
        assert!(json.contains("\"replacement_utf8_bytes\""));
        assert!(json.contains("abcdefghijklmnopqrstuvwx…"));
        assert!(!json.contains(long_text));
    }

    #[test]
    fn resolving_action_source_updates_metadata_without_reordering_trace() {
        let mut trace = ImeTrace::default();
        trace.push(
            ImeTraceEventKind::Undo,
            snapshot(),
            snapshot(),
            ImeTracePayload {
                note: Some("source=menu; transaction_id=7".to_string()),
                ..ImeTracePayload::default()
            },
        );
        trace.push(
            ImeTraceEventKind::MarkedRangeRequested,
            snapshot(),
            snapshot(),
            ImeTracePayload::default(),
        );

        trace.resolve_latest_action_source(ImeTraceEventKind::Undo, "keyboard");

        assert_eq!(trace.events[0].sequence, 1);
        assert_eq!(trace.events[1].sequence, 2);
        assert_eq!(
            trace.events[0].payload.note.as_deref(),
            Some("source=keyboard; transaction_id=7")
        );
    }
}
