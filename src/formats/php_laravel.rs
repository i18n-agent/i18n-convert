use super::*;

pub struct Parser;
pub struct Writer;

// ---------------------------------------------------------------------------
// Parser helpers
// ---------------------------------------------------------------------------

/// Unescape a PHP single-quoted string: only \' and \\ are escape sequences.
fn unescape_single_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek() {
                Some(&'\'') => {
                    chars.next();
                    out.push('\'');
                }
                Some(&'\\') => {
                    chars.next();
                    out.push('\\');
                }
                _ => {
                    // In PHP single-quoted strings, other backslashes are literal
                    out.push('\\');
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Unescape a PHP double-quoted string: handles \", \\, \n, \t, \r, \$, etc.
fn unescape_double_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek() {
                Some(&'"') => {
                    chars.next();
                    out.push('"');
                }
                Some(&'\\') => {
                    chars.next();
                    out.push('\\');
                }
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
                Some(&'$') => {
                    chars.next();
                    out.push('$');
                }
                _ => {
                    out.push('\\');
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Escape a string value for PHP single-quoted output.
fn escape_single_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\'' => out.push_str("\\'"),
            '\\' => out.push_str("\\\\"),
            other => out.push(other),
        }
    }
    out
}

/// A parsed token from the PHP array content.
#[derive(Debug)]
enum PhpToken {
    /// A key-value pair with optional preceding comment
    Entry {
        key: String,
        value: String,
        comment: Option<String>,
    },
    /// A nested array: 'key' => [ ... ]
    NestedArray {
        key: String,
        entries: Vec<PhpToken>,
        comment: Option<String>,
    },
}

/// Parse a PHP quoted string (single or double quoted).
/// The opening quote should already be consumed; `quote_char` indicates which.
fn parse_php_string(
    chars: &mut std::iter::Peekable<std::str::Chars>,
    quote_char: char,
) -> Result<String, ParseError> {
    let mut raw = String::new();
    loop {
        match chars.next() {
            Some('\\') => {
                raw.push('\\');
                match chars.next() {
                    Some(c) => raw.push(c),
                    None => {
                        return Err(ParseError::InvalidFormat(
                            "Unexpected end of input in escape sequence".to_string(),
                        ));
                    }
                }
            }
            Some(c) if c == quote_char => {
                // End of string
                return if quote_char == '\'' {
                    Ok(unescape_single_quoted(&raw))
                } else {
                    Ok(unescape_double_quoted(&raw))
                };
            }
            Some(c) => raw.push(c),
            None => {
                return Err(ParseError::InvalidFormat(
                    "Unterminated string literal".to_string(),
                ));
            }
        }
    }
}

/// Try to consume and return a comment (//, # or /* */) at the current position.
/// Returns None if the next character is not the start of a comment.
fn try_parse_comment(
    chars: &mut std::iter::Peekable<std::str::Chars>,
) -> Result<Option<String>, ParseError> {
    if chars.next_if_eq(&'#').is_some() {
        let text: String = std::iter::from_fn(|| chars.next_if(|c| *c != '\n')).collect();
        return Ok(Some(text.trim().to_string()));
    }
    if chars.peek() != Some(&'/') {
        return Ok(None);
    }

    // We need to peek ahead two chars. Clone the iterator to check.
    let mut lookahead = chars.clone();
    lookahead.next(); // consume '/'
    match lookahead.peek() {
        Some(&'/') => {
            // Single-line comment
            chars.next(); // consume '/'
            chars.next(); // consume '/'
            let mut text = String::new();
            while let Some(c) = chars.next_if(|c| *c != '\n') {
                text.push(c);
            }
            Ok(Some(text.trim().to_string()))
        }
        Some(&'*') => {
            // Block comment
            chars.next(); // consume '/'
            chars.next(); // consume '*'
            let mut text = String::new();
            let mut found_end = false;
            while let Some(c) = chars.next() {
                if c == '*' {
                    if chars.peek() == Some(&'/') {
                        chars.next(); // consume '/'
                        found_end = true;
                        break;
                    } else {
                        text.push(c);
                    }
                } else {
                    text.push(c);
                }
            }
            if !found_end {
                return Err(ParseError::InvalidFormat(
                    "Unterminated block comment".to_string(),
                ));
            }
            Ok(Some(text.trim().to_string()))
        }
        _ => Ok(None),
    }
}

enum PhpValue {
    Text(String),
    Array(Vec<PhpToken>),
}

/// Read a string, `[...]` or `array(...)`.
fn parse_php_value(
    chars: &mut std::iter::Peekable<std::str::Chars>,
) -> Result<PhpValue, ParseError> {
    match chars.peek() {
        Some(&quote @ ('\'' | '"')) => {
            chars.next();
            Ok(PhpValue::Text(parse_php_string(chars, quote)?))
        }
        Some('[') => {
            chars.next();
            Ok(PhpValue::Array(parse_php_array_contents(chars, ']')?))
        }
        Some(c) if c.is_ascii_digit() => {
            let digits = std::iter::from_fn(|| chars.next_if(char::is_ascii_digit));
            Ok(PhpValue::Text(digits.collect()))
        }
        found => {
            let found = found.copied();
            for expected in "array".chars() {
                if chars
                    .next_if(|c| c.eq_ignore_ascii_case(&expected))
                    .is_none()
                {
                    return Err(ParseError::InvalidFormat(format!(
                        "Unexpected character {found:?} in PHP array"
                    )));
                }
            }
            skip_space(chars);
            match chars.next() {
                Some('(') => Ok(PhpValue::Array(parse_php_array_contents(chars, ')')?)),
                _ => Err(ParseError::InvalidFormat(
                    "Expected '(' after 'array'".to_string(),
                )),
            }
        }
    }
}

/// Parse the contents of a PHP array (between `[` and `]` or `array(` and `)`).
/// Returns a list of PhpTokens representing keys, values, and nested arrays.
fn parse_php_array_contents(
    chars: &mut std::iter::Peekable<std::str::Chars>,
    closing: char, // ']' or ')'
) -> Result<Vec<PhpToken>, ParseError> {
    let mut tokens = Vec::new();
    let mut pending_comment: Option<String> = None;
    // An item without a key gets the next position.
    let mut next_position = 0;

    loop {
        let has_blank_line = skip_space(chars);

        match chars.peek() {
            None => {
                return Err(ParseError::InvalidFormat(format!(
                    "Unexpected end of input, expected '{closing}'"
                )));
            }
            Some(&c) if c == closing => {
                chars.next(); // consume closing bracket/paren
                return Ok(tokens);
            }
            Some(&('/' | '#')) => {
                if let Some(comment) = try_parse_comment(chars)? {
                    let above = pending_comment.take().filter(|_| !has_blank_line);
                    let above = above.map_or(String::new(), |above| above + "\n");
                    pending_comment = Some(above + &comment);
                    continue;
                } else {
                    return Err(ParseError::InvalidFormat(
                        "Unexpected '/' in array".to_string(),
                    ));
                }
            }
            Some(_) => {
                let first = parse_php_value(chars)?;
                skip_space(chars);
                let mut ahead = chars.clone();
                let has_key = (ahead.next(), ahead.next()) == (Some('='), Some('>'));
                let (key, value) = match first {
                    PhpValue::Text(key) if has_key => {
                        *chars = ahead;
                        skip_space(chars);
                        (key, parse_php_value(chars)?)
                    }
                    value => {
                        next_position += 1;
                        (position_name(next_position - 1), value)
                    }
                };
                // The comma can be in front of a comment on the same line, or behind it.
                let mut comment = pending_comment.take();
                for _ in 0..2 {
                    while chars.next_if(|c| *c == ' ' || *c == '\t').is_some() {}
                    if let Some(beside) = try_parse_comment(chars)? {
                        let above = comment.map_or(String::new(), |above| above + "\n");
                        comment = Some(above + &beside);
                    }
                    chars.next_if_eq(&',');
                }
                tokens.push(match value {
                    PhpValue::Text(value) => PhpToken::Entry {
                        key,
                        value,
                        comment,
                    },
                    PhpValue::Array(entries) => PhpToken::NestedArray {
                        key,
                        entries,
                        comment,
                    },
                });

                // A comma on the next line
                let mut ahead = chars.clone();
                skip_space(&mut ahead);
                if ahead.next_if_eq(&',').is_some() {
                    *chars = ahead;
                }
            }
        }
    }
}

fn php_comment(text: &str) -> Comment {
    Comment {
        text: text.to_string(),
        role: CommentRole::General,
        priority: None,
        annotates: None,
    }
}

/// Flatten PhpTokens into IR entries with dot-separated keys.
fn flatten_tokens(tokens: &[PhpToken], prefix: &str, entries: &mut IndexMap<String, I18nEntry>) {
    for token in tokens {
        match token {
            PhpToken::Entry {
                key,
                value,
                comment,
            } => {
                let full_key = join_key(prefix, key);
                let mut entry = I18nEntry {
                    key: full_key.clone(),
                    value: EntryValue::Simple(value.clone()),
                    ..Default::default()
                };
                if let Some(text) = comment.as_ref().filter(|text| !text.is_empty()) {
                    entry.comments.push(php_comment(text));
                }
                entries.insert(full_key, entry);
            }
            PhpToken::NestedArray {
                key,
                entries: nested,
                comment,
            } => {
                let new_prefix = join_key(prefix, key);
                // A list of texts
                let text = |(i, token): (usize, &PhpToken)| match token {
                    PhpToken::Entry {
                        key,
                        value,
                        comment: None,
                    } if *key == position_name(i) => Some(value.clone()),
                    _ => None,
                };
                let texts: Option<Vec<String>> = nested.iter().enumerate().map(text).collect();
                if let Some(texts) = texts {
                    entries.insert(
                        new_prefix.clone(),
                        I18nEntry {
                            key: new_prefix,
                            value: EntryValue::Array(texts),
                            comments: comment.iter().map(|c| php_comment(c)).collect(),
                            ..Default::default()
                        },
                    );
                    continue;
                }
                let first = entries.len();
                flatten_tokens(nested, &new_prefix, entries);
                // What is about the group goes to its first text.
                if let (Some(text), Some((_, entry))) = (comment, entries.get_index_mut(first)) {
                    entry.comments.insert(0, php_comment(text));
                }
            }
        }
    }
}

/// Detect the quote style used for keys by scanning for the first `'=>` pattern.
fn detect_key_quote_style(content: &str) -> Option<String> {
    // Find `'=>` or `"=>` (with optional space before `=>`) to detect key quoting
    let bytes = content.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'=' && i + 1 < bytes.len() && bytes[i + 1] == b'>' {
            // Walk backwards past whitespace to find the closing quote
            let mut j = i;
            while j > 0 {
                j -= 1;
                let c = bytes[j];
                if c == b'\'' {
                    return Some("single".to_string());
                } else if c == b'"' {
                    return Some("double".to_string());
                } else if c == b' ' || c == b'\t' {
                    continue;
                } else {
                    break;
                }
            }
        }
    }
    Some("single".to_string())
}

