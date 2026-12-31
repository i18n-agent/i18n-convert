use super::*;

pub struct Parser;
pub struct Writer;

// ---------------------------------------------------------------------------
// Parser helpers
// ---------------------------------------------------------------------------

/// Unescape a key or value of a .strings file: C escapes and \UXXXX. Any other
/// escaped character stands for itself, as in Apple's own parser.
fn unescape_strings_value(s: &str) -> Result<String, ParseError> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('a') => out.push('\u{7}'),
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('v') => out.push('\u{b}'),
            Some(first @ '0'..='7') => {
                let more = chars.as_str().bytes().take(2);
                let count = more.take_while(|b| (b'0'..=b'7').contains(b)).count();
                let digits = format!("{first}{}", &chars.as_str()[..count]);
                chars = chars.as_str()[count..].chars();
                // The upper half is in the encoding of NeXTSTEP.
                let code = u8::from_str_radix(&digits, 8).ok().filter(u8::is_ascii);
                let unknown = || format!("cannot read the escape \\{digits}");
                out.push(
                    code.ok_or_else(|| ParseError::InvalidFormat(unknown()))?
                        .into(),
                );
            }
            Some(escape @ ('U' | 'u')) => {
                // Also \U0001F600, which has eight digits
                let long = chars
                    .as_str()
                    .get(..8)
                    .filter(|digits| digits.starts_with("00"));
                let long = long.and_then(|digits| u32::from_str_radix(digits, 16).ok());
                let long = long.filter(|code| *code > 0xFFFF).and_then(char::from_u32);
                if let Some(character) = long {
                    chars.nth(7);
                    out.push(character);
                } else if let Some(character) = read_utf16_escape(&mut chars) {
                    out.push(character);
                } else {
                    out.extend(['\\', escape]);
                }
            }
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    Ok(out)
}

/// Escape a string for iOS .strings output: escapes ", \, newlines, tabs.
fn escape_strings_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

/// Parse .strings content into an I18nResource.
///
/// The format is line-based:
///   /* comment */
///   "key" = "value";
///
/// We handle:
/// - Block comments /* ... */ (potentially spanning multiple lines)
/// - Key-value pairs: "key" = "value";
/// - Blank lines
/// - // single-line comments (less common but valid)
fn parse_strings(content: &str) -> Result<I18nResource, ParseError> {
    let mut entries = IndexMap::new();
    let mut comments: Vec<Comment> = Vec::new();
    let comment = |text: &str| Comment {
        text: text.trim().to_string(),
        role: CommentRole::General,
        priority: None,
        annotates: None,
    };

    let mut chars = content.chars().peekable();

    loop {
        let has_blank_line = skip_space(&mut chars);

        // Check if we've reached the end
        if chars.peek().is_none() {
            break;
        }

        let ch = *chars.peek().expect("checked is_none above");

        // Block comment: /* ... */
        if ch == '/' {
            if has_blank_line {
                comments.clear();
            }
            chars.next();
            match chars.peek() {
                Some(&'*') => {
                    chars.next(); // consume '*'
                    let mut comment_text = String::new();
                    let mut found_end = false;
                    while let Some(c) = chars.next() {
                        if c == '*' {
                            if let Some(&'/') = chars.peek() {
                                chars.next(); // consume '/'
                                found_end = true;
                                break;
                            } else {
                                comment_text.push(c);
                            }
                        } else {
                            comment_text.push(c);
                        }
                    }
                    if !found_end {
                        return Err(ParseError::InvalidFormat(
                            "Unterminated block comment".to_string(),
                        ));
                    }
                    comments.push(comment(&comment_text));
                    continue;
                }
                Some(&'/') => {
                    // Single-line comment: // ...
                    chars.next(); // consume second '/'
                    let mut comment_text = String::new();
                    while let Some(c) = chars.next_if(|c| *c != '\n') {
                        comment_text.push(c);
                    }
                    comments.push(comment(&comment_text));
                    continue;
                }
                _ => {
                    return Err(ParseError::InvalidFormat(
                        "Unexpected '/' not followed by '*' or '/'".to_string(),
                    ));
                }
            }
        }

        // Key-value pair: "key" = "value";
        let key = read_token(&mut chars)?;
        skip_space(&mut chars);
        match chars.next() {
            Some('=') => {}
            other => {
                return Err(ParseError::InvalidFormat(format!(
                    "Expected '=' after key \"{key}\", got {other:?}"
                )));
            }
        }
        skip_space(&mut chars);
        let value = read_token(&mut chars)?;
        skip_space(&mut chars);
        match chars.next() {
            Some(';') => {}
            other => {
                return Err(ParseError::InvalidFormat(format!(
                    "Expected ';' after value for key \"{key}\", got {other:?}"
                )));
            }
        }

        let entry = I18nEntry {
            key: key.clone(),
            value: EntryValue::Simple(value),
            comments: std::mem::take(&mut comments)
                .into_iter()
                .filter(|comment| !comment.text.is_empty())
                .collect(),
            ..Default::default()
        };
        entries.insert(key, entry);
    }

    Ok(I18nResource {
        metadata: ResourceMetadata {
            source_format: FormatId::IosStrings,
            ..Default::default()
        },
        entries,
    })
}

