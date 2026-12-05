// Neutral helpers for reading the hidden headgate-findings-ledger comment out of review bodies
// and for sanitizing untrusted text before it is rendered into a prompt document. Shared by the
// gate's no-shadow introspection (summary-level) and the finding registry (full findings) so the
// two cannot drift on framing semantics.

const MARKER: &str = "<!-- headgate-findings-ledger";

pub(crate) fn decode_base64(value: &str) -> Option<Vec<u8>> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(value.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0u8;
    for byte in value.bytes() {
        if byte == b'=' {
            break;
        }
        let index = ALPHABET.iter().position(|&c| c == byte)? as u32;
        buffer = (buffer << 6) | index;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

/// Full-findings ledger extraction from a HeadGate-authored review body. Conservative: multiple
/// ledger blocks, a missing terminator, undecodable base64, unparseable JSON, or a non-array
/// `findings` field are all Unreadable with a reason — the caller decides what unreadable
/// evidence means (the registry records it; the gate treats it as a block).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LedgerExtract {
    Absent,
    Unreadable(&'static str),
    Findings(Vec<serde_json::Value>),
}

pub(crate) fn extract_ledger_findings(body: &str) -> LedgerExtract {
    let occurrences = body.matches(MARKER).count();
    if occurrences == 0 {
        return LedgerExtract::Absent;
    }
    if occurrences > 1 {
        return LedgerExtract::Unreadable("multiple ledger blocks");
    }
    let start = match body.find(MARKER) {
        Some(index) => index + MARKER.len(),
        None => return LedgerExtract::Absent,
    };
    let rest = &body[start..];
    let end = match rest.find("-->") {
        Some(index) => index,
        None => return LedgerExtract::Unreadable("missing comment terminator"),
    };
    let payload = rest[..end].trim();
    let json_text = if let Some(encoded) = payload.strip_prefix(":base64:") {
        match decode_base64(encoded.trim()).and_then(|bytes| String::from_utf8(bytes).ok()) {
            Some(text) => text,
            None => return LedgerExtract::Unreadable("undecodable base64 payload"),
        }
    } else {
        payload.to_string()
    };
    let parsed: serde_json::Value = match serde_json::from_str(&json_text) {
        Ok(value) => value,
        Err(_) => return LedgerExtract::Unreadable("unparseable ledger JSON"),
    };
    match parsed.get("findings").and_then(|value| value.as_array()) {
        Some(findings) => LedgerExtract::Findings(findings.clone()),
        None => LedgerExtract::Unreadable("ledger has no findings array"),
    }
}

/// Sanitize an untrusted string for embedding in a prompt document: neutralize fence and HTML
/// comment delimiters (so data can never close the surrounding fence or hide content), drop
/// control and bidi-override characters, and cap at `max_chars` on a char boundary. Table cells
/// additionally need `|` escaping — see `sanitize_table_cell`.
pub(crate) fn sanitize_text(value: &str, max_chars: usize) -> String {
    let mut cleaned = String::with_capacity(value.len().min(max_chars * 4));
    for ch in value.chars().take(max_chars) {
        match ch {
            '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{7f}' => {}
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {}
            _ => cleaned.push(ch),
        }
    }
    let truncated = value.chars().count() > max_chars;
    let mut out = cleaned
        .replace("```", "ʼʼʼ")
        .replace("~~~", "∼∼∼")
        .replace("<!--", "<ʼ!--")
        .replace("-->", "--ʼ>");
    if truncated {
        out.push('…');
    }
    out
}

pub(crate) fn sanitize_table_cell(value: &str, max_chars: usize) -> String {
    sanitize_text(value, max_chars)
        .replace('|', "\\|")
        .replace('\n', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_raw_and_base64_framings() {
        let raw = "x\n<!-- headgate-findings-ledger\n{\"findings\":[{\"id\":\"A\"}]}\n-->";
        assert!(matches!(
            extract_ledger_findings(raw),
            LedgerExtract::Findings(ref f) if f.len() == 1
        ));
        // base64 of {"findings":[]}
        let b64 = "<!-- headgate-findings-ledger:base64:eyJmaW5kaW5ncyI6W119 -->";
        assert!(matches!(
            extract_ledger_findings(b64),
            LedgerExtract::Findings(ref f) if f.is_empty()
        ));
    }

    #[test]
    fn unreadable_modes_each_have_reasons() {
        assert_eq!(extract_ledger_findings("no ledger"), LedgerExtract::Absent);
        let two = "<!-- headgate-findings-ledger\n{}\n-->\n<!-- headgate-findings-ledger\n{}\n-->";
        assert_eq!(
            extract_ledger_findings(two),
            LedgerExtract::Unreadable("multiple ledger blocks")
        );
        assert_eq!(
            extract_ledger_findings("<!-- headgate-findings-ledger\n{}"),
            LedgerExtract::Unreadable("missing comment terminator")
        );
        assert_eq!(
            extract_ledger_findings("<!-- headgate-findings-ledger:base64:!!! -->"),
            LedgerExtract::Unreadable("undecodable base64 payload")
        );
        assert_eq!(
            extract_ledger_findings("<!-- headgate-findings-ledger\nnot json\n-->"),
            LedgerExtract::Unreadable("unparseable ledger JSON")
        );
        assert_eq!(
            extract_ledger_findings("<!-- headgate-findings-ledger\n{\"x\":1}\n-->"),
            LedgerExtract::Unreadable("ledger has no findings array")
        );
    }

    #[test]
    fn sanitize_neutralizes_fences_comments_and_controls() {
        let hostile = "a```b~~~c<!--d-->e\u{202e}f\u{7}g|h";
        let cleaned = sanitize_text(hostile, 200);
        assert!(!cleaned.contains("```"));
        assert!(!cleaned.contains("~~~"));
        assert!(!cleaned.contains("<!--"));
        assert!(!cleaned.contains("-->"));
        assert!(!cleaned.contains('\u{202e}'));
        assert!(!cleaned.contains('\u{7}'));
        assert_eq!(sanitize_table_cell("a|b\nc", 10), "a\\|b c");
    }

    #[test]
    fn sanitize_caps_on_char_boundary_with_marker() {
        let long = "é".repeat(300);
        let out = sanitize_text(&long, 100);
        assert!(out.chars().count() <= 101);
        assert!(out.ends_with('…'));
    }
}
