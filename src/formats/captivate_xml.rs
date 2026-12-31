use super::*;
use indexmap::IndexMap;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, Event};
use quick_xml::reader::Reader;
use quick_xml::writer::Writer as XmlWriter;
use regex::Regex;
use std::io::Cursor;
use std::sync::LazyLock;

static RE_TOOL_ATTR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:original|tool-id|tool-name)\s*=\s*["'][^"']*captivate"#)
        .expect("valid regex")
});
static RE_SLIDE_ITEM_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"id\s*=\s*"slide_\d+_item_\d+"#).unwrap());
static RE_SLIDE_ITEM_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^slide_(\d+)_item_(\d+)$").unwrap());

pub struct Parser;
pub struct Writer;

// ---------------------------------------------------------------------------
// State machine for SAX-style parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
enum ParseState {
    Root,
    File,
    Header,
    Body,
    TransUnit,
    Source,
    Target,
    Note,
}

// Accumulator for a single <trans-unit>
#[derive(Debug, Default)]
struct TransUnitBuilder {
    id: String,
    source: InlineText,
    target: Option<InlineText>,
    notes: Vec<NoteBuilder>,
    css_style: Option<String>,
}

#[derive(Debug, Default)]
struct NoteBuilder {
    text: String,
    from: Option<String>,
}

// ---------------------------------------------------------------------------
// Detection helpers
// ---------------------------------------------------------------------------

/// Check if any content marker indicates Adobe Captivate.
pub(super) fn has_captivate_markers(content: &str) -> bool {
    // In the file name or the tool, or as slide_N_item_M in the IDs of the units
    RE_TOOL_ATTR.is_match(content) || RE_SLIDE_ITEM_ATTR.is_match(content)
}

// ---------------------------------------------------------------------------
// Mapping helpers
// ---------------------------------------------------------------------------

fn map_note_role(from: Option<&str>) -> CommentRole {
    match from {
        Some("developer") => CommentRole::Developer,
        Some("translator") => CommentRole::Translator,
        Some("extracted") => CommentRole::Extracted,
        _ => CommentRole::General,
    }
}

fn role_to_from(role: &CommentRole) -> Option<&'static str> {
    match role {
        CommentRole::Developer => Some("developer"),
        CommentRole::Translator => Some("translator"),
        CommentRole::Extracted => Some("extracted"),
        CommentRole::General => None,
    }
}

/// Parse slide_id and item_id from a trans-unit id like "slide_1_item_2"
fn parse_slide_item_id(id: &str) -> (Option<String>, Option<String>) {
    if let Some(caps) = RE_SLIDE_ITEM_ID.captures(id) {
        (Some(caps[1].to_string()), Some(caps[2].to_string()))
    } else {
        (None, None)
    }
}

