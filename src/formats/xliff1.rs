use super::*;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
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
    Body,
    TransUnit,
    Note,
    ContextGroup,
    Context,
    AltTrans,
}

// Accumulator for a single <trans-unit>
#[derive(Debug, Default)]
struct TransUnitBuilder {
    id: String,
    source: InlineText,
    target: Option<InlineText>,
    seg_source: Option<String>,
    target_state: Option<String>,
    target_state_qualifier: Option<String>,
    approved: Option<bool>,
    translatable: Option<bool>,
    max_width: Option<u32>,
    size_unit: Option<String>,
    restype: Option<String>,
    resname: Option<String>,
    notes: Vec<NoteBuilder>,
    contexts: Vec<ContextEntry>,
    alternatives: Vec<AltTransBuilder>,
    // Current context-group purpose
    current_context_group_purpose: Option<String>,
}

#[derive(Debug, Default)]
struct NoteBuilder {
    text: String,
    from: Option<String>,
    priority: Option<u8>,
    annotates: Option<String>,
}

#[derive(Debug, Default)]
struct AltTransBuilder {
    match_quality: Option<f32>,
    origin: Option<String>,
    source: Option<String>,
    target: Option<String>,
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
        // States that don't have a direct XLIFF 1.2 mapping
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

fn map_annotates(annotates: Option<&str>) -> Option<AnnotationTarget> {
    match annotates {
        Some("source") => Some(AnnotationTarget::Source),
        Some("target") => Some(AnnotationTarget::Target),
        Some("general") => Some(AnnotationTarget::General),
        _ => None,
    }
}

fn annotates_to_str(target: &AnnotationTarget) -> &'static str {
    match target {
        AnnotationTarget::Source => "source",
        AnnotationTarget::Target => "target",
        AnnotationTarget::General => "general",
    }
}

fn map_context_type(ct: &str) -> ContextType {
    match ct {
        "sourcefile" => ContextType::SourceFile,
        "linenumber" => ContextType::LineNumber,
        "element" => ContextType::Element,
        "x-disambiguation" => ContextType::Disambiguation,
        "x-description" => ContextType::Description,
        other => ContextType::Custom(other.to_string()),
    }
}

fn context_type_to_str(ct: &ContextType) -> String {
    match ct {
        ContextType::SourceFile => "sourcefile".to_string(),
        ContextType::LineNumber => "linenumber".to_string(),
        ContextType::Element => "element".to_string(),
        ContextType::Disambiguation => "x-disambiguation".to_string(),
        ContextType::Description => "x-description".to_string(),
        ContextType::Custom(s) => s.clone(),
    }
}

// ---------------------------------------------------------------------------
// Parser implementation
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension == ".xliff" || extension == ".xlf" {
            return Confidence::High;
        }
        if extension == ".xml" {
            if let Ok(s) = std::str::from_utf8(content) {
                if xliff_tag(s).is_some() && !captivate_xml::has_captivate_markers(s) {
                    return Confidence::Definite;
                }
            }
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        self.read(content, None)
    }

    fn parse_locale(&self, content: &[u8], locale: &str) -> Result<I18nResource, ParseError> {
        self.read(content, Some(locale))
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: false,
            arrays: false,
            comments: true,
            context: true,
            source_string: true,
            translatable_flag: true,
            translation_state: true,
            max_width: true,
            device_variants: false,
            select_gender: false,
            nested_keys: false,
            inline_markup: true,
            alternatives: true,
            source_references: false,
            custom_properties: false,
            repeated_texts: true,
            ..Default::default()
        }
    }
}

/// One `<file>` of a document
#[derive(Default)]
struct FilePart {
    source_locale: Option<String>,
    locale: Option<String>,
    datatype: Option<String>,
    original: Option<String>,
}

