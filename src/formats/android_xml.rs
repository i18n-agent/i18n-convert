use super::*;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

pub struct Parser;
pub struct Writer;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Reads string content the way aapt2, the resource compiler, does: backslash
/// escapes are decoded, whitespace collapses to one space, and double quotes
/// keep the whitespace inside them.
#[derive(Default)]
struct TextReader {
    read: InlineText,
    quoted: bool,
    after_space: bool,
}

impl TextReader {
    fn push(&mut self, raw: &str) -> Result<(), ParseError> {
        let text = &mut self.read.text;
        let mut chars = raw.chars();
        while let Some(c) = chars.next() {
            // Other spaces, such as a no-break space, are text.
            if is_plain_space(c) && !self.quoted {
                if !self.after_space {
                    text.push(' ');
                    self.after_space = true;
                }
                continue;
            }
            self.after_space = false;
            match c {
                '"' => self.quoted = !self.quoted,
                '\\' => match chars.next() {
                    Some('n') => text.push('\n'),
                    Some('t') => text.push('\t'),
                    Some('u') => text.push(read_utf16_escape(&mut chars).ok_or_else(|| {
                        let digits: String = chars.as_str().chars().take(4).collect();
                        ParseError::Xml(format!("invalid unicode escape \\u{digits}"))
                    })?),
                    // Any other escaped character stands for itself.
                    Some(other) => text.push(other),
                    None => {}
                },
                c => text.push(c),
            }
        }
        Ok(())
    }
}

/// The white space of C's `isspace`
fn is_plain_space(c: char) -> bool {
    c.is_ascii_whitespace() || c == '\u{b}'
}

/// A text that stands for another resource: `@string/title`, `?attr/label`
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:@(?:\+?(?:[\w.]+:)?\w+/[\w.]+|null|empty)|\?(?:[\w.]+:)?(?:attr/)?\w[\w.]*)$")
        .expect("valid regex")
});

/// Let references to texts of the same file read as those texts.
fn follow_references(entries: &mut IndexMap<String, I18nEntry>) {
    let texts: IndexMap<String, String> = entries
        .iter()
        .filter_map(|(key, entry)| match &entry.value {
            EntryValue::Simple(text) => Some((key.clone(), text.clone())),
            _ => None,
        })
        .collect();
    // A reference can lead to another one, but not in a circle.
    let follow = |reference: &str| {
        let mut text = reference;
        for _ in 0..8 {
            match text
                .strip_prefix("@string/")
                .and_then(|name| texts.get(name))
            {
                Some(found) => text = found,
                None => break,
            }
        }
        (text != reference).then(|| text.to_string())
    };
    for entry in entries.values_mut() {
        let Some(markup) = &mut entry.markup else {
            continue;
        };
        for tag in &mut markup.tags {
            if REFERENCE.is_match(&tag.xml) {
                tag.text = follow(&tag.xml).or(tag.text.take());
            }
        }
        if let Some(value) = markup.plain_value() {
            entry.value = value;
        }
    }
}

/// Tags with a prefix, in practice `<xliff:g>`, are notes for translators. All
/// others, such as `<b>`, are a part of the text.
fn is_note(tag: &BytesStart) -> bool {
    tag.name().prefix().is_some()
}

