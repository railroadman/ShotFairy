use std::collections::BTreeSet;

use shotfairy_app::i18n::{locale, normalize, text_in, ENGLISH_PAIRS, LANGUAGES};
use shotfairy_core::exporting::PromptWords;

fn placeholders(value: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut rest = value;
    while let Some(start) = rest.find('{') {
        match rest[start..].find('}') {
            Some(end) => {
                found.insert(rest[start..start + end + 1].to_owned());
                rest = &rest[start + end + 1..];
            }
            None => break,
        }
    }
    found
}

fn english() -> BTreeSet<&'static str> {
    ENGLISH_PAIRS.iter().map(|(_, en)| *en).collect()
}

/// Translated languages: everything but ru and en.
fn translated() -> impl Iterator<Item = &'static str> {
    LANGUAGES.iter().map(|(code, _)| *code).filter(|code| *code != "ru" && *code != "en")
}

#[test]
fn every_locale_translates_every_string() {
    let english = english();
    for code in translated() {
        let table = locale(code).unwrap_or_else(|| panic!("locales/{code}.json is missing or not valid JSON"));
        for en in &english {
            let translation = table.get(*en).unwrap_or_else(|| panic!("{code}: no translation for {en:?}"));
            assert!(!translation.trim().is_empty(), "{code}: empty translation for {en:?}");
            assert_eq!(placeholders(en), placeholders(translation), "{code}: placeholders differ for {en:?}");
        }
        for key in table.keys() {
            assert!(english.contains(key.as_str()), "{code}: stale key {key:?}");
        }
    }
}

/// String literals with Cyrillic letters in `shotfairy-app/src`, outside `i18n.rs` and comments.
fn russian_literals() -> Vec<(String, String)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "rs") || path.file_name().is_some_and(|n| n == "i18n.rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        for line in source.lines().filter(|l| !l.trim_start().starts_with("//")) {
            let mut chars = line.chars();
            while let Some(c) = chars.next() {
                if c != '"' {
                    continue;
                }
                let mut literal = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => match chars.next() {
                            Some('n') => literal.push('\n'),
                            Some(other) => literal.push(other),
                            None => break,
                        },
                        '"' => break,
                        other => literal.push(other),
                    }
                }
                if literal.chars().any(|c| matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё')) {
                    found.push((path.file_name().unwrap().to_string_lossy().into_owned(), literal));
                }
            }
        }
    }
    found
}

#[test]
fn every_russian_ui_string_has_an_english_pair() {
    let keys: BTreeSet<&str> = ENGLISH_PAIRS.iter().map(|(ru, _)| *ru).collect();
    let missing: Vec<_> = russian_literals().into_iter().filter(|(_, literal)| !keys.contains(literal.as_str())).collect();
    assert!(missing.is_empty(), "add these to ENGLISH_PAIRS and locales/*.json: {missing:#?}");
}

#[test]
fn text_falls_back_through_english() {
    assert_eq!(text_in("Настройки", "ru"), "Настройки");
    assert_eq!(text_in("Settings", "ru"), "Настройки");
    assert_eq!(text_in("Настройки", "en"), "Settings");
    assert_eq!(text_in("Настройки", "de"), "Einstellungen");
    assert_eq!(text_in("not a key", "de"), "not a key");
}

#[test]
fn language_codes_normalize() {
    assert_eq!(normalize("EN"), "en");
    assert_eq!(normalize("pt"), "pt-BR");
    assert_eq!(normalize("pt-br"), "pt-BR");
    assert_eq!(normalize("xx"), "ru");
    assert_eq!(normalize(""), "ru");
}

#[test]
fn every_language_has_its_own_prompt_words() {
    for (code, _) in LANGUAGES {
        let words = PromptWords::for_language(Some(code));
        assert_eq!(code == "ru", *words == PromptWords::RUSSIAN, "{code}");
    }
}