/// Parse the full PHP file content into an I18nResource.
fn parse_php(content: &str) -> Result<I18nResource, ParseError> {
    let trimmed = content.trim();

    // Find `return [` or `return array(`
    let array_start = if let Some(pos) = trimmed.find("return [") {
        let after_return = pos + "return [".len();
        let remaining = &trimmed[after_return..];
        let mut chars = remaining.chars().peekable();

        parse_php_array_contents(&mut chars, ']')?
    } else if let Some(pos) = trimmed.find("return array(") {
        let after_return = pos + "return array(".len();
        let remaining = &trimmed[after_return..];
        let mut chars = remaining.chars().peekable();

        parse_php_array_contents(&mut chars, ')')?
    } else {
        return Err(ParseError::InvalidFormat(
            "PHP file must contain 'return [' or 'return array('".to_string(),
        ));
    };

    let mut entries = IndexMap::new();
    flatten_tokens(&array_start, "", &mut entries);

    // Detect quote style by checking the first key quote character in the source
    let quote_style = detect_key_quote_style(content);

    Ok(I18nResource {
        metadata: ResourceMetadata {
            source_format: FormatId::PhpLaravel,
            format_ext: Some(FormatExtension::PhpLaravel(PhpLaravelExt { quote_style })),
            ..Default::default()
        },
        entries: from_nested(entries),
    })
}

