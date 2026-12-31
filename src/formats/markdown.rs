use super::*;

pub struct Parser;
pub struct Writer;

// ---------------------------------------------------------------------------
// Parsing helpers
// ---------------------------------------------------------------------------

/// Convert heading text to a kebab-case key segment.
/// e.g. "Getting Started" -> "getting-started"
///      "How do I reset my password?" -> "how-do-i-reset-my-password"
fn heading_to_key(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut prev_was_separator = false;

    for ch in text.chars() {
        if ch.is_alphanumeric() {
            if prev_was_separator && !result.is_empty() {
                result.push('-');
            }
            result.push(ch.to_lowercase().next().unwrap_or(ch));
            prev_was_separator = false;
        } else if ch == ' ' || ch == '_' || ch == '-' {
            prev_was_separator = true;
        }
        // Other punctuation (?, !, etc.) is silently dropped
    }

    match result.is_empty() {
        // Such as an emoji
        true => "section".to_string(),
        false => result,
    }
}

/// The line without its indentation, which can be of three spaces. With more, it is
/// code.
fn outer_line(line: &str) -> Option<&str> {
    let text = line.trim_start_matches(' ');
    (line.len() - text.len() < 4).then_some(text)
}

/// Count the heading level from a line starting with '#' characters.
/// Returns (level, heading_text) or None if not a heading line.
fn parse_heading_line(line: &str) -> Option<(usize, String)> {
    let line = outer_line(line)?;
    let level = line.chars().take_while(|&c| c == '#').count();
    if level == 0 || level > 6 {
        return None;
    }

    // Must have a space after the '#' chars (standard Markdown)
    let rest = &line[level..];
    if !rest.starts_with([' ', '\t']) && !rest.is_empty() {
        return None;
    }

    let text = rest.trim().to_string();
    Some((level, text))
}

/// The mark above or below a block of code: three backticks or tildes, or more. A
/// line below the block has nothing else.
fn fence_of(line: &str) -> Option<(char, usize, bool)> {
    let line = outer_line(line)?;
    let mark = line.chars().next().filter(|c| ['`', '~'].contains(c))?;
    let rest = line.trim_start_matches(mark);
    let length = line.len() - rest.len();
    (length > 2).then(|| (mark, length, rest.trim().is_empty()))
}

/// The key of what is above the first heading
const PREAMBLE: &str = "preamble";

/// The key of the front matter in other formats
pub(crate) const FRONT_MATTER: &str = "front-matter";

/// Add a section with its heading, which is a text like any other. Two sections can
/// have the same one.
fn add_section(entries: &mut IndexMap<String, I18nEntry>, key: &str, lines: &[&str]) {
    let is_text = |line: &&str| !line.trim().is_empty();
    let Some(first) = lines.iter().position(is_text) else {
        return;
    };
    let last = lines.iter().rposition(is_text).unwrap_or(first);
    let numbered = (1..).map(|number| format!("{key}-{number}"));
    let mut keys = std::iter::once(key.to_string()).chain(numbered);
    let key = keys.find(|key| !entries.contains_key(key));
    let key = key.expect("one of the keys is free");
    entries.insert(
        key.clone(),
        I18nEntry {
            key,
            value: EntryValue::Simple(lines[first..=last].join("\n")),
            ..Default::default()
        },
    );
}

/// Whether an entry was a part of a document, which needs no heading from its key.
fn is_section(entry: &I18nEntry) -> bool {
    let text = entry.value.plain_text();
    let first = text.lines().next().unwrap_or_default();
    match entry.key.as_str() {
        PREAMBLE => true,
        FRONT_MATTER => first == "---",
        _ => parse_heading_line(first).is_some(),
    }
}

