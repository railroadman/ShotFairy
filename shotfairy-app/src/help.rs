//! The "Горячие клавиши" help sheet: global shortcuts from the settings plus the editor keys.

use shotfairy_core::hotkeys::{self, DEFAULT_CAPTURE_ID, DEFAULT_FULLSCREEN_SAVE_ID, DEFAULT_NEW_SERIES_ID};
use shotfairy_infra::settings::HotkeySettings;

use crate::editor_shortcuts::TOOLS;
use crate::i18n::text;

/// Editor keys handled by `OverlayEditor::keys` and the surface (besides the tool letters).
pub const EDITOR_ACTIONS: [(&str, &str); 10] = [
    ("Ctrl+Z", "Отменить"),
    ("Ctrl+Y", "Повторить"),
    ("Enter", "Готово"),
    ("Ctrl+C", "Готово"),
    ("Esc", "Отменить снимок"),
    ("Delete", "Удалить выделенную аннотацию"),
    ("Ctrl+колесо мыши", "Масштаб"),
    ("Колесо мыши", "Прокрутка при увеличении"),
    ("Shift+колесо мыши", "Прокрутка по горизонтали"),
    ("Пробел+перетаскивание", "Сдвиг изображения"),
];

pub struct Section {
    pub title: String,
    pub rows: Vec<(String, String)>,
}

/// Sections of the help sheet for the current settings, in display order.
pub fn sections(settings: &HotkeySettings) -> Vec<Section> {
    let mut global = Vec::new();
    if settings.capture_enabled {
        global.push((hotkeys::find(&settings.capture_id, DEFAULT_CAPTURE_ID).label, text("Новый снимок")));
    }
    if settings.fullscreen_save_enabled {
        global.push((hotkeys::find(&settings.fullscreen_save_id, DEFAULT_FULLSCREEN_SAVE_ID).label, text("Сохранить весь экран")));
    }
    if settings.new_series_enabled {
        global.push((hotkeys::find(&settings.new_series_id, DEFAULT_NEW_SERIES_ID).label, text("Новая серия")));
    }
    global.push(("Ctrl + V".to_owned(), text("Вставить подготовленный пакет в целевое окно")));
    vec![
        Section { title: text("Глобальные"), rows: global },
        Section {
            title: text("Редактор: инструменты"),
            rows: TOOLS.iter().map(|(_, _, key, name)| ((*key).to_owned(), text(name))).collect(),
        },
        Section {
            title: text("Редактор: действия"),
            rows: EDITOR_ACTIONS.iter().map(|(keys, action)| (text(keys), text(action))).collect(),
        },
    ]
}