impl Parser {
    /// Read the files in one language: `locale`, or that of the first one.
    fn read(&self, content: &[u8], locale: Option<&str>) -> Result<I18nResource, ParseError> {
        let content = xml_lines(content);
        let mut reader = Reader::from_reader(&*content);
        reader.config_mut().expand_empty_elements = true;

        let mut metadata = ResourceMetadata {
            source_format: FormatId::Xliff1,
            ..Default::default()
        };

        let mut files: Vec<FilePart> = Vec::new();
        let mut units: Vec<(usize, I18nEntry)> = Vec::new();
        let mut state = ParseState::Root;
        let mut buf = Vec::new();
        let mut text_buf = String::new();

        let mut current_tu: Option<TransUnitBuilder> = None;
        let mut current_note: Option<NoteBuilder> = None;
        let mut current_context_type: Option<String> = None;
        // xml:space="preserve" on the file and on the current unit
        let mut file_preserves = false;
        let mut preserve = false;

        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Eof) => break,
                Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                    let tag_name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                    // Strip namespace prefix
                    let local_name = tag_name.split(':').next_back().unwrap_or(&tag_name);

                    match local_name {
                        "xliff" => keep_prefixes(e, &mut metadata),
                        "file" => {
                            state = ParseState::File;
                            keep_prefixes(e, &mut metadata);
                            files.push(FilePart {
                                source_locale: get_attr(e, b"source-language"),
                                locale: get_attr(e, b"target-language"),
                                datatype: get_attr(e, b"datatype"),
                                original: get_attr(e, b"original"),
                            });
                            file_preserves = preserves_space(e).unwrap_or(false);
                        }
                        "body" => {
                            state = ParseState::Body;
                        }
                        "trans-unit" => {
                            state = ParseState::TransUnit;
                            preserve = preserves_space(e).unwrap_or(file_preserves);
                            let id = get_attr(e, b"id").unwrap_or_default();
                            let approved = get_attr(e, b"approved").map(|v| v == "yes");
                            let translatable = get_attr(e, b"translate").map(|v| v == "yes");
                            let max_width =
                                get_attr(e, b"maxwidth").and_then(|v| v.parse::<u32>().ok());
                            let size_unit = get_attr(e, b"size-unit");
                            let restype = get_attr(e, b"restype");
                            let resname = get_attr(e, b"resname");

                            current_tu = Some(TransUnitBuilder {
                                id,
                                approved,
                                translatable,
                                max_width,
                                size_unit,
                                restype,
                                resname,
                                ..Default::default()
                            });
                        }
                        "seg-source" => {
                            let xml = reader.read_text(e.name());
                            let xml = xml.map_err(|e| ParseError::Xml(e.to_string()))?;
                            if let Some(ref mut tu) = current_tu {
                                tu.seg_source = Some(xml.into_owned());
                            }
                        }
                        "source" | "target" => {
                            let is_source = local_name == "source";
                            if let (false, ParseState::TransUnit, Some(tu)) =
                                (is_source, &state, current_tu.as_mut())
                            {
                                tu.target_state = get_attr(e, b"state");
                                tu.target_state_qualifier = get_attr(e, b"state-qualifier");
                            }
                            let text = read_text_element(&mut reader, e, preserve, &xliff1_tag)?;
                            if let Some(ref mut tu) = current_tu {
                                match (&state, tu.alternatives.last_mut()) {
                                    (ParseState::AltTrans, Some(alt)) if is_source => {
                                        alt.source = Some(text.plain());
                                    }
                                    (ParseState::AltTrans, Some(alt)) => {
                                        alt.target = Some(text.plain());
                                    }
                                    _ if is_source => tu.source = text,
                                    _ => tu.target = Some(text),
                                }
                            }
                        }
                        "note" => {
                            let prev_state = state.clone();
                            state = ParseState::Note;
                            current_note = Some(NoteBuilder {
                                from: get_attr(e, b"from"),
                                priority: get_attr(e, b"priority")
                                    .and_then(|v| v.parse::<u8>().ok()),
                                annotates: get_attr(e, b"annotates"),
                                ..Default::default()
                            });
                            text_buf.clear();
                            // We'll restore the state on End
                            let _ = prev_state;
                        }
                        "context-group" => {
                            state = ParseState::ContextGroup;
                            if let Some(ref mut tu) = current_tu {
                                tu.current_context_group_purpose = get_attr(e, b"purpose");
                            }
                        }
                        "context" => {
                            state = ParseState::Context;
                            current_context_type = get_attr(e, b"context-type");
                            text_buf.clear();
                        }
                        "alt-trans" => {
                            state = ParseState::AltTrans;
                            let match_quality =
                                get_attr(e, b"match-quality").and_then(|v| v.parse::<f32>().ok());
                            let origin = get_attr(e, b"origin");
                            if let Some(ref mut tu) = current_tu {
                                tu.alternatives.push(AltTransBuilder {
                                    match_quality,
                                    origin,
                                    ..Default::default()
                                });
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
                                if let Some(ref mut tu) = current_tu {
                                    tu.notes.push(note);
                                }
                            }
                            state = ParseState::TransUnit;
                            text_buf.clear();
                        }
                        "context" => {
                            if let Some(ref mut tu) = current_tu {
                                let ct = current_context_type.take().unwrap_or_default();
                                tu.contexts.push(ContextEntry {
                                    context_type: map_context_type(&ct),
                                    value: text_buf.clone(),
                                    purpose: tu.current_context_group_purpose.clone(),
                                });
                            }
                            state = ParseState::ContextGroup;
                            text_buf.clear();
                        }
                        "context-group" => {
                            if let Some(ref mut tu) = current_tu {
                                tu.current_context_group_purpose = None;
                            }
                            state = ParseState::TransUnit;
                        }
                        "alt-trans" => {
                            state = ParseState::TransUnit;
                        }
                        "trans-unit" => {
                            if let Some(tu) = current_tu.take() {
                                let comments: Vec<Comment> = tu
                                    .notes
                                    .iter()
                                    .map(|n| Comment {
                                        text: n.text.clone(),
                                        role: map_note_role(n.from.as_deref()),
                                        priority: n.priority,
                                        annotates: map_annotates(n.annotates.as_deref()),
                                    })
                                    .collect();

                                let alternatives: Vec<AlternativeTranslation> = tu
                                    .alternatives
                                    .iter()
                                    .map(|a| AlternativeTranslation {
                                        value: a.target.clone().unwrap_or_default(),
                                        source: a.source.clone(),
                                        match_quality: a.match_quality,
                                        origin: a.origin.clone(),
                                        alt_type: None,
                                    })
                                    .collect();

                                let target_state =
                                    tu.target_state.as_deref().and_then(map_xliff_state);

                                let markup = markup_of(&tu.source, tu.target.as_ref())?;
                                let value = tu.target.map(|target| target.plain());

                                // The name of a gettext or Qt text, see `xml_key`
                                let mut contexts = tu.contexts.iter();
                                let context = contexts
                                    .find(|c| c.context_type == ContextType::Disambiguation);
                                let name = context
                                    .map(|c| format!("{}\u{4}{}", c.value, tu.source.plain()));
                                let name = name.filter(|name| xml_key(name) == tu.id);

                                let entry = I18nEntry {
                                    key: name.unwrap_or(tu.id),
                                    value: EntryValue::Simple(value.unwrap_or_default()),
                                    markup,
                                    comments,
                                    contexts: tu.contexts,
                                    source: Some(tu.source.plain()),
                                    translatable: tu.translatable,
                                    state: target_state,
                                    state_qualifier: tu.target_state_qualifier,
                                    approved: tu.approved,
                                    max_width: tu.max_width,
                                    size_unit: tu.size_unit,
                                    alternatives,
                                    resource_type: tu.restype,
                                    resource_name: tu.resname,
                                    format_ext: tu.seg_source.map(|xml| {
                                        FormatExtension::Xliff1(Xliff1Ext {
                                            seg_source: Some(xml),
                                            ..Default::default()
                                        })
                                    }),
                                    ..Default::default()
                                };
                                units.push((files.len().saturating_sub(1), entry));
                            }
                            state = ParseState::Body;
                        }
                        "body" => {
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

        let mut locales: Vec<String> = Vec::new();
        for locale in files.iter().filter_map(|file| file.locale.as_ref()) {
            if !locales.iter().any(|l| same_locale(l, locale)) {
                locales.push(locale.clone());
            }
        }
        metadata.locale = match locale {
            Some(wanted) if locales.len() > 1 => {
                let found = locales.iter().find(|l| same_locale(l, wanted));
                Some(
                    found
                        .ok_or_else(|| missing_locale(wanted, &locales))?
                        .clone(),
                )
            }
            Some(wanted) => Some(wanted.to_string()),
            None => locales.first().cloned(),
        };
        let is_read = |locale: &String| {
            let read = metadata.locale.as_ref();
            locales.len() < 2 || read.is_some_and(|read| same_locale(read, locale))
        };
        let is_wanted = |file: &FilePart| file.locale.as_ref().is_none_or(is_read);

        let has_parts = files.iter().filter(|file| is_wanted(file)).count() > 1;
        let mut entries = IndexMap::new();
        for (file, mut entry) in units {
            let file = files.get(file);
            if file.is_none_or(is_wanted) {
                let original = file.and_then(|file| file.original.as_deref());
                entry.part = original.filter(|_| has_parts).map(str::to_string);
                insert_unique(&mut entries, original, entry);
            }
        }
        let other_locales = locales.iter().filter(|l| !is_read(l)).cloned().collect();
        let first = files.into_iter().find(is_wanted).unwrap_or_default();
        metadata.other_locales = other_locales;
        metadata.source_locale = first.source_locale;
        metadata.format_ext = Some(FormatExtension::Xliff1(Xliff1Ext {
            datatype: first.datatype,
            original: first.original,
            ..Default::default()
        }));

        Ok(I18nResource { metadata, entries })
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

        let has_sources = has_sources(resource);
        for (part, units) in document_files(resource) {
            // <file>
            let mut file_start = BytesStart::new("file");
            file_start.push_attribute(("source-language", source_language(resource)));
            if let Some(ref tl) = resource.metadata.locale {
                file_start.push_attribute(("target-language", tl.as_str()));
            }

            let datatype = match &resource.metadata.format_ext {
                Some(FormatExtension::Xliff1(ext)) => ext.datatype.as_deref(),
                _ => None,
            };
            file_start.push_attribute(("datatype", datatype.unwrap_or("plaintext")));
            let original = part.or(original_file(&resource.metadata));
            let original = original.unwrap_or("messages");
            push_text_attr(&mut file_start, "original", original);

            writer
                .write_event(Event::Start(file_start))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;

            // <body>
            writer
                .write_event(Event::Start(BytesStart::new("body")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;

            for (id, entry) in units {
                self.write_trans_unit(&mut writer, id, entry, keeps_tags, has_sources)?;
            }

            // </body>
            writer
                .write_event(Event::End(BytesEnd::new("body")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;

            // </file>
            writer
                .write_event(Event::End(BytesEnd::new("file")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
        }

        // </xliff>
        writer
            .write_event(Event::End(BytesEnd::new("xliff")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // Flush and get the bytes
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
        id: &str,
        entry: &I18nEntry,
        keeps_tags: bool,
        has_sources: bool,
    ) -> Result<(), WriteError> {
        let target_text = entry.value.plain_text();
        // A unit without <source> is invalid.
        let source = source_or_own(entry, &target_text, has_sources);
        let texts = TextPair::new(entry, source, &target_text, keeps_tags);

        let mut tu_start = BytesStart::new("trans-unit");
        push_text_attr(&mut tu_start, "id", id);

        if let Some(ref rn) = entry.resource_name {
            push_text_attr(&mut tu_start, "resname", rn);
        }
        if let Some(ref rt) = entry.resource_type {
            tu_start.push_attribute(("restype", rt.as_str()));
        }
        if let Some(mw) = entry.max_width {
            let mw_str = mw.to_string();
            tu_start.push_attribute(("maxwidth", mw_str.as_str()));
        }
        if let Some(ref su) = entry.size_unit {
            tu_start.push_attribute(("size-unit", su.as_str()));
        }
        if let Some(translatable) = entry.translatable {
            tu_start.push_attribute(("translate", if translatable { "yes" } else { "no" }));
        }
        if let Some(approved) = entry.approved {
            tu_start.push_attribute(("approved", if approved { "yes" } else { "no" }));
        }
        if texts.needs_space_preserved() {
            tu_start.push_attribute(("xml:space", "preserve"));
        }

        writer
            .write_event(Event::Start(tu_start))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <source>
        write_text_element(writer, BytesStart::new("source"), texts.source)?;
        if let (true, Some(FormatExtension::Xliff1(ext))) = (keeps_tags, &entry.format_ext) {
            if let Some(xml) = &ext.seg_source {
                write_xml_element(writer, BytesStart::new("seg-source"), xml)?;
            }
        }

        // <target>
        // Only write target if there's actual content or a state
        if !texts.target.text.is_empty() || entry.state.is_some() {
            let mut target_start = BytesStart::new("target");
            if let Some(ref state) = entry.state {
                target_start.push_attribute(("state", state_to_xliff(state)));
            }
            if let Some(ref sq) = entry.state_qualifier {
                target_start.push_attribute(("state-qualifier", sq.as_str()));
            }
            write_text_element(writer, target_start, texts.target)?;
        }

        // <note> elements
        for comment in &entry.comments {
            let mut note_start = BytesStart::new("note");
            if let Some(from) = role_to_from(&comment.role) {
                note_start.push_attribute(("from", from));
            }
            if let Some(priority) = comment.priority {
                let p_str = priority.to_string();
                note_start.push_attribute(("priority", p_str.as_str()));
            }
            if let Some(ref annotates) = comment.annotates {
                note_start.push_attribute(("annotates", annotates_to_str(annotates)));
            }
            write_plain_element(writer, note_start, &comment.text)?;
        }

        // <context-group> elements
        // Group contexts by purpose
        if !entry.contexts.is_empty() {
            // Group by purpose
            let mut groups: IndexMap<Option<String>, Vec<&ContextEntry>> = IndexMap::new();
            for ctx in &entry.contexts {
                groups.entry(ctx.purpose.clone()).or_default().push(ctx);
            }

            for (purpose, ctxs) in &groups {
                let mut cg_start = BytesStart::new("context-group");
                if let Some(ref p) = purpose {
                    cg_start.push_attribute(("purpose", p.as_str()));
                }
                writer
                    .write_event(Event::Start(cg_start))
                    .map_err(|e| WriteError::Serialization(e.to_string()))?;

                for ctx in ctxs {
                    let ct_str = context_type_to_str(&ctx.context_type);
                    let mut ctx_start = BytesStart::new("context");
                    ctx_start.push_attribute(("context-type", ct_str.as_str()));
                    writer
                        .write_event(Event::Start(ctx_start))
                        .map_err(|e| WriteError::Serialization(e.to_string()))?;
                    writer
                        .write_event(Event::Text(BytesText::new(&ctx.value)))
                        .map_err(|e| WriteError::Serialization(e.to_string()))?;
                    writer
                        .write_event(Event::End(BytesEnd::new("context")))
                        .map_err(|e| WriteError::Serialization(e.to_string()))?;
                }

                writer
                    .write_event(Event::End(BytesEnd::new("context-group")))
                    .map_err(|e| WriteError::Serialization(e.to_string()))?;
            }
        }

        // <alt-trans> elements
        for alt in &entry.alternatives {
            let mut alt_start = BytesStart::new("alt-trans");
            if let Some(mq) = alt.match_quality {
                // Write as integer if it's a whole number, else as float
                let mq_str = if mq == mq.floor() {
                    format!("{}", mq as i32)
                } else {
                    format!("{mq}")
                };
                alt_start.push_attribute(("match-quality", mq_str.as_str()));
            }
            if let Some(ref origin) = alt.origin {
                alt_start.push_attribute(("origin", origin.as_str()));
            }
            writer
                .write_event(Event::Start(alt_start))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;

            if let Some(ref source) = alt.source {
                write_plain_element(writer, BytesStart::new("source"), source)?;
            }

            write_plain_element(writer, BytesStart::new("target"), &alt.value)?;

            writer
                .write_event(Event::End(BytesEnd::new("alt-trans")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
        }

        // </trans-unit>
        writer
            .write_event(Event::End(BytesEnd::new("trans-unit")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        Ok(())
    }
}
