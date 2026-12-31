use super::plural_rules::{lost_forms, plural_sets, NumberedForms, MAX_FORMS};
use super::*;
use indexmap::IndexMap;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

pub struct Parser;
pub struct Writer;

// ---------------------------------------------------------------------------
//  PO Parser
// ---------------------------------------------------------------------------

/// Represents one raw PO block before conversion to IR.
#[derive(Debug, Default)]
struct PoBlock {
    translator_comments: Vec<String>,
    extracted_comments: Vec<String>,
    references: Vec<String>,
    flags: Vec<String>,
    /// The `#|` lines: the fields of the entry before its text was changed
    previous: IndexMap<&'static str, String>,
    msgctxt: Option<String>,
    msgid: String,
    msgid_plural: Option<String>,
    msgstr: Option<String>,               // for non-plural
    msgstr_plural: IndexMap<u32, String>, // msgstr[N]
    obsolete: bool,
}

/// Decode the C escapes of a PO string. Octal and hex escapes are bytes of the
/// UTF-8 text, so `\303\251` is one character.
fn po_unescape(s: &str) -> String {
    fn digits(text: &str, max: usize, radix: u32) -> usize {
        text.chars()
            .take(max)
            .take_while(|c| c.is_digit(radix))
            .count()
    }
    let mut out: Vec<u8> = Vec::with_capacity(s.len());
    let mut rest = s;
    while let Some(backslash) = rest.find('\\') {
        out.extend_from_slice(&rest.as_bytes()[..backslash]);
        rest = &rest[backslash + 1..];
        let (byte, length) = match rest.chars().next() {
            Some('n') => (b'\n', 1),
            Some('t') => (b'\t', 1),
            Some('r') => (b'\r', 1),
            Some('\\') => (b'\\', 1),
            Some('"') => (b'"', 1),
            Some('0'..='7') => {
                let length = digits(rest, 3, 8);
                let code = u32::from_str_radix(&rest[..length], 8).expect("octal digits");
                (code as u8, length)
            }
            Some('x') if digits(&rest[1..], 2, 16) > 0 => {
                let length = 1 + digits(&rest[1..], 2, 16);
                let code = u8::from_str_radix(&rest[1..length], 16).expect("hex digits");
                (code, length)
            }
            // Not an escape: keep the backslash.
            _ => (b'\\', 0),
        };
        out.push(byte);
        rest = &rest[length..];
    }
    out.extend_from_slice(rest.as_bytes());
    String::from_utf8_lossy(&out).into_owned()
}

/// Escape a string for PO output.
fn po_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out
}

/// Extract the quoted string content from a line like `"some text"`.
/// Returns None if the line doesn't start with a quote.
fn extract_quoted(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        let inner = &trimmed[1..trimmed.len() - 1];
        Some(po_unescape(inner))
    } else {
        None
    }
}

/// Parse the keyword value from a line like `msgid "hello"` or `msgstr[0] "text"`.
/// Returns the unescaped string value.
fn extract_keyword_value(line: &str, keyword: &str) -> Option<String> {
    let trimmed = line.trim();
    if !trimmed.starts_with(keyword) {
        return None;
    }
    let after = &trimmed[keyword.len()..];
    // There should be at least a space before the quote
    let after = after.trim_start();
    extract_quoted(after)
}

/// The fields that can be in `#|` lines, and where an entry keeps them. The source
/// text has a place of its own.
const PREVIOUS: [(&str, &str); 3] = [
    ("msgctxt", "previous_msgctxt"),
    ("msgid_plural", "previous_msgid_plural"),
    ("msgid", ""),
];

