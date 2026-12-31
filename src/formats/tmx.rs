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
    Header,
    Body,
    Tu,
    Tuv,
    Note,
    Prop,
}

// Accumulator for a single <tu>
#[derive(Debug, Default)]
struct TuBuilder {
    tuid: String,
    notes: Vec<String>,
    properties: IndexMap<String, String>,
    variants: Vec<TuvData>,
    change_date: Option<String>,
    change_id: Option<String>,
    // Current property type being parsed
    current_prop_type: Option<String>,
}

#[derive(Debug, Default)]
struct TuvData {
    lang: String,
    text: InlineText,
}

/// The inline tags of TMX hold the original code, which is their text. One
/// without content does not tell.
fn read_code(e: &BytesStart, is_empty: bool) -> TagText {
    match local_name(e).as_str() {
        "hi" | "sub" => TagText::content(),
        _ if is_empty => TagText::code(None),
        _ => TagText::content(),
    }
}

// Helper to get xml:lang attribute (may appear as "xml:lang" or just "lang")
fn get_lang_attr(e: &BytesStart) -> Option<String> {
    e.attributes()
        .filter_map(|a| a.ok())
        .find(|a| {
            let key = a.key.as_ref();
            key == b"xml:lang" || key == b"lang"
        })
        .and_then(|a| String::from_utf8(a.value.to_vec()).ok())
}

// ---------------------------------------------------------------------------
// Parser implementation
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension == ".tmx" {
            return Confidence::Definite;
        }
        if let Ok(s) = std::str::from_utf8(content) {
            if s.contains("<tmx") {
                return Confidence::High;
            }
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        parse_tmx(content, None)
    }

    fn parse_locale(&self, content: &[u8], locale: &str) -> Result<I18nResource, ParseError> {
        parse_tmx(content, Some(locale))
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: false,
            arrays: false,
            comments: true,
            context: false,
            source_string: true,
            translatable_flag: false,
            translation_state: false,
            max_width: false,
            device_variants: false,
            select_gender: false,
            nested_keys: false,
            inline_markup: false,
            alternatives: false,
            source_references: false,
            custom_properties: true,
            ..Default::default()
        }
    }
}

/// The language that the units have for the one in the header. That can be "en"
/// where they say "en-US", or "*all*" where each language can be the source.
fn source_in(units: &[TuBuilder], srclang: &str) -> String {
    let languages = || {
        let variants = units.iter().flat_map(|unit| &unit.variants);
        variants.map(|variant| variant.lang.as_str())
    };
    let found = languages()
        .find(|l| same_locale(l, srclang))
        .or_else(|| languages().find(|l| same_language(l, srclang) || srclang == "*all*"));
    found.unwrap_or(srclang).to_string()
}

/// Whether two codes are for one language, perhaps in different regions
fn same_language(a: &str, b: &str) -> bool {
    let language = |code: &str| code.split(['-', '_']).next().map(str::to_lowercase);
    language(a) == language(b)
}

/// The languages that the units are translated into. Another region of the source
/// language is one of them if a unit has a text for both.
fn target_languages(units: &[TuBuilder], source_lang: &str) -> Vec<String> {
    let is_source = |variant: &TuvData| same_locale(&variant.lang, source_lang);
    let mut targets: Vec<String> = Vec::new();
    for unit in units {
        let has_source = unit.variants.iter().any(is_source);
        for variant in unit.variants.iter().filter(|variant| !is_source(variant)) {
            let is_target = has_source || !same_language(&variant.lang, source_lang);
            if is_target && !targets.iter().any(|l| same_locale(l, &variant.lang)) {
                targets.push(variant.lang.clone());
            }
        }
    }
    targets
}