/// Parse front matter delimited by `---` markers.
/// Returns (front_matter_content, remaining_content).
fn extract_front_matter(content: &str) -> (Option<String>, &str) {
    let trimmed = content.trim_start();
    if !trimmed.starts_with("---") {
        return (None, content);
    }

    // Find the opening ---
    let after_first = &trimmed[3..];
    let after_first = after_first.trim_start_matches('-'); // handle ---- etc.

    // Find the closing ---
    if let Some(end_pos) = after_first.find("\n---") {
        let fm_content = after_first[..end_pos].trim_start_matches('\n');
        let fm_content = fm_content.trim_end();

        // Find where after the closing ---
        let remaining_start = end_pos + 1; // skip the \n
        let after_closing = &after_first[remaining_start..];
        // Skip the --- and any trailing content on that line
        let after_closing = if let Some(newline_pos) = after_closing.find('\n') {
            &after_closing[newline_pos + 1..]
        } else {
            ""
        };

        (Some(fm_content.to_string()), after_closing)
    } else {
        // No closing --- found, treat as not front matter
        (None, content)
    }
}

/// Build a full dot-separated key from the heading stack and a new heading.
fn build_key(heading_stack: &[(usize, String)], level: usize, text: &str) -> String {
    let key_segment = heading_to_key(text);

    // Find parent headings: all headings with level < current level
    let mut parts: Vec<&str> = Vec::new();
    for (h_level, h_key) in heading_stack {
        if *h_level < level {
            parts.push(h_key);
        } else {
            break;
        }
    }
    parts.push(&key_segment);
    parts.join(".")
}

// ---------------------------------------------------------------------------
// Parser implementation
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        let ext_lower = extension.to_lowercase();
        if ext_lower == ".md" || ext_lower == ".markdown" {
            // Check for heading patterns to increase confidence
            if let Ok(s) = std::str::from_utf8(content) {
                if s.contains("\n# ") || s.starts_with("# ") || s.starts_with("---") {
                    return Confidence::High;
                }
            }
            return Confidence::Low;
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        let text = std::str::from_utf8(content)
            .map_err(|e| ParseError::InvalidFormat(format!("Invalid UTF-8: {e}")))?;

        let (front_matter, body) = extract_front_matter(text);

        // Extract locale from front matter if present
        let locale = front_matter.as_ref().and_then(|fm| {
            for line in fm.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("locale:") {
                    return Some(rest.trim().to_string());
                }
            }
            None
        });

        let mut entries = IndexMap::new();
        // Stack of (level, key_segment) for building nested keys
        let mut heading_stack: Vec<(usize, String)> = Vec::new();
        let mut key = PREAMBLE.to_string();
        let mut section: Vec<&str> = Vec::new();
        // The mark that a block of code ends with
        let mut fence: Option<(char, usize)> = None;

        for line in body.lines() {
            match (fence, fence_of(line)) {
                (None, Some((mark, length, _))) => fence = Some((mark, length)),
                (Some((mark, length)), Some((end, count, true))) if mark == end => {
                    fence = fence.filter(|_| count < length);
                }
                _ => {}
            }
            // `# install it` in a block of code is no heading.
            let heading = parse_heading_line(line).filter(|_| fence.is_none());
            if let Some((level, heading_text)) = heading {
                add_section(&mut entries, &key, &section);
                section.clear();

                // Update heading stack: remove headings at same or deeper level
                while heading_stack.last().is_some_and(|(l, _)| *l >= level) {
                    heading_stack.pop();
                }
                key = build_key(&heading_stack, level, &heading_text);
                heading_stack.push((level, heading_to_key(&heading_text)));
            }
            section.push(line);
        }
        add_section(&mut entries, &key, &section);

        Ok(I18nResource {
            metadata: ResourceMetadata {
                source_format: FormatId::Markdown,
                locale,
                format_ext: Some(FormatExtension::Markdown(MarkdownExt { front_matter })),
                ..Default::default()
            },
            entries,
        })
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: false,
            arrays: false,
            comments: false,
            context: false,
            source_string: false,
            translatable_flag: false,
            translation_state: false,
            max_width: false,
            device_variants: false,
            select_gender: false,
            nested_keys: true,
            inline_markup: true,
            alternatives: false,
            source_references: false,
            custom_properties: true,
            ..Default::default()
        }
    }
}

