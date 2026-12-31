//! What the XML formats share: attributes, characters XML cannot hold, and texts
//! with inline tags.

use super::{ParseError, WriteError};
use crate::ir::*;
use indexmap::IndexMap;
use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
use quick_xml::reader::Reader;
use std::borrow::Cow;
use std::io::Cursor;

// ---------------------------------------------------------------------------
// Attributes and characters
// ---------------------------------------------------------------------------

/// Extract an attribute value from a quick_xml BytesStart event, with XML
/// entities decoded (`Fish &amp; chips` is the key `Fish & chips`).
pub fn get_attr(e: &BytesStart, name: &[u8]) -> Option<String> {
    e.attributes()
        .filter_map(|a| a.ok())
        .find(|a| a.key.as_ref() == name)
        .map(|a| match a.unescape_value() {
            Ok(v) => v.into_owned(),
            // An entity XML does not define: keep what the file says.
            Err(_) => String::from_utf8_lossy(&a.value).into_owned(),
        })
}

/// The XML with line feeds for the line ends of Windows, as every XML reader
/// sees it.
pub(crate) fn xml_lines(content: &[u8]) -> Cow<'_, [u8]> {
    match std::str::from_utf8(content) {
        Ok(xml) if xml.contains('\r') && xml.trim_start().starts_with('<') => {
            let xml = xml.replace("\r\n", "\n").replace('\r', "\n");
            Cow::Owned(xml.into_bytes())
        }
        _ => Cow::Borrowed(content),
    }
}

/// Escape text for an XML attribute. Line breaks and tabs need a character
/// reference, because XML readers turn raw ones into spaces.
pub(crate) fn xml_attr_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\n', "&#10;")
        .replace('\r', "&#13;")
        .replace('\t', "&#9;")
}

/// Add an attribute that holds arbitrary text, such as a key.
pub(crate) fn push_text_attr(e: &mut BytesStart, name: &str, value: &str) {
    let value = xml_attr_escape(&xml_key(value));
    e.push_attribute((name.as_bytes(), value.as_bytes()));
}

/// gettext joins the context and the text of a key with U+0004. XML does not
/// allow that character, so XML files get a visible one.
pub(crate) fn xml_key(key: &str) -> String {
    key.replace('\u{4}', "|")
}

/// Control characters XML has no way to write. A file with one is unreadable.
pub(crate) fn is_xml_forbidden(byte: u8) -> bool {
    byte < 0x20 && !b"\n\r\t".contains(&byte)
}

/// The finished XML, or an error for a text that XML cannot hold. XML readers
/// turn a raw carriage return into a line feed, so it becomes a reference.
pub(crate) fn finish_xml(bytes: Vec<u8>) -> Result<Vec<u8>, WriteError> {
    if let Some(byte) = bytes.iter().find(|b| is_xml_forbidden(**b)) {
        return Err(WriteError::Serialization(format!(
            "a text has the control character U+{byte:04X}, which XML cannot hold"
        )));
    }
    let lines: Vec<&[u8]> = bytes.split(|b| *b == b'\r').collect();
    Ok(lines.join(&b"&#13;"[..]))
}

/// Text of an XML event. An entity XML does not define is an error: treating
/// it as empty would drop the text without a word.
pub(crate) fn event_text(e: &BytesText) -> Result<String, ParseError> {
    e.unescape()
        .map(|t| t.into_owned())
        .map_err(|err| ParseError::Xml(err.to_string()))
}

/// The namespace prefixes of an element, which the inline tags in it can use.
pub(crate) fn keep_prefixes(root: &BytesStart, metadata: &mut ResourceMetadata) {
    for attribute in root.attributes().flatten() {
        let name = String::from_utf8_lossy(attribute.key.as_ref()).into_owned();
        if let (true, Some(uri)) = (name.starts_with("xmlns:"), get_attr(root, name.as_bytes())) {
            metadata.properties.insert(name, uri);
        }
    }
}

/// Declare the prefixes that `keep_prefixes` found.
pub(crate) fn push_prefixes(root: &mut BytesStart, metadata: &ResourceMetadata) {
    for (name, uri) in &metadata.properties {
        if name.starts_with("xmlns:") {
            push_text_attr(root, name, uri);
        }
    }
}

/// The source language of a file, which XLIFF and TMX require. Source texts
/// without a language are English in gettext and Qt. In a file with one language
/// it is that one, and "und" is the language code for "not known".
pub(crate) fn source_language(resource: &I18nResource) -> &str {
    let metadata = &resource.metadata;
    if let Some(locale) = &metadata.source_locale {
        return locale;
    }
    if has_sources(resource) {
        return "en";
    }
    metadata.locale.as_deref().unwrap_or("und")
}

