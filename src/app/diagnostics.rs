use std::ops::Range;

use gpui_kit::base::input::{
    Diagnostic, DiagnosticSeverity, Position, RangeDecoration, RangeDecorationStyle,
};
use waveasm::AssemblyDiagnostic;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SourceError {
    pub(super) span: Range<usize>,
    pub(super) message: String,
}

impl From<&AssemblyDiagnostic> for SourceError {
    fn from(error: &AssemblyDiagnostic) -> Self {
        Self {
            span: error.span.clone(),
            message: error.message.clone(),
        }
    }
}

/// `compiler` names the origin of the errors.
pub(super) fn compiler_diagnostics(
    source: &str,
    errors: &[SourceError],
    compiler: &'static str,
) -> Vec<Diagnostic> {
    let ranges = compiler_error_ranges(source, errors);
    errors
        .iter()
        .zip(ranges)
        .map(|(error, span)| {
            Diagnostic::new(
                editor_position(source, span.start)..editor_position(source, span.end),
                error.message.clone(),
            )
            .with_severity(DiagnosticSeverity::Error)
            .with_source(compiler)
        })
        .collect()
}

pub(super) fn compiler_range_highlights(
    source: &str,
    errors: &[SourceError],
    color: gpui_kit::Hsla,
) -> Vec<RangeDecoration> {
    compiler_error_ranges(source, errors)
        .into_iter()
        .map(|range| {
            RangeDecoration::new(range)
                .with_style(RangeDecorationStyle::Fill)
                .with_color(color)
        })
        .collect()
}

fn compiler_error_ranges(source: &str, errors: &[SourceError]) -> Vec<Range<usize>> {
    errors
        .iter()
        .map(|error| non_empty_error_span(source, error.span.clone()))
        .collect()
}

fn non_empty_error_span(source: &str, span: Range<usize>) -> Range<usize> {
    let start = span.start.min(source.len());
    let end = span.end.min(source.len()).max(start);
    if start < end || source.is_empty() {
        return start..end;
    }

    if let Some(character) = source[start..].chars().next() {
        start..start + character.len_utf8()
    } else {
        source[..start]
            .char_indices()
            .next_back()
            .map_or(start..start, |(previous, character)| {
                previous..previous + character.len_utf8()
            })
    }
}

pub(super) fn editor_position(source: &str, offset: usize) -> Position {
    let prefix = &source[..offset];
    let line = prefix.bytes().filter(|&byte| byte == b'\n').count();
    let line_start = prefix.rfind('\n').map_or(0, |newline| newline + 1);
    Position {
        line: line as u32,
        character: source[line_start..offset].encode_utf16().count() as u32,
    }
}