// ---------------------------------------------------------------------------
// Writer implementation
// ---------------------------------------------------------------------------

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        let mut output = String::new();

        // Write front matter if present
        if let Some(FormatExtension::Markdown(ext)) = &resource.metadata.format_ext {
            if let Some(fm) = &ext.front_matter {
                output.push_str("---\n");
                output.push_str(fm);
                output.push_str("\n---\n\n");
            }
        }

        // Track which heading prefixes have already been emitted so we can
        // insert intermediate headings for gaps in nesting depth.
        let mut emitted_prefixes: std::collections::HashSet<String> =
            std::collections::HashSet::new();

        // Write entries as headings with content
        for (_key, entry) in &resource.entries {
            if is_section(entry) {
                output.push_str(&entry.value.plain_text());
                output.push_str("\n\n");
                continue;
            }
            let parts: Vec<&str> = entry.key.split('.').collect();

            // Emit any missing intermediate headings.
            // For key "a.b.c" (depth 3), ensure headings for "a" (depth 1) and "a.b" (depth 2)
            // exist. Only emit headings that haven't been emitted yet (as real entries or intermediates).
            for i in 1..parts.len() {
                let prefix: String = parts[..i].join(".");
                if !emitted_prefixes.contains(&prefix) {
                    let level = i.min(6);
                    let hashes: String = "#".repeat(level);
                    let heading_text = key_to_heading(parts[i - 1]);
                    output.push_str(&format!("{hashes} {heading_text}\n\n"));
                    emitted_prefixes.insert(prefix);
                }
            }

            // Emit the heading for this entry itself
            let depth = parts.len();
            let heading_level = depth.min(6);
            let hashes: String = "#".repeat(heading_level);
            let heading_text =
                key_to_heading(parts.last().expect("key should have at least one part"));
            output.push_str(&format!("{hashes} {heading_text}\n\n"));
            emitted_prefixes.insert(entry.key.clone());

            // Write the content
            let value_str = match &entry.value {
                EntryValue::Simple(s) => s.clone(),
                EntryValue::Plural(ps) => ps.other.clone(),
                EntryValue::Array(arr) => arr.join("\n"),
                EntryValue::Select(ss) => ss.cases.get("other").cloned().unwrap_or_default(),
                EntryValue::MultiVariablePlural(mvp) => mvp.pattern.clone(),
            };

            if !value_str.is_empty() {
                output.push_str(&value_str);
                output.push_str("\n\n");
            }
        }

        // Remove trailing extra newline (keep exactly one)
        while output.ends_with("\n\n") {
            output.pop();
        }
        if !output.ends_with('\n') {
            output.push('\n');
        }

        Ok(output.into_bytes())
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }

    fn keeps_data_of(&self, source: FormatId) -> bool {
        source == FormatId::Markdown
    }

    /// The name of any other text becomes a heading.
    fn content_warnings(&self, resource: &I18nResource) -> Vec<DataLossWarning> {
        let is_kept = |name: &str| heading_to_key(&key_to_heading(name)) == name;
        let is_valid = |key: &str| {
            let entry = resource.entries.get(key);
            entry.is_some_and(is_section) || key.split('.').all(is_kept)
        };
        rejected_names(resource, "a Markdown heading", is_valid)
    }
}

/// Convert a kebab-case key segment back to a human-readable heading.
/// e.g. "getting-started" -> "Getting Started"
///      "how-do-i-reset-my-password" -> "How Do I Reset My Password"
fn key_to_heading(key: &str) -> String {
    key.split('-')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => {
                    let upper: String = first.to_uppercase().collect();
                    upper + &chars.collect::<String>()
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