/// Read the XML of a text, and the placeholders that `<xliff:g>` marks in it.
fn read_content(xml: &str) -> Result<(InlineText, Vec<Placeholder>), ParseError> {
    if REFERENCE.is_match(xml.trim()) {
        let mut reference = InlineText::default();
        reference.push_tag(xml.trim(), Some(xml.trim().to_string()))?;
        return Ok((reference, Vec::new()));
    }
    let pieces = pieces(xml)?;
    let is_styled = pieces.iter().any(|piece| match piece {
        Piece::Open(_, tag) | Piece::Empty(_, tag) => !is_note(tag),
        _ => false,
    });
    // Space at the ends of a text is dropped, unless it has style tags.
    let mut out = TextReader {
        after_space: !is_styled,
        ..Default::default()
    };
    let mut placeholders = Vec::new();
    // The open tags: whether it is a note, where its content starts, and the
    // placeholder that it marks.
    let mut open: Vec<(bool, usize, Option<Placeholder>)> = Vec::new();
    for piece in pieces {
        let (xml, is_note) = match piece {
            Piece::Text(text) => {
                out.push(&text)?;
                continue;
            }
            Piece::Empty(xml, tag) => (xml, is_note(&tag)),
            Piece::Open(xml, tag) => {
                let placeholder = (is_note(&tag) && local_name(&tag) == "g").then(|| Placeholder {
                    name: get_attr(&tag, b"id").unwrap_or_default(),
                    original_syntax: String::new(),
                    placeholder_type: None,
                    position: None,
                    example: get_attr(&tag, b"example"),
                    description: None,
                    format: None,
                    optional_parameters: None,
                });
                open.push((is_note(&tag), out.read.text.len(), placeholder));
                (xml, is_note(&tag))
            }
            Piece::Close(xml) => {
                let (is_note, start, placeholder) = open.pop().unwrap_or_default();
                if let Some(mut placeholder) = placeholder {
                    let content = &out.read.text[start..];
                    let content = InlineTag::plain(content, &out.read.tags);
                    placeholder.original_syntax = content.trim().to_string();
                    if placeholder.name.is_empty() {
                        placeholder.name = placeholder.original_syntax.clone();
                    }
                    placeholders.push(placeholder);
                }
                (xml, is_note)
            }
        };
        let shown = if is_note { "" } else { xml };
        out.read.push_tag(xml, Some(shown.to_string()))?;
        out.after_space &= is_note;
    }
    let mut read = out.read;
    if out.after_space && !is_styled {
        if let Some(space) = read.text.rfind(' ') {
            read.text.remove(space);
        }
    }
    Ok((read, placeholders))
}

/// The attribute that tells variants for different devices apart. All variants
/// have the same name, so it is a part of the key.
fn product_of(tag: &BytesStart) -> Option<String> {
    get_attr(tag, b"product").filter(|product| !product.is_empty())
}

fn key_of(name: &str, product: Option<&str>) -> String {
    match product {
        None | Some("default") => name.to_string(),
        Some(product) => format!("{product}/{name}"),
    }
}

fn name_of(entry: &I18nEntry) -> &str {
    let own = match &entry.format_ext {
        Some(FormatExtension::AndroidXml(ext)) => ext.name.as_deref(),
        _ => None,
    };
    own.unwrap_or(&entry.key)
}

/// The element for a value
fn kind_of(value: &EntryValue) -> &'static str {
    match value {
        EntryValue::Plural(_) => "plurals",
        EntryValue::Array(_) => "string-array",
        _ => "string",
    }
}

fn plural_set(quantities: &[String], texts: Vec<String>) -> PluralSet {
    let mut set = PluralSet::default();
    for (quantity, text) in quantities.iter().zip(texts) {
        match quantity.as_str() {
            "zero" => set.zero = Some(text),
            "one" => set.one = Some(text),
            "two" => set.two = Some(text),
            "few" => set.few = Some(text),
            "many" => set.many = Some(text),
            "other" => set.other = text,
            _ => {} // ignore unknown quantities
        }
    }
    set
}

fn xml_error(error: quick_xml::Error) -> ParseError {
    ParseError::Xml(error.to_string())
}

fn comment_of(text: &[u8]) -> Comment {
    Comment {
        text: String::from_utf8_lossy(text).trim().to_string(),
        role: CommentRole::General,
        priority: None,
        annotates: None,
    }
}