/// Parse all PO blocks from the content.
fn parse_blocks(content: &str) -> Result<Vec<PoBlock>, ParseError> {
    let mut blocks: Vec<PoBlock> = Vec::new();
    let mut current = PoBlock::default();
    let mut in_block = false;
    // Tracks which field we are accumulating multiline strings for
    let mut current_field: Option<CurrentField> = None;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        // Obsolete entries (#~ ...) are entries behind a marker, with `#~|` for `#|`.
        let (line, is_obsolete) = match trimmed.strip_prefix("#~") {
            Some(rest) if rest.starts_with('|') => (Cow::Owned(format!("#{rest}")), true),
            Some(rest) => (Cow::Borrowed(rest.trim()), true),
            None => (Cow::Borrowed(trimmed), false),
        };
        let trimmed = &*line;

        // An entry ends where the next one starts. Blank lines mean nothing.
        let is_start = trimmed.starts_with('#')
            || trimmed.starts_with("msgctxt")
            || trimmed.starts_with("msgid") && !trimmed.starts_with("msgid_plural");
        if is_start && (current.msgstr.is_some() || !current.msgstr_plural.is_empty()) {
            blocks.push(std::mem::take(&mut current));
            current_field = None;
        }
        in_block = true;
        current.obsolete |= is_obsolete;

        // Comment lines
        if trimmed.starts_with('#') {
            current_field = None;

            if let Some(stripped) = trimmed.strip_prefix("#.") {
                // Extracted comment
                let text = stripped.trim().to_string();
                current.extracted_comments.push(text);
            } else if let Some(stripped) = trimmed.strip_prefix("#:") {
                // Reference
                let text = stripped.trim().to_string();
                current.references.push(text);
            } else if let Some(stripped) = trimmed.strip_prefix("#,") {
                // Flags
                let text = stripped.trim();
                for flag in text.split(',') {
                    let flag = flag.trim().to_string();
                    if !flag.is_empty() {
                        current.flags.push(flag);
                    }
                }
            } else if let Some(stripped) = trimmed.strip_prefix("#|") {
                let rest = stripped.trim();
                let field = PREVIOUS.iter().find_map(|(field, _)| {
                    let value = extract_keyword_value(rest, field)?;
                    Some((*field, value))
                });
                if let Some((field, value)) = field {
                    current.previous.insert(field, value);
                } else if let (Some(more), Some((_, value))) =
                    (extract_quoted(rest), current.previous.last_mut())
                {
                    // The next line of the same field
                    value.push_str(&more);
                }
            } else if trimmed.starts_with("# ") || trimmed == "#" {
                // Translator comment
                let text = if trimmed.len() > 2 {
                    trimmed[2..].to_string()
                } else {
                    String::new()
                };
                current.translator_comments.push(text);
            }
            continue;
        }

        // Keyword lines
        if let Some(val) = extract_keyword_value(trimmed, "msgctxt") {
            current.msgctxt = Some(val);
            current_field = Some(CurrentField::Msgctxt);
        } else if let Some(val) = extract_keyword_value(trimmed, "msgid_plural") {
            current.msgid_plural = Some(val);
            current_field = Some(CurrentField::MsgidPlural);
        } else if trimmed.starts_with("msgstr[") {
            // Parse msgstr[N] "value"
            if let Some(bracket_end) = trimmed.find(']') {
                let idx_str = &trimmed[7..bracket_end];
                if let Ok(idx) = idx_str.parse::<u32>() {
                    if idx as usize >= MAX_FORMS {
                        return Err(ParseError::InvalidFormat(format!(
                            "no language has a plural form {idx}"
                        )));
                    }
                    let rest = trimmed[bracket_end + 1..].trim();
                    if let Some(val) = extract_quoted(rest) {
                        current.msgstr_plural.insert(idx, val);
                        current_field = Some(CurrentField::MsgstrPlural(idx));
                    }
                }
            }
        } else if let Some(val) = extract_keyword_value(trimmed, "msgstr") {
            current.msgstr = Some(val);
            current_field = Some(CurrentField::Msgstr);
        } else if let Some(val) = extract_keyword_value(trimmed, "msgid") {
            current.msgid = val;
            current_field = Some(CurrentField::Msgid);
        } else if let Some(val) = extract_quoted(trimmed) {
            // Continuation line (multiline string)
            append_to_field(&mut current, &current_field, &val);
        }
    }

    // Don't forget the last block
    if in_block {
        blocks.push(current);
    }

    Ok(blocks)
}

#[derive(Debug, Clone)]
enum CurrentField {
    Msgctxt,
    Msgid,
    MsgidPlural,
    Msgstr,
    MsgstrPlural(u32),
}

