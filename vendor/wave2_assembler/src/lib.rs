mod codegen;
mod diag;
mod instruction;
mod lexer;
mod parser;
mod reader;
mod source;

use std::{collections::BTreeMap, ops::Range};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledProgram {
    pub memory: Vec<u16>,
    pub code: Vec<u16>,
    pub source_map: BTreeMap<usize, u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssemblyDiagnostic {
    pub message: String,
    pub formatted_message: String,
    pub span: Range<usize>,
}

pub fn assemble(source: &str) -> Result<AssembledProgram, String> {
    assemble_with_diagnostics(source).map_err(|diagnostics| {
        diagnostics
            .into_iter()
            .map(|diagnostic| diagnostic.formatted_message)
            .collect::<Vec<_>>()
            .join("\n")
    })
}

pub fn assemble_with_diagnostics(
    source: &str,
) -> Result<AssembledProgram, Vec<AssemblyDiagnostic>> {
    let filename = "program.w2s".to_owned();
    let source_info = source::Source::new_from_string(&source.to_owned(), &filename);
    let mut context = diag::Context::new(source_info);
    let mut parser = match parser::Parser::new(source) {
        Ok(parser) => parser,
        Err(diagnostic) => {
            context.add_diag(diagnostic);
            return Err(to_assembly_diagnostics(
                context.formatted_diagnostics_with_spans(),
            ));
        }
    };

    let mut instructions = Vec::new();
    loop {
        match parser.parse_inst(&mut context) {
            Ok(parsed) => {
                if parsed.is_empty() || context.had_errs() {
                    break;
                }
                instructions.extend(parsed);
            }
            Err(diagnostic) => {
                context.add_diag(diagnostic);
                break;
            }
        }
    }

    if context.had_errs() {
        return Err(to_assembly_diagnostics(
            context.formatted_diagnostics_with_spans(),
        ));
    }

    let (code, source_spans) =
        codegen::gen_with_source_map(&instructions).map_err(|diagnostic| {
            vec![AssemblyDiagnostic {
                message: diagnostic.message().to_owned(),
                formatted_message: context.format_diagnostic(&diagnostic),
                span: diagnostic.span().low() as usize..diagnostic.span().high() as usize,
            }]
        })?;
    let mut source_map = BTreeMap::new();
    for (offset, address) in source_spans {
        let line = source.as_bytes()[..offset as usize]
            .iter()
            .filter(|&&byte| byte == b'\n')
            .count();
        source_map.entry(line).or_insert(address);
    }

    Ok(AssembledProgram {
        memory: parse_memory_section(source),
        code,
        source_map,
    })
}

fn to_assembly_diagnostics(
    diagnostics: Vec<(String, String, Range<usize>)>,
) -> Vec<AssemblyDiagnostic> {
    diagnostics
        .into_iter()
        .map(|(formatted_message, message, span)| AssemblyDiagnostic {
            message,
            formatted_message,
            span,
        })
        .collect()
}

fn parse_memory_section(source: &str) -> Vec<u16> {
    let mut memory_lines = Vec::new();
    let mut in_memory = false;

    for line in source.lines() {
        let line = line.trim();
        if line.starts_with(".memory") {
            in_memory = true;
        } else if line.starts_with(".code") {
            in_memory = false;
        } else if in_memory {
            memory_lines.push(line);
        }
    }

    let hex_digits = memory_lines
        .iter()
        .filter_map(|line| line.split(';').next())
        .flat_map(str::chars)
        .filter(char::is_ascii_hexdigit);

    let mut words = Vec::new();
    let mut bytes = Vec::new();
    let mut byte = 0u8;
    let mut nibble_count = 0;
    for digit in hex_digits {
        byte = (byte << 4) | digit.to_digit(16).expect("hex digit") as u8;
        nibble_count += 1;
        if nibble_count == 2 {
            bytes.push(byte);
            byte = 0;
            nibble_count = 0;
        }
    }
    words.extend(
        bytes
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]])),
    );
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_code_lines_to_instruction_addresses() {
        let program = assemble(".code\n:start\nnop\njmp :start\nhalt\n").unwrap();

        assert_eq!(program.source_map.get(&1), Some(&0x0040));
        assert_eq!(program.source_map.get(&2), Some(&0x0040));
        assert_eq!(program.source_map.get(&3), Some(&0x0041));
        assert_eq!(program.source_map.get(&4), Some(&0x0042));
    }
}
