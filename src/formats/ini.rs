use super::*;
use indexmap::IndexMap;

pub struct Parser;
pub struct Writer;

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

/// Represents one raw key-value pair with associated metadata before IR conversion.
#[derive(Debug)]
struct RawEntry {
    section: Option<String>,
    key: String,
    value: String,
    delimiter: char,
}

fn parse_ini_content(content: &str) -> Result<I18nResource, ParseError> {
    let mut raw_entries: Vec<RawEntry> = Vec::new();
    let mut current_section: Option<String> = None;
    let mut comments = Comments::default();
    let mut first_delimiter: Option<char> = None;
    let mut first_comment_char: Option<char> = None;

    // How far in the last text starts
    let mut last_indent: Option<usize> = None;

    for (i, line) in content.lines().enumerate() {
        let trimmed = line.trim();

        if trimmed.is_empty() {
            comments.blank_line();
            continue;
        }

        // Comment lines (# or ;)
        if trimmed.starts_with(';') || trimmed.starts_with('#') {
            let ch = trimmed.chars().next().expect("non-empty trimmed");
            if first_comment_char.is_none() {
                first_comment_char = Some(ch);
            }
            comments.add(trimmed);
            continue;
        }

        // Section header [section]
        if trimmed.starts_with('[') {
            if let Some(end) = trimmed.find(']') {
                let section_name = trimmed[1..end].trim().to_string();
                comments.next_group();
                last_indent = None;
                current_section = Some(section_name);
                continue;
            }
        }

        let indent = line.len() - line.trim_start().len();
        let Some((key, value, delimiter)) = split_ini_kv(trimmed) else {
            // Python writes the next line of a text further in.
            let is_next_line = last_indent.is_some_and(|last| indent > last);
            let last = raw_entries.last_mut().filter(|_| is_next_line);
            let last = last.ok_or_else(|| {
                ParseError::InvalidFormat(format!("Cannot read INI line {}: {trimmed}", i + 1))
            })?;
            last.value.push('\n');
            last.value.push_str(&unescape_ini_value(trimmed));
            continue;
        };
        {
            last_indent = Some(indent);
            if first_delimiter.is_none() {
                first_delimiter = Some(delimiter);
            }

            comments.text(&make_full_key(&current_section, &key));
            comments.next_line();
            raw_entries.push(RawEntry {
                section: current_section.clone(),
                key,
                value,
                delimiter,
            });
        }
    }

    // Joomla and PHP have every text in quotes, which are no part of it.
    let is_quoted = |raw: &RawEntry| {
        let text = raw.value.strip_prefix('"');
        text.is_some_and(|text| text.ends_with('"'))
    };
    let quoted = raw_entries.iter().any(is_quoted)
        && raw_entries
            .iter()
            .all(|raw| raw.value.is_empty() || is_quoted(raw));
    for raw in raw_entries.iter_mut().filter(|_| quoted) {
        let text = raw
            .value
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'));
        raw.value = text.unwrap_or_default().replace("\\\"", "\"");
    }

    // Now group plural keys and build IR entries
    let mut entries = group_entries(raw_entries)?;
    attach_comments(&mut entries, comments.found, CommentRole::General);

    Ok(I18nResource {
        metadata: ResourceMetadata {
            source_format: FormatId::Ini,
            format_ext: Some(FormatExtension::Ini(IniExt {
                section: None,
                delimiter: first_delimiter,
                comment_char: first_comment_char,
                quoted,
            })),
            ..Default::default()
        },
        entries,
    })
}