/// Read the `<item>` elements in the XML of a list, each with its quantity, and the
/// comments between them.
fn read_items(xml: &str, comments: &mut Vec<Comment>) -> Result<Vec<(String, String)>, ParseError> {
    let mut reader = Reader::from_str(xml);
    let mut items = Vec::new();
    loop {
        let quantity = |tag: &BytesStart| get_attr(tag, b"quantity").unwrap_or_default();
        match reader.read_event().map_err(xml_error)? {
            Event::Start(tag) if tag.name().as_ref() == b"item" => {
                let xml = reader.read_text(tag.name()).map_err(xml_error)?;
                items.push((quantity(&tag), xml.into_owned()));
            }
            Event::Empty(tag) if tag.name().as_ref() == b"item" => {
                items.push((quantity(&tag), String::new()));
            }
            Event::Comment(text) => comments.push(comment_of(&text)),
            Event::Eof => return Ok(items),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension == ".xml" {
            if let Ok(s) = std::str::from_utf8(content) {
                if s.contains("<resources") {
                    return Confidence::Definite;
                }
            }
            return Confidence::Low;
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        let content = xml_lines(content);
        let mut reader = Reader::from_reader(&*content);
        let mut metadata = ResourceMetadata {
            source_format: FormatId::AndroidXml,
            ..Default::default()
        };
        let mut entries: IndexMap<String, I18nEntry> = IndexMap::new();
        let mut comments = Vec::new();
        let mut has_blank_line = false;
        // The key of the text that ends on this line
        let mut beside: Option<String> = None;

        loop {
            let (tag, is_empty) = match reader.read_event().map_err(xml_error)? {
                Event::Text(space) => {
                    let breaks = space.iter().filter(|b| **b == b'\n').count();
                    has_blank_line = breaks > 1;
                    beside = beside.filter(|_| breaks == 0);
                    continue;
                }
                Event::Comment(comment) => {
                    if let Some(entry) = beside.as_ref().and_then(|key| entries.get_mut(key)) {
                        entry.comments.push(comment_of(&comment));
                        continue;
                    }
                    // What is above a blank line is not about the next entry.
                    if std::mem::take(&mut has_blank_line) {
                        comments.clear();
                    }
                    comments.push(comment_of(&comment));
                    continue;
                }
                Event::Start(tag) => (tag, false),
                Event::Empty(tag) => (tag, true),
                Event::Eof => break,
                _ => continue,
            };
            let mut kind = String::from_utf8_lossy(tag.name().as_ref()).into_owned();
            if kind == "item" && get_attr(&tag, b"type").as_deref() == Some("string") {
                kind = "string".to_string();
            }
            match kind.as_str() {
                "string" | "plurals" | "string-array" => {}
                "resources" => {
                    keep_prefixes(&tag, &mut metadata);
                    // `tools:locale` and `tools:ignore`, for the whole file
                    for attribute in tag.attributes().flatten() {
                        let name = String::from_utf8_lossy(attribute.key.as_ref()).into_owned();
                        let value = get_attr(&tag, name.as_bytes());
                        if let (true, Some(value)) = (name.starts_with("tools:"), value) {
                            metadata.properties.insert(name, value);
                        }
                    }
                    continue;
                }
                _ => continue,
            }

            let name = get_attr(&tag, b"name")
                .ok_or_else(|| ParseError::Xml(format!("{kind} missing name attr")))?;
            let xml = match is_empty {
                true => String::new(),
                false => reader
                    .read_text(tag.name())
                    .map_err(xml_error)?
                    .into_owned(),
            };
            let items = match kind.as_str() {
                "string" => vec![(String::new(), xml)],
                _ => read_items(&xml, &mut comments)?,
            };
            let mut quantities = Vec::new();
            let mut texts = Vec::new();
            let mut placeholders = Vec::new();
            for (quantity, xml) in items {
                let (text, found) = read_content(&xml)?;
                quantities.push(quantity);
                texts.push(text);
                placeholders.extend(found);
            }
            let value = |texts: Vec<String>| match kind.as_str() {
                "string" => EntryValue::Simple(texts.concat()),
                "plurals" => EntryValue::Plural(plural_set(&quantities, texts)),
                _ => EntryValue::Array(texts),
            };
            let (tagged, tags) = share_tags(&texts)?;

            let product = product_of(&tag);
            let mut key = key_of(&name, product.as_deref());
            // A text, a plural and a list can have the same name.
            let is_other_kind = |other: &I18nEntry| kind_of(&other.value) != kind;
            if entries.get(&key).is_some_and(is_other_kind) {
                key = format!("{kind}/{key}");
            }
            let formatted = get_attr(&tag, b"formatted").map(|v| v == "true");
            let ext = AndroidXmlExt {
                name: Some(name.clone()).filter(|name| *name != key),
                formatted,
                product: product.clone(),
                tools_ignore: get_attr(&tag, b"tools:ignore"),
                xml_comments: Vec::new(),
            };
            let ext = Some(ext).filter(|ext| *ext != AndroidXmlExt::default());
            let entry = I18nEntry {
                key,
                value: value(texts.iter().map(InlineText::plain).collect()),
                markup: (!tags.is_empty()).then(|| Markup {
                    value: Some(value(tagged)),
                    source: None,
                    tags,
                }),
                comments: std::mem::take(&mut comments),
                placeholders,
                translatable: get_attr(&tag, b"translatable")
                    .map(|v| parse_translatable(&v, &name)),
                format_ext: ext.map(FormatExtension::AndroidXml),
                ..Default::default()
            };
            beside = Some(entry.key.clone());
            entries.insert(entry.key.clone(), entry);
        }

        follow_references(&mut entries);
        Ok(I18nResource { metadata, entries })
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: true,
            arrays: true,
            comments: true,
            context: false,
            source_string: false,
            translatable_flag: true,
            translation_state: false,
            max_width: false,
            device_variants: false,
            select_gender: false,
            nested_keys: false,
            inline_markup: true,
            alternatives: false,
            source_references: false,
            custom_properties: false,
            plain_messages: true,
            ..Default::default()
        }
    }
}

// ---------------------------------------------------------------------------
// Writer — builds output as a string for full control over inline XML
// ---------------------------------------------------------------------------

/// Write text so that the resource compiler reads back exactly this text.
fn write_text(content: Tagged) -> String {
    let tag_at = |c: char| InlineTag::find(content.tags, c);
    let is_style = |c: char| tag_at(c).is_some_and(|tag| tag.text.as_deref() != Some(""));
    let is_styled = content.text.chars().any(is_style);
    let last = content
        .text
        .char_indices()
        .rfind(|(_, c)| tag_at(*c).is_none());
    let mut out = String::with_capacity(content.text.len() + 16);
    let mut at_start = true;
    // A plain space is dropped after another one, and at either end of a text
    // without style tags.
    let mut space_is_dropped = !is_styled;
    for (i, c) in content.text.char_indices() {
        if let Some(tag) = tag_at(c) {
            out.push_str(&tag.xml);
            space_is_dropped &= !is_style(c);
            continue;
        }
        let at_end = !is_styled && last.is_some_and(|(last, _)| last == i);
        let plain_space = c == ' ' && !space_is_dropped && !at_end;
        match c {
            ' ' if plain_space => out.push(' '),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\\' | '\'' | '"' => out.extend(['\\', c]),
            // Only a leading one would make the text a resource reference.
            '@' | '?' if at_start => out.extend(['\\', c]),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if c.is_whitespace() || c.is_control() => {
                out.push_str(&format!("\\u{:04X}", c as u32));
            }
            c => out.push(c),
        }
        space_is_dropped = plain_space;
        at_start = false;
    }
    out
}

/// A text from another format in which `<xliff:g>` marks the placeholders
fn with_placeholder_tags(text: &str) -> Result<InlineText, ParseError> {
    static MARKED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(<xliff:g(?:\s[^<>]*)?>)([^<]*)(</xliff:g>)").expect("valid regex")
    });
    let mut read = InlineText::default();
    let mut end = 0;
    for marked in MARKED.captures_iter(text) {
        let whole = marked.get(0).expect("the whole match");
        read.text.push_str(&text[end..whole.start()]);
        read.push_tag(&marked[1], Some(String::new()))?;
        read.text.push_str(&marked[2]);
        read.push_tag(&marked[3], Some(String::new()))?;
        end = whole.end();
    }
    read.text.push_str(&text[end..]);
    Ok(read)
}

