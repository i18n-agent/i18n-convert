use super::*;
use indexmap::IndexMap;
use regex::Regex;
use std::sync::LazyLock;

pub struct Parser;
pub struct Writer;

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

/// The script with spaces in place of its comments, so that everything else keeps
/// its position.
fn blank_comments(script: &str) -> String {
    let mut out = String::with_capacity(script.len());
    let mut rest = script;
    while let Some(first) = rest.chars().next() {
        let is_comment = rest.starts_with("//") || rest.starts_with("/*");
        let end = match first {
            _ if rest.starts_with("/*") => rest[2..].find("*/").map(|end| end + 4),
            _ if is_comment => rest.find('\n'),
            '"' | '\'' | '`' => end_of_string(rest, first),
            _ => Some(first.len_utf8()),
        };
        let (token, after) = rest.split_at(end.unwrap_or(rest.len()));
        match is_comment {
            true => out.extend(token.bytes().map(|b| if b == b'\n' { '\n' } else { ' ' })),
            false => out.push_str(token),
        }
        rest = after;
    }
    out
}

/// The object that a script exports, or its first one. JSON5 covers the JavaScript
/// syntax locale files use: unquoted keys, both quote styles and their escapes,
/// trailing commas.
pub(super) fn read_object(script: &str) -> Result<(serde_json::Value, &str), ParseError> {
    static DEFAULT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^\s*(?:export\s+default\b|(?:module\.exports|export)\s*=)\s*([\w$]*)")
            .expect("valid regex")
    });
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?m)^\s*(export\s+|exports\.)?(?:(?:const|let|var)\s+)?([\w$]+)\b[^=;{}]*=[^=;{}]*\{",
        )
        .expect("valid regex")
    });
    let invalid = |problem: String| ParseError::InvalidFormat(problem);
    // Without the comments, an apostrophe or brace in one cannot end the object.
    let code = blank_comments(script);
    let named: Vec<(bool, &str, usize)> = NAMED
        .captures_iter(&code)
        .map(|found| {
            let whole = found.get(0).expect("the whole match");
            let name = found.get(2).expect("a name").as_str();
            (found.get(1).is_some(), name, whole.end() - 1)
        })
        .collect();
    let start = match DEFAULT.captures(&code) {
        Some(default) => {
            let object = named.iter().find(|(_, name, _)| *name == &default[1]);
            object.map_or(default.get(0).expect("the whole match").end(), |found| {
                found.2
            })
        }
        None => {
            let exported: Vec<_> = named
                .iter()
                .filter(|(is_exported, ..)| *is_exported)
                .collect();
            if exported.len() > 1 {
                let names: Vec<&str> = exported.iter().map(|(_, name, _)| *name).collect();
                return Err(invalid(format!(
                    "this file has several objects: {}. Only one can be read, with \"export default\"",
                    names.join(", ")
                )));
            }
            exported
                .first()
                .copied()
                .or(named.first())
                .map_or(0, |found| found.2)
        }
    };
    let literal = extract_object_literal(&code[start..])
        .ok_or_else(|| invalid("No object literal found in the script".to_string()))?;
    let start = start
        + code[start..]
            .find('{')
            .expect("an object starts with a brace");
    let object = parse_json5(literal)
        .map_err(|e| ParseError::Json(format!("Failed to parse the object literal: {e}")))?;
    Ok((object, &script[start..start + literal.len()]))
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

        let (json_value, object) = read_object(text)?;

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
        attach_comments(
            &mut entries,
            script_comments(object, false),
            CommentRole::Translator,
        );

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
        let parsed = read_object("{ greeting: 'Hello' }").unwrap().0;
        assert_eq!(parsed["greeting"], "Hello");
    }

    #[test]
    fn test_clean_object_for_json_unquoted_keys() {
        let parsed = read_object("{ greeting: \"Hello\", farewell: \"Bye\" }")
            .unwrap()
            .0;
        assert_eq!(parsed["greeting"], "Hello");
        assert_eq!(parsed["farewell"], "Bye");
    }

    #[test]
    fn test_clean_object_for_json_trailing_comma() {
        let parsed = read_object("{ greeting: \"Hello\", }").unwrap().0;
        assert_eq!(parsed["greeting"], "Hello");
    }

    #[test]
    fn test_blank_comments() {
        let input = "// é\nvar x = 1; /* in\nline */ var y = \"//\";";
        let blank = "     \nvar x = 1;      \n        var y = \"//\";";
        assert_eq!(blank_comments(input), blank);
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
