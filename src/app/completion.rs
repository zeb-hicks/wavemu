//! Offers waverc's completions in the Waver editor.

use gpui_kit::base::input::{CompletionProvider, Rope};
use gpui_kit::{App, Result, Task, Window};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit,
    Documentation, Range, TextEdit,
};
use waverc::completion::{CompletionKind, Signature, ValueType, complete};

use super::diagnostics::editor_position;

pub(super) struct WaverCompletions;

impl CompletionProvider for WaverCompletions {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let source = text.to_string();
        cx.background_executor()
            .spawn(async move { Ok(CompletionResponse::Array(items(&source, offset))) })
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        let mut characters = new_text.chars();
        matches!(
            (characters.next(), characters.next()),
            (Some(character), None)
                if character.is_ascii_alphanumeric() || matches!(character, '_' | '.')
        )
    }
}

fn items(source: &str, offset: usize) -> Vec<CompletionItem> {
    let Ok(result) = complete(source, offset) else {
        return Vec::new();
    };
    result
        .items
        .into_iter()
        // Accepting what is already typed would only get in the way of Enter.
        .filter(|item| source.get(item.replacement.clone()) != Some(item.insert_text.as_str()))
        .enumerate()
        .map(|(index, item)| CompletionItem {
            detail: item
                .signature
                .as_ref()
                .map(signature)
                .or_else(|| item.ty.as_ref().map(type_name)),
            label: item.label,
            kind: Some(match item.kind {
                CompletionKind::Local | CompletionKind::Parameter => CompletionItemKind::VARIABLE,
                CompletionKind::Constant => CompletionItemKind::CONSTANT,
                CompletionKind::Function | CompletionKind::Builtin => CompletionItemKind::FUNCTION,
                CompletionKind::Type => CompletionItemKind::CLASS,
                CompletionKind::Keyword => CompletionItemKind::KEYWORD,
                CompletionKind::Literal => CompletionItemKind::VALUE,
                CompletionKind::Swizzle => CompletionItemKind::FIELD,
            }),
            documentation: item.documentation.map(Documentation::String),
            // The compiler ranks items by how well their type fits.
            sort_text: Some(format!("{index:04}")),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                range: Range {
                    start: editor_position(source, item.replacement.start),
                    end: editor_position(source, item.replacement.end),
                },
                new_text: item.insert_text,
            })),
            ..Default::default()
        })
        .collect()
}

fn signature(signature: &Signature) -> String {
    let parameters = signature
        .parameters
        .iter()
        .map(|parameter| match &parameter.ty {
            Some(ty) => format!("{}: {}", parameter.name, type_name(ty)),
            None => parameter.name.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    match &signature.return_type {
        None | Some(ValueType::Unit) => format!("({parameters})"),
        Some(ty) => format!("({parameters}) -> {}", type_name(ty)),
    }
}

fn type_name(ty: &ValueType) -> String {
    match ty {
        ValueType::Word => "word".to_owned(),
        ValueType::Vector(width) => format!("vec{width}"),
        ValueType::List(length) => format!("list[{length}]"),
        ValueType::Unit => "()".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_types::Position;

    fn complete_at_cursor(source: &str) -> Vec<CompletionItem> {
        let offset = source.find('|').unwrap();
        items(&source.replace('|', ""), offset)
    }

    #[test]
    fn edits_replace_the_word_at_utf16_positions() {
        let items = complete_at_cursor("entry {\n/* 😀 */ sto| }");
        let store = items.iter().find(|item| item.label == "store").unwrap();
        assert_eq!(store.detail.as_deref(), Some("(addr: word, value: word)"));
        assert!(store.documentation.is_some());
        let Some(CompletionTextEdit::Edit(edit)) = &store.text_edit else {
            panic!("expected an edit");
        };
        assert_eq!(edit.new_text, "store");
        assert_eq!(edit.range.start, Position::new(1, 9));
        assert_eq!(edit.range.end, Position::new(1, 12));
    }

    #[test]
    fn swizzles_are_offered_after_a_dot_and_comments_are_left_alone() {
        let items = complete_at_cursor("entry { let v = (1, 2); let x = v.|; }");
        assert!(items.iter().any(|item| item.label == "yx"));
        assert!(items.iter().all(|item| !item.label.contains('z')));
        assert!(complete_at_cursor("entry { // sto|\n}").is_empty());
    }

    #[test]
    fn a_finished_word_is_not_offered_again() {
        let items = complete_at_cursor("entry { store| }");
        assert!(items.iter().all(|item| item.label != "store"));
    }
}