/// True when aapt2 refuses the text unless it is marked `formatted="false"`:
/// it has two or more substitutions and not all of them are numbered (`%1$s`).
fn has_unnumbered_substitutions(text: &str) -> bool {
    let mut count = 0;
    let mut unnumbered = false;
    let mut rest = text;
    while let Some(percent) = rest.find('%') {
        rest = &rest[percent + 1..];
        if let Some(after) = rest.strip_prefix(['%', 'n']) {
            rest = after;
            continue;
        }
        if rest.is_empty() {
            break;
        }
        count += 1;
        let after_digits = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        unnumbered |= after_digits.len() == rest.len() || !after_digits.starts_with('$');
        // Conversions that only exist for dates: aapt2 skips such texts.
        let conversion = rest
            .trim_start_matches(|c: char| c.is_ascii_digit() || "-#+ ,(".contains(c))
            .chars()
            .next();
        if conversion.is_some_and(|c| "DFKMWZkmwyz".contains(c)) {
            return false;
        }
    }
    count > 1 && unnumbered
}

/// The words that Java keeps for itself. Each name becomes one in its code.
const KEYWORDS: &str = "abstract assert boolean break byte case catch char class const continue \
    default do double else enum extends false final finally float for goto if implements import \
    instanceof int interface long native new null package private protected public return short \
    static strictfp super switch synchronized this throw throws transient true try void volatile \
    while";