fn append_to_field(block: &mut PoBlock, field: &Option<CurrentField>, value: &str) {
    match field {
        Some(CurrentField::Msgctxt) => {
            if let Some(ref mut ctx) = block.msgctxt {
                ctx.push_str(value);
            }
        }
        Some(CurrentField::Msgid) => {
            block.msgid.push_str(value);
        }
        Some(CurrentField::MsgidPlural) => {
            if let Some(ref mut p) = block.msgid_plural {
                p.push_str(value);
            }
        }
        Some(CurrentField::Msgstr) => {
            if let Some(ref mut s) = block.msgstr {
                s.push_str(value);
            }
        }
        Some(CurrentField::MsgstrPlural(idx)) => {
            let idx = *idx;
            if let Some(existing) = block.msgstr_plural.get_mut(&idx) {
                existing.push_str(value);
            }
        }
        None => {}
    }
}

/// Build the entry key from msgctxt and msgid.
/// If msgctxt is present, the key is "msgctxt\x04msgid" (standard PO convention).
fn make_entry_key(msgctxt: &Option<String>, msgid: &str) -> String {
    match msgctxt {
        Some(ctx) => format!("{ctx}\x04{msgid}"),
        None => msgid.to_string(),
    }
}

/// Parse source references from "#: file:line" strings.
fn parse_source_refs(refs: &[String]) -> Vec<SourceRef> {
    let mut result = Vec::new();
    for ref_str in refs {
        // Each #: line can have multiple space-separated references
        for part in ref_str.split_whitespace() {
            if let Some(colon_pos) = part.rfind(':') {
                let file = &part[..colon_pos];
                let line_str = &part[colon_pos + 1..];
                if let Ok(line) = line_str.parse::<u32>() {
                    result.push(SourceRef {
                        file: file.to_string(),
                        line: Some(line),
                    });
                } else {
                    result.push(SourceRef {
                        file: part.to_string(),
                        line: None,
                    });
                }
            } else {
                result.push(SourceRef {
                    file: part.to_string(),
                    line: None,
                });
            }
        }
    }
    result
}

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension == ".po" || extension == ".pot" {
            return Confidence::Definite;
        }
        if let Ok(s) = std::str::from_utf8(content) {
            if s.contains("msgid") && s.contains("msgstr") {
                return Confidence::Definite;
            }
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        parse_po(content, None)
    }

    /// The language decides what the numbers of the plural forms mean.
    fn parse_locale(&self, content: &[u8], locale: &str) -> Result<I18nResource, ParseError> {
        parse_po(content, Some(locale))
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: true,
            arrays: false,
            comments: true,
            context: true,
            source_string: true,
            exact_plurals: true,
            obsolete_entries: true,
            translatable_flag: false,
            translation_state: true,
            max_width: false,
            device_variants: false,
            select_gender: false,
            nested_keys: false,
            inline_markup: false,
            alternatives: false,
            source_references: true,
            custom_properties: false,
            ..Default::default()
        }
    }
}

/// Says where an entry has its key in the app, because the source text is not the
/// key: in its context, or in a comment with this mark. Written by the writer below.
const KEYS_HEADER: &str = "X-Keys";
const IN_CONTEXT: &str = "msgctxt";
const IN_COMMENTS: &str = "comments";
const ID_MARK: &str = "id: ";

