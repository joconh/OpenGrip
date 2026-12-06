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
}
