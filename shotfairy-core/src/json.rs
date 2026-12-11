//! Serde helpers that reproduce System.Text.Json output used by `ShotFairyJson.Options`:
//! doubles without a trailing `.0`, and `DateTimeOffset` in round-trip form with trimmed fraction.

use chrono::{DateTime, FixedOffset, Timelike};
use serde::{Deserialize, Deserializer, Serializer};

/// Timestamp type equivalent to .NET `DateTimeOffset`.
pub type Timestamp = DateTime<FixedOffset>;

/// Current UTC time as a `Timestamp` with a `+00:00` offset.
pub fn utc_now() -> Timestamp {
    chrono::Utc::now().fixed_offset()
}

/// Formats like System.Text.Json: `2026-10-19T09:20:05.9440402+00:00`, trailing zeros trimmed.
pub fn format_timestamp(value: &Timestamp) -> String {
    // .NET keeps 100 ns ticks; truncate to 7 fractional digits.
    let ticks = value.nanosecond() / 100;
    let base = value.format("%Y-%m-%dT%H:%M:%S").to_string();
    let offset = value.format("%:z").to_string();
    if ticks == 0 {
        return format!("{base}{offset}");
    }
    let fraction = format!("{ticks:07}");
    format!("{base}.{}{offset}", fraction.trim_end_matches('0'))
}

pub fn parse_timestamp(text: &str) -> Result<Timestamp, chrono::ParseError> {
    DateTime::parse_from_rfc3339(text)
}

pub mod timestamp {
    use super::*;

    pub fn serialize<S: Serializer>(value: &Timestamp, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format_timestamp(value))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Timestamp, D::Error> {
        let text = String::deserialize(deserializer)?;
        parse_timestamp(&text).map_err(serde::de::Error::custom)
    }
}

/// Writes integral doubles as integers (`96` instead of `96.0`), like System.Text.Json.
pub mod number {
    use super::*;

    pub fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
        write(*value, serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
        f64::deserialize(deserializer)
    }

    pub(crate) fn write<S: Serializer>(value: f64, serializer: S) -> Result<S::Ok, S::Error> {
        if value.is_finite() && value.fract() == 0.0 && value.abs() < 9.0e15 {
            serializer.serialize_i64(value as i64)
        } else {
            serializer.serialize_f64(value)
        }
    }
}

/// `Option<f64>` with the same integral formatting as [`number`]; `None` is `null`.
pub mod opt_number {
    use super::*;

    pub fn serialize<S: Serializer>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(v) => number::write(*v, serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
        Option::<f64>::deserialize(deserializer)
    }
}

/// Serializes like `JsonSerializer.Serialize(value, new JsonSerializerOptions { WriteIndented = true })`
/// on Windows: two-space indent, CRLF line breaks and the default `JavaScriptEncoder`
/// (non-ASCII, HTML-sensitive characters and `"` written as `\uXXXX`).
pub fn to_string_indented<T: serde::Serialize + ?Sized>(value: &T) -> serde_json::Result<String> {
    let mut buffer = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut buffer, StjFormatter::default());
    value.serialize(&mut serializer)?;
    let text = String::from_utf8(buffer).expect("serializer writes UTF-8");
    Ok(text.replace('\n', "\r\n"))
}

#[derive(Default)]
struct StjFormatter {
    pretty: serde_json::ser::PrettyFormatter<'static>,
}

fn write_escaped_unit<W: ?Sized + std::io::Write>(writer: &mut W, unit: u16) -> std::io::Result<()> {
    write!(writer, "\\u{unit:04X}")
}

impl serde_json::ser::Formatter for StjFormatter {
    fn write_string_fragment<W: ?Sized + std::io::Write>(&mut self, writer: &mut W, fragment: &str) -> std::io::Result<()> {
        let mut units = [0u16; 2];
        for ch in fragment.chars() {
            let escape = !ch.is_ascii() || matches!(ch, '<' | '>' | '&' | '\'' | '+' | '`');
            if escape {
                for unit in ch.encode_utf16(&mut units) {
                    write_escaped_unit(writer, *unit)?;
                }
            } else {
                let mut bytes = [0u8; 4];
                writer.write_all(ch.encode_utf8(&mut bytes).as_bytes())?;
            }
        }
        Ok(())
    }

    fn write_char_escape<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        escape: serde_json::ser::CharEscape,
    ) -> std::io::Result<()> {
        use serde_json::ser::CharEscape::*;
        match escape {
            Quote => write_escaped_unit(writer, b'"' as u16),
            ReverseSolidus => writer.write_all(b"\\\\"),
            Solidus => writer.write_all(b"/"),
            Backspace => writer.write_all(b"\\b"),
            FormFeed => writer.write_all(b"\\f"),
            LineFeed => writer.write_all(b"\\n"),
            CarriageReturn => writer.write_all(b"\\r"),
            Tab => writer.write_all(b"\\t"),
            AsciiControl(byte) => write_escaped_unit(writer, byte as u16),
        }
    }

    fn begin_array<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.pretty.begin_array(w)
    }
    fn end_array<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.pretty.end_array(w)
    }
    fn begin_array_value<W: ?Sized + std::io::Write>(&mut self, w: &mut W, first: bool) -> std::io::Result<()> {
        self.pretty.begin_array_value(w, first)
    }
    fn end_array_value<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.pretty.end_array_value(w)
    }
    fn begin_object<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.pretty.begin_object(w)
    }
    fn end_object<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.pretty.end_object(w)
    }
    fn begin_object_key<W: ?Sized + std::io::Write>(&mut self, w: &mut W, first: bool) -> std::io::Result<()> {
        self.pretty.begin_object_key(w, first)
    }
    fn begin_object_value<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.pretty.begin_object_value(w)
    }
    fn end_object_value<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.pretty.end_object_value(w)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indented_output_escapes_like_system_text_json() {
        let value = serde_json::json!({ "a": "При\"вет<+>\\ 😀", "b": [] , "c": {} });
        let text = to_string_indented(&value).unwrap();
        assert_eq!(
            text,
            "{\r\n  \"a\": \"\\u041F\\u0440\\u0438\\u0022\\u0432\\u0435\\u0442\\u003C\\u002B\\u003E\\\\ \\uD83D\\uDE00\",\r\n  \"b\": [],\r\n  \"c\": {}\r\n}"
        );
    }

    #[test]
    fn timestamp_round_trips_with_seven_digits() {
        let text = "2026-10-19T09:20:05.9440402+00:00";
        let parsed = parse_timestamp(text).unwrap();
        assert_eq!(format_timestamp(&parsed), text);
    }

    #[test]
    fn timestamp_trims_trailing_zeros() {
        let parsed = parse_timestamp("2026-10-19T09:20:05.5000000+00:00").unwrap();
        assert_eq!(format_timestamp(&parsed), "2026-10-19T09:20:05.5+00:00");
        let whole = parse_timestamp("2026-10-19T09:20:05+03:00").unwrap();
        assert_eq!(format_timestamp(&whole), "2026-10-19T09:20:05+03:00");
    }
}
