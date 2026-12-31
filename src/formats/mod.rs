use crate::ir::*;
use indexmap::IndexMap;
use regex::Regex;
use std::sync::LazyLock;
use thiserror::Error;

// ---------------------------------------------------------------------------
// Shared utilities used by multiple format implementations
// ---------------------------------------------------------------------------

/// Standard plural suffixes used by i18next-style formats (INI, NEON, JS, TS, YAML plain).
pub const PLURAL_SUFFIXES: &[(&str, &str)] = &[
    ("_zero", "zero"),
    ("_one", "one"),
    ("_two", "two"),
    ("_few", "few"),
    ("_many", "many"),
    ("_other", "other"),
];

/// Check if a key ends with a plural suffix. Returns (base_key, category) if so.
pub fn strip_plural_suffix(key: &str) -> Option<(&str, &str)> {
    for &(suffix, category) in PLURAL_SUFFIXES {
        if let Some(base) = key.strip_suffix(suffix) {
            if !base.is_empty() {
                return Some((base, category));
            }
        }
    }
    None
}

/// The lines of a comment, for formats where every line needs its own marker.
pub(crate) fn comment_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .flat_map(|l| l.split(['\r', '\u{2028}', '\u{2029}']))
}

/// Read the character of an escape such as `\u00e9`, after the `u`: four hex
/// digits, and the other half of a surrogate pair. None if they are none, and
/// then nothing is read.
pub(crate) fn read_utf16_escape(chars: &mut std::str::Chars) -> Option<char> {
    fn unit(chars: &mut std::str::Chars) -> Option<u16> {
        let digits = chars.as_str().get(..4)?;
        let is_hex = digits.bytes().all(|b| b.is_ascii_hexdigit());
        chars.nth(3).filter(|_| is_hex)?;
        u16::from_str_radix(digits, 16).ok()
    }
    let mut ahead = chars.clone();
    let mut units = vec![unit(&mut ahead)?];
    if (0xD800..0xDC00).contains(&units[0]) {
        let escape = (ahead.next()?, ahead.next()?);
        if !matches!(escape, ('\\', 'u' | 'U')) {
            return None;
        }
        units.push(unit(&mut ahead)?);
    }
    let character = String::from_utf16(&units).ok()?.chars().next()?;
    *chars = ahead;
    Some(character)
}

/// Parse JSON5. A string can have U+2028 and U+2029 as they are, as in
/// JavaScript, but the library takes them for line breaks.
pub(crate) fn parse_json5(text: &str) -> Result<serde_json::Value, json5::Error> {
    json5::from_str(
        &text
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029"),
    )
}

/// Skip white space, and tell whether there is a blank line in it. One between
/// two comments means that the first is not about the entry that follows.
pub(crate) fn skip_space(chars: &mut std::iter::Peekable<std::str::Chars>) -> bool {
    let mut line_breaks = 0;
    while let Some(c) = chars.next_if(|c| c.is_whitespace()) {
        line_breaks += usize::from(c == '\n');
    }
    line_breaks > 1
}

/// The comments of an entry as one text, for formats that have a single one.
pub(crate) fn all_comments(entry: &I18nEntry) -> String {
    let texts = entry.comments.iter().map(|comment| comment.text.as_str());
    let texts: Vec<&str> = texts.filter(|text| !text.is_empty()).collect();
    texts.join("\n")
}

/// Insert an entry under its key. Files can use a key once for each of their
/// parts: then the later ones are named after their part as well.
pub(crate) fn insert_unique(
    entries: &mut IndexMap<String, I18nEntry>,
    part: Option<&str>,
    mut entry: I18nEntry,
) {
    let is_same = |other: &I18nEntry| {
        other.value == entry.value
            && other.source == entry.source
            && other.contexts == entry.contexts
            && other.obsolete == entry.obsolete
    };
    if entries.get(&entry.key).is_some_and(is_same) {
        return;
    }
    let name = |attempt: usize| match (attempt, part) {
        (0, _) => entry.key.clone(),
        (1, Some(part)) => format!("{part}/{}", entry.key),
        _ => format!("{} ({attempt})", entry.key),
    };
    let is_taken = |attempt: usize| entries.contains_key(&name(attempt));
    let mut free = 0;
    if is_taken(0) {
        // Numbers are given in order, so halving finds the first one that is free.
        let mut taken = 0;
        free = 1;
        while is_taken(free) {
            taken = free;
            free *= 2;
        }
        while free - taken > 1 {
            let middle = (taken + free) / 2;
            match is_taken(middle) {
                true => taken = middle,
                false => free = middle,
            }
        }
    }
    entry.key = name(free);
    entries.insert(entry.key.clone(), entry);
}

