use super::plural_rules::{lost_forms, NumberedForms};
use super::*;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use quick_xml::reader::Reader;
use quick_xml::writer::Writer as XmlWriter;
use std::io::Cursor;

pub struct Parser;
pub struct Writer;

/// Separator used to join context name and source text into a unique key.
/// Same as PO convention (\x04 = EOT).
const CONTEXT_SEPARATOR: &str = "\x04";

/// Where Qt Linguist keeps the plural source text of a PO entry.
const PLURAL_SOURCE: &str = "extra-po-msgid_plural";

// ---------------------------------------------------------------------------
// State machine for SAX-style parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum ParseState {
    Root,
    Ts,
    Context,
    ContextName,
    Message,
    Source,
    OldSource,
    Translation,
    NumerusForm,
    Comment,
    ExtraComment,
    TranslatorComment,
    OldComment,
    ExtraElement,
}

/// Accumulator for a single <message>
#[derive(Debug, Default)]
struct MessageBuilder {
    id: Option<String>,
    source: String,
    translation: Option<String>,
    translation_type: Option<String>,
    numerus: bool,
    numerus_forms: Vec<String>,
    /// The lengths of the text that is being read
    variants: Vec<String>,
    /// The shorter lengths of each form
    shorter: Vec<Vec<String>>,
    /// Tells messages with the same source text apart
    comment: Option<String>,
    extra_comment: Option<String>,
    translator_comment: Option<String>,
    old_source: Option<String>,
    old_comment: Option<String>,
    locations: Vec<SourceRef>,
    extra_elements: IndexMap<String, String>,
}

impl MessageBuilder {
    /// The text of a form that ends here. It can have several lengths, and the first
    /// is the longest.
    fn end_form(&mut self, text: &str) -> String {
        let mut variants = std::mem::take(&mut self.variants).into_iter();
        let longest = variants.next().unwrap_or_else(|| text.to_string());
        self.shorter.push(variants.collect());
        longest
    }
}

/// Map the Qt Linguist translation type attribute to IR TranslationState
fn map_qt_state(type_attr: Option<&str>) -> Option<TranslationState> {
    match type_attr {
        None => Some(TranslationState::Translated),
        Some("unfinished") => Some(TranslationState::NeedsReview),
        Some("obsolete") => Some(TranslationState::Obsolete),
        Some("vanished") => Some(TranslationState::Vanished),
        _ => None,
    }
}

/// Map IR TranslationState back to the Qt Linguist type attribute value
fn state_to_qt_type(state: &TranslationState) -> Option<&'static str> {
    match state {
        TranslationState::NeedsReview
        | TranslationState::New
        | TranslationState::NeedsTranslation => Some("unfinished"),
        TranslationState::Obsolete => Some("obsolete"),
        TranslationState::Vanished => Some("vanished"),
        TranslationState::Translated | TranslationState::Reviewed | TranslationState::Final => None,
        _ => Some("unfinished"),
    }
}

// ---------------------------------------------------------------------------
// Parser implementation
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension == ".ts" {
            if let Ok(s) = std::str::from_utf8(content) {
                // TypeScript can have Qt's tags in a string.
                let has_tag = |tag: &&str| s.contains(tag);
                if s.trim_start().starts_with('<')
                    && ["<!DOCTYPE TS>", "<TS version=", "<TS>"]
                        .iter()
                        .any(has_tag)
                {
                    return Confidence::Definite;
                }
            }
            // .ts extension alone is ambiguous (could be TypeScript)
            return Confidence::None;
        }
        // Check content for any extension (e.g. .xml)
        if let Ok(s) = std::str::from_utf8(content) {
            if s.contains("<!DOCTYPE TS>") || s.contains("<TS version=") {
                return Confidence::High;
            }
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        parse_qt(content, None)
    }

    /// The language decides what the numbers of the plural forms mean.
    fn parse_locale(&self, content: &[u8], locale: &str) -> Result<I18nResource, ParseError> {
        parse_qt(content, Some(locale))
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
            plain_messages: true,
            ..Default::default()
        }
    }
}

