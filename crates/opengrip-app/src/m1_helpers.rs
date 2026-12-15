/// Pretty-format a JSON string if valid; returns `(formatted, is_valid)`.
pub fn format_json_preview(raw: &str) -> (String, bool) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (String::new(), false);
    }
    match serde_json::from_str::<serde_json::Value>(trimmed) {
        Ok(val) => (
            serde_json::to_string_pretty(&val).unwrap_or_else(|_| raw.to_string()),
            true,
        ),
        Err(err) => (format!("Invalid JSON: {err}\n\n{raw}"), false),
    }
}

/// Minify a valid JSON string; returns `None` if invalid.
pub fn minify_json_value(raw: &str) -> Option<String> {
    let val = serde_json::from_str::<serde_json::Value>(raw.trim()).ok()?;
    serde_json::to_string(&val).ok()
}

/// Lightweight pretty-printer for XML cell values.
pub fn format_xml_preview(raw: &str) -> String {
    let trimmed = raw.trim();
    if !trimmed.starts_with('<') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(trimmed.len() + 64);
    let mut indent: usize = 0;
    let mut i = 0;
    let bytes = trimmed.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let Some(end_rel) = trimmed[i..].find('>') else {
                out.push_str(&trimmed[i..]);
                break;
            };
            let tag = &trimmed[i..=i + end_rel];
            let is_closing = tag.starts_with("</");
            let is_self_closing =
                tag.ends_with("/>") || tag.starts_with("<?") || tag.starts_with("<!");
            if is_closing {
                indent = indent.saturating_sub(1);
            }
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            for _ in 0..indent {
                out.push_str("  ");
            }
            out.push_str(tag);
            if !is_closing && !is_self_closing {
                indent += 1;
            }
            i += end_rel + 1;
        } else {
            let next_tag = trimmed[i..].find('<').unwrap_or(trimmed.len() - i);
            let text = trimmed[i..i + next_tag].trim();
            if !text.is_empty() {
                out.push_str(text);
            }
            i += next_tag;
        }
    }
    out
}

/// Format raw bytes as a classic 16-byte-per-line hex + ASCII dump.
pub fn format_hex_dump(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "(empty — 0 bytes)".to_string();
    }
    let max_bytes = bytes.len().min(4096);
    let mut out = String::new();
    for (row_idx, chunk) in bytes[..max_bytes].chunks(16).enumerate() {
        let offset = row_idx * 16;
        out.push_str(&format!("{offset:04X}: "));
        for idx in 0..16 {
            if let Some(b) = chunk.get(idx) {
                out.push_str(&format!("{b:02X} "));
            } else {
                out.push_str("   ");
            }
            if idx == 7 {
                out.push(' ');
            }
        }
        out.push_str(" | ");
        for &b in chunk {
            if b.is_ascii_graphic() || b == b' ' {
                out.push(b as char);
            } else {
                out.push('.');
            }
        }
        out.push('\n');
    }
    if bytes.len() > max_bytes {
        out.push_str(&format!(
            "... ({} more bytes truncated)\n",
            bytes.len() - max_bytes
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_json_xml_and_hex_cleanly() {
        let (pretty, valid) = format_json_preview(r#"{"id":1,"name":"OpenGrip"}"#);
        assert!(valid);
        assert!(pretty.contains("\n"));
        assert_eq!(
            minify_json_value(&pretty).as_deref(),
            Some(r#"{"id":1,"name":"OpenGrip"}"#)
        );

        let xml = format_xml_preview("<root><item id=\"1\">Hello</item></root>");
        assert!(xml.contains("  <item id=\"1\">Hello"));

        let hex = format_hex_dump(b"Hello!");
        assert!(hex.starts_with("0000: 48 65 6C 6C 6F 21"));
        assert!(hex.contains("| Hello!"));
    }

    #[test]
    fn json_preview_and_minify_handle_empty_and_invalid_inputs() {
        assert_eq!(format_json_preview(""), (String::new(), false));
        assert_eq!(format_json_preview("   \n\t "), (String::new(), false));

        let (msg, valid) = format_json_preview("{not json");
        assert!(!valid);
        assert!(msg.starts_with("Invalid JSON:"));
        assert!(msg.contains("{not json"));

        assert_eq!(minify_json_value(""), None);
        assert_eq!(minify_json_value("{broken"), None);
        assert_eq!(
            minify_json_value("  [ 1, 2, 3 ] ").as_deref(),
            Some("[1,2,3]")
        );
    }

    #[test]
    fn xml_preview_handles_passthrough_special_tags_and_unclosed_tag() {
        // Non-XML passthrough preserves original string untouched
        assert_eq!(format_xml_preview("  plain text  "), "  plain text  ");

        // Processing instruction, comment/DOCTYPE, self-closing, nested, and whitespace text
        let raw = r#"<?xml version="1.0"?><!DOCTYPE note><!-- hi --><root><empty/>  <child>ok</child></root>"#;
        let formatted = format_xml_preview(raw);
        let lines: Vec<&str> = formatted.lines().collect();
        assert_eq!(lines[0], r#"<?xml version="1.0"?>"#);
        assert_eq!(lines[1], "<!DOCTYPE note>");
        assert_eq!(lines[2], "<!-- hi -->");
        assert_eq!(lines[3], "<root>");
        assert_eq!(lines[4], "  <empty/>");
        assert_eq!(lines[5], "  <child>ok");
        assert_eq!(lines[6], "  </child>");
        assert_eq!(lines[7], "</root>");

        // Unclosed `<` tag breaks cleanly and appends the remainder
        let unclosed = format_xml_preview("<root><dangling attr=\"1\"");
        assert!(unclosed.contains("<root>"));
        assert!(unclosed.contains("<dangling attr=\"1\""));
    }

    #[test]
    fn hex_dump_handles_empty_non_ascii_multi_row_and_truncation() {
        assert_eq!(format_hex_dump(&[]), "(empty — 0 bytes)");

        // Control bytes and non-ASCII bytes map to '.', space & printable ASCII preserved
        let sample: Vec<u8> = vec![
            0x00, 0x09, 0x20, b'A', b'z', 0x7f, 0x80, 0xff, // 8 bytes
            b'0', b'1', b'2', b'3', b'4', b'5', b'6', b'7', // 8 bytes (row 0 full)
            b'X', // row 1 (offset 0010)
        ];
        let dump = format_hex_dump(&sample);
        assert!(dump.contains(
            "0000: 00 09 20 41 7A 7F 80 FF  30 31 32 33 34 35 36 37  | .. Az...01234567"
        ));
        assert!(dump.contains("0010: 58 "));
        assert!(dump.contains("| X\n"));

        // Truncates payloads larger than 4096 bytes
        let large = vec![b'A'; 4106];
        let large_dump = format_hex_dump(&large);
        assert!(large_dump.contains("0FF0:"));
        assert!(!large_dump.contains("1000:"));
        assert!(large_dump.ends_with("... (10 more bytes truncated)\n"));
    }
}
