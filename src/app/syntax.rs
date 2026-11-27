use std::ops::Range;

use gpui_kit::base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope,
};
use gpui_kit::{Context, HighlightStyle, SharedString, Window};

#[derive(Default)]
pub(super) struct Wave2Highlighter {
    highlights: Vec<(Range<usize>, &'static str)>,
}

impl InputHighlighter for Wave2Highlighter {
    fn language(&self) -> SharedString {
        "wave2".into()
    }

    fn update(
        &mut self,
        _edit: Option<InputEdit>,
        text: &Rope,
        _folding: bool,
        _window: &mut Window,
        _cx: &mut Context<EditorState>,
    ) {
        self.highlights = tokenize(&text.to_string());
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut styles = Vec::new();
        let mut cursor = range.start;

        for (highlight_range, name) in self.highlights.iter().filter(|(highlight_range, _)| {
            highlight_range.start < range.end && highlight_range.end > range.start
        }) {
            let start = highlight_range.start.max(cursor);
            let end = highlight_range.end.min(range.end);
            if cursor < start {
                styles.push((cursor..start, HighlightStyle::default()));
            }
            if start < end {
                styles.push((start..end, resolver.style(name).unwrap_or_default()));
                cursor = end;
            }
        }

        if cursor < range.end {
            styles.push((cursor..range.end, HighlightStyle::default()));
        }
        styles
    }

    fn fold_ranges(&self, _text: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Code,
    Memory,
}

fn tokenize(source: &str) -> Vec<(Range<usize>, &'static str)> {
    let mut highlights = Vec::new();
    let mut section = Section::Code;
    let mut line_start = 0;

    for line in source.split_inclusive('\n') {
        let content = line.strip_suffix('\n').unwrap_or(line);
        tokenize_line(content, line_start, &mut section, &mut highlights);
        line_start += line.len();
    }

    highlights
}

fn tokenize_line(
    line: &str,
    line_start: usize,
    section: &mut Section,
    highlights: &mut Vec<(Range<usize>, &'static str)>,
) {
    let bytes = line.as_bytes();
    let mut offset = 0;
    let mut statement_start = true;
    let mut swizzle_allowed = false;

    while offset < bytes.len() {
        let byte = bytes[offset];
        if byte == b';' || byte == b'#' {
            highlights.push((line_start + offset..line_start + bytes.len(), "comment"));
            break;
        }
        if byte.is_ascii_whitespace() {
            swizzle_allowed = false;
            offset += 1;
            continue;
        }

        if byte == b':' && *section == Section::Code {
            let end = identifier_end(bytes, offset + 1);
            if end > offset + 1 {
                highlights.push((line_start + offset..line_start + end, "label"));
                offset = end;
                swizzle_allowed = false;
                continue;
            }
        }

        if byte == b'.' {
            if let Some((end, declared_section)) = section_declaration(bytes, offset) {
                *section = declared_section;
                highlights.push((line_start + offset..line_start + end, "keyword"));
                statement_start = declared_section == Section::Code;
                offset = end;
                swizzle_allowed = false;
                continue;
            }

            let end = identifier_end(bytes, offset + 1);
            if *section == Section::Code {
                let selector = &line[offset + 1..end];
                if swizzle_allowed && is_swizzle(selector) {
                    highlights.push((line_start + offset..line_start + end, "property"));
                } else if is_selector(selector) {
                    highlights.push((line_start + offset..line_start + end, "operator"));
                }
            }
            swizzle_allowed = false;
            if end > offset + 1 {
                offset = end;
                continue;
            }
        }

        if *section == Section::Memory {
            let end = memory_word_end(bytes, offset);
            if is_u16_hex(&line[offset..end]) {
                highlights.push((line_start + offset..line_start + end, "number"));
            }
            offset = end;
            swizzle_allowed = false;
            continue;
        }

        if byte == b'$' {
            let end = hex_end(bytes, offset + 1);
            highlights.push((
                line_start + offset..line_start + end.max(offset + 1),
                "number",
            ));
            offset = end.max(offset + 1);
            statement_start = false;
            swizzle_allowed = false;
            continue;
        }
        if byte == b'!' {
            let end = hex_end(bytes, offset + 1);
            highlights.push((
                line_start + offset..line_start + end.max(offset + 1),
                "number",
            ));
            offset = end.max(offset + 1);
            statement_start = false;
            swizzle_allowed = false;
            continue;
        }
        if matches!(byte, b'+' | b'[' | b']') {
            highlights.push((line_start + offset..line_start + offset + 1, "operator"));
            offset += 1;
            statement_start = false;
            swizzle_allowed = false;
            continue;
        }
        if byte.is_ascii_digit() {
            let end = digit_end(bytes, offset);
            highlights.push((line_start + offset..line_start + end, "number"));
            offset = end;
            statement_start = false;
            swizzle_allowed = false;
            continue;
        }
        if is_identifier_start(byte) {
            let end = identifier_end(bytes, offset);
            let word = &line[offset..end];
            let register = *section == Section::Code && is_register(word);
            let style = if *section == Section::Code && statement_start && is_instruction(word) {
                Some("keyword")
            } else if register {
                Some("type")
            } else {
                None
            };
            if let Some(style) = style {
                highlights.push((line_start + offset..line_start + end, style));
            }
            statement_start = false;
            swizzle_allowed = register;
            offset = end;
            continue;
        }

        if !byte.is_ascii() {
            offset += line[offset..].chars().next().unwrap().len_utf8();
        } else {
            offset += 1;
        }
        statement_start = false;
        swizzle_allowed = false;
    }
}

fn section_declaration(bytes: &[u8], dot: usize) -> Option<(usize, Section)> {
    let mut name_start = dot + 1;
    while name_start < bytes.len() && bytes[name_start].is_ascii_whitespace() {
        name_start += 1;
    }

    let end = identifier_end(bytes, name_start);
    let section = match &bytes[name_start..end] {
        name if name.eq_ignore_ascii_case(b"memory") => Section::Memory,
        name if name.eq_ignore_ascii_case(b"code") || name.eq_ignore_ascii_case(b"bank") => {
            Section::Code
        }
        _ => return None,
    };
    Some((end, section))
}

fn memory_word_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len()
        && !bytes[end].is_ascii_whitespace()
        && bytes[end] != b';'
        && bytes[end] != b'#'
    {
        end += 1;
    }
    end
}

fn is_u16_hex(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= 4
        && word.bytes().all(|byte| byte.is_ascii_hexdigit())
        && u16::from_str_radix(word, 16).is_ok()
}

fn identifier_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    end
}

fn digit_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    end
}