/// The entries of a gettext or Qt file by their names. Several can have the same
/// one: it goes to the entry that a program finds by it, which is not obsolete and
/// needs no comment to be found.
pub(crate) fn by_name(entries: Vec<I18nEntry>) -> IndexMap<String, I18nEntry> {
    let comment = |entry: &I18nEntry| {
        let mut contexts = entry.contexts.iter();
        let comment = contexts.find(|c| c.context_type == ContextType::Description)?;
        Some(comment.value.clone())
    };
    let mut places: Vec<(usize, I18nEntry)> = entries.into_iter().enumerate().collect();
    places.sort_by_key(|(_, entry)| (entry.obsolete, comment(entry).is_some()));
    let mut named = IndexMap::new();
    let mut order = Vec::new();
    for (place, mut entry) in places {
        if named.contains_key(&entry.key) {
            match comment(&entry) {
                _ if entry.obsolete => entry.key = format!("{}\u{4}#~{place}", entry.key),
                Some(comment) => entry.key = format!("{}\u{4}{comment}", entry.key),
                None => {}
            }
        }
        insert_unique(&mut named, None, entry);
        if named.len() > order.len() {
            order.push(place);
        }
    }
    let mut named: Vec<_> = order.into_iter().zip(named).collect();
    named.sort_by_key(|(place, _)| *place);
    named.into_iter().map(|(_, entry)| entry).collect()
}

pub mod android_xml;
pub mod arb;
pub mod captivate_xml;
pub mod csv_format;
pub mod excel;
pub mod hjson;
pub mod i18next;
pub mod ini;
pub mod ios_plist;
pub mod ios_strings;
pub mod ispring_xliff;
pub mod java_properties;
pub mod js_format;
pub mod json5_format;
pub mod json_structured;
pub mod markdown;
pub mod neon;
mod nested;
pub mod php_laravel;
pub mod plain_text;
mod plural_rules;
pub mod po;
pub mod qt_linguist;
pub mod resx;
pub mod srt;
pub mod stringsdict;
pub mod tmx;
pub mod toml_format;
pub mod ts_format;
pub mod xcstrings;
pub mod xliff1;
pub mod xliff2;
mod xml;
pub mod yaml_plain;
pub mod yaml_rails;

pub(crate) use nested::*;
pub use plural_rules::{numbered_plural_forms, plural_form};
pub use xml::get_attr;
pub(crate) use xml::*;

/// Stands for a quote until the YAML is written. Unicode reserves this code
/// point for internal use, so no text contains it.
const YAML_QUOTE: char = '\u{FDD0}';

/// A YAML string. Ruby, PyYAML and other YAML 1.1 readers take more plain words
/// for a boolean, number, date or symbol than serde_yaml, which only knows YAML
/// 1.2 (`no` is false, `12:30` is 750). Those get quotes.
pub(crate) fn yaml_string(text: &str) -> serde_yaml::Value {
    static AMBIGUOUS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:(?i:y|n|yes|no|on|off|true|false|null)|~|=|<<|:.+",
            r"|[-+]?[0-9.][0-9a-fA-FxXoO_.,:+-]*",
            r"|\d{4}-\d{1,2}-\d{1,2}[Tt ].*)$"
        ))
        .expect("valid regex")
    });
    let is_plain =
        || serde_yaml::to_string(text).is_ok_and(|out| out.trim_end_matches('\n') == text);
    if AMBIGUOUS.is_match(text) && is_plain() {
        let quoted = text.replace('\'', "''");
        serde_yaml::Value::String(format!("{YAML_QUOTE}{quoted}{YAML_QUOTE}"))
    } else {
        serde_yaml::Value::String(text.to_string())
    }
}