/// The file that the texts were taken from, which every version of XLIFF names
pub(crate) fn original_file(metadata: &ResourceMetadata) -> Option<&str> {
    match &metadata.format_ext {
        Some(FormatExtension::Xliff1(ext)) => ext.original.as_deref(),
        Some(FormatExtension::Xliff2(ext)) => ext.original_data.get("original").map(String::as_str),
        _ => metadata.properties.get("original").map(String::as_str),
    }
}

/// The files of an XLIFF document by their names, each with its entries by their ids.
/// Xcode and other tools find a text by both.
pub(crate) fn document_files(
    resource: &I18nResource,
) -> IndexMap<Option<&str>, IndexMap<&str, &I18nEntry>> {
    let mut files: IndexMap<Option<&str>, IndexMap<&str, &I18nEntry>> = IndexMap::new();
    for entry in resource.entries.values() {
        let part = entry.part.as_deref();
        let file = files.entry(part).or_default();
        // The key has the file where another file has the same id, see `insert_unique`.
        let id = part.and_then(|part| entry.key.strip_prefix(part)?.strip_prefix('/'));
        let id = id.filter(|id| !file.contains_key(id));
        file.insert(id.unwrap_or(&entry.key), entry);
    }
    if files.is_empty() {
        // A document needs one.
        files.insert(None, IndexMap::new());
    }
    files
}

/// Whether the entries have source texts besides their own. Then the text of one
/// without is a translation, and otherwise each text is its own source.
pub(crate) fn has_sources(resource: &I18nResource) -> bool {
    let mut entries = resource.entries.values();
    entries.any(|entry| entry.source.is_some())
}

/// The source text for a format that needs one for every entry
pub(crate) fn source_or_own<'a>(entry: &'a I18nEntry, text: &'a str, has_sources: bool) -> &'a str {
    match &entry.source {
        Some(source) => source,
        None if has_sources => "",
        None => text,
    }
}

/// The language of the translations. An error if the file has translations and
/// does not say into which language: they must not be labelled as another one.
pub(crate) fn translation_language(resource: &I18nResource) -> Result<&str, WriteError> {
    let is_translated = |entry: &I18nEntry| entry.source.is_some() && !entry.value.is_empty();
    match &resource.metadata.locale {
        Some(locale) => Ok(locale),
        None if resource.entries.values().any(is_translated) => Err(WriteError::Serialization(
            "the file does not say which language it is translated into, name it with --locale"
                .to_string(),
        )),
        None => Ok(source_language(resource)),
    }
}

// ---------------------------------------------------------------------------
// Texts with inline tags
// ---------------------------------------------------------------------------

/// A part of a text with inline tags. The tags come with their XML.
pub(crate) enum Piece<'a> {
    Text(String),
    Open(&'a str, BytesStart<'a>),
    Close(&'a str),
    Empty(&'a str, BytesStart<'a>),
}

/// Take the XML inside an element apart.
pub(crate) fn pieces(xml: &str) -> Result<Vec<Piece<'_>>, ParseError> {
    let mut found = Vec::new();
    // The library skips a byte order mark, which is a character of the text here.
    let text = xml.trim_start_matches('\u{feff}');
    if text.len() < xml.len() {
        found.push(Piece::Text(xml[..xml.len() - text.len()].to_string()));
    }
    let xml = text;
    let mut reader = Reader::from_str(xml);
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader
            .read_event()
            .map_err(|e| ParseError::Xml(format!("XML parse error: {e}")))?;
        let raw = &xml[start..reader.buffer_position() as usize];
        match event {
            Event::Text(text) => found.push(Piece::Text(event_text(&text)?)),
            Event::CData(data) => {
                found.push(Piece::Text(String::from_utf8_lossy(&data).into_owned()));
            }
            Event::Start(tag) => found.push(Piece::Open(raw, tag)),
            Event::End(_) => found.push(Piece::Close(raw)),
            Event::Empty(tag) => found.push(Piece::Empty(raw, tag)),
            Event::Eof => return Ok(found),
            // Comments are no text.
            _ => {}
        }
    }
}

/// The name of an element without its prefix.
pub(crate) fn local_name(e: &BytesStart) -> String {
    String::from_utf8_lossy(e.local_name().as_ref()).into_owned()
}

/// What an inline tag reads as, before and after its content. Nothing if it
/// stands for something that the text does not show.
pub(crate) struct TagText {
    before: Option<String>,
    after: Option<String>,
}

impl TagText {
    /// Only the content counts.
    pub fn content() -> Self {
        Self::code(Some(String::new()))
    }