/// Read the source language and one other: `locale`, or the first one found.
fn parse_tmx(content: &[u8], locale: Option<&str>) -> Result<I18nResource, ParseError> {
    let content = xml_lines(content);
    let mut reader = Reader::from_reader(&*content);
    reader.config_mut().expand_empty_elements = true;

    let mut metadata = ResourceMetadata {
        source_format: FormatId::Tmx,
        ..Default::default()
    };

    let mut state = ParseState::Root;
    let mut buf = Vec::new();
    let mut text_buf = String::new();

    let mut units: Vec<TuBuilder> = Vec::new();
    let mut current_tu: Option<TuBuilder> = None;
    let mut current_tuv_lang: Option<String> = None;

    // Header-level data
    let mut seg_type: Option<String> = None;
    let mut o_tmf: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Eof) => break,
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                let tag_name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let local_name = tag_name.split(':').next_back().unwrap_or(&tag_name);

                match local_name {
                    "tmx" => {
                        // Root element
                    }
                    "header" => {
                        state = ParseState::Header;
                        metadata.source_locale = get_attr(e, b"srclang");
                        metadata.tool_name = get_attr(e, b"creationtool");
                        metadata.tool_version = get_attr(e, b"creationtoolversion");
                        seg_type = get_attr(e, b"segtype");
                        o_tmf = get_attr(e, b"o-tmf");

                        if let Some(ref admin_lang) = get_attr(e, b"adminlang") {
                            metadata
                                .headers
                                .insert("adminlang".to_string(), admin_lang.clone());
                        }
                        if let Some(ref datatype) = get_attr(e, b"datatype") {
                            metadata
                                .headers
                                .insert("datatype".to_string(), datatype.clone());
                        }
                    }
                    "body" => {
                        state = ParseState::Body;
                    }
                    "tu" => {
                        state = ParseState::Tu;
                        let tuid = get_attr(e, b"tuid").unwrap_or_default();
                        let change_date = get_attr(e, b"changedate");
                        let change_id = get_attr(e, b"changeid");
                        current_tu = Some(TuBuilder {
                            tuid,
                            change_date,
                            change_id,
                            ..Default::default()
                        });
                    }
                    "tuv" => {
                        state = ParseState::Tuv;
                        current_tuv_lang = get_lang_attr(e);
                    }
                    "seg" => {
                        let text = read_text_element(&mut reader, e, true, &read_code)?;
                        if let (Some(tu), Some(lang)) = (&mut current_tu, &current_tuv_lang) {
                            tu.variants.push(TuvData {
                                lang: lang.clone(),
                                text,
                            });
                        }
                    }
                    "note" if state == ParseState::Tu => {
                        state = ParseState::Note;
                        text_buf.clear();
                    }
                    "prop" if state == ParseState::Tu => {
                        state = ParseState::Prop;
                        if let Some(ref mut tu) = current_tu {
                            tu.current_prop_type = get_attr(e, b"type");
                        }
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
                    "tuv" => {
                        current_tuv_lang = None;
                        state = ParseState::Tu;
                    }
                    "note" if matches!(state, ParseState::Note) => {
                        if let Some(ref mut tu) = current_tu {
                            tu.notes.push(text_buf.clone());
                        }
                        text_buf.clear();
                        state = ParseState::Tu;
                    }
                    "prop" if matches!(state, ParseState::Prop) => {
                        if let Some(ref mut tu) = current_tu {
                            if let Some(prop_type) = tu.current_prop_type.take() {
                                tu.properties.insert(prop_type, text_buf.clone());
                            }
                        }
                        text_buf.clear();
                        state = ParseState::Tu;
                    }
                    "tu" => {
                        units.extend(current_tu.take());
                        state = ParseState::Body;
                    }
                    "body" => {
                        state = ParseState::Root;
                    }
                    "header" => {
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

    let source_lang = source_in(&units, metadata.source_locale.as_deref().unwrap_or("en"));
    metadata.source_locale = metadata.source_locale.map(|_| source_lang.clone());
    let mut locales = target_languages(&units, &source_lang);
    // A unit can have the source text with its region where others have none.
    let is_source = {
        let locales = locales.clone();
        let source_lang = source_lang.clone();
        move |lang: &str| {
            let is_target = locales.iter().any(|l| same_locale(l, lang));
            same_locale(lang, &source_lang) || same_language(lang, &source_lang) && !is_target
        }
    };
    // One language for the whole file. A unit without it is untranslated.
    let target = match locale {
        Some(wanted) if is_source(wanted) => None,
        Some(wanted) => match locales.iter().find(|l| same_locale(l, wanted)) {
            Some(found) => Some(found.clone()),
            None => {
                locales.insert(0, source_lang);
                return Err(missing_locale(wanted, &locales));
            }
        },
        None => locales.first().cloned(),
    };
    metadata.other_locales = locales
        .into_iter()
        .filter(|l| Some(l) != target.as_ref())
        .collect();
    metadata.locale = Some(
        target
            .clone()
            .or(locale.map(str::to_string))
            .unwrap_or_else(|| {
                let mut variants = units.iter().flat_map(|tu| &tu.variants);
                let first = variants.next().map(|v| v.lang.clone());
                first.unwrap_or_else(|| source_lang.clone())
            }),
    );

    let mut entries = IndexMap::new();
    for tu in units {
        let text_in = |lang: &str| {
            tu.variants
                .iter()
                .find(|v| same_locale(&v.lang, lang))
                .map(|v| &v.text)
        };
        let of_region = || tu.variants.iter().find(|v| is_source(&v.lang));
        let source = text_in(&source_lang).or_else(|| of_region().map(|v| &v.text));
        let text = match &target {
            Some(target) => text_in(target),
            // Only the source language: its texts are the texts.
            None => source,
        };
        let no_source = InlineText::default();
        let markup = markup_of(source.unwrap_or(&no_source), text)?;
        let text = text.map(InlineText::plain);
        let source = source.map(InlineText::plain);

        let mut properties = tu.properties;
        properties.extend(tu.change_date.map(|v| ("changedate".to_string(), v)));
        properties.extend(tu.change_id.map(|v| ("changeid".to_string(), v)));

        let key = if !tu.tuid.is_empty() {
            tu.tuid
        } else {
            source
                .clone()
                .unwrap_or_else(|| format!("entry_{}", entries.len()))
        };
        let entry = I18nEntry {
            key,
            value: EntryValue::Simple(text.unwrap_or_default()),
            markup,
            comments: tu
                .notes
                .into_iter()
                .map(|text| Comment {
                    text,
                    role: CommentRole::General,
                    priority: None,
                    annotates: None,
                })
                .collect(),
            source,
            properties,
            ..Default::default()
        };
        insert_unique(&mut entries, None, entry);
    }

    // Set format extension
    metadata.format_ext = Some(FormatExtension::Tmx(TmxExt { seg_type, o_tmf }));

    Ok(I18nResource { metadata, entries })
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

        // <tmx>
        let mut tmx_start = BytesStart::new("tmx");
        tmx_start.push_attribute(("version", "1.4"));
        writer
            .write_event(Event::Start(tmx_start))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <header>
        let mut header = BytesStart::new("header");

        let tool_name = resource
            .metadata
            .tool_name
            .as_deref()
            .unwrap_or("i18n-convert");
        let tool_version = resource.metadata.tool_version.as_deref().unwrap_or("0.1.0");
        header.push_attribute(("creationtool", tool_name));
        header.push_attribute(("creationtoolversion", tool_version));

        let (seg_type, o_tmf) = match &resource.metadata.format_ext {
            Some(FormatExtension::Tmx(ext)) => (ext.seg_type.as_deref(), ext.o_tmf.as_deref()),
            _ => (None, None),
        };

        header.push_attribute(("segtype", seg_type.unwrap_or("sentence")));
        header.push_attribute(("o-tmf", o_tmf.unwrap_or("undefined")));

        let admin_lang = resource
            .metadata
            .headers
            .get("adminlang")
            .map(|s| s.as_str())
            .unwrap_or("en");
        header.push_attribute(("adminlang", admin_lang));

        let src_lang = source_language(resource);
        header.push_attribute(("srclang", src_lang));

        let datatype = resource
            .metadata
            .headers
            .get("datatype")
            .map(|s| s.as_str())
            .unwrap_or("plaintext");
        header.push_attribute(("datatype", datatype));

        // Write as empty element
        writer
            .write_event(Event::Empty(header))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <body>
        writer
            .write_event(Event::Start(BytesStart::new("body")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        let trg_lang = translation_language(resource)?;
        let keeps_tags = self.keeps_tags_of(resource.metadata.source_format);
        for (_key, entry) in &resource.entries {
            self.write_tu(&mut writer, entry, src_lang, trg_lang, keeps_tags)?;
        }

        // </body>
        writer
            .write_event(Event::End(BytesEnd::new("body")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // </tmx>
        writer
            .write_event(Event::End(BytesEnd::new("tmx")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        drop(writer);
        finish_xml(buf)
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }

    fn keeps_tags_of(&self, source: FormatId) -> bool {
        source == FormatId::Tmx
    }
}

impl Writer {
    fn write_tu(
        &self,
        writer: &mut XmlWriter<Cursor<&mut Vec<u8>>>,
        entry: &I18nEntry,
        src_lang: &str,
        trg_lang: &str,
        keeps_tags: bool,
    ) -> Result<(), WriteError> {
        let mut tu_start = BytesStart::new("tu");
        push_text_attr(&mut tu_start, "tuid", &entry.key);

        // Write changedate and changeid from properties
        if let Some(cd) = entry.properties.get("changedate") {
            tu_start.push_attribute(("changedate", cd.as_str()));
        }
        if let Some(ci) = entry.properties.get("changeid") {
            tu_start.push_attribute(("changeid", ci.as_str()));
        }

        writer
            .write_event(Event::Start(tu_start))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        // <note> elements
        for comment in &entry.comments {
            write_plain_element(writer, BytesStart::new("note"), &comment.text)?;
        }

        // <prop> elements (excluding changedate/changeid which are on <tu>)
        for (prop_type, prop_value) in &entry.properties {
            if prop_type == "changedate" || prop_type == "changeid" {
                continue;
            }
            let mut prop_start = BytesStart::new("prop");
            push_text_attr(&mut prop_start, "type", prop_type);
            write_plain_element(writer, prop_start, prop_value)?;
        }

        let target_text = match &entry.value {
            EntryValue::Simple(s) => s.clone(),
            EntryValue::Plural(ps) => ps.other.clone(),
            EntryValue::Array(arr) => arr.join(", "),
            EntryValue::Select(ss) => ss.cases.get("other").cloned().unwrap_or_default(),
            EntryValue::MultiVariablePlural(mvp) => mvp.pattern.clone(),
        };
        let source = entry.source.as_deref().unwrap_or_default();
        let texts = TextPair::new(entry, source, &target_text, keeps_tags);

        // Source <tuv>, unless the file only has the one language
        if entry.source.is_some() && !same_locale(src_lang, trg_lang) {
            self.write_tuv(writer, src_lang, texts.source)?;
        }

        // Target <tuv>
        if !target_text.is_empty() {
            self.write_tuv(writer, trg_lang, texts.target)?;
        }

        // </tu>
        writer
            .write_event(Event::End(BytesEnd::new("tu")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        Ok(())
    }

    fn write_tuv(
        &self,
        writer: &mut XmlWriter<Cursor<&mut Vec<u8>>>,
        lang: &str,
        text: Tagged,
    ) -> Result<(), WriteError> {
        let mut tuv_start = BytesStart::new("tuv");
        tuv_start.push_attribute(("xml:lang", lang));
        writer
            .write_event(Event::Start(tuv_start))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        write_text_element(writer, BytesStart::new("seg"), text)?;

        writer
            .write_event(Event::End(BytesEnd::new("tuv")))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        Ok(())
    }
}
