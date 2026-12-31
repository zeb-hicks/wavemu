//! Compiles Waver to Wave2 assembly, and relates the assembly's rows to Waver rows.

use std::ops::Range;

use waverc::{
    compiler::compile_with_verbosity,
    frontend::{self, Program},
};

use super::diagnostics::SourceError;

/// The stack range which the waverc command line defaults to.
const STACK_START: u16 = 0x0f00;
const STACK_END: u16 = 0x0fff;
/// Copies each statement's source into the assembly as comments.
const SOURCE_COMMENTS: u8 = 2;

#[derive(Debug)]
pub(super) struct WaverOutput {
    pub(super) source: String,
    pub(super) assembly: String,
    /// The Waver rows which each assembly row was generated from.
    lines: Vec<Option<Range<usize>>>,
}

impl WaverOutput {
    pub(super) fn source_rows(&self, assembly_row: usize) -> Option<Range<usize>> {
        self.lines.get(assembly_row).cloned().flatten()
    }
}

pub(super) fn check(source: &str) -> Vec<SourceError> {
    parse(source)
        .and_then(|program| emit(&program, source))
        .err()
        .unwrap_or_default()
}

pub(super) fn compile(source: String) -> Result<WaverOutput, Vec<SourceError>> {
    let program = parse(&source)?;
    let assembly = emit(&program, &source)?;
    let lines = source_lines(&program, &source, &assembly).unwrap_or_default();
    Ok(WaverOutput {
        source,
        assembly,
        lines,
    })
}

fn parse(source: &str) -> Result<Program, Vec<SourceError>> {
    frontend::parse(source).map_err(|errors| errors.into_iter().map(source_error).collect())
}

/// `comments` is the text which the comments are taken from. It has no other effect.
fn emit(program: &Program, comments: &str) -> Result<String, Vec<SourceError>> {
    compile_with_verbosity(program, STACK_START, STACK_END, comments, SOURCE_COMMENTS)
        .map_err(|error| vec![source_error(error)])
}

fn source_error(error: frontend::Diagnostic) -> SourceError {
    SourceError {
        span: error.span.into_range(),
        message: error.message,
    }
}

const FIRST_DIGIT: u8 = b'!';
const BASE: usize = (b'~' - b'!' + 1) as usize;

/// The compiler has no source map, but it copies comments from whatever text it is given.
/// This compiles again with each source line overwritten by a digit of its own number, once
/// for each digit, and reads the numbers back from the comments.
///
/// Returns `None` if the assembly is not the same each time apart from its comments.
fn source_lines(
    program: &Program,
    source: &str,
    assembly: &str,
) -> Option<Vec<Option<Range<usize>>>> {
    let rows: Vec<&str> = assembly.lines().collect();
    // The Waver row in each comment. Rows of other kinds, and comments which the compiler
    // words itself, have none.
    let mut comments = vec![Some(0); rows.len()];
    let last_line = source.split('\n').count() - 1;
    let mut place = 1;
    loop {
        let numbered = emit(program, &number_lines(source, place)).ok()?;
        let numbered: Vec<&str> = numbered.lines().collect();
        if numbered.len() != rows.len() {
            return None;
        }
        for ((row, numbered), line) in rows.iter().zip(numbered).zip(&mut comments) {
            if !row.starts_with(';') {
                if *row != numbered {
                    return None;
                }
                *line = None;
                continue;
            }
            *line = line
                .zip(digit(numbered))
                .map(|(line, digit)| line + digit * place);
        }
        place *= BASE;
        if place > last_line {
            break;
        }
    }

    let mut current: Option<Range<usize>> = None;
    let mut after_comment = false;
    Some(
        rows.iter()
            .zip(comments)
            .map(|(row, line)| {
                if !row.starts_with(';') {
                    after_comment = false;
                    return current.clone();
                }
                current = match (line, current.take()) {
                    // A statement over several lines has a comment for each.
                    (Some(line), Some(rows)) if after_comment && rows.end == line => {
                        Some(rows.start..line + 1)
                    }
                    (Some(line), _) => Some(line..line + 1),
                    // An empty line inside a statement has no room for a digit.
                    (None, Some(rows)) if after_comment && row.trim_end() == ";" => {
                        Some(rows.start..rows.end + 1)
                    }
                    (None, _) => None,
                };
                after_comment = true;
                None
            })
            .collect(),
    )
}

