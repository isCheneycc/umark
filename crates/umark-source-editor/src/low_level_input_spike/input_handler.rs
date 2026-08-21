use std::ops::Range;

use gpui::{Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window};

use super::{
    LowLevelInputSpike,
    buffer::SpikeBufferError,
    composition::CompositionOutcome,
    geometry::range_bounds,
    offset::{Utf8Range, Utf16Range, utf8_to_utf16, utf16_range_to_utf8},
    trace::{ImeTraceEventKind, ImeTracePayload},
    transaction::SpikeEditKind,
};

const EVIDENCE_BACKED_CANCEL_NOTE: &str = "Evidence-backed composition cancellation: empty marked update while active composition; original fragment and Selection restored; no Undo transaction created";

impl EntityInputHandler for LowLevelInputSpike {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let before = self.trace_snapshot();
        let requested = range_utf16.clone();
        let resolved: Result<Utf8Range, SpikeBufferError> =
            Utf16Range::from_std(range_utf16.clone())
                .map_err(Into::into)
                .and_then(|range| {
                    utf16_range_to_utf8(self.buffer.text(), range).map_err(Into::into)
                });
        let result = Utf16Range::from_std(range_utf16)
            .map_err(Into::into)
            .and_then(|range| self.buffer.text_for_utf16_range(range));
        let mut payload = ImeTracePayload {
            requested_utf16_range: Some(requested),
            resolved_utf8_range: resolved.ok(),
            ..ImeTracePayload::default()
        };
        let output = match result {
            Ok((actual, text)) => {
                adjusted_range.replace(actual.as_std());
                Some(text)
            }
            Err(error) => {
                payload.note = Some(format!("Rejected: {error}"));
                self.record_error("text_for_range", error);
                None
            }
        };
        self.record_trace(ImeTraceEventKind::TextRequested, before, payload);
        cx.notify();
        output
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let before = self.trace_snapshot();
        let result = match self.buffer.selection_utf16() {
            Ok((range, reversed)) => Some(UTF16Selection {
                range: range.as_std(),
                reversed,
            }),
            Err(error) => {
                self.record_error("selected_text_range", error);
                None
            }
        };
        self.record_trace(
            ImeTraceEventKind::SelectionRequested,
            before,
            ImeTracePayload::default(),
        );
        cx.notify();
        result
    }

    fn marked_text_range(&self, _: &mut Window, cx: &mut Context<Self>) -> Option<Range<usize>> {
        let before = self.trace_snapshot();
        let (result, note) = match self.buffer.marked_range_utf16() {
            Ok(range) => (range.map(Utf16Range::as_std), None),
            Err(error) => {
                let message = format!("Rejected: {error}");
                eprintln!("Umark low-level input Spike marked range error: {error}");
                (None, Some(message))
            }
        };
        self.record_trace(
            ImeTraceEventKind::MarkedRangeRequested,
            before,
            ImeTracePayload {
                note,
                ..ImeTracePayload::default()
            },
        );
        cx.notify();
        result
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let before = self.trace_snapshot();
        self.last_ime_requested_range = None;
        let mut payload = ImeTracePayload {
            resolved_utf8_range: self.buffer.marked_range(),
            ..ImeTracePayload::default()
        };
        match self.buffer.unmark_composition() {
            Ok(Some(CompositionOutcome::AmbiguousTermination)) => {
                let message = "Ambiguous composition termination: public unmark_text has no commit/cancel intent; no Undo transaction was created"
                    .to_string();
                payload.note = Some(message.clone());
                self.last_error = Some(message);
            }
            Ok(None) => {
                payload.note = Some("No active composition".to_string());
                self.last_error = None;
            }
            Ok(Some(
                CompositionOutcome::Updated
                | CompositionOutcome::Cancelled
                | CompositionOutcome::IgnoredNoActiveComposition,
            )) => {
                let message = "unmark_text returned an impossible composition outcome".to_string();
                eprintln!("Umark low-level input Spike error: {message}");
                payload.note = Some(message.clone());
                self.last_error = Some(message);
            }
            Err(error) => {
                payload.note = Some(format!("Rejected: {error}"));
                self.record_error("unmark_text", error);
            }
        }
        self.record_trace(ImeTraceEventKind::UnmarkText, before, payload);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.trace_snapshot();
        self.last_ime_requested_range = None;
        let resolved = self.resolve_requested_range(range_utf16.as_ref());
        let explicit = range_utf16.clone().map(Utf16Range::from_std).transpose();
        let result = explicit
            .map_err(Into::into)
            .and_then(|range| self.buffer.replace_committed(range, text));
        let mut payload = ImeTracePayload {
            requested_utf16_range: range_utf16,
            resolved_utf8_range: resolved.ok(),
            ..ImeTracePayload::default()
        }
        .with_replacement(text);

        match result {
            Ok(transaction) => {
                payload.note = Some(if transaction.kind == SpikeEditKind::CompositionCommit {
                    format!("Composition commit transaction {}", transaction.id)
                } else {
                    format!("Committed edit transaction {}", transaction.id)
                });
                self.last_error = None;
            }
            Err(error) => {
                payload.note = Some(format!("Rejected: {error}"));
                self.record_error("replace_text_in_range", error);
            }
        }
        self.record_trace(ImeTraceEventKind::ReplaceText, before, payload);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.trace_snapshot();
        self.last_ime_requested_range = None;
        let resolved = self.resolve_requested_range(range_utf16.as_ref());
        let requested = range_utf16.clone().map(Utf16Range::from_std).transpose();
        let selected = new_selected_range
            .clone()
            .map(Utf16Range::from_std)
            .transpose();
        let result = requested
            .map_err(Into::into)
            .and_then(|range| {
                selected
                    .map_err(Into::into)
                    .map(|selected| (range, selected))
            })
            .and_then(|(range, selected)| self.buffer.replace_and_mark(range, new_text, selected));
        let mut payload = ImeTracePayload {
            requested_utf16_range: range_utf16,
            resolved_utf8_range: resolved.ok(),
            note: new_selected_range.map(|range| {
                format!(
                    "Relative marked selection {}..{} UTF-16",
                    range.start, range.end
                )
            }),
            ..ImeTracePayload::default()
        }
        .with_replacement(new_text);

        match result {
            Ok(CompositionOutcome::Updated) => {
                self.last_error = None;
            }
            Ok(CompositionOutcome::Cancelled) => {
                payload.note = Some(EVIDENCE_BACKED_CANCEL_NOTE.to_string());
                self.last_error = None;
            }
            Ok(CompositionOutcome::IgnoredNoActiveComposition) => {
                payload.note = Some(
                    "Ignored empty marked update: no active composition; text, Selection, and history unchanged"
                        .to_string(),
                );
                self.last_error = None;
            }
            Ok(CompositionOutcome::AmbiguousTermination) => {
                let message =
                    "marked callback returned an impossible ambiguous composition outcome"
                        .to_string();
                eprintln!("Umark low-level input Spike error: {message}");
                payload.note = Some(message.clone());
                self.last_error = Some(message);
            }
            Err(error) => {
                payload.note = Some(format!("Rejected: {error}"));
                self.record_error("replace_and_mark_text_in_range", error);
            }
        }
        self.record_trace(ImeTraceEventKind::ReplaceAndMarkText, before, payload);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let before = self.trace_snapshot();
        let requested = range_utf16.clone();
        let resolved: Result<Utf8Range, SpikeBufferError> = Utf16Range::from_std(range_utf16)
            .map_err(Into::into)
            .and_then(|range| utf16_range_to_utf8(self.buffer.text(), range).map_err(Into::into));
        let mut payload = ImeTracePayload {
            requested_utf16_range: Some(requested),
            resolved_utf8_range: resolved.as_ref().ok().copied(),
            ..ImeTracePayload::default()
        };
        let bounds = match resolved {
            Ok(range) => match range_bounds(&self.last_layout, range) {
                Some(bounds) => {
                    self.last_ime_requested_range = Some(range);
                    self.last_caret_bounds = Some(bounds);
                    payload.caret_bounds = Some(bounds);
                    Some(bounds)
                }
                None => {
                    let message = "bounds_for_range: shaped layout is unavailable".to_string();
                    eprintln!("Umark low-level input Spike error: {message}");
                    payload.note = Some(message.clone());
                    self.last_error = Some(message);
                    None
                }
            },
            Err(error) => {
                payload.note = Some(format!("Rejected: {error}"));
                self.record_error("bounds_for_range", error);
                None
            }
        };
        self.record_trace(ImeTraceEventKind::BoundsRequested, before, payload);
        cx.notify();
        bounds
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let before = self.trace_snapshot();
        let mut payload = ImeTracePayload::default();
        let result = match self.caret_for_point(point) {
            Some(offset) => match utf8_to_utf16(self.buffer.text(), offset) {
                Ok(offset) => Some(offset.get()),
                Err(error) => {
                    payload.note = Some(format!("Rejected: {error}"));
                    self.record_error("character_index_for_point", error.into());
                    None
                }
            },
            None => {
                let message = "character_index_for_point: shaped layout is unavailable".to_string();
                eprintln!("Umark low-level input Spike error: {message}");
                payload.note = Some(message.clone());
                self.last_error = Some(message);
                None
            }
        };
        self.record_trace(ImeTraceEventKind::PointIndexRequested, before, payload);
        cx.notify();
        result
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.trace_snapshot();
        self.last_ime_requested_range = None;
        let requested = range_utf16.clone();
        let resolved: Result<Utf8Range, SpikeBufferError> =
            Utf16Range::from_std(range_utf16.clone())
                .map_err(Into::into)
                .and_then(|range| {
                    utf16_range_to_utf8(self.buffer.text(), range).map_err(Into::into)
                });
        let result = Utf16Range::from_std(range_utf16)
            .map_err(Into::into)
            .and_then(|range| self.buffer.set_selection_utf16(range, false));
        let mut payload = ImeTracePayload {
            requested_utf16_range: Some(requested),
            resolved_utf8_range: resolved.ok(),
            ..ImeTracePayload::default()
        };
        if let Err(error) = result {
            payload.note = Some(format!("Rejected: {error}"));
            self.record_error("set_selected_text_range", error);
        } else {
            self.last_error = None;
        }
        self.record_trace(ImeTraceEventKind::SelectionUpdated, before, payload);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.buffer.utf16_units())
    }
}