/// The names the resource compiler accepts.
fn is_valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || "_.-".contains(c))
        && !KEYWORDS.split_whitespace().any(|word| word == name)
}

/// The name in the code, where `a.b` and `a-b` are the same.
fn field_of(entry: &I18nEntry) -> String {
    let name = name_of(entry).replace(['.', '-'], "_");
    let kind = kind_of(&entry.value).replace("string-array", "array");
    format!("R.{kind}.{name}")
}

/// Whether Android takes a `%` for the start of a placeholder that is none, as in
/// "25% off".
fn has_false_placeholder(text: &str) -> bool {
    static PERCENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"%%|%[-+#0,(]* [-+#0,( ]*[a-zA-Z]").expect("valid regex"));
    PERCENT.find_iter(text).any(|found| found.as_str() != "%%")
}

/// XML comments must not contain `--`.
fn write_comment(text: &str) -> String {
    text.replace('\r', "")
        .replace("--", "- -")
        .replace("--", "- -")
}

/// Parse a translatable attribute value. Android XML recognizes "true" and "false".
fn parse_translatable(value: &str, key: &str) -> bool {
    match value {
        "true" => true,
        "false" => false,
        other => {
            eprintln!(
                "Warning: unrecognized translatable value '{other}' for key '{key}', treating as true"
            );
            true
        }
    }
}