/// Serialize a mapping whose strings were made with `yaml_string`.
pub(crate) fn write_yaml(root: impl Into<serde_yaml::Value>) -> Result<Vec<u8>, WriteError> {
    serde_yaml::to_string(&root.into())
        .map(|yaml| yaml.replace(YAML_QUOTE, "'").into_bytes())
        .map_err(|e| WriteError::Serialization(format!("{e}")))
}

/// Read YAML, with the texts of a group in every group that merges it (`<<: *base`).
pub(crate) fn read_yaml(text: &str) -> Result<serde_yaml::Value, ParseError> {
    let error = |e: serde_yaml::Error| ParseError::Yaml(format!("{e}"));
    let mut root: serde_yaml::Value = serde_yaml::from_str(text).map_err(error)?;
    root.apply_merge().map_err(error)?;
    Ok(root)
}

/// A YAML key as text. `404: Not found` has a number for a key.
pub(crate) fn yaml_key(key: &serde_yaml::Value) -> Option<String> {
    match key {
        serde_yaml::Value::String(s) => Some(s.clone()),
        serde_yaml::Value::Number(n) => Some(n.to_string()),
        serde_yaml::Value::Bool(b) => Some(b.to_string()),
        serde_yaml::Value::Null => Some("null".to_string()),
        _ => None,
    }
}

/// Compare language codes: case and `_` or `-` make no difference.
pub(crate) fn same_locale(a: &str, b: &str) -> bool {
    a.replace('_', "-")
        .eq_ignore_ascii_case(&b.replace('_', "-"))
}

/// The languages of ISO 639-1, and some of three letters that programs are
/// translated into. Other codes of three letters look like words ("ref", "max").
const LANGUAGES: &str = "aa ab ae af ak am an ar as av ay az ba be bg bh bi bm bn bo br bs ca ce \
    ch co cr cs cu cv cy da de dv dz ee el en eo es et eu fa ff fi fj fo fr fy ga gd gl gn gu gv \
    ha he hi ho hr ht hu hy hz ia id ie ig ii ik in io is it iu iw ja ji jv ka kg ki kj kk kl km \
    kn ko kr ks ku kv kw ky la lb lg li ln lo lt lu lv mg mh mi mk ml mn mo mr ms mt my na nb nd \
    ne ng nl nn no nr nv ny oc oj om or os pa pi pl ps pt qu rm rn ro ru rw sa sc sd se sg sh si \
    sk sl sm sn so sq sr ss st su sv sw ta te tg th ti tk tl tn to tr ts tt tw ty ug uk ur uz ve \
    vi vo wa wo xh yi yo za zh zu ast bho brx ceb chr ckb dsb fil fur gsw haw hmn hsb kab kok lij \
    mai mni nds pcm sah scn szl tzm vec yue zgh";

/// Language codes that are English words as well
const WORDS: &str = "am an as be he hi id in is it la my no or so to";

/// Whether a column name is a language code such as `en`, `pt-BR`, `zh_Hant`.
/// "No" and "to_do" are words.
pub(crate) fn is_locale_code(name: &str) -> bool {
    let mut parts = name.split(['-', '_']);
    let language = parts.next().unwrap_or_default();
    let regions: Vec<&str> = parts.collect();
    let is_one_of = |list: &str| {
        list.split_whitespace()
            .any(|l| l.eq_ignore_ascii_case(language))
    };
    let is_region = |part: &&str| match part.len() {
        // `pt-rBR` is how Android names its folders.
        3 if part.starts_with('r') => part[1..].bytes().all(|b| b.is_ascii_uppercase()),
        3 => part.bytes().all(|b| b.is_ascii_digit()),
        2 | 4 => part.bytes().all(|b| b.is_ascii_alphanumeric()),
        _ => false,
    };
    let is_written_as_word = match regions.first() {
        Some(region) => region.bytes().all(|b| b.is_ascii_lowercase()),
        None => {
            language.starts_with(|c: char| c.is_ascii_uppercase())
                && language.ends_with(|c: char| c.is_ascii_lowercase())
        }
    };
    is_one_of(LANGUAGES)
        && regions.iter().all(is_region)
        && !(is_one_of(WORDS) && is_written_as_word)
}