/// Read a PO file, in `locale` if the file does not have to tell.
fn parse_po(content: &[u8], locale: Option<&str>) -> Result<I18nResource, ParseError> {
    let text = std::str::from_utf8(content)
        .map_err(|e| ParseError::InvalidFormat(format!("Invalid UTF-8: {e}")))?;

    let blocks = parse_blocks(text)?;
    let mut metadata = ResourceMetadata {
        source_format: FormatId::Po,
        ..Default::default()
    };
    let mut entries: Vec<I18nEntry> = Vec::new();
    let mut plural_forms_header: Option<String> = None;
    let mut translator_comments = Vec::new();
    // The plural texts in their numbered order, until the header is known
    let mut plurals: Vec<(usize, Vec<String>)> = Vec::new();

    for mut block in blocks {
        // Header block: msgid is empty string
        if block.msgid.is_empty() && block.msgctxt.is_none() && !block.obsolete {
            // Without a text, these are the comments at the end of the file.
            if let Some(ref msgstr) = block.msgstr {
                translator_comments = block.translator_comments;
                // Parse header lines
                for header_line in msgstr.split('\n') {
                    let header_line = header_line.trim();
                    if header_line.is_empty() {
                        continue;
                    }
                    if let Some(colon_pos) = header_line.find(':') {
                        let key = header_line[..colon_pos].trim().to_string();
                        let val = header_line[colon_pos + 1..].trim().to_string();

                        if key == "Language" && !val.is_empty() {
                            metadata.locale = Some(val.clone());
                        }
                        if key == "Plural-Forms" {
                            plural_forms_header = Some(val.clone());
                        }
                        metadata.headers.insert(key, val);
                    }
                }
            }
            continue;
        }

        // Regular entry
        let keys_are = metadata.headers.get(KEYS_HEADER).map(String::as_str);
        let has_keys = keys_are == Some(IN_CONTEXT);
        let is_id =
            |comment: &String| keys_are == Some(IN_COMMENTS) && comment.starts_with(ID_MARK);
        let id = block.extracted_comments.iter().position(is_id);
        let id = id.map(|i| block.extracted_comments.remove(i).split_off(ID_MARK.len()));
        let key = match &block.msgctxt {
            Some(key) if has_keys => key.clone(),
            _ => id.unwrap_or_else(|| make_entry_key(&block.msgctxt, &block.msgid)),
        };

        let value = if block.msgid_plural.is_some() {
            let count = block.msgstr_plural.keys().max().map_or(0, |last| last + 1);
            let texts = (0..count)
                .map(|i| block.msgstr_plural.get(&i).cloned().unwrap_or_default())
                .collect();
            plurals.push((entries.len(), texts));
            EntryValue::Plural(PluralSet::default())
        } else {
            EntryValue::Simple(block.msgstr.unwrap_or_default())
        };

        // Store msgid_plural in properties for round-trip fidelity
        let mut properties = IndexMap::new();
        if let Some(ref plural) = block.msgid_plural {
            properties.insert("msgid_plural".to_string(), plural.clone());
        }
        let mut previous = block.previous;
        let previous_source = previous.shift_remove("msgid");
        for (field, name) in PREVIOUS {
            if let Some(value) = previous.shift_remove(field) {
                properties.insert(name.to_string(), value);
            }
        }

        let mut comments = Vec::new();
        for c in &block.translator_comments {
            comments.push(Comment {
                text: c.clone(),
                role: CommentRole::Translator,
                priority: None,
                annotates: None,
            });
        }
        for c in &block.extracted_comments {
            comments.push(Comment {
                text: c.clone(),
                role: CommentRole::Extracted,
                priority: None,
                annotates: None,
            });
        }

        let source_references = parse_source_refs(&block.references);

        let mut state = None;
        if block.flags.iter().any(|f| f == "fuzzy") {
            state = Some(TranslationState::NeedsReview);
        }

        let mut contexts = Vec::new();
        if let Some(ctx) = block.msgctxt.as_ref().filter(|_| !has_keys) {
            contexts.push(ContextEntry {
                context_type: ContextType::Disambiguation,
                value: ctx.clone(),
                purpose: None,
            });
        }

        entries.push(I18nEntry {
            key,
            value,
            comments,
            contexts,
            source: Some(block.msgid.clone()),
            previous_source,
            state,
            obsolete: block.obsolete,
            source_references,
            flags: block.flags,
            properties,
            ..Default::default()
        });
    }

    if let Some(locale) = locale {
        metadata.locale = Some(locale.to_string());
    }
    let plural_count = plurals.iter().map(|(_, texts)| texts.len()).max();
    if let Some(count) = plural_count {
        let forms = NumberedForms::read_gettext(
            metadata.locale.as_deref(),
            plural_forms_header.as_deref(),
            count,
        )
        .ok_or_else(|| {
            ParseError::InvalidFormat(format!("no language has {count} plural forms"))
        })?;
        for (i, texts) in plurals {
            entries[i].value = EntryValue::Plural(forms.read(&texts));
        }
    }
    metadata.format_ext = Some(FormatExtension::Po(PoExt {
        plural_forms_header,
        translator_comments,
        plural_count,
    }));

    Ok(I18nResource {
        metadata,
        entries: by_name(entries),
    })
}

