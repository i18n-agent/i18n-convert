use super::*;
use indexmap::IndexMap;

pub struct Parser;
pub struct Writer;

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

/// A raw entry extracted from the NEON file before IR conversion.
#[derive(Debug)]
struct RawEntry {
    key: String,
    value: String,
    comments: Vec<String>,
}

/// Read one string at the start of `s`: 'single' (`''` is a quote), "double"
/// (JSON escapes), or bare up to `end`. Returns it with the rest of the line.
fn read_string(s: &str, end: fn(&str) -> bool) -> Option<(String, &str)> {
    let s = s.trim_start();
    let quote = s.chars().next().filter(|c| "\"'".contains(*c));
    let Some(quote) = quote else {
        let stop = s
            .char_indices()
            .find(|(i, _)| end(&s[*i..]))
            .map_or(s.len(), |(i, _)| i);
        return Some((s[..stop].trim_end().to_string(), &s[stop..]));
    };
    let mut chars = s.char_indices().skip(1).peekable();
    while let Some((i, c)) = chars.next() {
        if quote == '"' && c == '\\' {
            chars.next();
        } else if c == quote {
            if quote == '\'' && chars.peek().is_some_and(|(_, c)| *c == '\'') {
                chars.next();
                continue;
            }
            let (body, rest) = (&s[1..i], &s[i + 1..]);
            let text = if quote == '"' {
                // `\_` is a no-break space, the one escape JSON does not have.
                // A tab can stand in the text as it is, which JSON does not allow.
                let json = body.replace("\\\\", "\u{0}").replace("\\_", "\u{a0}");
                let json = json.replace('\t', "\\t");
                serde_json::from_str(&format!("\"{}\"", json.replace('\u{0}', "\\\\"))).ok()?
            } else {
                body.replace("''", "'")
            };
            return Some((text, rest));
        }
    }
    None
}

/// A key ends at a colon that is followed by a space or the end of the line.
fn ends_key(rest: &str) -> bool {
    rest.strip_prefix(':')
        .is_some_and(|after| after.is_empty() || after.starts_with([' ', '\t']))
}

/// A bare value ends where a comment starts.
fn ends_value(rest: &str) -> bool {
    rest.starts_with(" #") || rest.starts_with("\t#")
}

/// Parse NEON content into raw entries with the keys of `join_key`.
fn parse_neon_content(content: &str) -> Result<I18nResource, ParseError> {
    let mut raw_entries: Vec<RawEntry> = Vec::new();
    let mut pending_comments: Vec<String> = Vec::new();

    // Stack to track nesting: (indent_level, key_prefix)
    let mut key_stack: Vec<(usize, String)> = Vec::new();

    // Detect indent unit from first indented line
    let mut indent_unit: Option<usize> = None;
    for line in content.lines() {
        if line.is_empty() || line.trim().is_empty() || line.trim().starts_with('#') {
            continue;
        }
        let leading: usize = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
        if leading > 0 {
            // Check if it's tabs
            let first_ws = line.chars().next().unwrap_or(' ');
            if first_ws == '\t' {
                indent_unit = Some(1); // tab-based
            } else {
                indent_unit = Some(leading); // space-based, use first indent as unit
            }
            break;
        }
    }
    let indent_size = indent_unit.unwrap_or(1);

    for (line_index, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        let unreadable = || {
            ParseError::InvalidFormat(format!(
                "Cannot read NEON line {}: {trimmed}",
                line_index + 1
            ))
        };

        // Blank lines reset pending comments
        if trimmed.is_empty() {
            pending_comments.clear();
            continue;
        }

        // Comment lines
        if let Some(text) = trimmed.strip_prefix('#') {
            let text = if let Some(stripped) = text.strip_prefix(' ') {
                stripped
            } else {
                text
            };
            pending_comments.push(text.to_string());
            continue;
        }

        // Determine indentation level
        let leading_ws: usize = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
        let current_level = if leading_ws == 0 {
            0
        } else {
            let first_ws = line.chars().next().unwrap_or(' ');
            if first_ws == '\t' {
                leading_ws // each tab is one level
            } else {
                // space-based indentation
                leading_ws.checked_div(indent_size).unwrap_or(0)
            }
        };

        // Pop key_stack to match current level
        while let Some(&(level, _)) = key_stack.last() {
            if level >= current_level {
                key_stack.pop();
            } else {
                break;
            }
        }

        // Parse key: value or key: (section header for nesting)
        {
            let (key_part, rest) = read_string(trimmed, ends_key).ok_or_else(unreadable)?;
            let value_part = match rest.trim_start().strip_prefix(':') {
                Some(value) => value.trim(),
                None => return Err(unreadable()),
            };

            // Build full key from stack. The items of a list have names here.
            let names = key_stack.iter().map(|(_, name)| name).chain([&key_part]);
            let full_key = names
                .flat_map(|name| split_positions(name))
                .fold(String::new(), |group, name| join_key(&group, name));

            if value_part.is_empty() || value_part.starts_with('#') {
                // This is a section/group key — push onto stack for nesting
                key_stack.push((current_level, key_part));
                // Comments before a section header annotate the section itself,
                // not the first child — so consume them here.
                pending_comments.clear();
            } else {
                // This is a concrete key-value pair
                let (value, rest) = read_string(value_part, ends_value).ok_or_else(unreadable)?;
                let rest = rest.trim();
                if !rest.is_empty() && !rest.starts_with('#') {
                    return Err(unreadable());
                }

                raw_entries.push(RawEntry {
                    key: full_key,
                    value,
                    comments: std::mem::take(&mut pending_comments),
                });
            }
        }
    }

    // Group entries into IR, handling plural suffixes
    let entries = group_entries(raw_entries)?;

    Ok(I18nResource {
        metadata: ResourceMetadata {
            source_format: FormatId::Neon,
            format_ext: Some(FormatExtension::Neon(NeonExt {})),
            ..Default::default()
        },
        entries: from_nested(entries),
    })
}

