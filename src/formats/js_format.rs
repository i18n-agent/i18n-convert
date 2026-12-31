use super::*;
use indexmap::IndexMap;
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

pub struct Parser;
pub struct Writer;

// ---------------------------------------------------------------------------
// Comment extraction
// ---------------------------------------------------------------------------

/// The comments in an object literal, by the key right below them. One that is on
/// a line with code is about that code.
fn comments_by_key(script: &str) -> HashMap<String, Vec<String>> {
    let mut found = HashMap::new();
    let mut above: Vec<String> = Vec::new();
    // The groups and lists around a place by their keys, and the place in a list
    let mut open: Vec<(String, Option<usize>)> = Vec::new();
    // The key of the value that comes next, or that its name comes first
    let mut key = String::new();
    let mut is_name = false;
    let mut rest = script;
    let mut breaks = 1;
    loop {
        let code = rest.trim_start();
        breaks += rest[..rest.len() - code.len()].matches('\n').count();
        if breaks > 1 && !above.is_empty() {
            above.clear();
        }
        let Some(first) = code.chars().next() else {
            return found;
        };
        let is_comment = code.starts_with("//") || code.starts_with("/*");
        let end = match first {
            '/' if code.starts_with("//") => code.find('\n'),
            '/' if is_comment => code[2..].find("*/").map(|end| end + 4),
            '"' | '\'' | '`' => end_of_string(code, first),
            ',' | ':' | '{' | '}' | '[' | ']' => Some(1),
            _ => code.find(|c: char| c.is_whitespace() || ",:{}[]\"'`/".contains(c)),
        };
        let end = end.unwrap_or(code.len()).max(first.len_utf8());
        let token = &code[..end];
        rest = &code[end..];
        let is_line = std::mem::take(&mut breaks) > 0;
        match first {
            _ if is_comment => {
                if is_line {
                    above.extend(comment_text(token));
                }
            }
            '{' => {
                open.push((key.clone(), None));
                is_name = true;
            }
            '[' => {
                open.push((key.clone(), Some(0)));
                key = join_key(&key, &position_name(0));
                is_name = false;
            }
            '}' | ']' => {
                open.pop();
                // The rest of the script is not read.
                if open.is_empty() && first == '}' {
                    return found;
                }
                above.clear();
                is_name = false;
            }
            ',' => match open.last_mut() {
                Some((list, Some(position))) => {
                    *position += 1;
                    key = join_key(list, &position_name(*position));
                }
                group => is_name = group.is_some(),
            },
            ':' => is_name = false,
            _ if is_name => {
                let name = match first {
                    '"' | '\'' => json5::from_str(token).unwrap_or_default(),
                    _ => token.to_string(),
                };
                let group = open.last().map_or("", |(group, _)| group);
                key = join_key(group, &name);
                is_name = false;
                if !above.is_empty() {
                    found.insert(key.clone(), std::mem::take(&mut above));
                }
            }
            _ => above.clear(),
        }
    }
}

/// Where a string ends that starts with this quote
fn end_of_string(code: &str, quote: char) -> Option<usize> {
    let mut is_escaped = false;
    let end = code.char_indices().skip(1).find(|(_, c)| {
        let is_end = *c == quote && !is_escaped;
        is_escaped = *c == '\\' && !is_escaped;
        is_end
    });
    end.map(|(end, _)| end + 1)
}

/// The text of a comment, if it has one
fn comment_text(comment: &str) -> Option<String> {
    let text = match comment.strip_prefix("//") {
        Some(text) => text.trim().to_string(),
        None => {
            let lines = comment
                .trim_start_matches('/')
                .trim_end_matches("*/")
                .lines();
            let lines = lines.map(|line| line.trim().trim_start_matches('*').trim());
            let lines: Vec<&str> = lines.collect();
            lines.join("\n").trim().to_string()
        }
    };
    Some(text).filter(|text| !text.is_empty())
}

/// Give the entries the comments above them in the script. A plural has those of all
/// its forms.
pub(super) fn add_comments(entries: &mut IndexMap<String, I18nEntry>, script: &str) {
    let mut comments = comments_by_key(script);
    if comments.is_empty() {
        return;
    }
    for (key, entry) in entries {
        let texts = match &entry.value {
            EntryValue::Plural(_) => {
                let forms = PLURAL_SUFFIXES.iter();
                let texts = forms.filter_map(|(form, _)| comments.remove(&format!("{key}{form}")));
                texts.flatten().collect()
            }
            _ => comments.remove(key).unwrap_or_default(),
        };
        let texts = texts.into_iter().map(|text| Comment {
            text,
            role: CommentRole::Translator,
            priority: None,
            annotates: None,
        });
        entry.comments = texts.collect();
    }
}