// ---------------------------------------------------------------------------
//  PO Writer
// ---------------------------------------------------------------------------

/// Format a PO string, potentially as multiline if it contains newlines.
/// Returns lines like `"text"` or `""` + `"line1\n"` + `"line2"`.
fn format_po_string(s: &str) -> Vec<String> {
    let escaped = po_escape(s);
    // If the string contains literal \n (i.e., the escaped form), split into multiline
    if escaped.contains("\\n")
        && escaped != "\\n"
        && escaped.len() > escaped.find("\\n").unwrap_or(0) + 2
    {
        let mut lines = Vec::new();
        lines.push("\"\"".to_string());
        // Split on \n but keep the \n at the end of each segment
        let parts: Vec<&str> = escaped.split("\\n").collect();
        for (i, part) in parts.iter().enumerate() {
            if i < parts.len() - 1 {
                lines.push(format!("\"{part}\\n\""));
            } else if !part.is_empty() {
                lines.push(format!("\"{part}\""));
            }
        }
        lines
    } else {
        vec![format!("\"{}\"", escaped)]
    }
}

/// The numbered forms to write: the ones the file was read with, or those of its
/// language.
fn numbered_forms(resource: &I18nResource) -> NumberedForms {
    let locale = resource.metadata.locale.as_deref();
    let header = resource.metadata.headers.get("Plural-Forms");
    let own = match &resource.metadata.format_ext {
        Some(FormatExtension::Po(ext)) => ext.plural_count.and_then(|count| {
            NumberedForms::read_gettext(locale, header.map(String::as_str), count)
        }),
        _ => None,
    };
    own.unwrap_or_else(|| NumberedForms::write_gettext(locale, plural_sets(resource)))
}

fn keys_are(resource: &I18nResource) -> Option<&str> {
    resource
        .metadata
        .headers
        .get(KEYS_HEADER)
        .map(String::as_str)
}

/// The entries of an XLIFF file whose ids would be lost. They go into a comment: with
/// a context, gettext would not find the text.
fn ids_as_comment<'a>(resource: &'a I18nResource, keys: &HashSet<&str>) -> HashSet<&'a str> {
    let format = resource.metadata.source_format;
    let is_id = |entry: &&I18nEntry| {
        let (context, source) = name_of(entry);
        let name = make_entry_key(&context.map(Cow::into_owned), source);
        entry.key != name && !keys.contains(entry.key.as_str())
    };
    let has_ids =
        format == FormatId::Xliff2 || is_xliff1(format) || keys_are(resource) == Some(IN_COMMENTS);
    let entries = resource
        .entries
        .values()
        .filter(|entry| has_ids && is_id(entry));
    entries.map(|entry| entry.key.as_str()).collect()
}

/// The keys to write as the context of their entries. Apple's catalogs have keys
/// that are not the source text. From other files, only those are needed that
/// would be the same gettext entry otherwise.
fn keys_as_context(resource: &I18nResource) -> HashSet<&str> {
    let has_keys = keys_are(resource) == Some(IN_CONTEXT);
    if resource.metadata.source_format == FormatId::Po && !has_keys {
        return HashSet::new();
    }
    let is_keyed = has_keys || resource.metadata.source_format == FormatId::Xcstrings;
    // Qt finds some messages by an id.
    let has_id = |entry: &I18nEntry| match &entry.format_ext {
        Some(FormatExtension::QtLinguist(ext)) => ext.id.is_some(),
        _ => false,
    };
    let mut seen = HashMap::new();
    for entry in resource.entries.values() {
        *seen.entry(name_of(entry)).or_insert(0) += 1;
    }
    let needs_key = |entry: &&I18nEntry| {
        let (context, source) = name_of(entry);
        let is_used = is_keyed && context.is_none() || has_id(entry);
        source != entry.key && (is_used || seen[&(context, source)] > 1)
    };
    let entries = resource.entries.values().filter(needs_key);
    entries.map(|entry| entry.key.as_str()).collect()
}

