mod codegen;
mod diag;
mod instruction;
mod lexer;
mod parser;
mod reader;
mod source;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledProgram {
    pub memory: Vec<u16>,
    pub code: Vec<u16>,
}

pub fn assemble(source: &str) -> Result<AssembledProgram, String> {
    let filename = "program.w2s".to_owned();
    let source_info = source::Source::new_from_string(&source.to_owned(), &filename);
    let mut context = diag::Context::new(source_info);
    let mut parser = match parser::Parser::new(source) {
        Ok(parser) => parser,
        Err(diagnostic) => {
            context.add_diag(diagnostic);
            return Err(context.formatted_diagnostics().join("\n"));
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
        return Err(context.formatted_diagnostics().join("\n"));
    }

    let code =
        codegen::gen(&instructions).map_err(|diagnostic| context.format_diagnostic(&diagnostic))?;
    Ok(AssembledProgram {
        memory: parse_memory_section(source),
        code,
    })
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