/// Group raw entries into IR entries, handling plural suffixes.
fn group_entries(raw_entries: Vec<RawEntry>) -> Result<IndexMap<String, I18nEntry>, ParseError> {
    // First pass: detect plural groups
    let mut plural_bases: IndexMap<String, IndexMap<String, usize>> = IndexMap::new();
    let mut non_plural_indices: Vec<usize> = Vec::new();

    for (i, raw) in raw_entries.iter().enumerate() {
        if let Some((base, category)) = strip_plural_suffix(&raw.key) {
            plural_bases
                .entry(base.to_string())
                .or_default()
                .insert(category.to_string(), i);
        } else {
            non_plural_indices.push(i);
        }
    }

    let mut entries = IndexMap::new();
    let mut consumed: std::collections::HashSet<usize> = std::collections::HashSet::new();

    // Process plural groups (only if they have _other)
    let keys: std::collections::HashSet<&str> =
        raw_entries.iter().map(|raw| raw.key.as_str()).collect();
    for (base_key, category_map) in &plural_bases {
        // A text can have the name of the plural as well.
        if !category_map.contains_key("other") || keys.contains(base_key.as_str()) {
            // Not a valid plural group; treat each as a regular entry
            for &idx in category_map.values() {
                non_plural_indices.push(idx);
            }
            continue;
        }

        let mut ps = PluralSet::default();
        let mut comments = Vec::new();

        for (category, &idx) in category_map {
            consumed.insert(idx);
            let raw = &raw_entries[idx];

            match category.as_str() {
                "zero" => ps.zero = Some(raw.value.clone()),
                "one" => ps.one = Some(raw.value.clone()),
                "two" => ps.two = Some(raw.value.clone()),
                "few" => ps.few = Some(raw.value.clone()),
                "many" => ps.many = Some(raw.value.clone()),
                "other" => ps.other = raw.value.clone(),
                _ => {}
            }

            // Collect comments from the first entry
            if comments.is_empty() {
                for text in &raw.comments {
                    if !text.is_empty() {
                        comments.push(Comment {
                            text: text.clone(),
                            role: CommentRole::General,
                            priority: None,
                            annotates: None,
                        });
                    }
                }
            }
        }

        let entry = I18nEntry {
            key: base_key.clone(),
            value: EntryValue::Plural(ps),
            comments,
            ..Default::default()
        };
        entries.insert(base_key.clone(), entry);
    }

    // Process non-plural entries
    non_plural_indices.sort();
    for idx in non_plural_indices {
        if consumed.contains(&idx) {
            continue;
        }
        let raw = &raw_entries[idx];

        let mut entry_comments = Vec::new();
        for text in &raw.comments {
            if !text.is_empty() {
                entry_comments.push(Comment {
                    text: text.clone(),
                    role: CommentRole::General,
                    priority: None,
                    annotates: None,
                });
            }
        }

        let entry = I18nEntry {
            key: raw.key.clone(),
            value: EntryValue::Simple(raw.value.clone()),
            comments: entry_comments,
            ..Default::default()
        };
        entries.insert(raw.key.clone(), entry);
    }

    Ok(entries)
}