fn hex_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_hexdigit() {
        end += 1;
    }
    end
}

fn is_identifier_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_register(word: &str) -> bool {
    let Some((prefix, suffix)) = word.split_at_checked(1) else {
        return false;
    };
    matches!(prefix.to_ascii_lowercase().as_str(), "r" | "c")
        && !suffix.is_empty()
        && suffix.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_selector(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(name.as_str(), "h" | "l" | "w") || is_swizzle(&name)
}

fn is_swizzle(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| matches!(byte, b'x' | b'y' | b'z' | b'w'))
}

fn is_instruction(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "mov"
            | "move"
            | "swi"
            | "swizzle"
            | "wmov"
            | "wmove"
            | "wswap"
            | "wadd"
            | "wsub"
            | "add"
            | "adds"
            | "sub"
            | "subs"
            | "eq"
            | "equ"
            | "ne"
            | "neq"
            | "carry"
            | "lt"
            | "gt"
            | "le"
            | "lte"
            | "ge"
            | "gte"
            | "ado"
            | "addo"
            | "addover"
            | "suo"
            | "subo"
            | "subover"
            | "rso"
            | "rsuo"
            | "rsubo"
            | "rsubover"
            | "lsl"
            | "asl"
            | "rol"
            | "asr"
            | "lsr"
            | "ror"
            | "all"
            | "zero"
            | "one"
            | "swp"
            | "swap"
            | "nsrc"
            | "notsrc"
            | "ndst"
            | "notdst"
            | "notdest"
            | "sand"
            | "srcandnotdst"
            | "nsad"
            | "notsrcanddst"
            | "sond"
            | "srcornotdst"
            | "nsod"
            | "notsrcordst"
            | "and"
            | "or"
            | "xor"
            | "nand"
            | "nor"
            | "xnor"
            | "hadd"
            | "mul"
            | "mults"
            | "multisat"
            | "mlo"
            | "multl"
            | "multlow"
            | "mhi"
            | "multh"
            | "multhigh"
            | "div"
            | "divide"
            | "rdiv"
            | "rdivide"
            | "nop"
            | "hlt"
            | "halt"
            | "slp"
            | "sleep"
            | "skip"
            | "skip1"
            | "skip2"
            | "skip3"
            | "skip4"
            | "set"
            | "set1"
            | "set2"
            | "set3"
            | "set4"
            | "jmp"
            | "jump"
            | "je"
            | "jeq"
            | "jc"
            | "jcp"
            | "jne"
            | "jnc"
            | "jcc"
    )
}

#[cfg(test)]
mod tests {
    use super::tokenize;

    fn highlighted_token<'a>(
        source: &'a str,
        highlights: &[(std::ops::Range<usize>, &'static str)],
        token: &str,
    ) -> Option<&'static str> {
        highlights
            .iter()
            .find_map(|(range, style)| (source.get(range.clone()) == Some(token)).then_some(*style))
    }

