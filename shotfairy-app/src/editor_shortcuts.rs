//! `EditorShortcuts`: one-letter tool keys and the captions of the tool buttons.

use eframe::egui::Key;
use shotfairy_render::mark::EditorTool;

use crate::i18n::text;

pub const TOOLS: [(EditorTool, Key, &str, &str); 11] = [
    (EditorTool::Select, Key::V, "V", "Выбор"),
    (EditorTool::Rectangle, Key::R, "R", "Область"),
    (EditorTool::Arrow, Key::A, "A", "Стрелка"),
    (EditorTool::Line, Key::L, "L", "Линия"),
    (EditorTool::Pen, Key::P, "P", "Карандаш"),
    (EditorTool::Highlight, Key::H, "H", "Маркер"),
    (EditorTool::Text, Key::T, "T", "Текст"),
    (EditorTool::Eraser, Key::E, "E", "Ластик"),
    (EditorTool::Blur, Key::B, "B", "Размыть"),
    (EditorTool::Crop, Key::C, "C", "Обрезать"),
    (EditorTool::Comment, Key::N, "N", "Добавить комментарий"),
];

pub const ACTIONS: [(&str, &str); 8] = [
    ("Ctrl+Z", "Отменить"),
    ("Ctrl+Y", "Повторить"),
    ("Ctrl+S", "Сохранить на компьютер"),
    ("Ctrl+Shift+C", "Копировать снимок"),
    ("Ctrl+C", "Готово"),
    ("Esc", "Отменить снимок"),
    ("Enter", "Закончить заметку"),
    ("Shift+Enter", "Новая строка в заметке"),
];

/// `EditorShortcuts.ToolFor`
pub fn tool_for(key: Key) -> Option<EditorTool> {
    TOOLS.iter().find(|t| t.1 == key).map(|t| t.0)
}

/// `EditorShortcuts.Caption`: "Name (Key)".
pub fn caption(tool: EditorTool) -> String {
    match TOOLS.iter().find(|t| t.0 == tool) {
        Some((_, _, key, name)) => format!("{} ({key})", text(name)),
        None => format!("{tool:?}"),
    }
}