// ---------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------

/// Represents a node in the nested key tree for writing.
enum NeonNode {
    Leaf(String, Vec<Comment>), // (value, comments)
    Branch(IndexMap<String, NeonNode>),
}

/// Build a tree from the keys.
fn build_tree(resource: &I18nResource) -> IndexMap<String, NeonNode> {
    let mut root: IndexMap<String, NeonNode> = IndexMap::new();

    // First, expand plurals back into suffix keys
    let mut flat_entries: Vec<(String, String, Vec<Comment>)> = Vec::new();

    for (key, entry) in to_nested(resource) {
        match &entry.value {
            EntryValue::Simple(val) => {
                flat_entries.push((key, val.clone(), entry.comments.clone()));
            }
            EntryValue::Plural(ps) => {
                // Expand plural into individual suffix keys. The comments are above
                // the first one.
                let mut comments = entry.comments.clone();
                let forms = [&ps.zero, &ps.one, &ps.two, &ps.few, &ps.many];
                let forms = forms.into_iter().map(Option::as_ref);
                for (text, (suffix, _)) in forms.chain([Some(&ps.other)]).zip(PLURAL_SUFFIXES) {
                    if let Some(text) = text {
                        let comments = std::mem::take(&mut comments);
                        flat_entries.push((format!("{key}{suffix}"), text.clone(), comments));
                    }
                }
            }
            EntryValue::Array(arr) => {
                flat_entries.push((key, arr.join(", "), entry.comments.clone()));
            }
            EntryValue::Select(ss) => {
                let val = ss.cases.values().next().cloned().unwrap_or_default();
                flat_entries.push((key, val, entry.comments.clone()));
            }
            EntryValue::MultiVariablePlural(mvp) => {
                flat_entries.push((key, mvp.pattern.clone(), entry.comments.clone()));
            }
        }
    }

    for (full_key, value, comments) in flat_entries {
        let parts: Vec<String> = full_key.split('.').map(plain).collect();
        insert_into_tree(&mut root, &parts, value, comments);
    }

    root
}

fn insert_into_tree(
    tree: &mut IndexMap<String, NeonNode>,
    parts: &[String],
    value: String,
    comments: Vec<Comment>,
) {
    if parts.is_empty() {
        return;
    }

    if parts.len() == 1 {
        tree.insert(parts[0].to_string(), NeonNode::Leaf(value, comments));
        return;
    }

    let key = parts[0].to_string();
    let sub_tree = tree
        .entry(key)
        .or_insert_with(|| NeonNode::Branch(IndexMap::new()));

    if let NeonNode::Branch(ref mut branch) = sub_tree {
        insert_into_tree(branch, &parts[1..], value, comments);
    }
}

/// Write NEON output from the nested tree.
fn write_neon(resource: &I18nResource) -> String {
    let tree = build_tree(resource);
    let mut out = String::new();
    write_tree(&tree, 0, &mut out);
    out
}

fn write_tree(tree: &IndexMap<String, NeonNode>, depth: usize, out: &mut String) {
    let indent = "\t".repeat(depth);

    for (key, node) in tree {
        match node {
            NeonNode::Leaf(value, comments) => {
                // Write comments
                for comment in comments {
                    for line in comment_lines(&comment.text) {
                        out.push_str(&format!("{indent}# {line}\n"));
                    }
                }
                // Determine if quoting is needed
                let formatted_value = format_neon_value(value);
                let key = format_neon_value(key);
                out.push_str(&format!("{indent}{key}: {formatted_value}\n"));
            }
            NeonNode::Branch(sub_tree) => {
                out.push_str(&format!("{indent}{}:\n", format_neon_value(key)));
                write_tree(sub_tree, depth + 1, out);
            }
        }
    }
}