/// Read a key or a value. One word needs no quotes, as in `CFBundleName = "x";`.
fn read_token(chars: &mut std::iter::Peekable<std::str::Chars>) -> Result<String, ParseError> {
    if chars.next_if_eq(&'"').is_some() {
        return unescape_strings_value(&parse_quoted_string(chars)?);
    }
    let is_word = |c: &char| c.is_ascii_alphanumeric() || "_$/:.-".contains(*c);
    let word: String = std::iter::from_fn(|| chars.next_if(is_word)).collect();
    if word.is_empty() {
        let problem = match chars.peek() {
            Some(c) => format!("Unexpected character: '{c}'"),
            None => "Unexpected end of the file".to_string(),
        };
        return Err(ParseError::InvalidFormat(problem));
    }
    Ok(word)
}

/// Parse the content of a quoted string (after the opening `"`).
/// Returns the raw content (with escape sequences still present).
/// Consumes up to and including the closing `"`.
fn parse_quoted_string(
    chars: &mut std::iter::Peekable<std::str::Chars>,
) -> Result<String, ParseError> {
    let mut s = String::new();
    loop {
        match chars.next() {
            Some('\\') => {
                s.push('\\');
                // Push the next character as-is (part of the escape sequence)
                match chars.next() {
                    Some(c) => s.push(c),
                    None => {
                        return Err(ParseError::InvalidFormat(
                            "Unexpected end of input in escape sequence".to_string(),
                        ));
                    }
                }
            }
            Some('"') => {
                // End of quoted string
                return Ok(s);
            }
            Some(c) => s.push(c),
            None => {
                return Err(ParseError::InvalidFormat(
                    "Unterminated quoted string".to_string(),
                ));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Writer helpers
// ---------------------------------------------------------------------------

fn write_strings(resource: &I18nResource) -> String {
    let mut out = String::new();
    let mut first = true;

    for (_key, entry) in &resource.entries {
        if !first {
            out.push('\n');
        }
        first = false;

        // Write comment if present
        for comment in &entry.comments {
            // `*/` inside the comment would end it early.
            out.push_str(&format!("/* {} */\n", comment.text.replace("*/", "* /")));
        }

        // Write key = value
        let value_str = match &entry.value {
            EntryValue::Simple(s) => s.clone(),
            EntryValue::Plural(ps) => {
                // .strings doesn't support plurals; fall back to "other"
                ps.other.clone()
            }
            EntryValue::Array(arr) => {
                // .strings doesn't support arrays; join with newlines
                arr.join("\n")
            }
            EntryValue::Select(ss) => {
                // Fall back to first case or empty
                ss.cases.values().next().cloned().unwrap_or_default()
            }
            EntryValue::MultiVariablePlural(mvp) => mvp.pattern.clone(),
        };

        out.push_str(&format!(
            "\"{}\" = \"{}\";\n",
            escape_strings_value(&entry.key),
            escape_strings_value(&value_str)
        ));
    }

    out
}

// ---------------------------------------------------------------------------
// Trait implementations
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension == ".strings" {
            return Confidence::Definite;
        }
        if let Ok(s) = std::str::from_utf8(content) {
            // Pattern: "key" = "value"; which a text in another format can have too
            let looks_like_it = s.contains("\" = \"") && s.contains(';');
            if looks_like_it && parse_strings(s).is_ok() {
                return Confidence::High;
            }
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        let text = std::str::from_utf8(content)
            .map_err(|e| ParseError::InvalidFormat(format!("Invalid UTF-8: {e}")))?;
        parse_strings(text)
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: false,
            arrays: false,
            comments: true,
            context: false,
            source_string: false,
            translatable_flag: false,
            translation_state: false,
            max_width: false,
            device_variants: false,
            select_gender: false,
            nested_keys: false,
            inline_markup: false,
            alternatives: false,
            source_references: false,
            custom_properties: false,
            plain_messages: true,
            ..Default::default()
        }
    }
}

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        let output = write_strings(resource);
        Ok(output.into_bytes())
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }
}
