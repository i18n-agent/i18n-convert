use super::*;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, Event};
use quick_xml::reader::Reader;
use quick_xml::writer::Writer as XmlWriter;
use std::io::Cursor;

pub struct Parser;
pub struct Writer;

// ---------------------------------------------------------------------------
// State machine for SAX-style parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum ParseState {
    Root,
    File,
    Header,
    Body,
    TransUnit,
    Note,
}

/// Accumulator for a single `<trans-unit>`.
#[derive(Debug, Default)]
struct TransUnitBuilder {
    id: String,
    source: InlineText,
    target: Option<InlineText>,
    target_state: Option<String>,
    notes: Vec<NoteBuilder>,
}

#[derive(Debug, Default)]
struct NoteBuilder {
    text: String,
    from: Option<String>,
}

// ---------------------------------------------------------------------------
// Mapping helpers
// ---------------------------------------------------------------------------

fn map_xliff_state(state: &str) -> Option<TranslationState> {
    match state {
        "new" => Some(TranslationState::New),
        "translated" => Some(TranslationState::Translated),
        "needs-translation" => Some(TranslationState::NeedsTranslation),
        "needs-adaptation" => Some(TranslationState::NeedsAdaptation),
        "needs-l10n" => Some(TranslationState::NeedsL10n),
        "needs-review-translation" => Some(TranslationState::NeedsReview),
        "needs-review-adaptation" => Some(TranslationState::NeedsReviewAdaptation),
        "needs-review-l10n" => Some(TranslationState::NeedsReviewL10n),
        "signed-off" => Some(TranslationState::Reviewed),
        "final" => Some(TranslationState::Final),
        _ => None,
    }
}

fn state_to_xliff(state: &TranslationState) -> &'static str {
    match state {
        TranslationState::New => "new",
        TranslationState::Translated => "translated",
        TranslationState::NeedsTranslation => "needs-translation",
        TranslationState::NeedsAdaptation => "needs-adaptation",
        TranslationState::NeedsL10n => "needs-l10n",
        TranslationState::NeedsReview => "needs-review-translation",
        TranslationState::NeedsReviewAdaptation => "needs-review-adaptation",
        TranslationState::NeedsReviewL10n => "needs-review-l10n",
        TranslationState::Reviewed => "signed-off",
        TranslationState::Final => "final",
        TranslationState::Stale => "needs-review-translation",
        TranslationState::Vanished => "needs-translation",
        TranslationState::Obsolete => "needs-translation",
    }
}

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

/// Check whether the given content contains iSpring markers.
/// Looks for "ispring" (case-insensitive) in the document text.
fn content_has_ispring_markers(content: &[u8]) -> bool {
    if let Ok(s) = std::str::from_utf8(content) {
        let lower = s.to_ascii_lowercase();
        lower.contains("ispring")
    } else {
        false
    }
}

// ---------------------------------------------------------------------------
// Parser implementation
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension != ".xliff" && extension != ".xlf" {
            return Confidence::None;
        }
        if content_has_ispring_markers(content) {
            Confidence::Definite
        } else {
            Confidence::None
        }
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        let content = xml_lines(content);
        let mut reader = Reader::from_reader(&*content);
        reader.config_mut().expand_empty_elements = true;

        let mut metadata = ResourceMetadata {
            source_format: FormatId::IspringXliff,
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

        // Extension data
        let mut xliff_version: Option<String> = None;
        let mut source_language: Option<String> = None;

        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Eof) => break,
                Ok(Event::Start(ref e)) => {
                    let tag_name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                    let local_name = tag_name.split(':').next_back().unwrap_or(&tag_name);

                    match local_name {
                        "xliff" => {
                            xliff_version = get_attr(e, b"version");
                            keep_prefixes(e, &mut metadata);
                        }
                        "file" => {
                            state = ParseState::File;
                            let src_lang = get_attr(e, b"source-language");
                            metadata.source_locale = src_lang.clone();
                            source_language = src_lang;
                            metadata.locale = get_attr(e, b"target-language");
                        }
                        "header" => {
                            state = ParseState::Header;
                        }
                        "tool" => {
                            if let Some(tool_name) = get_attr(e, b"tool-name") {
                                metadata.tool_name = Some(tool_name);
                            }
                            if let Some(tool_version) = get_attr(e, b"tool-version") {
                                metadata.tool_version = Some(tool_version);
                            }
                        }
                        "body" => {
                            state = ParseState::Body;
                        }
                        "trans-unit" => {
                            state = ParseState::TransUnit;
                            preserve = preserves_space(e).unwrap_or(false);
                            let id = get_attr(e, b"id").unwrap_or_default();
                            current_tu = Some(TransUnitBuilder {
                                id,
                                ..Default::default()
                            });
                        }
                        "source" | "target" if state == ParseState::TransUnit => {
                            let is_source = local_name == "source";
                            if let (false, Some(tu)) = (is_source, current_tu.as_mut()) {
                                tu.target_state = get_attr(e, b"state");
                            }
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
                        "note" if state == ParseState::Note => {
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

                                let target_state =
                                    tu.target_state.as_deref().and_then(map_xliff_state);

                                // If target exists, use it; otherwise fall back to source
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

                                let entry = I18nEntry {
                                    key: tu.id,
                                    value,
                                    markup,
                                    comments,
                                    source: Some(tu.source.plain()),
                                    state: target_state,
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

        // Store format extension
        metadata.format_ext = Some(FormatExtension::IspringXliff(IspringXliffExt {
            xliff_version,
            source_language,
        }));

        Ok(I18nResource { metadata, entries })
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            source_string: true,
            translation_state: true,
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
        file_start.push_attribute(("original", "ispring_course"));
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

        // <tool tool-id="ispring" tool-name="iSpring Suite"/>
        let mut tool_elem = BytesStart::new("tool");
        tool_elem.push_attribute(("tool-id", "ispring"));
        tool_elem.push_attribute((
            "tool-name",
            resource
                .metadata
                .tool_name
                .as_deref()
                .unwrap_or("iSpring Suite"),
        ));
        if let Some(ref tv) = resource.metadata.tool_version {
            tool_elem.push_attribute(("tool-version", tv.as_str()));
        }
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

        let has_sources = has_sources(resource);
        for (_key, entry) in &resource.entries {
            self.write_trans_unit(&mut writer, entry, keeps_tags, has_sources)?;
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
        has_sources: bool,
    ) -> Result<(), WriteError> {
        let target_text = entry.value.plain_text();
        // A unit without <source> is invalid.
        let source = source_or_own(entry, &target_text, has_sources);
        let texts = TextPair::new(entry, source, &target_text, keeps_tags);

        let mut tu_start = BytesStart::new("trans-unit");
        push_text_attr(&mut tu_start, "id", &entry.key);
        if texts.needs_space_preserved() {
            tu_start.push_attribute(("xml:space", "preserve"));
        }
        writer
            .write_event(Event::Start(tu_start))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <source>
        write_text_element(writer, BytesStart::new("source"), texts.source)?;

        // <target>
        // Only write target if there's content or a state
        if !texts.target.text.is_empty() || entry.state.is_some() {
            let mut target_start = BytesStart::new("target");
            if let Some(ref st) = entry.state {
                target_start.push_attribute(("state", state_to_xliff(st)));
            }
            write_text_element(writer, target_start, texts.target)?;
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