/// Unescape an INI value: handles \n, \t, \r, \\.
fn unescape_ini_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek() {
                Some(&'n') => {
                    chars.next();
                    out.push('\n');
                }
                Some(&'t') => {
                    chars.next();
                    out.push('\t');
                }
                Some(&'r') => {
                    chars.next();
                    out.push('\r');
                }
                Some(&'\\') => {
                    chars.next();
                    out.push('\\');
                }
                _ => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Escape an INI value: escapes \n, \t, \r, \\.
fn escape_ini_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

/// Split a line into key, value, and delimiter.
fn split_ini_kv(line: &str) -> Option<(String, String, char)> {
    let equals = line.find('=');
    // `menu:file = File` has a colon in its name, and `sum: 1 + 1 = 2` an equals sign
    // in its text.
    let is_separator = |colon: &usize| {
        let after = &line[colon + 1..];
        let is_end = after.is_empty() || after.starts_with(char::is_whitespace);
        equals.is_none_or(|equals| *colon < equals && is_end)
    };
    let at = line.find(':').filter(is_separator).or(equals)?;
    let (key, value) = (line[..at].trim(), line[at + 1..].trim());
    let delimiter = line[at..].chars().next()?;
    (!key.is_empty()).then(|| (key.to_string(), unescape_ini_value(value), delimiter))
}

/// Build the full IR key from section and key name.
fn make_full_key(section: &Option<String>, key: &str) -> String {
    match section {
        Some(sec) => format!("{sec}.{key}"),
        None => key.to_string(),
    }
}

/// Group raw entries into IR entries, handling plural suffixes.
fn group_entries(raw_entries: Vec<RawEntry>) -> Result<IndexMap<String, I18nEntry>, ParseError> {
    // First pass: collect all full keys to detect plural groups
    // A plural group requires at least an _other form.
    let mut plural_bases: IndexMap<String, IndexMap<String, usize>> = IndexMap::new();
    let mut non_plural_indices: Vec<usize> = Vec::new();

    for (i, raw) in raw_entries.iter().enumerate() {
        let full_key = make_full_key(&raw.section, &raw.key);
        if let Some((base, category)) = strip_plural_suffix(&full_key) {
            plural_bases
                .entry(base.to_string())
                .or_default()
                .insert(category.to_string(), i);
        } else {
            non_plural_indices.push(i);
        }
    }

    let mut entries = IndexMap::new();

    // Process plural groups (only if they have _other)
    let mut consumed: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let keys: std::collections::HashSet<String> = raw_entries
        .iter()
        .map(|raw| make_full_key(&raw.section, &raw.key))
        .collect();
    for (base_key, category_map) in &plural_bases {
        // A text can have the name of the plural as well.
        if !category_map.contains_key("other") || keys.contains(base_key) {
            // Not a valid plural group; treat each as a regular entry
            for &idx in category_map.values() {
                non_plural_indices.push(idx);
            }
            continue;
        }

        let mut ps = PluralSet::default();
        let mut section = None;
        let mut delimiter = '=';

        for (category, &idx) in category_map {
            consumed.insert(idx);
            let raw = &raw_entries[idx];
            if section.is_none() {
                section = raw.section.clone();
            }
            delimiter = raw.delimiter;

            match category.as_str() {
                "zero" => ps.zero = Some(raw.value.clone()),
                "one" => ps.one = Some(raw.value.clone()),
                "two" => ps.two = Some(raw.value.clone()),
                "few" => ps.few = Some(raw.value.clone()),
                "many" => ps.many = Some(raw.value.clone()),
                "other" => ps.other = raw.value.clone(),
                _ => {}
            }
        }

        let entry = I18nEntry {
            key: base_key.clone(),
            value: EntryValue::Plural(ps),
            format_ext: Some(FormatExtension::Ini(IniExt {
                section,
                delimiter: Some(delimiter),
                comment_char: None,
                quoted: false,
            })),
            ..Default::default()
        };
        entries.insert(base_key.clone(), entry);
    }

    // Process non-plural entries
    // Sort to maintain original order
    non_plural_indices.sort();
    for idx in non_plural_indices {
        if consumed.contains(&idx) {
            continue;
        }
        let raw = &raw_entries[idx];
        let full_key = make_full_key(&raw.section, &raw.key);

        let entry = I18nEntry {
            key: full_key.clone(),
            value: EntryValue::Simple(raw.value.clone()),
            format_ext: Some(FormatExtension::Ini(IniExt {
                section: raw.section.clone(),
                delimiter: Some(raw.delimiter),
                comment_char: None,
                quoted: false,
            })),
            ..Default::default()
        };
        entries.insert(full_key, entry);
    }

    Ok(entries)
}

// ---------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------

fn write_ini(resource: &I18nResource) -> String {
    let mut out = String::new();

    // Determine default delimiter from resource metadata
    let (default_delim, is_quoted) = match &resource.metadata.format_ext {
        Some(FormatExtension::Ini(ext)) => (ext.delimiter.unwrap_or('='), ext.quoted),
        _ => ('=', false),
    };

    // Group entries by section
    let mut sections: IndexMap<Option<String>, Vec<(&String, &I18nEntry)>> = IndexMap::new();

    for (key, entry) in &resource.entries {
        let section = match &entry.format_ext {
            Some(FormatExtension::Ini(ext)) => ext.section.clone(),
            _ => {
                // Try to derive section from dotted key. A name in brackets ends
                // at the first one.
                let section = split_group(key).map(|(section, _)| section.to_string());
                section.filter(|section| !section.contains(['[', ']']))
            }
        };
        sections.entry(section).or_default().push((key, entry));
    }

    // Ensure root-level entries (None section) come before named sections
    sections.sort_by(|k1, _, k2, _| match (k1, k2) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        (Some(a), Some(b)) => a.cmp(b),
    });

    let mut first_section = true;
    for (section, section_entries) in &sections {
        if !first_section {
            out.push('\n');
        }
        first_section = false;

        // Write section header
        if let Some(sec) = section {
            out.push_str(&format!("[{sec}]\n"));
        }

        for (full_key, entry) in section_entries {
            let delim = match &entry.format_ext {
                Some(FormatExtension::Ini(ext)) => ext.delimiter.unwrap_or(default_delim),
                _ => default_delim,
            };

            // Determine the local key (strip section prefix)
            let local_key = match section {
                Some(sec) => {
                    let prefix = format!("{sec}.");
                    if full_key.starts_with(&prefix) {
                        &full_key[prefix.len()..]
                    } else {
                        full_key.as_str()
                    }
                }
                None => full_key.as_str(),
            };

            // Write comments
            for comment in &entry.comments {
                for line in comment_lines(&comment.text) {
                    out.push_str(&format!("# {line}\n"));
                }
            }

            let line = |name: &str, text: &str| match is_quoted {
                true => {
                    let text = escape_ini_value(text).replace('"', "\\\"");
                    format!("{name}{delim}\"{text}\"\n")
                }
                false => format!("{name} {delim} {}\n", escape_ini_value(text)),
            };
            match &entry.value {
                EntryValue::Plural(set) => {
                    // Write each plural form as separate key with suffix
                    let forms = [&set.zero, &set.one, &set.two, &set.few, &set.many];
                    let forms = forms.into_iter().map(Option::as_ref);
                    for (text, (suffix, _)) in forms.chain([Some(&set.other)]).zip(PLURAL_SUFFIXES)
                    {
                        if let Some(text) = text {
                            out.push_str(&line(&format!("{local_key}{suffix}"), text));
                        }
                    }
                }
                EntryValue::Simple(text) => out.push_str(&line(local_key, text)),
                EntryValue::Array(texts) => out.push_str(&line(local_key, &texts.join(", "))),
                EntryValue::Select(set) => {
                    let text = set.cases.values().next().cloned().unwrap_or_default();
                    out.push_str(&line(local_key, &text));
                }
                EntryValue::MultiVariablePlural(plurals) => {
                    out.push_str(&line(local_key, &plurals.pattern));
                }
            }
        }
    }

    out
}

