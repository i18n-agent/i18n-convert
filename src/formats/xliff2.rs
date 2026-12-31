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
    Group,
    Unit,
    Notes,
    Note,
    Segment,
}

// Accumulator for a single <unit>
#[derive(Debug, Default)]
struct UnitBuilder {
    id: String,
    translatable: Option<bool>,
    segments: Vec<Segment>,
    segment_state: Option<String>,
    notes: Vec<NoteBuilder>,
    /// The original code that inline tags stand for, by its id
    data: IndexMap<String, String>,
}

#[derive(Debug, Default)]
struct Segment {
    source: InlineText,
    target: Option<InlineText>,
    /// Only the space between two others
    is_ignorable: bool,
}

#[derive(Debug, Default)]
struct NoteBuilder {
    text: String,
    category: Option<String>,
    priority: Option<u8>,
}

// ---------------------------------------------------------------------------
// Mapping helpers
// ---------------------------------------------------------------------------

fn map_xliff2_state(state: &str) -> Option<TranslationState> {
    match state {
        "initial" => Some(TranslationState::New),
        "translated" => Some(TranslationState::Translated),
        "reviewed" => Some(TranslationState::Reviewed),
        "final" => Some(TranslationState::Final),
        "needs-review" => Some(TranslationState::NeedsReview),
        _ => None,
    }
}

/// Says "translated, but a person has to look at it" in a `subState`, because
/// XLIFF 2.0 has no state for that. The part before the colon names the tool.
const NEEDS_REVIEW: &str = "i18n-convert:needs-review";

fn state_to_xliff2(state: &TranslationState) -> &'static str {
    match state {
        TranslationState::New => "initial",
        TranslationState::Translated => "translated",
        TranslationState::Reviewed => "reviewed",
        TranslationState::Final => "final",
        TranslationState::NeedsReview => "translated",
        TranslationState::NeedsTranslation => "initial",
        TranslationState::NeedsAdaptation => "initial",
        TranslationState::NeedsL10n => "initial",
        TranslationState::NeedsReviewAdaptation => "translated",
        TranslationState::NeedsReviewL10n => "translated",
        TranslationState::Stale => "translated",
        TranslationState::Vanished => "initial",
        TranslationState::Obsolete => "initial",
    }
}

/// An id this writer made for a unit whose key cannot be one.
fn is_made_id(id: &str) -> bool {
    id.strip_prefix("key-")
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// What an inline tag reads as: the original code it stands for, or what the file
/// has to show for it.
fn read_code(e: &BytesStart, data: &IndexMap<String, String>) -> TagText {
    let code = |reference: &str, shown: &str, equivalent: &str| {
        let original = get_attr(e, reference.as_bytes()).and_then(|id| data.get(&id).cloned());
        original
            .or_else(|| get_attr(e, shown.as_bytes()))
            .or_else(|| get_attr(e, equivalent.as_bytes()))
    };
    match local_name(e).as_str() {
        // A character that XML cannot hold
        "cp" => {
            let code = get_attr(e, b"hex").and_then(|hex| u32::from_str_radix(&hex, 16).ok());
            TagText::code(code.and_then(char::from_u32).map(String::from))
        }
        "pc" => TagText::pair(
            code("dataRefStart", "dispStart", "equivStart"),
            code("dataRefEnd", "dispEnd", "equivEnd"),
        ),
        "mrk" | "sm" | "em" => TagText::content(),
        _ => TagText::code(code("dataRef", "disp", "equiv")),
    }
}

/// The source and the translation of a unit, and whether all of it is translated.
fn join_segments(
    segments: &[Segment],
) -> Result<(InlineText, Option<InlineText>, bool), ParseError> {
    let source = InlineText::join(segments.iter().map(|s| &s.source))?;
    let mut texts = segments.iter().filter(|s| !s.is_ignorable);
    if !texts.clone().any(|s| s.target.is_some()) {
        return Ok((source, None, true));
    }
    let is_finished = texts.all(|s| s.target.is_some());
    let target = segments.iter().filter_map(|segment| match &segment.target {
        None if segment.is_ignorable => Some(&segment.source),
        target => target.as_ref(),
    });
    Ok((source, Some(InlineText::join(target)?), is_finished))
}

fn map_note_role(category: Option<&str>) -> CommentRole {
    match category {
        Some("description") => CommentRole::Developer,
        Some("translator") => CommentRole::Translator,
        Some("extracted") => CommentRole::Extracted,
        _ => CommentRole::General,
    }
}

fn role_to_category(role: &CommentRole) -> Option<&'static str> {
    match role {
        CommentRole::Developer => Some("description"),
        CommentRole::Translator => Some("translator"),
        CommentRole::Extracted => Some("extracted"),
        CommentRole::General => Some("general"),
    }
}