    /// The text of a code, if the file tells.
    pub fn code(text: Option<String>) -> Self {
        Self::pair(text, None)
    }

    pub fn pair(before: Option<String>, after: Option<String>) -> Self {
        if before.is_none() && after.is_none() {
            return Self { before, after };
        }
        Self {
            before: before.or(Some(String::new())),
            after: after.or(Some(String::new())),
        }
    }
}

/// How the tags of a format read. The second argument tells an empty element.
pub(crate) type ReadTag<'a> = &'a dyn Fn(&BytesStart, bool) -> TagText;

/// A text in which each inline tag is one character
#[derive(Debug, Clone, Default)]
pub(crate) struct InlineText {
    pub text: String,
    pub tags: Vec<InlineTag>,
}

impl InlineText {
    /// Several texts as one
    pub fn join<'a>(texts: impl Iterator<Item = &'a InlineText>) -> Result<Self, ParseError> {
        let mut joined = Self::default();
        for text in texts {
            joined.append(text)?;
        }
        Ok(joined)
    }

    /// What it reads as
    pub fn plain(&self) -> String {
        InlineTag::plain(&self.text, &self.tags)
    }

    pub fn push_tag(&mut self, xml: &str, text: Option<String>) -> Result<(), ParseError> {
        let character = InlineTag::character(self.tags.len());
        let too_many = || ParseError::Xml("a text has too many inline tags".to_string());
        self.text.push(character.ok_or_else(too_many)?);
        self.tags.push(InlineTag {
            xml: xml.to_string(),
            text,
        });
        Ok(())
    }

    /// Add another text. Its tags get the next characters.
    fn append(&mut self, other: &InlineText) -> Result<(), ParseError> {
        for character in other.text.chars() {
            match InlineTag::find(&other.tags, character) {
                Some(tag) => self.push_tag(&tag.xml, tag.text.clone())?,
                None => self.text.push(character),
            }
        }
        Ok(())
    }
}

/// Read the XML inside an element.
pub(crate) fn read_inline(xml: &str, read_tag: ReadTag) -> Result<InlineText, ParseError> {
    let mut read = InlineText::default();
    let mut open = Vec::new();
    for piece in pieces(xml)? {
        let (xml, text) = match piece {
            Piece::Text(text) => {
                read.text.push_str(&text);
                continue;
            }
            Piece::Open(xml, tag) => {
                let TagText { before, after } = read_tag(&tag, false);
                open.push(after);
                (xml, before)
            }
            Piece::Close(xml) => (xml, open.pop().flatten()),
            Piece::Empty(xml, tag) => {
                let TagText { before, after } = read_tag(&tag, true);
                (xml, before.map(|text| text + &after.unwrap_or_default()))
            }
        };
        read.push_tag(xml, text)?;
    }
    Ok(read)
}

/// The `xml:space` attribute, if the element has one.
pub(crate) fn preserves_space(e: &BytesStart) -> Option<bool> {
    get_attr(e, b"xml:space").map(|v| v == "preserve")
}

/// White space with a line break at either end of an XLIFF text is indentation
/// from a pretty-printer, unless the file says `xml:space="preserve"`.
pub(crate) fn without_indentation(text: &str, preserve: bool) -> &str {
    const SPACE: [char; 4] = [' ', '\t', '\r', '\n'];
    if preserve {
        return text;
    }
    let mut text = text;
    let trimmed = text.trim_start_matches(SPACE);
    if text[..text.len() - trimmed.len()].contains('\n') {
        text = trimmed;
    }
    let trimmed = text.trim_end_matches(SPACE);
    if text[trimmed.len()..].contains('\n') {
        text = trimmed;
    }
    text
}

/// Read the text of the element that `start` opened.
pub(crate) fn read_text_element(
    reader: &mut Reader<&[u8]>,
    start: &BytesStart,
    preserve: bool,
    read_tag: ReadTag,
) -> Result<InlineText, ParseError> {
    let xml = reader
        .read_text(start.name())
        .map_err(|e| ParseError::Xml(format!("XML parse error: {e}")))?;
    read_inline(without_indentation(&xml, preserve), read_tag)
}

/// The texts of one entry with a character of its own for each tag, and the tags
pub(crate) fn share_tags(
    texts: &[InlineText],
) -> Result<(Vec<String>, Vec<InlineTag>), ParseError> {
    let mut all = InlineText::default();
    let mut shared = Vec::new();
    for text in texts {
        let start = all.text.len();
        all.append(text)?;
        shared.push(all.text[start..].to_string());
    }
    Ok((shared, all.tags))
}