/// The error for a language that is not in the file.
pub(crate) fn missing_locale(locale: &str, available: &[String]) -> ParseError {
    ParseError::InvalidFormat(format!(
        "no {locale} in this file, it has: {}",
        available.join(", ")
    ))
}

/// Warn about keys the target cannot use as names, so its build would fail.
pub(crate) fn rejected_names(
    resource: &I18nResource,
    target: &str,
    is_valid: impl Fn(&str) -> bool,
) -> Vec<DataLossWarning> {
    let keys: Vec<String> = resource
        .entries
        .keys()
        .filter(|k| !is_valid(k))
        .cloned()
        .collect();
    if keys.is_empty() {
        return Vec::new();
    }
    let shown: Vec<String> = keys.iter().take(3).map(|k| format!("{k:?}")).collect();
    let more = if keys.len() > 3 { ", ..." } else { "" };
    vec![DataLossWarning {
        severity: WarningSeverity::Error,
        message: format!(
            "{} entries have names {target} does not accept: {}{more}",
            keys.len(),
            shown.join(", ")
        ),
        count: keys.len(),
        affected_keys: keys,
        lost_attribute: "names".to_string(),
    }]
}

#[derive(Error, Debug)]
pub enum ParseError {
    #[error("Invalid format: {0}")]
    InvalidFormat(String),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("XML error: {0}")]
    Xml(String),
    #[error("JSON error: {0}")]
    Json(String),
    #[error("YAML error: {0}")]
    Yaml(String),
}

#[derive(Error, Debug)]
pub enum WriteError {
    #[error("Serialization error: {0}")]
    Serialization(String),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence {
    None,
    Low,
    High,
    Definite,
}

pub trait FormatParser: Send + Sync {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence;
    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError>;

    /// Read one language. For a file that holds several, this picks it. For
    /// any other file it says which language the file is in.
    fn parse_locale(&self, content: &[u8], locale: &str) -> Result<I18nResource, ParseError> {
        let mut resource = self.parse(content)?;
        resource.metadata.locale = Some(locale.to_string());
        Ok(resource)
    }

    fn capabilities(&self) -> FormatCapabilities;
}

pub trait FormatWriter: Send + Sync {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError>;
    fn capabilities(&self) -> FormatCapabilities;

    /// Whether this writer can write the inline tags of another format.
    fn keeps_tags_of(&self, _source: FormatId) -> bool {
        false
    }

    /// Whether this writer has a place for entries of another format that are no
    /// texts, such as the images in a `.resx` file.
    fn keeps_data_of(&self, _source: FormatId) -> bool {
        false
    }

    /// Losses that depend on what the entries contain, not only on what the
    /// format supports. `check_data_loss` covers the latter.
    fn content_warnings(&self, _resource: &I18nResource) -> Vec<DataLossWarning> {
        Vec::new()
    }
}

/// Reads a file as Windows programs and Xcode write it: with a byte order mark,
/// or in UTF-16.
struct AnyEncoding<P> {
    parser: P,
    /// The format has the mark of UTF-8 among its data, to write it back.
    keeps_mark: bool,
}

impl<P> AnyEncoding<P> {
    fn decode<'a>(&self, content: &'a [u8]) -> std::borrow::Cow<'a, [u8]> {
        let units = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
            let units: Vec<u16> = bytes.chunks_exact(2).map(|b| unit([b[0], b[1]])).collect();
            String::from_utf16(&units).map(String::into_bytes)
        };
        let decoded = match content {
            [0xEF, 0xBB, 0xBF, rest @ ..] if !self.keeps_mark => return rest.into(),
            [0xFF, 0xFE, rest @ ..] => units(rest, u16::from_le_bytes),
            [0xFE, 0xFF, rest @ ..] => units(rest, u16::from_be_bytes),
            _ => return content.into(),
        };
        // What only looks like UTF-16 is left to the parser, which reports it.
        decoded.map_or(content.into(), Into::into)
    }
}

impl<P: FormatParser> FormatParser for AnyEncoding<P> {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        self.parser.detect(extension, &self.decode(content))
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        self.parser.parse(&self.decode(content))
    }

    fn parse_locale(&self, content: &[u8], locale: &str) -> Result<I18nResource, ParseError> {
        self.parser.parse_locale(&self.decode(content), locale)
    }

    fn capabilities(&self) -> FormatCapabilities {
        self.parser.capabilities()
    }
}