/// Read a Qt file, in `locale` if the file does not have to tell.
fn parse_qt(content: &[u8], locale: Option<&str>) -> Result<I18nResource, ParseError> {
    let content = xml_lines(content);
    let mut reader = Reader::from_reader(&*content);
    reader.config_mut().trim_text(false);
    reader.config_mut().expand_empty_elements = true;

    let mut metadata = ResourceMetadata {
        source_format: FormatId::QtLinguist,
        ..Default::default()
    };

    let mut entries = Vec::new();
    let mut state = ParseState::Root;
    let mut buf = Vec::new();
    let mut text_buf = String::new();

    let mut current_context_name = String::new();
    // The names of the plural forms, for the number of forms seen last
    let mut numbered: Option<(usize, NumberedForms)> = None;
    let mut current_message: Option<MessageBuilder> = None;
    let mut current_extra_name: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Eof) => break,
            Ok(Event::Start(ref e)) => {
                let tag_name = String::from_utf8_lossy(e.name().as_ref()).to_string();

                match tag_name.as_str() {
                    "TS" => {
                        state = ParseState::Ts;
                        metadata.locale = locale
                            .map(String::from)
                            .or_else(|| get_attr(e, b"language").filter(|l| !l.is_empty()));
                        metadata.source_locale = get_attr(e, b"sourcelanguage");
                        if let Some(ref version) = get_attr(e, b"version") {
                            metadata
                                .properties
                                .insert("ts_version".to_string(), version.clone());
                        }
                    }
                    "context" if state == ParseState::Ts => {
                        state = ParseState::Context;
                        current_context_name.clear();
                    }
                    "name" if state == ParseState::Context => {
                        state = ParseState::ContextName;
                        text_buf.clear();
                    }
                    "message" if state == ParseState::Context => {
                        state = ParseState::Message;
                        let numerus = get_attr(e, b"numerus").map(|v| v == "yes").unwrap_or(false);
                        current_message = Some(MessageBuilder {
                            id: get_attr(e, b"id"),
                            numerus,
                            ..Default::default()
                        });
                    }
                    "source" if state == ParseState::Message => {
                        state = ParseState::Source;
                        text_buf.clear();
                    }
                    "oldsource" if state == ParseState::Message => {
                        state = ParseState::OldSource;
                        text_buf.clear();
                    }
                    "translation" if state == ParseState::Message => {
                        state = ParseState::Translation;
                        if let Some(ref mut msg) = current_message {
                            msg.translation_type = get_attr(e, b"type");
                        }
                        text_buf.clear();
                    }
                    "numerusform" if state == ParseState::Translation => {
                        state = ParseState::NumerusForm;
                        text_buf.clear();
                    }
                    "lengthvariant" => text_buf.clear(),
                    // A control character, which XML cannot hold directly
                    "byte" => {
                        let value = get_attr(e, b"value").unwrap_or_default();
                        let code = match value.strip_prefix('x') {
                            Some(hex) => u32::from_str_radix(hex, 16),
                            None => value.parse(),
                        };
                        text_buf.push(code.ok().and_then(char::from_u32).ok_or_else(|| {
                            ParseError::Xml(format!("invalid <byte value=\"{value}\">"))
                        })?);
                    }
                    "comment" if state == ParseState::Message => {
                        state = ParseState::Comment;
                        text_buf.clear();
                    }
                    "extracomment" if state == ParseState::Message => {
                        state = ParseState::ExtraComment;
                        text_buf.clear();
                    }
                    "translatorcomment" if state == ParseState::Message => {
                        state = ParseState::TranslatorComment;
                        text_buf.clear();
                    }
                    "oldcomment" if state == ParseState::Message => {
                        state = ParseState::OldComment;
                        text_buf.clear();
                    }
                    "location" if state == ParseState::Message => {
                        if let Some(ref mut msg) = current_message {
                            let file = get_attr(e, b"filename").unwrap_or_default();
                            let line = get_attr(e, b"line").and_then(|v| v.parse::<u32>().ok());
                            msg.locations.push(SourceRef { file, line });
                        }
                    }
                    other if state == ParseState::Message && other.starts_with("extra-") => {
                        state = ParseState::ExtraElement;
                        current_extra_name = Some(other.to_string());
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

                match tag_name.as_str() {
                    "name" if state == ParseState::ContextName => {
                        current_context_name = text_buf.trim().to_string();
                        text_buf.clear();
                        state = ParseState::Context;
                    }
                    "source" if state == ParseState::Source => {
                        if let Some(ref mut msg) = current_message {
                            msg.source = text_buf.clone();
                        }
                        text_buf.clear();
                        state = ParseState::Message;
                    }
                    "oldsource" if state == ParseState::OldSource => {
                        if let Some(ref mut msg) = current_message {
                            msg.old_source = Some(text_buf.clone());
                        }
                        text_buf.clear();
                        state = ParseState::Message;
                    }
                    "lengthvariant" => {
                        if let Some(ref mut msg) = current_message {
                            msg.variants.push(std::mem::take(&mut text_buf));
                        }
                    }
                    "numerusform" if state == ParseState::NumerusForm => {
                        if let Some(ref mut msg) = current_message {
                            let text = msg.end_form(&text_buf);
                            msg.numerus_forms.push(text);
                        }
                        text_buf.clear();
                        state = ParseState::Translation;
                    }
                    "translation" if state == ParseState::Translation => {
                        if let Some(ref mut msg) = current_message {
                            // If not numerus (no numerusform children), use text_buf
                            if !msg.numerus {
                                msg.translation = Some(msg.end_form(&text_buf));
                            }
                        }
                        text_buf.clear();
                        state = ParseState::Message;
                    }
                    "comment" if state == ParseState::Comment => {
                        if let Some(ref mut msg) = current_message {
                            msg.comment = Some(text_buf.trim().to_string());
                        }
                        text_buf.clear();
                        state = ParseState::Message;
                    }
                    "extracomment" if state == ParseState::ExtraComment => {
                        if let Some(ref mut msg) = current_message {
                            msg.extra_comment = Some(text_buf.trim().to_string());
                        }
                        text_buf.clear();
                        state = ParseState::Message;
                    }
                    "translatorcomment" if state == ParseState::TranslatorComment => {
                        if let Some(ref mut msg) = current_message {
                            msg.translator_comment = Some(text_buf.trim().to_string());
                        }
                        text_buf.clear();
                        state = ParseState::Message;
                    }
                    "oldcomment" if state == ParseState::OldComment => {
                        if let Some(ref mut msg) = current_message {
                            msg.old_comment = Some(text_buf.trim().to_string());
                        }
                        text_buf.clear();
                        state = ParseState::Message;
                    }
                    other
                        if state == ParseState::ExtraElement
                            && current_extra_name.as_deref() == Some(other) =>
                    {
                        if let Some(ref mut msg) = current_message {
                            if let Some(ref extra_name) = current_extra_name {
                                msg.extra_elements
                                    .insert(extra_name.clone(), text_buf.trim().to_string());
                            }
                        }
                        current_extra_name = None;
                        text_buf.clear();
                        state = ParseState::Message;
                    }
                    "message" if state == ParseState::Message => {
                        if let Some(msg) = current_message.take() {
                            // Build the key: context + separator + source
                            let key = if let Some(id) = &msg.id {
                                id.clone()
                            } else if current_context_name.is_empty() {
                                msg.source.clone()
                            } else {
                                format!(
                                    "{}{}{}",
                                    current_context_name, CONTEXT_SEPARATOR, msg.source
                                )
                            };

                            // Determine translation state
                            let is_obsolete = matches!(
                                msg.translation_type.as_deref(),
                                Some("obsolete") | Some("vanished")
                            );
                            let ir_state = map_qt_state(msg.translation_type.as_deref());

                            // Build value
                            let value = if msg.numerus && !msg.numerus_forms.is_empty() {
                                let count = msg.numerus_forms.len();
                                if numbered.as_ref().is_none_or(|(n, _)| *n != count) {
                                    let locale = metadata.locale.as_deref();
                                    let forms = NumberedForms::read_qt(locale, count);
                                    numbered = forms.map(|forms| (count, forms));
                                }
                                let (_, forms) = numbered.as_ref().ok_or_else(|| {
                                    ParseError::InvalidFormat(format!(
                                        "no language has {count} plural forms"
                                    ))
                                })?;
                                EntryValue::Plural(forms.read(&msg.numerus_forms))
                            } else {
                                EntryValue::Simple(msg.translation.clone().unwrap_or_default())
                            };

                            // Build comments
                            let comments = [
                                (&msg.comment, CommentRole::Developer),
                                (&msg.extra_comment, CommentRole::Extracted),
                                (&msg.translator_comment, CommentRole::Translator),
                            ];
                            let comments = comments.into_iter().filter_map(|(text, role)| {
                                Some(Comment {
                                    text: text.clone().filter(|text| !text.is_empty())?,
                                    role,
                                    priority: None,
                                    annotates: None,
                                })
                            });
                            let comments = comments.collect();

                            // Build contexts
                            let mut contexts = Vec::new();
                            if !current_context_name.is_empty() {
                                contexts.push(ContextEntry {
                                    value: current_context_name.clone(),
                                    context_type: ContextType::Disambiguation,
                                    purpose: None,
                                });
                            }
                            let comment = msg.comment.filter(|comment| !comment.is_empty());
                            contexts.extend(comment.map(|value| ContextEntry {
                                value,
                                context_type: ContextType::Description,
                                purpose: None,
                            }));

                            let mut properties = IndexMap::new();
                            if let Some(plural) = msg.extra_elements.get(PLURAL_SOURCE) {
                                properties.insert("msgid_plural".to_string(), plural.clone());
                            }

                            // Build format extension
                            let format_ext = {
                                let ext = QtLinguistExt {
                                    numerus: if msg.numerus { Some(true) } else { None },
                                    extra_elements: msg.extra_elements,
                                    id: msg.id,
                                    length_variants: match msg.shorter.iter().all(Vec::is_empty) {
                                        true => Vec::new(),
                                        false => msg.shorter,
                                    },
                                };
                                Some(ext).filter(|ext| *ext != QtLinguistExt::default())
                            };
                            let format_ext = format_ext.map(FormatExtension::QtLinguist);

                            entries.push(I18nEntry {
                                key,
                                properties,
                                value,
                                comments,
                                contexts,
                                source: Some(msg.source),
                                previous_source: msg.old_source,
                                previous_comment: msg.old_comment,
                                state: ir_state,
                                obsolete: is_obsolete,
                                source_references: msg.locations,
                                format_ext,
                                ..Default::default()
                            });
                        }
                        state = ParseState::Context;
                    }
                    "context" if state == ParseState::Context => {
                        state = ParseState::Ts;
                    }
                    "TS" => {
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

    Ok(I18nResource {
        metadata,
        entries: by_name(entries),
    })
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
            .write_event(Event::Decl(BytesDecl::new("1.0", Some("utf-8"), None)))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <TS>
        let mut ts_start = BytesStart::new("TS");

        // Version from properties
        let version = resource
            .metadata
            .properties
            .get("ts_version")
            .cloned()
            .unwrap_or_else(|| "2.1".to_string());
        ts_start.push_attribute(("version", version.as_str()));

        if let Some(ref lang) = resource.metadata.locale {
            ts_start.push_attribute(("language", lang.as_str()));
        }
        if let Some(ref src_lang) = resource.metadata.source_locale {
            ts_start.push_attribute(("sourcelanguage", src_lang.as_str()));
        }

        writer
            .write_event(Event::Start(ts_start))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // Group entries by context name
        let mut context_groups: IndexMap<String, Vec<&I18nEntry>> = IndexMap::new();
        for (_key, entry) in &resource.entries {
            let context_name = entry
                .contexts
                .iter()
                .find(|c| c.context_type == ContextType::Disambiguation)
                .map(|c| c.value.clone())
                .unwrap_or_default();
            context_groups.entry(context_name).or_default().push(entry);
        }

        let forms = NumberedForms::qt(resource.metadata.locale.as_deref());

        // Write each context group
        for (context_name, messages) in &context_groups {
            writer
                .write_event(Event::Start(BytesStart::new("context")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;

            // <name>
            writer
                .write_event(Event::Start(BytesStart::new("name")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
            writer
                .write_event(Event::Text(BytesText::new(context_name)))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
            writer
                .write_event(Event::End(BytesEnd::new("name")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;

            let is_qt = resource.metadata.source_format == FormatId::QtLinguist;
            for entry in messages {
                self.write_message(&mut writer, entry, &forms, is_qt)?;
            }

            writer
                .write_event(Event::End(BytesEnd::new("context")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
        }

        // </TS>
        writer
            .write_event(Event::End(BytesEnd::new("TS")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        drop(writer);

        // Insert <!DOCTYPE TS> after the XML declaration.
        // Find the end of the XML declaration (?>), then insert the DOCTYPE line.
        let xml_str =
            String::from_utf8(buf).map_err(|e| WriteError::Serialization(e.to_string()))?;
        let result = if let Some(pos) = xml_str.find("?>") {
            let insert_pos = pos + 2;
            let mut output = String::with_capacity(xml_str.len() + 16);
            output.push_str(&xml_str[..insert_pos]);
            output.push_str("\n<!DOCTYPE TS>");
            output.push_str(&xml_str[insert_pos..]);
            output.into_bytes()
        } else {
            // No XML declaration found, prepend DOCTYPE
            let mut output = b"<!DOCTYPE TS>\n".to_vec();
            output.extend_from_slice(xml_str.as_bytes());
            output
        };

        finish_xml(result)
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }

    fn keeps_data_of(&self, source: FormatId) -> bool {
        // Qt numbers its plural forms as well.
        source == FormatId::QtLinguist
    }

    fn content_warnings(&self, resource: &I18nResource) -> Vec<DataLossWarning> {
        let forms = NumberedForms::qt(resource.metadata.locale.as_deref());
        lost_forms(resource, &forms, "Qt")
    }
}

/// Write an element with a text. Qt has `<byte>` for the control characters that
/// XML does not allow.
fn write_text(
    writer: &mut XmlWriter<Cursor<&mut Vec<u8>>>,
    start: BytesStart,
    text: &str,
) -> Result<(), WriteError> {
    let end = start.to_end().into_owned();
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match u8::try_from(c) {
            Ok(byte) if is_xml_forbidden(byte) => {
                escaped.push_str(&format!("<byte value=\"x{byte:x}\"/>"));
            }
            _ => escaped.push_str(&quick_xml::escape::escape(
                c.encode_utf8(&mut [0; 4]) as &str
            )),
        }
    }
    for event in [
        Event::Start(start),
        Event::Text(BytesText::from_escaped(escaped)),
        Event::End(end),
    ] {
        writer
            .write_event(event)
            .map_err(|e| WriteError::Serialization(e.to_string()))?;
    }
    Ok(())
}

/// Write a text, with its shorter variants if it has any.
fn write_form(
    writer: &mut XmlWriter<Cursor<&mut Vec<u8>>>,
    mut start: BytesStart,
    text: &str,
    shorter: &[String],
) -> Result<(), WriteError> {
    if shorter.is_empty() {
        return write_text(writer, start, text);
    }
    start.push_attribute(("variants", "yes"));
    let end = start.to_end().into_owned();
    writer
        .write_event(Event::Start(start))
        .map_err(|e| WriteError::Serialization(e.to_string()))?;
    for text in std::iter::once(text).chain(shorter.iter().map(String::as_str)) {
        write_text(writer, BytesStart::new("lengthvariant"), text)?;
    }
    writer
        .write_event(Event::End(end))
        .map_err(|e| WriteError::Serialization(e.to_string()))
}

impl Writer {
    fn write_message(
        &self,
        writer: &mut XmlWriter<Cursor<&mut Vec<u8>>>,
        entry: &I18nEntry,
        forms: &NumberedForms,
        is_qt: bool,
    ) -> Result<(), WriteError> {
        let ext = match &entry.format_ext {
            Some(FormatExtension::QtLinguist(ext)) => Some(ext),
            _ => None,
        };
        // Determine if this is a numerus message
        let is_numerus = matches!(&entry.value, EntryValue::Plural(_))
            || ext.and_then(|ext| ext.numerus).unwrap_or(false);

        let mut msg_start = BytesStart::new("message");
        // Apps with texts by id find them this way. The other ones have the
        // context and source text as the key.
        let context = |kind: ContextType| {
            let mut contexts = entry.contexts.iter();
            let context = contexts.find(|c| c.context_type == kind);
            context.map_or("", |c| c.value.as_str())
        };
        let comment = context(ContextType::Description);
        let default_key = match (context(ContextType::Disambiguation), &entry.source) {
            (_, None) => entry.key.clone(),
            ("", Some(source)) => source.clone(),
            (context, Some(source)) => format!("{context}{CONTEXT_SEPARATOR}{source}"),
        };
        let rest = entry.key.strip_prefix(&default_key);
        let is_default = rest.is_some_and(|rest| {
            rest.is_empty() || rest.strip_prefix(CONTEXT_SEPARATOR) == Some(comment)
        });
        let id = match is_qt {
            true => ext.and_then(|ext| ext.id.as_ref()),
            false => (!is_default && !entry.obsolete).then_some(&entry.key),
        };
        if let Some(id) = id {
            push_text_attr(&mut msg_start, "id", id);
        }
        if is_numerus {
            msg_start.push_attribute(("numerus", "yes"));
        }
        writer
            .write_event(Event::Start(msg_start))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <location> elements
        for src_ref in &entry.source_references {
            let mut loc = BytesStart::new("location");
            loc.push_attribute(("filename", src_ref.file.as_str()));
            if let Some(line) = src_ref.line {
                let line_str = line.to_string();
                loc.push_attribute(("line", line_str.as_str()));
            }
            writer
                .write_event(Event::Empty(loc))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
        }

        // <source> is how Qt finds a message. Files without source texts have
        // only the key for that.
        let source = entry.source.as_ref().unwrap_or(&entry.key);
        write_text(writer, BytesStart::new("source"), &xml_key(source))?;

        // <oldsource>
        if let Some(ref old_source) = entry.previous_source {
            writer
                .write_event(Event::Start(BytesStart::new("oldsource")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
            writer
                .write_event(Event::Text(BytesText::new(old_source)))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
            writer
                .write_event(Event::End(BytesEnd::new("oldsource")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
        }

        // <translation>
        {
            let mut trans_start = BytesStart::new("translation");
            if let Some(ref state) = entry.state {
                if let Some(type_str) = state_to_qt_type(state) {
                    trans_start.push_attribute(("type", type_str));
                }
            }

            let shorter = |form: usize| {
                let shorter = ext.and_then(|ext| ext.length_variants.get(form));
                shorter.map_or(&[][..], Vec::as_slice)
            };
            match &entry.value {
                EntryValue::Plural(plural_set) => {
                    writer
                        .write_event(Event::Start(trans_start))
                        .map_err(|e| WriteError::Serialization(e.to_string()))?;

                    for (i, form) in forms.write(plural_set).into_iter().enumerate() {
                        write_form(writer, BytesStart::new("numerusform"), form, shorter(i))?;
                    }

                    writer
                        .write_event(Event::End(BytesEnd::new("translation")))
                        .map_err(|e| WriteError::Serialization(e.to_string()))?;
                }
                value => write_form(writer, trans_start, &value.plain_text(), shorter(0))?,
            }
        }

        // Qt has one comment of the developer and one of the translator. The one
        // that is a part of the name of a message comes from `tr("Open", "verb")`.
        if !comment.is_empty() {
            write_text(writer, BytesStart::new("comment"), comment)?;
        }
        let is_translator = |c: &&Comment| c.role == CommentRole::Translator;
        let comments = entry.comments.iter().filter(|c| c.text != comment);
        let (translator, developer): (Vec<_>, Vec<_>) = comments.partition(is_translator);
        for (name, comments) in [
            ("extracomment", developer),
            ("translatorcomment", translator),
        ] {
            let texts: Vec<&str> = comments.iter().map(|c| c.text.as_str()).collect();
            let text = texts.join("\n");
            if !text.is_empty() {
                write_text(writer, BytesStart::new(name), &text)?;
            }
        }

        // <oldcomment>
        if let Some(ref old_comment) = entry.previous_comment {
            writer
                .write_event(Event::Start(BytesStart::new("oldcomment")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
            writer
                .write_event(Event::Text(BytesText::new(old_comment)))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
            writer
                .write_event(Event::End(BytesEnd::new("oldcomment")))
                .map_err(|e| WriteError::Serialization(e.to_string()))?;
        }

        // The plural source text of a PO entry, under the name Qt Linguist uses
        if let Some(plural) = entry.properties.get("msgid_plural") {
            let start = BytesStart::new(PLURAL_SOURCE);
            write_text(writer, start, plural)?;
        }

        // <extra-*> elements
        if let Some(FormatExtension::QtLinguist(ref ext)) = entry.format_ext {
            let extra = ext.extra_elements.iter();
            for (name, value) in extra.filter(|(name, _)| *name != PLURAL_SOURCE) {
                writer
                    .write_event(Event::Start(BytesStart::new(name.as_str())))
                    .map_err(|e| WriteError::Serialization(e.to_string()))?;
                writer
                    .write_event(Event::Text(BytesText::new(value)))
                    .map_err(|e| WriteError::Serialization(e.to_string()))?;
                writer
                    .write_event(Event::End(BytesEnd::new(name.as_str())))
                    .map_err(|e| WriteError::Serialization(e.to_string()))?;
            }
        }

        // </message>
        writer
            .write_event(Event::End(BytesEnd::new("message")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        Ok(())
    }
}