// ---------------------------------------------------------------------------
// Export style detection
// ---------------------------------------------------------------------------

static RE_MODULE_EXPORTS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*module\.exports\s*=").expect("valid regex"));

static RE_EXPORT_DEFAULT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*export\s+default\b").expect("valid regex"));

static RE_EXPORTS_DOT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*exports\.").expect("valid regex"));

/// Detect the export style used in the source.
fn detect_export_style(text: &str) -> Option<String> {
    if RE_MODULE_EXPORTS.is_match(text) {
        Some("module.exports".to_string())
    } else if RE_EXPORT_DEFAULT.is_match(text) {
        Some("export default".to_string())
    } else if RE_EXPORTS_DOT.is_match(text) {
        Some("exports".to_string())
    } else {
        None
    }
}

/// Detect the predominant quote style used for values.
fn detect_quote_style(text: &str) -> Option<char> {
    let single_count = text.matches('\'').count();
    let double_count = text.matches('"').count();
    if single_count > double_count {
        Some('\'')
    } else if double_count > 0 {
        Some('"')
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Object literal extraction & cleaning
// ---------------------------------------------------------------------------

/// Find the outermost object literal { ... } in the source text.
/// Returns the substring including the braces.
pub(super) fn extract_object_literal(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let bytes = text.as_bytes();
    let mut depth = 0;
    let mut in_single_quote = false;
    let mut in_double_quote = false;
    let mut in_template = false;
    let mut escape = false;

    for i in start..bytes.len() {
        let ch = bytes[i] as char;

        if escape {
            escape = false;
            continue;
        }

        if ch == '\\' && (in_single_quote || in_double_quote || in_template) {
            escape = true;
            continue;
        }

        if in_single_quote {
            if ch == '\'' {
                in_single_quote = false;
            }
            continue;
        }

        if in_double_quote {
            if ch == '"' {
                in_double_quote = false;
            }
            continue;
        }

        if in_template {
            if ch == '`' {
                in_template = false;
            }
            continue;
        }

        match ch {
            '\'' => in_single_quote = true,
            '"' => in_double_quote = true,
            '`' => in_template = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[start..=i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Strip single-line (//) and multi-line (/* */) comments from JS source,
/// being careful not to strip comment-like patterns inside strings.
fn strip_js_comments(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        // Check for string literals
        if chars[i] == '"' || chars[i] == '\'' || chars[i] == '`' {
            let quote = chars[i];
            result.push(quote);
            i += 1;
            while i < len {
                if chars[i] == '\\' {
                    result.push(chars[i]);
                    i += 1;
                    if i < len {
                        result.push(chars[i]);
                        i += 1;
                    }
                    continue;
                }
                if chars[i] == quote {
                    result.push(quote);
                    i += 1;
                    break;
                }
                result.push(chars[i]);
                i += 1;
            }
            continue;
        }

        // Check for single-line comment
        if i + 1 < len && chars[i] == '/' && chars[i + 1] == '/' {
            // Skip until end of line
            while i < len && chars[i] != '\n' {
                i += 1;
            }
            // Keep the newline to preserve line structure
            if i < len {
                result.push('\n');
                i += 1;
            }
            continue;
        }

        // Check for multi-line comment
        if i + 1 < len && chars[i] == '/' && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < len {
                if chars[i] == '*' && chars[i + 1] == '/' {
                    i += 2;
                    break;
                }
                // Preserve newlines for line counting
                if chars[i] == '\n' {
                    result.push('\n');
                }
                i += 1;
            }
            continue;
        }

        result.push(chars[i]);
        i += 1;
    }

    result
}

/// Parse the object literal of a script. JSON5 covers the JavaScript syntax
/// locale files use: unquoted keys, both quote styles and their escapes,
/// trailing commas.
pub(super) fn parse_object_literal(text: &str) -> Result<serde_json::Value, ParseError> {
    // Without the comments, an apostrophe or brace in one cannot end the object.
    let code = strip_js_comments(text);
    let literal = extract_object_literal(&code).ok_or_else(|| {
        ParseError::InvalidFormat("No object literal found in the script".to_string())
    })?;
    parse_json5(literal)
        .map_err(|e| ParseError::Json(format!("Failed to parse the object literal: {e}")))
}

// ---------------------------------------------------------------------------
// Flatten JSON to dot-separated keys
// ---------------------------------------------------------------------------

pub(super) fn flatten_json_object(
    obj: &serde_json::Map<String, serde_json::Value>,
    prefix: &str,
    out: &mut IndexMap<String, String>,
    lists: &mut IndexMap<String, I18nEntry>,
) {
    for (key, value) in obj {
        let full_key = join_key(prefix, key);
        match value {
            serde_json::Value::Object(nested) => {
                flatten_json_object(nested, &full_key, out, lists);
            }
            serde_json::Value::String(s) => {
                out.insert(full_key, s.clone());
            }
            serde_json::Value::Number(n) => {
                out.insert(full_key, n.to_string());
            }
            serde_json::Value::Bool(b) => {
                out.insert(full_key, b.to_string());
            }
            serde_json::Value::Null => {
                out.insert(full_key, String::new());
            }
            serde_json::Value::Array(items) => match json_list(items) {
                Ok(texts) => {
                    lists.insert(
                        full_key.clone(),
                        I18nEntry {
                            key: full_key,
                            value: EntryValue::Array(texts),
                            ..Default::default()
                        },
                    );
                }
                Err(group) => flatten_json_object(&group, &full_key, out, lists),
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Group flat keys into IR entries with plural detection
// ---------------------------------------------------------------------------

pub(super) fn group_entries(flat: &IndexMap<String, String>) -> IndexMap<String, I18nEntry> {
    let mut entries: IndexMap<String, I18nEntry> = IndexMap::new();
    let mut consumed: std::collections::HashSet<String> = std::collections::HashSet::new();
    let all_keys: Vec<String> = flat.keys().cloned().collect();

    // First pass: identify plural groups (need _other to be valid)
    for key in &all_keys {
        if consumed.contains(key) {
            continue;
        }
        if let Some((base, _cat)) = strip_plural_suffix(key) {
            let other_key = format!("{base}_other");
            let is_plural = flat.contains_key(&other_key) && !flat.contains_key(base);
            if is_plural && !consumed.contains(&other_key) {
                let ps = collect_plural(base, flat, &mut consumed);
                entries.insert(
                    base.to_string(),
                    I18nEntry {
                        key: base.to_string(),
                        value: EntryValue::Plural(ps),
                        ..Default::default()
                    },
                );
            }
        }
    }

    // Second pass: remaining keys are simple entries
    for (key, value) in flat {
        if consumed.contains(key) {
            continue;
        }
        entries.insert(
            key.clone(),
            I18nEntry {
                key: key.clone(),
                value: EntryValue::Simple(value.clone()),
                ..Default::default()
            },
        );
    }

    entries
}

fn collect_plural(
    base: &str,
    flat: &IndexMap<String, String>,
    consumed: &mut std::collections::HashSet<String>,
) -> PluralSet {
    let mut ps = PluralSet::default();
    for &(suffix, category) in PLURAL_SUFFIXES {
        let full_key = format!("{base}{suffix}");
        if let Some(value) = flat.get(&full_key) {
            consumed.insert(full_key);
            match category {
                "zero" => ps.zero = Some(value.clone()),
                "one" => ps.one = Some(value.clone()),
                "two" => ps.two = Some(value.clone()),
                "few" => ps.few = Some(value.clone()),
                "many" => ps.many = Some(value.clone()),
                "other" => ps.other = value.clone(),
                _ => {}
            }
        }
    }
    ps
}

// ---------------------------------------------------------------------------
// Writer helpers
// ---------------------------------------------------------------------------

/// Expand IR entries into flat key-value pairs, expanding plurals to suffixed keys.
pub(super) fn expand_entries_to_flat(
    entries: &IndexMap<String, &I18nEntry>,
) -> IndexMap<String, String> {
    let mut flat = IndexMap::new();
    for (key, entry) in entries {
        match &entry.value {
            EntryValue::Simple(s) => {
                flat.insert(key.clone(), s.clone());
            }
            EntryValue::Plural(ps) => {
                if let Some(ref v) = ps.zero {
                    flat.insert(format!("{key}_zero"), v.clone());
                }
                if let Some(ref v) = ps.one {
                    flat.insert(format!("{key}_one"), v.clone());
                }
                if let Some(ref v) = ps.two {
                    flat.insert(format!("{key}_two"), v.clone());
                }
                if let Some(ref v) = ps.few {
                    flat.insert(format!("{key}_few"), v.clone());
                }
                if let Some(ref v) = ps.many {
                    flat.insert(format!("{key}_many"), v.clone());
                }
                flat.insert(format!("{key}_other"), ps.other.clone());
            }
            // `nested_json` takes them from the entries.
            EntryValue::Array(_) => {}
            EntryValue::Select(ss) => {
                let val = ss.cases.get("other").cloned().unwrap_or_default();
                flat.insert(key.clone(), val);
            }
            EntryValue::MultiVariablePlural(mvp) => {
                flat.insert(key.clone(), mvp.pattern.clone());
            }
        }
    }
    flat
}

/// Write a value of an object literal, with the comments of the entries in it.
pub(super) fn write_value(
    value: &serde_json::Value,
    entries: &IndexMap<String, &I18nEntry>,
    indent: usize,
    quote: char,
    key: &str,
) -> String {
    let inner_indent = "  ".repeat(indent + 1);
    match value {
        serde_json::Value::Object(map) => {
            if map.is_empty() {
                return "{}".to_string();
            }
            let mut lines = vec!["{".to_string()];
            // The plural whose forms are being written
            let mut plural = None;
            for (i, (name, member)) in map.iter().enumerate() {
                let key = join_key(key, name);
                let comma = if i < map.len() - 1 { "," } else { "" };
                let base = strip_plural_suffix(&key).and_then(|(base, _)| entries.get(base));
                let base = base.filter(|entry| matches!(entry.value, EntryValue::Plural(_)));
                let entry = match (entries.get(&key), base) {
                    (None, Some(base)) if plural == Some(&base.key) => None,
                    (own, base) => own.or(base),
                };
                plural = base.map(|entry| &entry.key);
                let comments = entry.iter().flat_map(|entry| &entry.comments);
                for comment in comments.filter(|comment| !comment.text.is_empty()) {
                    for line in comment_lines(&comment.text) {
                        lines.push(format!("{inner_indent}// {line}"));
                    }
                }
                // Use unquoted key if it's a valid JS identifier, otherwise quote it
                let name = if is_valid_js_identifier(name) {
                    name.to_string()
                } else {
                    format!("{quote}{}{quote}", escape_js_string(name, quote))
                };
                let member = write_value(member, entries, indent + 1, quote, &key);
                lines.push(format!("{inner_indent}{name}: {member}{comma}"));
            }
            lines.push(format!("{}}}", "  ".repeat(indent)));
            lines.join("\n")
        }
        serde_json::Value::String(s) => {
            // Escape the string value for the chosen quote style
            let escaped = escape_js_string(s, quote);
            format!("{quote}{escaped}{quote}")
        }
        serde_json::Value::Array(items) => {
            let item = |(i, item): (usize, &serde_json::Value)| {
                let key = join_key(key, &position_name(i));
                write_value(item, entries, indent + 1, quote, &key)
            };
            let items: Vec<String> = items.iter().enumerate().map(item).collect();
            format!("[{}]", items.join(", "))
        }
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Null => "null".to_string(),
    }
}

static RE_VALID_JS_IDENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-zA-Z_$][a-zA-Z0-9_$]*$").expect("valid regex"));

fn is_valid_js_identifier(s: &str) -> bool {
    RE_VALID_JS_IDENT.is_match(s)
}

fn escape_js_string(s: &str, quote: char) -> String {
    let mut result = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch == quote {
            result.push('\\');
            result.push(ch);
        } else if ch == '\\' {
            result.push('\\');
            result.push('\\');
        } else if ch == '\n' {
            result.push('\\');
            result.push('n');
        } else if ch == '\r' {
            result.push('\\');
            result.push('r');
        } else if ch == '\t' {
            result.push('\\');
            result.push('t');
        } else {
            result.push(ch);
        }
    }
    result
}

// ---------------------------------------------------------------------------
// Trait implementations
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension != ".js" {
            return Confidence::None;
        }
        let text = String::from_utf8_lossy(content);
        if text.contains("module.exports")
            || text.contains("export default")
            || text.contains("exports.")
        {
            Confidence::High
        } else {
            Confidence::Low
        }
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        let text = std::str::from_utf8(content)
            .map_err(|e| ParseError::InvalidFormat(format!("Invalid UTF-8: {e}")))?;

        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(I18nResource {
                metadata: ResourceMetadata {
                    source_format: FormatId::JavaScript,
                    format_ext: Some(FormatExtension::JavaScript(JavaScriptExt::default())),
                    ..Default::default()
                },
                entries: IndexMap::new(),
            });
        }

        // Detect export style and quote style from original source
        let export_style = detect_export_style(text);
        let quote_style = detect_quote_style(text);

        let json_value = parse_object_literal(text)?;

        let obj = json_value
            .as_object()
            .ok_or_else(|| ParseError::InvalidFormat("Root value is not an object".to_string()))?;

        // Flatten nested structure to dot-separated keys
        let mut lists = IndexMap::new();
        let mut flat = IndexMap::new();
        flatten_json_object(obj, "", &mut flat, &mut lists);

        // Group entries with plural detection and comment association
        let mut entries = group_entries(&flat);
        entries.extend(lists);
        add_comments(&mut entries, text);

        Ok(I18nResource {
            metadata: ResourceMetadata {
                source_format: FormatId::JavaScript,
                format_ext: Some(FormatExtension::JavaScript(JavaScriptExt {
                    export_style,
                    quote_style,
                })),
                ..Default::default()
            },
            entries: from_nested(entries),
        })
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: true,
            arrays: true,
            comments: true,
            context: false,
            source_string: false,
            translatable_flag: false,
            translation_state: false,
            max_width: false,
            device_variants: false,
            select_gender: false,
            nested_keys: true,
            inline_markup: false,
            alternatives: false,
            source_references: false,
            custom_properties: false,
            nests_keys: true,
            ..Default::default()
        }
    }
}

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        // Determine export style and quote style from metadata
        let (export_style, quote) = match &resource.metadata.format_ext {
            Some(FormatExtension::JavaScript(ext)) => {
                let style = ext
                    .export_style
                    .clone()
                    .unwrap_or_else(|| "module.exports".to_string());
                let q = ext.quote_style.unwrap_or('"');
                (style, q)
            }
            _ => ("module.exports".to_string(), '"'),
        };

        // Expand entries to flat key-value pairs
        let entries = to_nested(resource);
        let flat = expand_entries_to_flat(&entries);

        // Build nested JSON structure
        let nested = nested_json(&flat, &entries);

        // Build the output with appropriate export statement
        let mut output = String::new();

        let prefix = match export_style.as_str() {
            "export default" => "export default ",
            "exports" => "module.exports = ",
            _ => "module.exports = ",
        };

        output.push_str(prefix);

        output.push_str(&write_value(&nested, &entries, 0, quote, ""));
        output.push_str(";\n");

        Ok(output.into_bytes())
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_plural_suffix() {
        assert_eq!(strip_plural_suffix("items_one"), Some(("items", "one")));
        assert_eq!(strip_plural_suffix("items_other"), Some(("items", "other")));
        assert_eq!(strip_plural_suffix("items"), None);
        assert_eq!(strip_plural_suffix("_other"), None);
    }

    #[test]
    fn test_detect_export_style() {
        assert_eq!(
            detect_export_style("module.exports = {};"),
            Some("module.exports".to_string())
        );
        assert_eq!(
            detect_export_style("export default {};"),
            Some("export default".to_string())
        );
        assert_eq!(
            detect_export_style("exports.messages = {};"),
            Some("exports".to_string())
        );
        assert_eq!(detect_export_style("var x = {};"), None);
    }

    #[test]
    fn test_extract_object_literal() {
        assert_eq!(
            extract_object_literal("module.exports = { a: 1 };"),
            Some("{ a: 1 }")
        );
        assert_eq!(
            extract_object_literal("export default { a: { b: 2 } };"),
            Some("{ a: { b: 2 } }")
        );
    }

    #[test]
    fn test_clean_object_for_json_single_quotes() {
        let parsed = parse_object_literal("{ greeting: 'Hello' }").unwrap();
        assert_eq!(parsed["greeting"], "Hello");
    }

    #[test]
    fn test_clean_object_for_json_unquoted_keys() {
        let parsed = parse_object_literal("{ greeting: \"Hello\", farewell: \"Bye\" }").unwrap();
        assert_eq!(parsed["greeting"], "Hello");
        assert_eq!(parsed["farewell"], "Bye");
    }

    #[test]
    fn test_clean_object_for_json_trailing_comma() {
        let parsed = parse_object_literal("{ greeting: \"Hello\", }").unwrap();
        assert_eq!(parsed["greeting"], "Hello");
    }

    #[test]
    fn test_strip_js_comments() {
        let input = "// comment\nvar x = 1; // inline\n/* block */\nvar y = 2;";
        let stripped = strip_js_comments(input);
        assert!(!stripped.contains("comment"));
        assert!(!stripped.contains("block"));
        assert!(stripped.contains("var x = 1;"));
        assert!(stripped.contains("var y = 2;"));
    }

    #[test]
    fn test_is_valid_js_identifier() {
        assert!(is_valid_js_identifier("greeting"));
        assert!(is_valid_js_identifier("_private"));
        assert!(is_valid_js_identifier("$special"));
        assert!(!is_valid_js_identifier("with-dash"));
        assert!(!is_valid_js_identifier("123start"));
        assert!(!is_valid_js_identifier(""));
    }
}