/// Write a NEON key or value, quoted unless it is plain text that no reader
/// can take for a number, a keyword, a list or an entity.
fn format_neon_value(value: &str) -> String {
    const KEYWORDS: [&str; 7] = ["true", "false", "yes", "no", "on", "off", "null"];
    let plain = value.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && !value.contains(|c: char| "#,:=[]{}()`%".contains(c) || c.is_control())
        && !value.ends_with(' ')
        && !KEYWORDS.contains(&value.to_ascii_lowercase().as_str());
    if plain {
        value.to_string()
    } else {
        // NEON's double-quoted strings use the escapes of JSON.
        serde_json::Value::String(value.to_string()).to_string()
    }
}

// ---------------------------------------------------------------------------
// Trait implementations
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, _content: &[u8]) -> Confidence {
        if extension == ".neon" {
            Confidence::Definite
        } else {
            Confidence::None
        }
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        let text = std::str::from_utf8(content)
            .map_err(|e| ParseError::InvalidFormat(format!("Invalid UTF-8: {e}")))?;
        parse_neon_content(text)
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
            nests_keys: true,
            ..Default::default()
        }
    }
}

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        let output = write_neon(resource);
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
        assert_eq!(strip_plural_suffix("items_zero"), Some(("items", "zero")));
        assert_eq!(strip_plural_suffix("items"), None);
        assert_eq!(strip_plural_suffix("_other"), None);
    }

    #[test]
    fn test_unquote_neon() {
        assert_eq!(read_string("hello", ends_value).unwrap().0, "hello");
        assert_eq!(read_string("\"hello\"", ends_value).unwrap().0, "hello");
        assert_eq!(read_string("'hello'", ends_value).unwrap().0, "hello");
        assert_eq!(read_string("  hello  ", ends_value).unwrap().0, "hello");
    }

    #[test]
    fn test_parse_basic() {
        let input = "greeting: Hello\nfarewell: Goodbye";
        let resource = parse_neon_content(input).expect("should parse");
        assert_eq!(resource.entries.len(), 2);
        assert!(resource.entries.contains_key("greeting"));
        assert!(resource.entries.contains_key("farewell"));
    }

    #[test]
    fn test_parse_nested() {
        let input = "messages:\n\twelcome: Hello\n\terror:\n\t\tnot_found: 404";
        let resource = parse_neon_content(input).expect("should parse");
        assert_eq!(resource.entries.len(), 2);
        assert!(resource.entries.contains_key("messages.welcome"));
        assert!(resource.entries.contains_key("messages.error.not_found"));
    }

    #[test]
    fn test_parse_comments() {
        let input = "# A greeting\ngreeting: Hello";
        let resource = parse_neon_content(input).expect("should parse");
        let entry = resource.entries.get("greeting").expect("should exist");
        assert_eq!(entry.comments.len(), 1);
        assert_eq!(entry.comments[0].text, "A greeting");
    }

    #[test]
    fn test_parse_plurals() {
        let input = "items_one: 1 item\nitems_other: many items";
        let resource = parse_neon_content(input).expect("should parse");
        assert_eq!(resource.entries.len(), 1);
        let entry = resource.entries.get("items").expect("should exist");
        match &entry.value {
            EntryValue::Plural(ps) => {
                assert_eq!(ps.one, Some("1 item".to_string()));
                assert_eq!(ps.other, "many items");
            }
            other => panic!("Expected plural, got {other:?}"),
        }
    }

    #[test]
    fn test_format_neon_value() {
        assert_eq!(format_neon_value("Hello"), "Hello");
        assert_eq!(format_neon_value("%count% items"), "\"%count% items\"");
        assert_eq!(format_neon_value("true"), "\"true\"");
        assert_eq!(format_neon_value(""), "\"\"");
    }
}