    #[test]
    fn highlights_wave2_syntax_without_treating_memory_words_as_instructions() {
        let source = "; café\n.memory\nhalt\n0001 # data\n.code\n:start\nADD.W r1.xy, c6, $00ff ; trailing\n!1234\n";
        let highlights = tokenize(source);

        assert_eq!(
            highlighted_token(source, &highlights, ".memory"),
            Some("keyword")
        );
        assert_eq!(
            highlighted_token(source, &highlights, ".code"),
            Some("keyword")
        );
        assert_eq!(
            highlighted_token(source, &highlights, ":start"),
            Some("label")
        );
        assert_eq!(
            highlighted_token(source, &highlights, "ADD"),
            Some("keyword")
        );
        assert_eq!(
            highlighted_token(source, &highlights, ".W"),
            Some("operator")
        );
        assert_eq!(
            highlighted_token(source, &highlights, ".xy"),
            Some("property")
        );
        assert_eq!(highlighted_token(source, &highlights, "r1"), Some("type"));
        assert_eq!(highlighted_token(source, &highlights, "c6"), Some("type"));
        assert_eq!(
            highlighted_token(source, &highlights, "$00ff"),
            Some("number")
        );
        assert_eq!(
            highlighted_token(source, &highlights, "!1234"),
            Some("number")
        );
        assert_eq!(
            highlighted_token(source, &highlights, "; café"),
            Some("comment")
        );
        assert_eq!(
            highlighted_token(source, &highlights, "# data"),
            Some("comment")
        );
        assert_eq!(
            highlights
                .iter()
                .filter(|(_, style)| *style == "keyword")
                .count(),
            3
        );
    }

    #[test]
    fn section_declarations_switch_register_highlighting_on_and_off() {
        let source = ".MEMORY\nr8\n.code mov r1, c6\n.memory\nc7\n";
        let highlights = tokenize(source);

        assert_eq!(
            highlighted_token(source, &highlights, ".MEMORY"),
            Some("keyword")
        );
        assert_eq!(
            highlighted_token(source, &highlights, ".code"),
            Some("keyword")
        );
        assert_eq!(
            highlighted_token(source, &highlights, ".memory"),
            Some("keyword")
        );
        assert_eq!(highlighted_token(source, &highlights, "r8"), None);
        assert_eq!(highlighted_token(source, &highlights, "c7"), Some("number"));
        assert_eq!(highlighted_token(source, &highlights, "r1"), Some("type"));
        assert_eq!(highlighted_token(source, &highlights, "c6"), Some("type"));
    }

    #[test]
    fn bank_section_restores_code_highlighting() {
        let source = ".memory\n0001\n.bank 2\nmov r0, c6\n";
        let highlights = tokenize(source);
        assert_eq!(
            highlighted_token(source, &highlights, ".bank"),
            Some("keyword")
        );
        assert_eq!(
            highlighted_token(source, &highlights, "mov"),
            Some("keyword")
        );
        assert_eq!(highlighted_token(source, &highlights, "r0"), Some("type"));
    }

    #[test]
    fn memory_words_are_whitespace_delimited_u16_hex_values() {
        let source = ".memory\n000b 0005\ncafe ffff\n10000 12xz\n.code\nmov r0, [c7+1]\n";
        let highlights = tokenize(source);

        for value in ["000b", "0005", "cafe", "ffff"] {
            assert_eq!(
                highlighted_token(source, &highlights, value),
                Some("number")
            );
        }
        assert_eq!(highlighted_token(source, &highlights, "10000"), None);
        assert_eq!(highlighted_token(source, &highlights, "12xz"), None);
        assert_eq!(
            highlighted_token(source, &highlights, "mov"),
            Some("keyword")
        );
        assert_eq!(highlighted_token(source, &highlights, "r0"), Some("type"));
        assert_eq!(
            highlighted_token(source, &highlights, "["),
            Some("operator")
        );
        assert_eq!(
            highlighted_token(source, &highlights, "+"),
            Some("operator")
        );
        assert_eq!(
            highlighted_token(source, &highlights, "]"),
            Some("operator")
        );
    }

    #[test]
    fn labels_and_register_swizzles_have_distinct_highlight_categories() {
        let source = ".code\n:FOO\n:fizz\nmov r0.xyzw, c2.zzzz\n";
        let highlights = tokenize(source);

        assert_eq!(
            highlighted_token(source, &highlights, ":FOO"),
            Some("label")
        );
        assert_eq!(
            highlighted_token(source, &highlights, ":fizz"),
            Some("label")
        );
        assert_eq!(
            highlighted_token(source, &highlights, ".xyzw"),
            Some("property")
        );
        assert_eq!(
            highlighted_token(source, &highlights, ".zzzz"),
            Some("property")
        );
    }
}