// ---------------------------------------------------------------------------
// Parser implementation
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        let is_xliff_ext = extension == ".xliff" || extension == ".xlf";

        if let Ok(s) = std::str::from_utf8(content) {
            let is_version_2 = |tag: &str| {
                tag.contains("version=\"2.") || tag.contains("urn:oasis:names:tc:xliff:document:2.")
            };
            if xliff_tag(s).is_some_and(is_version_2) {
                return Confidence::Definite;
            }
        }

        if is_xliff_ext {
            // Could be XLIFF 1.2 or 2.0, but we can't tell without content — return Low
            // (XLIFF 1.2 parser returns High for the same extension, so it takes priority)
            return Confidence::Low;
        }

        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        let content = xml_lines(content);
        let mut reader = Reader::from_reader(&*content);
        reader.config_mut().expand_empty_elements = true;

        let mut metadata = ResourceMetadata {
            source_format: FormatId::Xliff2,
            ..Default::default()
        };

        let mut entries = IndexMap::new();
        let mut state = ParseState::Root;
        let mut state_stack: Vec<ParseState> = Vec::new();
        let mut buf = Vec::new();
        let mut text_buf = String::new();

        let mut current_unit: Option<UnitBuilder> = None;
        let mut current_note: Option<NoteBuilder> = None;

        // File-level data
        let mut file_original: Option<String> = None;
        let mut file_ids: IndexMap<String, String> = IndexMap::new();
        let mut part = String::new();
        // xml:space="preserve" on the file and on the current unit
        let mut file_preserves = false;
        let mut unit_preserves = false;

        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Eof) => break,
                Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                    let tag_name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                    let local_name = tag_name.split(':').next_back().unwrap_or(&tag_name);

                    match local_name {
                        "xliff" => {
                            keep_prefixes(e, &mut metadata);
                            metadata.source_locale = get_attr(e, b"srcLang");
                            metadata.locale = get_attr(e, b"trgLang");
                        }
                        "file" => {
                            state = ParseState::File;
                            keep_prefixes(e, &mut metadata);
                            file_original = get_attr(e, b"original");
                            let id = get_attr(e, b"id").unwrap_or_default();
                            let is_new = |part: &String| !file_ids.contains_key(part);
                            let name = file_original.clone().filter(is_new);
                            part = name.unwrap_or_else(|| id.clone());
                            file_ids.insert(part.clone(), id);
                            file_preserves = preserves_space(e).unwrap_or(false);
                        }
                        "group" => {
                            state_stack.push(state.clone());
                            state = ParseState::Group;
                            // We don't push group IDs into key prefixes since XLIFF 2.0
                            // unit IDs are already fully qualified
                        }
                        "unit" => {
                            state_stack.push(state.clone());
                            state = ParseState::Unit;
                            unit_preserves = preserves_space(e).unwrap_or(file_preserves);
                            let id = get_attr(e, b"id").unwrap_or_default();
                            let id = match get_attr(e, b"name") {
                                Some(name) if is_made_id(&id) => name,
                                _ => id,
                            };
                            current_unit = Some(UnitBuilder {
                                id,
                                translatable: get_attr(e, b"translate").map(|v| v == "yes"),
                                ..Default::default()
                            });
                        }
                        "notes" => {
                            state_stack.push(state.clone());
                            state = ParseState::Notes;
                        }
                        "note" => {
                            state_stack.push(state.clone());
                            state = ParseState::Note;
                            current_note = Some(NoteBuilder {
                                category: get_attr(e, b"category"),
                                priority: get_attr(e, b"priority")
                                    .and_then(|v| v.parse::<u8>().ok()),
                                ..Default::default()
                            });
                            text_buf.clear();
                        }
                        "data" => {
                            let id = get_attr(e, b"id").unwrap_or_default();
                            let read_tag = |tag: &BytesStart, _| read_code(tag, &IndexMap::new());
                            let data = read_text_element(&mut reader, e, true, &read_tag)?;
                            if let Some(ref mut unit) = current_unit {
                                unit.data.insert(id, data.plain());
                            }
                        }
                        "segment" | "ignorable" => {
                            state_stack.push(state.clone());
                            state = ParseState::Segment;
                            if let Some(ref mut unit) = current_unit {
                                unit.segments.push(Segment {
                                    is_ignorable: local_name == "ignorable",
                                    ..Default::default()
                                });
                                unit.segment_state = match get_attr(e, b"subState") {
                                    Some(sub) if sub == NEEDS_REVIEW => {
                                        Some("needs-review".to_string())
                                    }
                                    _ => get_attr(e, b"state").or(unit.segment_state.take()),
                                };
                            }
                        }
                        // Suggestions of translation memories have these as well.
                        "source" | "target" if state == ParseState::Segment => {
                            let preserve = preserves_space(e).unwrap_or(unit_preserves);
                            if let Some(ref mut unit) = current_unit {
                                let data = &unit.data;
                                let read_tag = |tag: &BytesStart, _| read_code(tag, data);
                                let text = read_text_element(&mut reader, e, preserve, &read_tag)?;
                                if let Some(segment) = unit.segments.last_mut() {
                                    if local_name == "source" {
                                        segment.source = text;
                                    } else {
                                        segment.target = Some(text);
                                    }
                                }
                            }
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
                                if let Some(ref mut unit) = current_unit {
                                    unit.notes.push(note);
                                }
                            }
                            text_buf.clear();
                            state = state_stack.pop().unwrap_or(ParseState::Notes);
                        }
                        "notes" => {
                            state = state_stack.pop().unwrap_or(ParseState::Unit);
                        }
                        "segment" | "ignorable" => {
                            state = state_stack.pop().unwrap_or(ParseState::Unit);
                        }
                        "unit" => {
                            if let Some(unit) = current_unit.take() {
                                let comments: Vec<Comment> = unit
                                    .notes
                                    .iter()
                                    .map(|n| Comment {
                                        text: n.text.clone(),
                                        role: map_note_role(n.category.as_deref()),
                                        priority: n.priority,
                                        annotates: None,
                                    })
                                    .collect();

                                let (source, target, is_finished) = join_segments(&unit.segments)?;
                                let state = match unit.segment_state.as_deref() {
                                    _ if !is_finished => Some(TranslationState::NeedsTranslation),
                                    state => state.and_then(map_xliff2_state),
                                };
                                let markup = markup_of(&source, target.as_ref())?;
                                let value = target.map(|target| target.plain());
                                let has_data = !unit.data.is_empty();

                                let entry = I18nEntry {
                                    key: unit.id,
                                    part: Some(part.clone()),
                                    value: EntryValue::Simple(value.unwrap_or_default()),
                                    markup,
                                    comments,
                                    source: Some(source.plain()),
                                    translatable: unit.translatable,
                                    state,
                                    format_ext: has_data.then(|| {
                                        FormatExtension::Xliff2(Xliff2Ext {
                                            original_data: unit.data,
                                            ..Default::default()
                                        })
                                    }),
                                    ..Default::default()
                                };

                                insert_unique(&mut entries, Some(&part), entry);
                            }
                            state = state_stack.pop().unwrap_or(ParseState::File);
                        }
                        "group" => {
                            state = state_stack.pop().unwrap_or(ParseState::File);
                        }
                        "file" => {
                            state = ParseState::Root;
                        }
                        "xliff" => {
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

        if file_ids.len() < 2 {
            for entry in entries.values_mut() {
                entry.part = None;
            }
            let ids = file_ids.into_values();
            file_ids = ids.map(|id| (String::new(), id)).collect();
        }

        // Set file-level extension
        metadata.format_ext = Some(FormatExtension::Xliff2(Xliff2Ext {
            can_resegment: None,
            original_data: {
                let mut m = IndexMap::new();
                if let Some(orig) = file_original {
                    m.insert("original".to_string(), orig);
                }
                m
            },
            file_ids,
        }));

        Ok(I18nResource { metadata, entries })
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: false,
            arrays: false,
            comments: true,
            context: false,
            source_string: true,
            translatable_flag: true,
            translation_state: true,
            max_width: false,
            device_variants: false,
            select_gender: false,
            nested_keys: false,
            inline_markup: true,
            alternatives: false,
            source_references: false,
            custom_properties: false,
            repeated_texts: true,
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
        xliff_start.push_attribute(("xmlns", "urn:oasis:names:tc:xliff:document:2.0"));
        xliff_start.push_attribute(("version", "2.0"));
        let keeps_tags = self.keeps_tags_of(resource.metadata.source_format);
        if keeps_tags {
            push_prefixes(&mut xliff_start, &resource.metadata);
        }
        xliff_start.push_attribute(("srcLang", source_language(resource)));
        if let Some(ref tl) = resource.metadata.locale {
            xliff_start.push_attribute(("trgLang", tl.as_str()));
        }
        writer
            .write_event(Event::Start(xliff_start))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        let has_sources = has_sources(resource);
        let no_ids = IndexMap::new();
        let ids = match &resource.metadata.format_ext {
            Some(FormatExtension::Xliff2(ext)) => &ext.file_ids,
            _ => &no_ids,
        };
        let mut number = 0;
        for (i, (part, units)) in document_files(resource).into_iter().enumerate() {
            // <file>
            let mut file_start = BytesStart::new("file");
            let id = ids
                .get(part.unwrap_or_default())
                .filter(|id| !id.is_empty());
            let id = id.map_or_else(|| format!("f{}", i + 1), String::clone);
            file_start.push_attribute(("id", id.as_str()));

            // A file without a name goes by its id.
            let original = part.or(original_file(&resource.metadata));
            if let Some(original) = original.filter(|original| *original != id) {
                push_text_attr(&mut file_start, "original", original);
            }

            writer
                .write_event(Event::Start(file_start))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;

            for (id, entry) in units {
                number += 1;
                self.write_unit(&mut writer, (number, id), entry, keeps_tags, has_sources)?;
            }

            // </file>
            writer
                .write_event(Event::End(BytesEnd::new("file")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
        }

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
        source == FormatId::Xliff2
    }
}

impl Writer {
    fn write_unit(
        &self,
        writer: &mut XmlWriter<Cursor<&mut Vec<u8>>>,
        (number, id): (usize, &str),
        entry: &I18nEntry,
        keeps_tags: bool,
        has_sources: bool,
    ) -> Result<(), WriteError> {
        let target_text = match &entry.value {
            EntryValue::Simple(s) => s.clone(),
            EntryValue::Plural(ps) => ps.other.clone(),
            EntryValue::Array(arr) => arr.join(", "),
            EntryValue::Select(ss) => ss.cases.get("other").cloned().unwrap_or_default(),
            EntryValue::MultiVariablePlural(mvp) => mvp.pattern.clone(),
        };
        // A segment without <source> is invalid.
        let source = source_or_own(entry, &target_text, has_sources);
        let no_data = IndexMap::new();
        let data = match &entry.format_ext {
            Some(FormatExtension::Xliff2(ext)) => &ext.original_data,
            _ => &no_data,
        };
        let texts = TextPair::new(entry, source, &target_text, keeps_tags);

        let mut unit_start = BytesStart::new("unit");
        // An id is a single token. Any other key goes into the name.
        let is_token = |c: char| c.is_ascii_alphanumeric() || "._-:".contains(c);
        let is_id = !id.is_empty() && id.chars().all(is_token);
        if is_id && !is_made_id(id) {
            unit_start.push_attribute(("id", id));
        } else {
            unit_start.push_attribute(("id", format!("key-{number}").as_str()));
            push_text_attr(&mut unit_start, "name", id);
        }
        if let Some(translatable) = entry.translatable {
            unit_start.push_attribute(("translate", if translatable { "yes" } else { "no" }));
        }
        if texts.needs_space_preserved() {
            unit_start.push_attribute(("xml:space", "preserve"));
        }
        writer
            .write_event(Event::Start(unit_start))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <notes> with <note> elements
        if !entry.comments.is_empty() {
            writer
                .write_event(Event::Start(BytesStart::new("notes")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;

            for comment in &entry.comments {
                let mut note_start = BytesStart::new("note");
                if let Some(category) = role_to_category(&comment.role) {
                    note_start.push_attribute(("category", category));
                }
                if let Some(priority) = comment.priority {
                    let p_str = priority.to_string();
                    note_start.push_attribute(("priority", p_str.as_str()));
                }
                write_plain_element(writer, note_start, &comment.text)?;
            }

            writer
                .write_event(Event::End(BytesEnd::new("notes")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
        }

        // The codes that the tags refer to
        if !data.is_empty() && texts.has_tags() {
            writer
                .write_event(Event::Start(BytesStart::new("originalData")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
            for (id, code) in data {
                let mut start = BytesStart::new("data");
                push_text_attr(&mut start, "id", id);
                write_plain_element(writer, start, code)?;
            }
            writer
                .write_event(Event::End(BytesEnd::new("originalData")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
        }

        // <segment>
        let mut segment_start = BytesStart::new("segment");
        if let Some(ref state) = entry.state {
            segment_start.push_attribute(("state", state_to_xliff2(state)));
            if matches!(
                state,
                TranslationState::NeedsReview
                    | TranslationState::NeedsReviewAdaptation
                    | TranslationState::NeedsReviewL10n
                    | TranslationState::Stale
            ) {
                segment_start.push_attribute(("subState", NEEDS_REVIEW));
            }
        }
        writer
            .write_event(Event::Start(segment_start))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <source>
        write_text_element(writer, BytesStart::new("source"), texts.source)?;

        // <target>
        if !texts.target.text.is_empty() {
            write_text_element(writer, BytesStart::new("target"), texts.target)?;
        }

        // </segment>
        writer
            .write_event(Event::End(BytesEnd::new("segment")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // </unit>
        writer
            .write_event(Event::End(BytesEnd::new("unit")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        Ok(())
    }
}