impl LowLevelInputSpike {
    fn resolve_requested_range(
        &self,
        requested: Option<&Range<usize>>,
    ) -> Result<Utf8Range, super::buffer::SpikeBufferError> {
        match requested {
            Some(range) => {
                let range = Utf16Range::from_std(range.clone())?;
                utf16_range_to_utf8(self.buffer.text(), range).map_err(Into::into)
            }
            None => Ok(self
                .buffer
                .marked_range()
                .or_else(|| self.buffer.composition_range())
                .unwrap_or_else(|| self.buffer.selection().ordered_range())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::low_level_input_spike::trace::{ImeTrace, ImeTraceSnapshot};

    fn snapshot(
        state: &str,
        selection: &str,
        marked: &str,
        undo: usize,
        redo: usize,
    ) -> ImeTraceSnapshot {
        ImeTraceSnapshot {
            composition_state: state.to_string(),
            selection_utf8: selection.to_string(),
            selection_utf16: selection.to_string(),
            marked_utf8: marked.to_string(),
            marked_utf16: marked.to_string(),
            undo_stack: undo,
            redo_stack: redo,
        }
    }

    #[test]
    fn evidence_backed_cancel_trace_keeps_v1_order_state_and_privacy() {
        let mut trace = ImeTrace::default();
        trace.push(
            ImeTraceEventKind::ReplaceAndMarkText,
            snapshot("Marked", "20..20", "12..20", 2, 1),
            snapshot("Cancelled", "12..19", "None", 2, 1),
            ImeTracePayload {
                note: Some(EVIDENCE_BACKED_CANCEL_NOTE.to_string()),
                ..ImeTracePayload::default()
            },
        );
        trace.push(
            ImeTraceEventKind::MarkedRangeRequested,
            snapshot("Cancelled", "12..19", "None", 2, 1),
            snapshot("Cancelled", "12..19", "None", 2, 1),
            ImeTracePayload::default(),
        );

        let json = trace.as_json();
        assert!(json.contains("\"schema\": \"umark-ime-trace-v1\""));
        assert!(json.contains("\"composition_before\": \"Marked\""));
        assert!(json.contains("\"composition_after\": \"Cancelled\""));
        assert!(json.contains("\"marked_before_utf8\": \"12..20\""));
        assert!(json.contains("\"marked_after_utf8\": \"None\""));
        assert!(json.contains("\"selection_after_utf8\": \"12..19\""));
        assert!(json.contains("\"undo_before\": 2"));
        assert!(json.contains("\"undo_after\": 2"));
        assert!(json.contains("\"redo_before\": 1"));
        assert!(json.contains("\"redo_after\": 1"));
        assert!(json.contains(EVIDENCE_BACKED_CANCEL_NOTE));
        assert!(!json.contains("modeled-only cancel"));
        assert!(!json.contains("English 中文 input test"));
        let cancel_index = json.find("replace_and_mark_text");
        let request_index = json.find("marked_range_requested");
        assert!(matches!(
            (cancel_index, request_index),
            (Some(cancel), Some(request)) if cancel < request
        ));
    }
}