pub struct FormatEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub extensions: &'static [&'static str],
    pub parser: Box<dyn FormatParser>,
    pub writer: Box<dyn FormatWriter>,
}

pub struct FormatRegistry {
    formats: IndexMap<&'static str, FormatEntry>,
}

/// Formats that are recognized under the extension of the one they are based on
const VARIANTS: [(&str, &str); 10] = [
    (".json", "arb"),
    (".json", "xcstrings"),
    (".plist", "stringsdict"),
    (".xml", "ios-plist"),
    (".xml", "qt"),
    (".xml", "resx"),
    (".xml", "stringsdict"),
    (".xml", "tmx"),
    (".xml", "xliff"),
    (".xml", "xliff2"),
];

impl FormatRegistry {
    pub fn new() -> Self {
        let mut formats = IndexMap::new();

        // Register all Tier 1 formats
        Self::register(
            &mut formats,
            "android-xml",
            "Android XML",
            &[".xml"],
            android_xml::Parser,
            android_xml::Writer,
        );
        Self::register(
            &mut formats,
            "xcstrings",
            "Xcode String Catalog",
            &[".xcstrings"],
            xcstrings::Parser,
            xcstrings::Writer,
        );
        Self::register(
            &mut formats,
            "ios-strings",
            "iOS Strings",
            &[".strings"],
            ios_strings::Parser,
            ios_strings::Writer,
        );
        Self::register(
            &mut formats,
            "stringsdict",
            "iOS Stringsdict",
            &[".stringsdict"],
            stringsdict::Parser,
            stringsdict::Writer,
        );
        Self::register(
            &mut formats,
            "arb",
            "Flutter ARB",
            &[".arb"],
            arb::Parser,
            arb::Writer,
        );
        Self::register(
            &mut formats,
            "json",
            "Structured JSON",
            &[".json"],
            json_structured::Parser,
            json_structured::Writer,
        );
        Self::register(
            &mut formats,
            "i18next",
            "i18next JSON",
            &[".json"],
            i18next::Parser,
            i18next::Writer,
        );
        Self::register(
            &mut formats,
            "xliff",
            "XLIFF 1.2",
            &[".xliff", ".xlf"],
            xliff1::Parser,
            xliff1::Writer,
        );
        Self::register(
            &mut formats,
            "po",
            "Gettext PO",
            &[".po", ".pot"],
            po::Parser,
            po::Writer,
        );
        Self::register(
            &mut formats,
            "yaml-rails",
            "YAML (Rails)",
            &[".yml", ".yaml"],
            yaml_rails::Parser,
            yaml_rails::Writer,
        );

        // Tier 2 formats
        Self::register(
            &mut formats,
            "xliff2",
            "XLIFF 2.0",
            &[".xliff", ".xlf"],
            xliff2::Parser,
            xliff2::Writer,
        );
        Self::register(
            &mut formats,
            "resx",
            ".NET RESX",
            &[".resx"],
            resx::Parser,
            resx::Writer,
        );
        Self::register(
            &mut formats,
            "java-properties",
            "Java Properties",
            &[".properties"],
            java_properties::Parser,
            java_properties::Writer,
        );
        Self::register(
            &mut formats,
            "php-laravel",
            "PHP/Laravel",
            &[".php"],
            php_laravel::Parser,
            php_laravel::Writer,
        );
        Self::register(
            &mut formats,
            "qt",
            "Qt Linguist",
            &[".ts"],
            qt_linguist::Parser,
            qt_linguist::Writer,
        );
        Self::register(
            &mut formats,
            "csv",
            "CSV",
            &[".csv", ".tsv"],
            csv_format::Parser,
            csv_format::Writer,
        );
        Self::register(
            &mut formats,
            "toml",
            "TOML",
            &[".toml"],
            toml_format::Parser,
            toml_format::Writer,
        );
        Self::register(
            &mut formats,
            "ini",
            "INI",
            &[".ini"],
            ini::Parser,
            ini::Writer,
        );
        Self::register(
            &mut formats,
            "json5",
            "JSON5",
            &[".json5"],
            json5_format::Parser,
            json5_format::Writer,
        );
        Self::register(
            &mut formats,
            "hjson",
            "HJSON",
            &[".hjson"],
            hjson::Parser,
            hjson::Writer,
        );
        Self::register(
            &mut formats,
            "tmx",
            "TMX",
            &[".tmx"],
            tmx::Parser,
            tmx::Writer,
        );
        Self::register(
            &mut formats,
            "srt",
            "SRT Subtitles",
            &[".srt"],
            srt::Parser,
            srt::Writer,
        );
        Self::register(
            &mut formats,
            "excel",
            "Excel",
            &[".xlsx", ".xls"],
            excel::Parser,
            excel::Writer,
        );
        Self::register(
            &mut formats,
            "markdown",
            "Markdown",
            &[".md"],
            markdown::Parser,
            markdown::Writer,
        );

        // Tier 3 formats
        Self::register(
            &mut formats,
            "ios-plist",
            "iOS Property List",
            &[".plist"],
            ios_plist::Parser,
            ios_plist::Writer,
        );
        Self::register(
            &mut formats,
            "javascript",
            "JavaScript",
            &[".js"],
            js_format::Parser,
            js_format::Writer,
        );
        Self::register(
            &mut formats,
            "typescript",
            "TypeScript",
            &[".ts"],
            ts_format::Parser,
            ts_format::Writer,
        );
        Self::register(
            &mut formats,
            "neon",
            "NEON",
            &[".neon"],
            neon::Parser,
            neon::Writer,
        );
        Self::register(
            &mut formats,
            "plain-text",
            "Plain Text",
            &[".txt"],
            plain_text::Parser,
            plain_text::Writer,
        );
        Self::register(
            &mut formats,
            "yaml-plain",
            "YAML (Plain)",
            &[".yml", ".yaml"],
            yaml_plain::Parser,
            yaml_plain::Writer,
        );

        // Vendor-specific formats
        Self::register(
            &mut formats,
            "ispring-xliff",
            "iSpring Suite XLIFF",
            &[".xliff", ".xlf"],
            ispring_xliff::Parser,
            ispring_xliff::Writer,
        );
        Self::register(
            &mut formats,
            "captivate-xml",
            "Adobe Captivate XML",
            &[".xml"],
            captivate_xml::Parser,
            captivate_xml::Writer,
        );

        Self { formats }
    }