/// The markup of an entry, if its source or its translation has inline tags.
pub(crate) fn markup_of(
    source: &InlineText,
    target: Option<&InlineText>,
) -> Result<Option<Markup>, ParseError> {
    let (mut texts, tags) = share_tags(&[source.clone(), target.cloned().unwrap_or_default()])?;
    let value = texts.pop().filter(|_| target.is_some());
    Ok((!tags.is_empty()).then(|| Markup {
        value: value.map(EntryValue::Simple),
        source: texts.pop(),
        tags,
    }))
}

/// A text as it is written in a format with inline tags
#[derive(Clone, Copy)]
pub(crate) struct Tagged<'a> {
    pub text: &'a str,
    pub tags: &'a [InlineTag],
}

/// The source and the translation of an entry
pub(crate) struct TextPair<'a> {
    pub source: Tagged<'a>,
    pub target: Tagged<'a>,
}

impl<'a> TextPair<'a> {
    /// `keeps_tags` is for a file of the format that the entry was read from.
    pub fn new(entry: &'a I18nEntry, source: &'a str, target: &'a str, keeps_tags: bool) -> Self {
        let markup = entry.markup.as_ref().filter(|_| keeps_tags);
        let tags = markup.map_or(&[][..], |markup| &markup.tags);
        // A program can have changed the text since.
        let current = |text: &'a str, marked: Option<&'a String>| match marked {
            Some(marked) if InlineTag::plain(marked, tags) == text => Tagged { text: marked, tags },
            _ => Tagged { text, tags: &[] },
        };
        let value = markup.and_then(|markup| match &markup.value {
            Some(EntryValue::Simple(value)) => Some(value),
            _ => None,
        });
        Self {
            source: current(source, markup.and_then(|markup| markup.source.as_ref())),
            target: current(target, value),
        }
    }

    /// Whether a reader would take space around a text for indentation.
    pub fn needs_space_preserved(&self) -> bool {
        [self.source.text, self.target.text]
            .into_iter()
            .any(|text| without_indentation(text, false) != text)
    }

    pub fn has_tags(&self) -> bool {
        !self.source.tags.is_empty() || !self.target.tags.is_empty()
    }
}

/// Write an element that holds a text.
pub(crate) fn write_text_element(
    writer: &mut quick_xml::writer::Writer<Cursor<&mut Vec<u8>>>,
    start: BytesStart,
    content: Tagged,
) -> Result<(), WriteError> {
    let escaped = quick_xml::escape::escape(content.text);
    let xml = InlineTag::replace(&escaped, content.tags, |tag| &tag.xml);
    write_xml_element(writer, start, &xml)
}

/// Write an element around some XML.
pub(crate) fn write_xml_element(
    writer: &mut quick_xml::writer::Writer<Cursor<&mut Vec<u8>>>,
    start: BytesStart,
    xml: &str,
) -> Result<(), WriteError> {
    let end = BytesEnd::new(String::from_utf8_lossy(start.name().as_ref()).into_owned());
    for event in [
        Event::Start(start),
        Event::Text(BytesText::from_escaped(xml)),
        Event::End(end),
    ] {
        writer
            .write_event(event)
            .map_err(|e| WriteError::Serialization(e.to_string()))?;
    }
    Ok(())
}

/// Write an element that holds a plain text.
pub(crate) fn write_plain_element(
    writer: &mut quick_xml::writer::Writer<Cursor<&mut Vec<u8>>>,
    start: BytesStart,
    text: &str,
) -> Result<(), WriteError> {
    write_text_element(writer, start, Tagged { text, tags: &[] })
}

/// How the inline tags of XLIFF 1.2 read. Angular gives all of them an
/// `equiv-text`, and most tools put the original code into `<ph>` and its kin.
pub(crate) fn xliff1_tag(e: &BytesStart, is_empty: bool) -> TagText {
    match local_name(e).as_str() {
        "mrk" | "sub" => TagText::content(),
        "bpt" | "ept" | "ph" | "it" if !is_empty => TagText::content(),
        "g" => TagText::code(None),
        _ => TagText::code(get_attr(e, b"equiv-text")),
    }
}

/// The tag that starts an XLIFF document. Android has `<xliff:g>` for placeholders.
pub(crate) fn xliff_tag(text: &str) -> Option<&str> {
    let mut tags = text.split("<xliff").skip(1);
    let tag = tags.find(|tag| tag.starts_with(|c: char| c.is_whitespace() || c == '>'))?;
    tag.split('>').next()
}

/// XLIFF 1.2 and the formats that are variants of it
pub(crate) fn is_xliff1(format: FormatId) -> bool {
    matches!(
        format,
        FormatId::Xliff1 | FormatId::IspringXliff | FormatId::CaptivateXml
    )
}