// ---------------------------------------------------------------------------
// Writer helpers
// ---------------------------------------------------------------------------

/// Escape a string value for PHP double-quoted output.
fn escape_double_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '$' => out.push_str("\\$"),
            other => out.push(other),
        }
    }
    out
}

/// Build nested structure from the keys, then write PHP array syntax.
fn write_php(resource: &I18nResource) -> String {
    let use_double = matches!(
        &resource.metadata.format_ext,
        Some(FormatExtension::PhpLaravel(PhpLaravelExt { quote_style: Some(ref qs) })) if qs == "double"
    );

    let mut out = String::new();
    out.push_str("<?php\n\nreturn [\n");

    // Build a tree structure from the keys
    let entries = to_nested(resource);
    let tree = build_tree(&entries);
    write_tree_entries(&tree, &entries, &mut out, 1, use_double);

    out.push_str("];\n");
    out
}

/// A tree node for reconstructing nested PHP arrays.
#[derive(Debug)]
enum TreeNode {
    Leaf(String), // full key to look up in entries
    Branch(IndexMap<String, TreeNode>),
}

/// Build a tree of TreeNodes from the flat entries map.
fn build_tree(entries: &IndexMap<String, &I18nEntry>) -> IndexMap<String, TreeNode> {
    let mut root: IndexMap<String, TreeNode> = IndexMap::new();

    for full_key in entries.keys() {
        let parts = split_key(full_key);
        insert_into_tree(&mut root, &parts, full_key);
    }

    root
}