// ---------------------------------------------------------------------------
// Parser implementation
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension != ".xml" {
            return Confidence::None;
        }
        if let Ok(s) = std::str::from_utf8(content) {
            if has_captivate_markers(s) {
                return Confidence::Definite;
            }
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        let content = xml_lines(content);
        let mut reader = Reader::from_reader(&*content);
        reader.config_mut().expand_empty_elements = true;

        let mut metadata = ResourceMetadata {
            source_format: FormatId::CaptivateXml,
            ..Default::default()
        };

        let mut entries = IndexMap::new();
        let mut state = ParseState::Root;
        let mut buf = Vec::new();
        let mut text_buf = String::new();

        let mut current_tu: Option<TransUnitBuilder> = None;
        let mut current_note: Option<NoteBuilder> = None;

        // xml:space="preserve" on the current unit
        let mut preserve = false;

        // File-level attributes
        let mut file_original: Option<String> = None;

        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Eof) => break,
                Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                    let tag_name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                    let local_name = tag_name.split(':').next_back().unwrap_or(&tag_name);

                    match local_name {
                        "xliff" => keep_prefixes(e, &mut metadata),
                        "file" => {
                            state = ParseState::File;
                            metadata.source_locale = get_attr(e, b"source-language");
                            metadata.locale = get_attr(e, b"target-language");
                            file_original = get_attr(e, b"original");
                        }
                        "header" => {
                            state = ParseState::Header;
                        }
                        "tool" => {
                            // Extract tool info from header
                            if let Some(tool_name) = get_attr(e, b"tool-name") {
                                metadata.tool_name = Some(tool_name);
                            }
                        }
                        "body" => {
                            state = ParseState::Body;
                        }
                        "trans-unit" => {
                            state = ParseState::TransUnit;
                            preserve = preserves_space(e).unwrap_or(false);
                            let id = get_attr(e, b"id").unwrap_or_default();
                            let css_style = get_attr(e, b"css-style");

                            current_tu = Some(TransUnitBuilder {
                                id,
                                css_style,
                                ..Default::default()
                            });
                        }
                        "source" | "target" if state == ParseState::TransUnit => {
                            let is_source = local_name == "source";
                            let preserve = preserves_space(e).unwrap_or(preserve);
                            let text = read_text_element(&mut reader, e, preserve, &xliff1_tag)?;
                            if let Some(ref mut tu) = current_tu {
                                if is_source {
                                    tu.source = text;
                                } else {
                                    tu.target = Some(text);
                                }
                            }
                        }
                        "note" if state == ParseState::TransUnit => {
                            state = ParseState::Note;
                            current_note = Some(NoteBuilder {
                                from: get_attr(e, b"from"),
                                ..Default::default()
                            });
                            text_buf.clear();
                        }
                        _ => {}
                    }
                }
                Ok(Event::Text(ref e)) => {
                    text_buf.push_str(&event_text(e)?);
                }
                Ok(Event::CData(ref e)) => text_buf.push_str(&String::from_utf8_lossy(e)),
                Ok(Event::End(ref e)) => {
                    let tag_name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                    let local_name = tag_name.split(':').next_back().unwrap_or(&tag_name);

                    match local_name {
                        "note" => {
                            if let Some(mut note) = current_note.take() {
                                note.text = without_indentation(&text_buf, false).to_string();
                                if let Some(ref mut tu) = current_tu {
                                    tu.notes.push(note);
                                }
                            }
                            state = ParseState::TransUnit;
                            text_buf.clear();
                        }
                        "trans-unit" => {
                            if let Some(tu) = current_tu.take() {
                                let (slide_id, item_id) = parse_slide_item_id(&tu.id);

                                let comments: Vec<Comment> = tu
                                    .notes
                                    .iter()
                                    .map(|n| Comment {
                                        text: n.text.clone(),
                                        role: map_note_role(n.from.as_deref()),
                                        priority: None,
                                        annotates: None,
                                    })
                                    .collect();

                                // For mono-lingual: use target if present, otherwise use source
                                let locale = metadata.locale.as_deref();
                                let source_locale = metadata.source_locale.as_deref();
                                let is_bilingual = locale.is_some_and(|locale| {
                                    !source_locale.is_some_and(|s| same_locale(s, locale))
                                });
                                let value = match &tu.target {
                                    Some(target) => target.clone(),
                                    // Not translated yet
                                    None if is_bilingual => InlineText::default(),
                                    None => tu.source.clone(),
                                };
                                let markup = markup_of(&tu.source, Some(&value))?;
                                let value = value.plain();
                                let value = EntryValue::Simple(value);

                                let entry_ext = if slide_id.is_some()
                                    || item_id.is_some()
                                    || tu.css_style.is_some()
                                {
                                    Some(FormatExtension::CaptivateXml(CaptivateXmlExt {
                                        slide_id,
                                        item_id,
                                        css_style: tu.css_style.clone(),
                                    }))
                                } else {
                                    None
                                };

                                let entry = I18nEntry {
                                    key: tu.id,
                                    value,
                                    markup,
                                    comments,
                                    source: Some(tu.source.plain()),
                                    format_ext: entry_ext,
                                    ..Default::default()
                                };

                                insert_unique(&mut entries, None, entry);
                            }
                            state = ParseState::Body;
                        }
                        "body" => {
                            state = ParseState::File;
                        }
                        "header" => {
                            state = ParseState::File;
                        }
                        "file" => {
                            state = ParseState::Root;
                        }
                        _ => {}
                    }
                }
                Err(e) => {
                    return Err(ParseError::Xml(format!("XML parse error: {e}")));
                }
                _ => {}
            }
            buf.clear();
        }

        // Set resource-level extension with file original
        metadata.format_ext = Some(FormatExtension::CaptivateXml(CaptivateXmlExt {
            slide_id: None,
            item_id: None,
            css_style: None,
        }));

        // Store file original in metadata properties for round-trip
        if let Some(ref orig) = file_original {
            metadata
                .properties
                .insert("original".to_string(), orig.clone());
        }

        Ok(I18nResource { metadata, entries })
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            source_string: true,
            inline_markup: true,
            comments: true,
            context: false,
            ..Default::default()
        }
    }
}