/// Fills each line with the digit of its number at `place`, keeping every byte offset.
fn number_lines(source: &str, place: usize) -> String {
    let mut line = 0;
    source
        .bytes()
        .map(|byte| {
            if byte == b'\n' {
                line += 1;
                '\n'
            } else {
                char::from(FIRST_DIGIT + (line / place % BASE) as u8)
            }
        })
        .collect()
}

fn digit(comment: &str) -> Option<usize> {
    let digits = comment.strip_prefix("; ")?.as_bytes();
    let (&first, rest) = digits.split_first()?;
    rest.iter()
        .all(|&byte| byte == first)
        .then(|| usize::from(first - FIRST_DIGIT))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../../examples/sample.wvr");

    /// The Waver rows of every assembly row containing `text`.
    fn rows_of(output: &WaverOutput, text: &str) -> Vec<Option<Range<usize>>> {
        output
            .assembly
            .lines()
            .enumerate()
            .filter(|(_, line)| !line.starts_with(';') && line.contains(text))
            .map(|(row, _)| output.source_rows(row))
            .collect()
    }

    fn mapped_rows(output: &WaverOutput) -> Vec<Range<usize>> {
        let mut rows: Vec<_> = output.lines.iter().flatten().cloned().collect();
        rows.dedup();
        rows
    }

    #[test]
    fn sample_compiles_to_a_program_which_fits() {
        assert!(check(SAMPLE).is_empty());
        let output = compile(SAMPLE.to_owned()).unwrap();
        let program = waveasm::assemble(&output.assembly).unwrap();
        crate::app::validate_program(&program).unwrap();
        assert!(output.assembly.contains("; hue += 1;"));
        let hue = SAMPLE
            .lines()
            .position(|line| line.contains("hue += 1"))
            .unwrap();
        assert!(mapped_rows(&output).contains(&(hue..hue + 1)));
    }

    #[test]
    fn repeated_and_commented_out_statements_keep_their_own_rows() {
        let source = "entry {\n// store(0x900, 1);\nstore(0x900, 1);\n/* é store(0x900, 1); */\nstore(0x900, 1);\n}\n";
        let output = compile(source.to_owned()).unwrap();
        assert_eq!(mapped_rows(&output), [0..1, 2..3, 4..5]);
    }

    #[test]
    fn statements_over_several_lines_map_to_all_of_them() {
        let source = "entry {\n    store(\n        0x900,\n\n        load(0x901));\n}\n";
        let output = compile(source.to_owned()).unwrap();
        assert_eq!(mapped_rows(&output), [0..1, 1..5]);
    }

    #[test]
    fn code_after_a_construct_ends_is_not_mapped() {
        let source = "entry {\nloop {\nif load(0x900) {\nstore(0x901, 1);\n}\n}\n}\n";
        let output = compile(source.to_owned()).unwrap();
        assert_eq!(rows_of(&output, "jmp :L0"), [None]);
    }

    #[test]
    fn banked_programs_and_large_line_numbers_are_mapped() {
        let mut source = "\n".repeat(BASE * 2);
        source.push_str("entry {\n");
        for value in 0..200 {
            source.push_str(&format!("store(0x900, load({value}));\n"));
        }
        source.push('}');
        let output = compile(source).unwrap();
        assert!(output.assembly.contains(".bank 1"));
        let first = BASE * 2;
        let expected: Vec<_> = (first..=first + 200).map(|row| row..row + 1).collect();
        let mut rows = mapped_rows(&output);
        rows.dedup();
        assert_eq!(rows, expected);
    }

    #[test]
    fn errors_have_spans() {
        for (source, text) in [
            ("entry { missing(); }", "missing()"),
            ("entry { let x = ; }", ";"),
        ] {
            let errors = check(source);
            assert_eq!(&source[errors[0].span.clone()], text);
            assert!(!errors[0].message.is_empty());
            assert_eq!(compile(source.to_owned()).unwrap_err(), errors);
        }
    }
}