/// The context and the source text, which are the name of an entry in gettext.
/// In other files, both can be in the key, see `make_entry_key`.
fn name_of(entry: &I18nEntry) -> (Option<Cow<'_, str>>, &str) {
    let context = |kind: ContextType| {
        let mut contexts = entry.contexts.iter();
        let context = contexts.find(|c| c.context_type == kind);
        context.map(|c| c.value.as_str())
    };
    let named = entry.key.split_once('\u{4}');
    let source = match (&entry.source, named) {
        (Some(source), _) => source,
        (None, Some((_, source))) => source,
        (None, None) => &entry.key,
    };
    let own = named
        .filter(|(_, name)| *name == source)
        .map(|(own, _)| own);
    let context = match context(ContextType::Disambiguation).or(own) {
        // Qt tells texts apart by a comment as well.
        Some(name) => match context(ContextType::Description) {
            Some(comment) => Some(Cow::Owned(format!("{name}|{comment}"))),
            None => Some(Cow::Borrowed(name)),
        },
        None => None,
    };
    (context, source)
}

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        let mut out = String::new();
        let forms = numbered_forms(resource);

        let keys = keys_as_context(resource);

        // Write header block
        let is_key = |entry: &I18nEntry| keys.contains(&*entry.key) || name_of(entry).0.is_none();
        let has_keys = !keys.is_empty() && resource.entries.values().all(is_key);
        let ids = ids_as_comment(resource, &keys);
        let keys_are = match (has_keys, ids.is_empty()) {
            (true, true) => Some(IN_CONTEXT),
            (false, false) => Some(IN_COMMENTS),
            _ => None,
        };
        write_header(&mut out, resource, &forms, keys_are);

        // Write entries
        for (_key, entry) in &resource.entries {
            let key = keys.get(entry.key.as_str()).copied();
            if key.is_none() && is_nameless(entry) {
                continue;
            }
            out.push('\n');
            let id = ids.get(entry.key.as_str()).copied();
            write_entry(&mut out, entry, &forms, key, id);
        }

        Ok(out.into_bytes())
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }

    fn keeps_data_of(&self, source: FormatId) -> bool {
        source == FormatId::Po
    }

    fn content_warnings(&self, resource: &I18nResource) -> Vec<DataLossWarning> {
        let mut warnings = lost_forms(resource, &numbered_forms(resource), "gettext");
        let keys = keys_as_context(resource);
        let is_lost = |entry: &&I18nEntry| {
            is_nameless(entry) && !entry.value.is_empty() && !keys.contains(&*entry.key)
        };
        if resource.entries.values().any(|entry| is_lost(&entry)) {
            warnings.push(DataLossWarning {
                severity: WarningSeverity::Error,
                message: "1 entry without a name will be lost: gettext has its header there"
                    .to_string(),
                affected_keys: vec![String::new()],
                lost_attribute: "names".to_string(),
                count: 1,
            });
        }
        warnings
    }
}

/// Whether gettext would take an entry for the header. Xcode's catalogs have one
/// with an empty key.
fn is_nameless(entry: &I18nEntry) -> bool {
    let (context, source) = name_of(entry);
    context.is_none() && source.is_empty()
}

/// gettext reads the encoding, the language and the plural rule from the header.
/// A PO file keeps its own header. Any other source gets these fields.
fn write_header(
    out: &mut String,
    resource: &I18nResource,
    forms: &NumberedForms,
    keys_are: Option<&str>,
) {
    // Write header translator comments from PoExt
    if let Some(FormatExtension::Po(ref ext)) = resource.metadata.format_ext {
        for comment in &ext.translator_comments {
            out.push_str(&format!("# {comment}\n"));
        }
    }

    out.push_str("msgid \"\"\n");
    out.push_str("msgstr \"\"\n");

    let metadata = &resource.metadata;
    let mut headers = metadata.headers.clone();
    if metadata.source_format != FormatId::Po {
        headers.clear();
    }
    if let Some(locale) = &metadata.locale {
        headers.insert("Language".to_string(), locale.clone());
    }
    for (name, value) in [
        ("MIME-Version", "1.0"),
        ("Content-Type", "text/plain; charset=UTF-8"),
        ("Content-Transfer-Encoding", "8bit"),
    ] {
        headers.entry(name.to_string()).or_insert(value.to_string());
    }
    if let Some(place) = keys_are {
        headers.insert(KEYS_HEADER.to_string(), place.to_string());
    }
    if metadata.source_format != FormatId::Po && plural_sets(resource).next().is_some() {
        headers
            .entry("Plural-Forms".to_string())
            .or_insert(forms.header());
    }
    for (key, val) in &headers {
        out.push_str(&format!("\"{}: {}\\n\"\n", po_escape(key), po_escape(val)));
    }
}