    fn register(
        formats: &mut IndexMap<&'static str, FormatEntry>,
        id: &'static str,
        name: &'static str,
        extensions: &'static [&'static str],
        parser: impl FormatParser + 'static,
        writer: impl FormatWriter + 'static,
    ) {
        formats.insert(
            id,
            FormatEntry {
                id,
                name,
                extensions,
                parser: Box::new(AnyEncoding {
                    parser,
                    keeps_mark: id == "csv",
                }),
                writer: Box::new(writer),
            },
        );
    }

    pub fn get(&self, id: &str) -> Option<&FormatEntry> {
        self.formats.get(id)
    }

    pub fn list(&self) -> Vec<&FormatEntry> {
        self.formats.values().collect()
    }

    pub fn detect(&self, extension: &str, content: &[u8]) -> Vec<(&str, Confidence)> {
        // The extension rules out other formats. A JSON file with "msgid" in a
        // text is no PO file.
        let is_known = |entry: &FormatEntry| entry.extensions.contains(&extension);
        // Only a text file can be anything.
        let decides = extension != ".txt" && self.formats.values().any(is_known);
        let is_possible = |(id, entry): &(&&str, &FormatEntry)| {
            !decides || is_known(entry) || VARIANTS.contains(&(extension, **id))
        };
        let mut results: Vec<_> = self
            .formats
            .iter()
            .filter(is_possible)
            .map(|(id, entry)| (*id, entry.parser.detect(extension, content)))
            .filter(|(_, c)| *c != Confidence::None)
            .collect();
        results.sort_by_key(|b| std::cmp::Reverse(b.1));
        results
    }
}

impl Default for FormatRegistry {
    fn default() -> Self {
        Self::new()
    }
}