fn insert_into_tree(node: &mut IndexMap<String, TreeNode>, parts: &[String], full_key: &str) {
    if parts.len() == 1 {
        node.insert(parts[0].to_string(), TreeNode::Leaf(full_key.to_string()));
        return;
    }

    let first = parts[0].to_string();
    let rest = &parts[1..];

    let child = node
        .entry(first)
        .or_insert_with(|| TreeNode::Branch(IndexMap::new()));

    match child {
        TreeNode::Branch(ref mut children) => {
            insert_into_tree(children, rest, full_key);
        }
        TreeNode::Leaf(_) => {
            // Conflict: a key is both a leaf and a branch. Treat as leaf (keep as-is).
            // This shouldn't happen in well-formed input.
        }
    }
}

type QuoteStyle = (char, fn(&str) -> String, fn(&str) -> String);

fn write_tree_entries(
    tree: &IndexMap<String, TreeNode>,
    entries: &IndexMap<String, &I18nEntry>,
    out: &mut String,
    indent: usize,
    use_double: bool,
) {
    let indent_str = "    ".repeat(indent);
    let (q, esc_key, esc_val): QuoteStyle = if use_double {
        ('"', escape_double_quoted, escape_double_quoted)
    } else {
        ('\'', escape_single_quoted, escape_single_quoted)
    };

    let mut next_position = position_name(0);
    let mut position = 0;
    for (key, node) in tree {
        // The items of a list have no keys. After a gap, PHP needs the number.
        let name = match key.strip_prefix('[').and_then(|k| k.strip_suffix(']')) {
            Some(_) if *key == next_position => String::new(),
            Some(number) if number.parse::<usize>().is_ok() => format!("{number} => "),
            _ => format!("{q}{}{q} => ", esc_key(key)),
        };
        position += 1;
        next_position = position_name(position);
        match node {
            TreeNode::Leaf(full_key) => {
                if let Some(entry) = entries.get(full_key) {
                    // Write comments
                    for comment in &entry.comments {
                        // `?>` ends the PHP code, even inside a comment.
                        for line in comment_lines(&comment.text.replace("?>", "? >")) {
                            out.push_str(&format!("{indent_str}// {line}\n"));
                        }
                    }

                    let text = |text: &str| format!("{q}{}{q}", esc_val(text));
                    let value = match &entry.value {
                        EntryValue::Simple(s) => text(s),
                        EntryValue::Plural(ps) => text(&ps.other),
                        EntryValue::Array(texts) => {
                            let item = |item: &String| format!("{indent_str}    {},\n", text(item));
                            let items: String = texts.iter().map(item).collect();
                            format!("[\n{items}{indent_str}]")
                        }
                        EntryValue::Select(ss) => {
                            text(ss.cases.values().next().map_or("", String::as_str))
                        }
                        EntryValue::MultiVariablePlural(mvp) => text(&mvp.pattern),
                    };
                    out.push_str(&format!("{indent_str}{name}{value},\n"));
                }
            }
            TreeNode::Branch(children) => {
                out.push_str(&format!("{indent_str}{name}[\n"));
                write_tree_entries(children, entries, out, indent + 1, use_double);
                out.push_str(&format!("{indent_str}],\n"));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Trait implementations
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension == ".php" {
            if let Ok(s) = std::str::from_utf8(content) {
                if s.contains("return [") || s.contains("return array(") {
                    return Confidence::Definite;
                }
                // Might be a PHP file but without the return statement visible
                if s.contains("<?php") {
                    return Confidence::Low;
                }
            }
            return Confidence::Low;
        }
        if let Ok(s) = std::str::from_utf8(content) {
            if s.contains("<?php") && (s.contains("return [") || s.contains("return array(")) {
                return Confidence::High;
            }
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        let text = std::str::from_utf8(content)
            .map_err(|e| ParseError::InvalidFormat(format!("Invalid UTF-8: {e}")))?;
        parse_php(text)
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: false,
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
            plain_messages: true,
            ..Default::default()
        }
    }
}

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        let output = write_php(resource);
        Ok(output.into_bytes())
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }
}