// ---------------------------------------------------------------------------
// Writer implementation
// ---------------------------------------------------------------------------

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        let mut buf = Vec::new();
        let mut writer = XmlWriter::new_with_indent(Cursor::new(&mut buf), b' ', 2);

        // XML declaration
        writer
            .write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <xliff>
        let mut xliff_start = BytesStart::new("xliff");
        xliff_start.push_attribute(("version", "1.2"));
        xliff_start.push_attribute(("xmlns", "urn:oasis:names:tc:xliff:document:1.2"));
        let keeps_tags = self.keeps_tags_of(resource.metadata.source_format);
        if keeps_tags {
            push_prefixes(&mut xliff_start, &resource.metadata);
        }
        writer
            .write_event(Event::Start(xliff_start))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <file>
        let mut file_start = BytesStart::new("file");

        // Determine original attribute
        let original = resource
            .metadata
            .properties
            .get("original")
            .cloned()
            .unwrap_or_else(|| "captivate_project".to_string());

        file_start.push_attribute(("original", original.as_str()));

        file_start.push_attribute(("source-language", source_language(resource)));
        if let Some(ref tl) = resource.metadata.locale {
            file_start.push_attribute(("target-language", tl.as_str()));
        }
        file_start.push_attribute(("datatype", "plaintext"));

        writer
            .write_event(Event::Start(file_start))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <header>
        writer
            .write_event(Event::Start(BytesStart::new("header")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <tool tool-id="captivate" tool-name="Adobe Captivate"/>
        let mut tool_elem = BytesStart::new("tool");
        tool_elem.push_attribute(("tool-id", "captivate"));
        let tool_name = resource
            .metadata
            .tool_name
            .as_deref()
            .unwrap_or("Adobe Captivate");
        tool_elem.push_attribute(("tool-name", tool_name));
        writer
            .write_event(Event::Empty(tool_elem))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // </header>
        writer
            .write_event(Event::End(BytesEnd::new("header")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <body>
        writer
            .write_event(Event::Start(BytesStart::new("body")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        let source_language = source_language(resource);
        let locale = resource.metadata.locale.as_deref();
        let is_bilingual = locale.is_some_and(|locale| !same_locale(locale, source_language));
        let has_sources = has_sources(resource);
        for (_key, entry) in &resource.entries {
            self.write_trans_unit(&mut writer, entry, keeps_tags, is_bilingual, has_sources)?;
        }

        // </body>
        writer
            .write_event(Event::End(BytesEnd::new("body")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // </file>
        writer
            .write_event(Event::End(BytesEnd::new("file")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // </xliff>
        writer
            .write_event(Event::End(BytesEnd::new("xliff")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        drop(writer);
        finish_xml(buf)
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }

    fn keeps_tags_of(&self, source: FormatId) -> bool {
        is_xliff1(source)
    }
}

impl Writer {
    fn write_trans_unit(
        &self,
        writer: &mut XmlWriter<Cursor<&mut Vec<u8>>>,
        entry: &I18nEntry,
        keeps_tags: bool,
        is_bilingual: bool,
        has_sources: bool,
    ) -> Result<(), WriteError> {
        let target = entry.value.plain_text();
        // A unit without <source> is invalid.
        let source = source_or_own(entry, &target, has_sources);
        let texts = TextPair::new(entry, source, &target, keeps_tags);

        let mut tu_start = BytesStart::new("trans-unit");
        push_text_attr(&mut tu_start, "id", &entry.key);
        if texts.needs_space_preserved() {
            tu_start.push_attribute(("xml:space", "preserve"));
        }

        // Add css-style from format extension
        if let Some(FormatExtension::CaptivateXml(ref ext)) = entry.format_ext {
            if let Some(ref css) = ext.css_style {
                tu_start.push_attribute(("css-style", css.as_str()));
            }
        }

        writer
            .write_event(Event::Start(tu_start))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        write_text_element(writer, BytesStart::new("source"), texts.source)?;

        // <target>, which a file in one language does not have
        if !texts.target.text.is_empty() && (is_bilingual || target != source) {
            write_text_element(writer, BytesStart::new("target"), texts.target)?;
        }

        // <note> elements
        for comment in &entry.comments {
            let mut note_start = BytesStart::new("note");
            if let Some(from) = role_to_from(&comment.role) {
                note_start.push_attribute(("from", from));
            }
            write_plain_element(writer, note_start, &comment.text)?;
        }

        // </trans-unit>
        writer
            .write_event(Event::End(BytesEnd::new("trans-unit")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        Ok(())
    }
}