fn write_entry(
    out: &mut String,
    entry: &I18nEntry,
    forms: &NumberedForms,
    key: Option<&str>,
    id: Option<&str>,
) {
    // Write translator comments
    for comment in &entry.comments {
        let marker = match comment.role {
            CommentRole::Extracted => "#.",
            _ => "#",
        };
        for line in comment_lines(&comment.text) {
            out.push_str(&format!("{marker} {line}\n"));
        }
    }

    if let Some(id) = id {
        out.push_str(&format!("#. {ID_MARK}{}\n", xml_key(id)));
    }

    // Write source references
    for src_ref in &entry.source_references {
        if let Some(line) = src_ref.line {
            out.push_str(&format!("#: {}:{}\n", src_ref.file, line));
        } else {
            out.push_str(&format!("#: {}\n", src_ref.file));
        }
    }

    // Write flags. A half translated text is not one to use, which is what
    // "fuzzy" says.
    if !entry.flags.is_empty() {
        out.push_str(&format!("#, {}\n", entry.flags.join(", ")));
    } else if matches!(
        entry.state,
        Some(TranslationState::NeedsReview | TranslationState::NeedsTranslation)
    ) {
        out.push_str("#, fuzzy\n");
    }

    let marker = if entry.obsolete { "#~|" } else { "#|" };
    let previous = |name: &str| entry.properties.get(name);
    for (field, text) in [
        ("msgctxt", previous(PREVIOUS[0].1)),
        ("msgid", entry.previous_source.as_ref()),
        ("msgid_plural", previous(PREVIOUS[1].1)),
    ] {
        if let Some(text) = text {
            out.push_str(&format!("{marker} {field} \"{}\"\n", po_escape(text)));
        }
    }

    let mut texts = String::new();
    let mut field = |name: &str, text: &str| {
        for (i, line) in format_po_string(text).iter().enumerate() {
            let name = if i == 0 {
                format!("{name} ")
            } else {
                String::new()
            };
            // Obsolete entries stay in the file behind a marker.
            let marker = if entry.obsolete { "#~ " } else { "" };
            texts.push_str(&format!("{marker}{name}{line}\n"));
        }
    };

    let (context, msgid) = name_of(entry);
    if let Some(context) = key.or(context.as_deref()) {
        field("msgctxt", &xml_key(context));
    }
    field("msgid", &xml_key(msgid));

    match &entry.value {
        EntryValue::Plural(ps) => {
            let plural = entry.properties.get("msgid_plural");
            field("msgid_plural", plural.map_or(msgid, String::as_str));
            for (i, text) in forms.write(ps).into_iter().enumerate() {
                field(&format!("msgstr[{i}]"), text);
            }
        }
        value => field("msgstr", &value.plain_text()),
    }
    out.push_str(&texts);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_po_escape_unescape() {
        assert_eq!(po_escape("hello\nworld"), "hello\\nworld");
        assert_eq!(po_escape("say \"hi\""), "say \\\"hi\\\"");
        assert_eq!(po_unescape("hello\\nworld"), "hello\nworld");
        assert_eq!(po_unescape("say \\\"hi\\\""), "say \"hi\"");
        assert_eq!(po_unescape(r"caf\303\251 \x41 \\n \q"), "café A \\n \\q");
    }

    #[test]
    fn test_extract_quoted() {
        assert_eq!(extract_quoted("\"hello\""), Some("hello".to_string()));
        assert_eq!(extract_quoted("\"\""), Some("".to_string()));
        assert_eq!(
            extract_quoted("\"hello\\nworld\""),
            Some("hello\nworld".to_string())
        );
        assert_eq!(extract_quoted("not quoted"), None);
    }

    #[test]
    fn test_format_po_string_simple() {
        let lines = format_po_string("hello");
        assert_eq!(lines, vec!["\"hello\""]);
    }
}