/// The attributes of an element that holds an entry
fn write_attributes(entry: &I18nEntry) -> String {
    let mut out = format!(" name=\"{}\"", xml_attr_escape(&xml_key(name_of(entry))));
    if entry.translatable == Some(false) {
        out.push_str(" translatable=\"false\"");
    }
    let ext = match &entry.format_ext {
        Some(FormatExtension::AndroidXml(ext)) => ext.clone(),
        _ => AndroidXmlExt::default(),
    };
    let is_refused =
        |text: &String| has_unnumbered_substitutions(text) || has_false_placeholder(text);
    let formatted = ext.formatted.or_else(|| match &entry.value {
        EntryValue::Simple(text) if entry.translatable != Some(false) && is_refused(text) => {
            Some(false)
        }
        _ => None,
    });
    if let Some(formatted) = formatted {
        out.push_str(&format!(" formatted=\"{formatted}\""));
    }
    if let Some(product) = &ext.product {
        out.push_str(&format!(" product=\"{}\"", xml_attr_escape(product)));
    }
    if let Some(checks) = &ext.tools_ignore {
        out.push_str(&format!(" tools:ignore=\"{}\"", xml_attr_escape(checks)));
    }
    out
}

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        let is_android = resource.metadata.source_format == FormatId::AndroidXml;
        let mut out = String::new();

        for entry in resource.entries.values() {
            for comment in &entry.comments {
                out.push_str(&format!("    <!-- {} -->\n", write_comment(&comment.text)));
            }

            let tagged = entry.tagged_value().filter(|_| is_android);
            let (value, tags) = tagged.unwrap_or((&entry.value, &[]));
            let xml = |text: &str| -> Result<String, WriteError> {
                if !tags.is_empty() {
                    return Ok(write_text(Tagged { text, tags }));
                }
                let InlineText { text, tags } = with_placeholder_tags(text)
                    .map_err(|e| WriteError::Serialization(e.to_string()))?;
                Ok(write_text(Tagged {
                    text: &text,
                    tags: &tags,
                }))
            };
            let attributes = write_attributes(entry);

            match value {
                EntryValue::Simple(text) if text.is_empty() => {
                    out.push_str(&format!("    <string{attributes} />\n"));
                }
                EntryValue::Simple(text) => {
                    out.push_str(&format!(
                        "    <string{attributes}>{}</string>\n",
                        xml(text)?
                    ));
                }

                EntryValue::Plural(set) => {
                    out.push_str(&format!("    <plurals{attributes}>\n"));
                    let quantities = [
                        ("zero", set.zero.as_ref()),
                        ("one", set.one.as_ref()),
                        ("two", set.two.as_ref()),
                        ("few", set.few.as_ref()),
                        ("many", set.many.as_ref()),
                        ("other", Some(&set.other)),
                    ];
                    for (quantity, text) in quantities {
                        if let Some(text) = text {
                            let text = xml(text)?;
                            out.push_str(&format!(
                                "        <item quantity=\"{quantity}\">{text}</item>\n"
                            ));
                        }
                    }
                    out.push_str("    </plurals>\n");
                }

                EntryValue::Array(items) => {
                    out.push_str(&format!("    <string-array{attributes}>\n"));
                    for item in items {
                        out.push_str(&format!("        <item>{}</item>\n", xml(item)?));
                    }
                    out.push_str("    </string-array>\n");
                }

                _ => {
                    eprintln!(
                        "Warning: skipping entry '{}' with unsupported value type for Android XML",
                        entry.key
                    );
                }
            }
        }

        let mut root = BytesStart::new("resources");
        if is_android {
            push_prefixes(&mut root, &resource.metadata);
            for (name, value) in &resource.metadata.properties {
                if name.starts_with("tools:") {
                    push_text_attr(&mut root, name, value);
                }
            }
        }
        if out.contains("<xliff:g") && get_attr(&root, b"xmlns:xliff").is_none() {
            root.push_attribute(("xmlns:xliff", "urn:oasis:names:tc:xliff:document:1.2"));
        }
        let root = String::from_utf8_lossy(&root).into_owned();
        let xml =
            format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<{root}>\n{out}</resources>\n");
        finish_xml(xml.into_bytes())
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }

    fn keeps_tags_of(&self, source: FormatId) -> bool {
        source == FormatId::AndroidXml
    }

    fn content_warnings(&self, resource: &I18nResource) -> Vec<DataLossWarning> {
        let is_valid = |key: &str| {
            let entry = resource.entries.get(key);
            is_valid_name(entry.map_or(key, name_of))
        };
        let mut warnings = rejected_names(resource, "Android", is_valid);
        let mut fields: IndexMap<String, Vec<&I18nEntry>> = IndexMap::new();
        for entry in resource.entries.values() {
            fields.entry(field_of(entry)).or_default().push(entry);
        }
        // The variants of a text for different products have one name.
        fields.retain(|_, entries| entries.iter().any(|e| name_of(e) != name_of(entries[0])));
        if let Some((field, _)) = fields.first() {
            let keys = fields.values().flatten().map(|entry| entry.key.clone());
            let keys: Vec<String> = keys.collect();
            warnings.push(DataLossWarning {
                severity: WarningSeverity::Error,
                message: format!(
                    "{} entries have the same name in the code as another one, such as {field}, \
                     which finds only one of them",
                    keys.len()
                ),
                count: keys.len(),
                affected_keys: keys,
                lost_attribute: "names".to_string(),
            });
        }
        warnings
    }
}