// ---------------------------------------------------------------------------
// Trait implementations
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension == ".ini" {
            return Confidence::Definite;
        }
        if let Ok(s) = std::str::from_utf8(content) {
            // Heuristic: look for [section] headers
            let has_section = s.lines().any(|line| {
                let t = line.trim();
                t.starts_with('[') && t.ends_with(']')
            });
            let has_kv = s.lines().any(|line| {
                let t = line.trim();
                !t.is_empty()
                    && !t.starts_with('#')
                    && !t.starts_with(';')
                    && !t.starts_with('[')
                    && t.contains('=')
            });
            if has_section && has_kv {
                return Confidence::High;
            }
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        let text = std::str::from_utf8(content)
            .map_err(|e| ParseError::InvalidFormat(format!("Invalid UTF-8: {e}")))?;
        parse_ini_content(text)
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: true,
            arrays: false,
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
            ..Default::default()
        }
    }
}

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        let output = write_ini(resource);
        Ok(output.into_bytes())
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }

    fn content_warnings(&self, resource: &I18nResource) -> Vec<DataLossWarning> {
        // `=` and `:` end a key, `#` and `;` start a comment, `[` a section.
        rejected_names(resource, "INI", |name| {
            !name.is_empty()
                && !name.contains(['=', ':', '\n', '\r'])
                && !name.starts_with(['#', ';', '['])
                && name.trim() == name
        })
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
        assert_eq!(strip_plural_suffix("items_zero"), Some(("items", "zero")));
        assert_eq!(strip_plural_suffix("items"), None);
        assert_eq!(strip_plural_suffix("_other"), None);
    }

    #[test]
    fn test_split_ini_kv() {
        let result = split_ini_kv("greeting = Hello, World!");
        assert!(result.is_some());
        let (key, value, delim) = result.expect("should parse");
        assert_eq!(key, "greeting");
        assert_eq!(value, "Hello, World!");
        assert_eq!(delim, '=');
    }

    #[test]
    fn test_split_ini_kv_colon() {
        let result = split_ini_kv("greeting : Hello");
        assert!(result.is_some());
        let (key, value, delim) = result.expect("should parse");
        assert_eq!(key, "greeting");
        assert_eq!(value, "Hello");
        assert_eq!(delim, ':');
    }

    #[test]
    fn test_parse_basic_sections() {
        let input =
            "[general]\ngreeting = Hello\nfarewell = Goodbye\n\n[messages]\nwelcome = Welcome";
        let resource = parse_ini_content(input).expect("should parse");
        assert_eq!(resource.entries.len(), 3);
        assert!(resource.entries.contains_key("general.greeting"));
        assert!(resource.entries.contains_key("general.farewell"));
        assert!(resource.entries.contains_key("messages.welcome"));
    }

    #[test]
    fn test_parse_no_section() {
        let input = "greeting = Hello\nfarewell = Goodbye";
        let resource = parse_ini_content(input).expect("should parse");
        assert_eq!(resource.entries.len(), 2);
        assert!(resource.entries.contains_key("greeting"));
        assert!(resource.entries.contains_key("farewell"));
    }

    #[test]
    fn test_parse_comments() {
        let input = "; This is a comment\ngreeting = Hello";
        let resource = parse_ini_content(input).expect("should parse");
        let entry = resource.entries.get("greeting").expect("should exist");
        assert_eq!(entry.comments.len(), 1);
        assert_eq!(entry.comments[0].text, "This is a comment");
    }

    #[test]
    fn test_parse_plurals() {
        let input = "[plurals]\nitems_one = %d item\nitems_other = %d items";
        let resource = parse_ini_content(input).expect("should parse");
        assert_eq!(resource.entries.len(), 1);
        let entry = resource.entries.get("plurals.items").expect("should exist");
        match &entry.value {
            EntryValue::Plural(ps) => {
                assert_eq!(ps.one, Some("%d item".to_string()));
                assert_eq!(ps.other, "%d items".to_string());
            }
            _ => panic!("Expected plural value"),
        }
    }

    #[test]
    fn test_make_full_key() {
        assert_eq!(
            make_full_key(&Some("general".to_string()), "greeting"),
            "general.greeting"
        );
        assert_eq!(make_full_key(&None, "greeting"), "greeting");
    }
}
