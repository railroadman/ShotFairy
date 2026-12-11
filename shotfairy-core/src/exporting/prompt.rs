//! `PromptWords` and `PromptGenerator`.

use std::collections::HashMap;

use super::{has_content, label_for_index, labels_for_noted_annotations};
use crate::error::CoreResult;
use crate::models::{CaptureKind, ShotFairySession};
use crate::validation;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptWords {
    pub capture: &'static str,
    pub global_note: &'static str,
    pub capture_comment: &'static str,
    pub on_region: &'static str,
    pub fullscreen: &'static str,
}

impl PromptWords {
    pub const RUSSIAN: PromptWords = PromptWords {
        capture: "Снимок",
        global_note: "Общее пожелание",
        capture_comment: "Комментарий к снимку",
        on_region: "к области",
        fullscreen: "весь экран",
    };

    pub const ENGLISH: PromptWords = PromptWords {
        capture: "Capture",
        global_note: "General note",
        capture_comment: "Capture comment",
        on_region: "on region",
        fullscreen: "whole screen",
    };

    pub const GERMAN: PromptWords = PromptWords {
        capture: "Aufnahme",
        global_note: "Allgemeiner Hinweis",
        capture_comment: "Kommentar zur Aufnahme",
        on_region: "zum Bereich",
        fullscreen: "gesamter Bildschirm",
    };

    pub const SPANISH: PromptWords = PromptWords {
        capture: "Captura",
        global_note: "Nota general",
        capture_comment: "Comentario de la captura",
        on_region: "sobre la zona",
        fullscreen: "pantalla completa",
    };

    pub const FRENCH: PromptWords = PromptWords {
        capture: "Capture",
        global_note: "Remarque générale",
        capture_comment: "Commentaire de la capture",
        on_region: "sur la zone",
        fullscreen: "écran entier",
    };

    pub const ITALIAN: PromptWords = PromptWords {
        capture: "Cattura",
        global_note: "Nota generale",
        capture_comment: "Commento alla cattura",
        on_region: "sull'area",
        fullscreen: "schermo intero",
    };

    pub const POLISH: PromptWords = PromptWords {
        capture: "Zrzut",
        global_note: "Uwaga ogólna",
        capture_comment: "Komentarz do zrzutu",
        on_region: "do obszaru",
        fullscreen: "cały ekran",
    };

    pub const PORTUGUESE: PromptWords = PromptWords {
        capture: "Captura",
        global_note: "Observação geral",
        capture_comment: "Comentário da captura",
        on_region: "na área",
        fullscreen: "tela inteira",
    };

    pub const TURKISH: PromptWords = PromptWords {
        capture: "Görüntü",
        global_note: "Genel not",
        capture_comment: "Görüntü yorumu",
        on_region: "ilgili alan",
        fullscreen: "tüm ekran",
    };

    /// The words for a UI language code; unknown codes are Russian.
    pub fn for_language(language: Option<&str>) -> &'static PromptWords {
        match language {
            Some("en") => &Self::ENGLISH,
            Some("de") => &Self::GERMAN,
            Some("es") => &Self::SPANISH,
            Some("fr") => &Self::FRENCH,
            Some("it") => &Self::ITALIAN,
            Some("pl") => &Self::POLISH,
            Some("pt-BR") => &Self::PORTUGUESE,
            Some("tr") => &Self::TURKISH,
            _ => &Self::RUSSIAN,
        }
    }
}

pub struct PromptGenerator<'a> {
    single_capture_label: Option<&'a str>,
    words: &'a PromptWords,
}

impl<'a> PromptGenerator<'a> {
    pub fn new(single_capture_label: Option<&'a str>, words: Option<&'a PromptWords>) -> Self {
        Self { single_capture_label, words: words.unwrap_or(&PromptWords::RUSSIAN) }
    }

    pub fn generate(&self, session: &ShotFairySession) -> CoreResult<String> {
        validation::validate(session)?;
        let mut blocks: Vec<String> = Vec::new();
        if has_content(&session.global_note) {
            blocks.push(format!("{}:\n{}", self.words.global_note, session.global_note));
        }
        for (index, capture) in session.captures.iter().enumerate() {
            let label = match self.single_capture_label {
                Some(single) if session.captures.len() == 1 => single.to_owned(),
                _ => label_for_index(index),
            };
            let labeled = labels_for_noted_annotations(&label, capture);
            let title = if has_content(&capture.title) {
                Some(capture.title.as_str())
            } else {
                self.kind_title(capture.kind)
            };
            let has_title = title.is_some_and(has_content);
            if !has_title && !has_content(&capture.note) && labeled.is_empty() {
                continue;
            }
            let mut text = format!("{} {}", self.words.capture, label);
            if has_title {
                text.push_str(" — ");
                text.push_str(title.unwrap());
            }
            text.push('.');
            if has_content(&capture.note) {
                text.push('\n');
                text.push_str(self.words.capture_comment);
                text.push_str(":\n");
                text.push_str(&capture.note);
            }
            let by_id: HashMap<_, _> =
                labeled.iter().map(|item| (item.annotation.id, item.display_label.as_str())).collect();
            for item in &labeled {
                text.push('\n');
                text.push_str(&item.display_label);
                text.push_str(": ");
                text.push_str(&item.annotation.note);
                if let Some(parent) = item.annotation.parent_annotation_id {
                    if let Some(parent_label) = by_id.get(&parent).filter(|label| !label.is_empty()) {
                        text.push_str(" (");
                        text.push_str(self.words.on_region);
                        text.push(' ');
                        text.push_str(parent_label);
                        text.push(')');
                    }
                }
            }
            blocks.push(text);
        }
        Ok(blocks.join("\n\n"))
    }

    fn kind_title(&self, kind: CaptureKind) -> Option<&'a str> {
        (kind == CaptureKind::Fullscreen).then_some(self.words.fullscreen)
    }
}
