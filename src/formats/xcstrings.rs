use super::stringsdict::NUMBER;
use super::*;
use serde_json::{json, Value};

pub struct Parser;
pub struct Writer;

/// Where an entry keeps the texts of the languages that were not asked for, as
/// the JSON of the catalog. The language follows the dot.
pub const CATALOG_LANGUAGE: &str = "xcstrings.localization.";

/// The fields of an entry that have a place in `I18nEntry`
const KNOWN_FIELDS: [&str; 4] = [
    "comment",
    "extractionState",
    "localizations",
    "shouldTranslate",
];

// ─── Device key mapping ───────────────────────────────────────────────

fn device_key_to_type(key: &str) -> DeviceType {
    match key {
        "iphone" => DeviceType::Phone,
        "ipad" => DeviceType::Tablet,
        "ipod" => DeviceType::IPod,
        "mac" => DeviceType::Desktop,
        "appletv" => DeviceType::TV,
        "applewatch" => DeviceType::Watch,
        "applevision" => DeviceType::Vision,
        "other" => DeviceType::Default,
        _ => DeviceType::Other(key.to_string()),
    }
}

fn device_type_to_key(dt: &DeviceType) -> &str {
    match dt {
        DeviceType::Phone => "iphone",
        DeviceType::Tablet => "ipad",
        DeviceType::IPod => "ipod",
        DeviceType::Desktop => "mac",
        DeviceType::TV => "appletv",
        DeviceType::Watch => "applewatch",
        DeviceType::Vision => "applevision",
        DeviceType::Default => "other",
        DeviceType::Other(s) => s.as_str(),
    }
}

// ─── State mapping ────────────────────────────────────────────────────

fn state_from_str(s: &str) -> Option<TranslationState> {
    match s {
        "new" => Some(TranslationState::New),
        "translated" => Some(TranslationState::Translated),
        "needs_review" => Some(TranslationState::NeedsReview),
        "stale" => Some(TranslationState::Stale),
        _ => None,
    }
}

fn state_to_str(s: &TranslationState) -> &'static str {
    match s {
        TranslationState::New => "new",
        TranslationState::Translated => "translated",
        TranslationState::NeedsReview => "needs_review",
        TranslationState::Stale => "stale",
        // Map other states to the closest xcstrings equivalent
        TranslationState::Reviewed | TranslationState::Final => "translated",
        TranslationState::NeedsTranslation
        | TranslationState::NeedsAdaptation
        | TranslationState::NeedsL10n
        | TranslationState::NeedsReviewAdaptation
        | TranslationState::NeedsReviewL10n => "needs_review",
        TranslationState::Vanished | TranslationState::Obsolete => "stale",
    }
}

// ─── Parse helpers ────────────────────────────────────────────────────

/// Parse a stringUnit JSON object into (state, value).
fn parse_string_unit(su: &Value) -> Option<(Option<TranslationState>, String)> {
    let obj = su.as_object()?;
    let value = obj.get("value")?.as_str()?.to_string();
    let state = obj
        .get("state")
        .and_then(|s| s.as_str())
        .and_then(state_from_str);
    Some((state, value))
}

/// Parse plural variations into a PluralSet.
fn parse_plural_variations(plural_obj: &Value) -> Option<PluralSet> {
    let map = plural_obj.as_object()?;
    let mut ps = PluralSet::default();

    for (category, variant) in map {
        let su = variant.get("stringUnit")?;
        let (_, value) = parse_string_unit(su)?;
        match category.as_str() {
            "zero" => ps.zero = Some(value),
            "one" => ps.one = Some(value),
            "two" => ps.two = Some(value),
            "few" => ps.few = Some(value),
            "many" => ps.many = Some(value),
            "other" => ps.other = value,
            _ => {}
        }
    }
    Some(ps)
}

/// Parse the plural variables of a text.
fn parse_substitutions(subs_obj: &Value) -> Option<IndexMap<String, PluralVariable>> {
    let map = subs_obj.as_object()?;
    let mut variables = IndexMap::new();

    for (name, sub) in map {
        let sub_obj = sub.as_object()?;
        let arg_num = sub_obj
            .get("argNum")
            .and_then(|v| v.as_u64())
            .map(|n| n as u32);
        let format_specifier = sub_obj
            .get("formatSpecifier")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let plural_set = sub_obj
            .get("variations")
            .and_then(|v| v.get("plural"))
            .and_then(parse_plural_variations)?;

        variables.insert(
            name.clone(),
            PluralVariable {
                name: name.clone(),
                format_specifier,
                arg_num,
                plural_set,
            },
        );
    }

    Some(variables)
}

/// The text of one entry in one language.
#[derive(PartialEq)]
struct Localization {
    value: EntryValue,
    state: Option<TranslationState>,
    /// Texts for single devices. The one for all others is `value`.
    devices: Option<IndexMap<DeviceType, EntryValue>>,
}

/// A text or its plural forms.
fn parse_variant(variant: &Value) -> Result<(EntryValue, Option<TranslationState>), String> {
    if let Some((state, value)) = variant.get("stringUnit").and_then(parse_string_unit) {
        return Ok((EntryValue::Simple(value), state));
    }
    let plural = variant.get("variations").and_then(|v| v.get("plural"));
    if let Some(set) = plural.and_then(parse_plural_variations) {
        let unit = plural
            .and_then(|p| p.get("other"))
            .and_then(|other| other.get("stringUnit"))
            .and_then(parse_string_unit);
        return Ok((EntryValue::Plural(set), unit.and_then(|(state, _)| state)));
    }
    let kinds = match variant.get("variations").and_then(Value::as_object) {
        Some(variations) => variations.keys().cloned().collect::<Vec<_>>().join(", "),
        None => "nothing".to_string(),
    };
    Err(format!("cannot read a text that varies by {kinds}"))
}

/// Read one language of an entry. A structure this does not know is an error:
/// leaving the text empty would hide that it is lost.
fn parse_localization(localization: &Value) -> Result<Localization, String> {
    let variables = match localization.get("substitutions") {
        Some(substitutions) => Some(
            parse_substitutions(substitutions).ok_or("substitutions that are not plural forms")?,
        ),
        None => None,
    };
    let with_variables = |value: EntryValue| match (value, &variables) {
        (EntryValue::Simple(pattern), Some(variables)) => {
            EntryValue::MultiVariablePlural(MultiVariablePlural {
                pattern,
                variables: variables.clone(),
            })
        }
        (value, _) => value,
    };
    // The phrases of an App Shortcut
    if let Some(set) = localization.get("stringSet") {
        let values = set.get("values").and_then(Value::as_array);
        let values = values.ok_or("a stringSet without values")?;
        return Ok(Localization {
            value: EntryValue::Array(
                values
                    .iter()
                    .map(|v| v.as_str().unwrap_or_default().to_string())
                    .collect(),
            ),
            state: set
                .get("state")
                .and_then(Value::as_str)
                .and_then(state_from_str),
            devices: None,
        });
    }
    let devices = localization.get("variations").and_then(|v| v.get("device"));
    if let Some(devices) = devices.and_then(Value::as_object) {
        let mut texts = IndexMap::new();
        let mut main = None;
        for (device, variant) in devices {
            let (value, state) = parse_variant(variant)?;
            let value = with_variables(value);
            match device_key_to_type(device) {
                DeviceType::Default => main = Some((value, state)),
                device => {
                    texts.insert(device, value);
                }
            }
        }
        // Without a text for "other", any device's text has to do.
        let (value, state) = main
            .or_else(|| texts.values().next().map(|v| (v.clone(), None)))
            .ok_or("device variations without a text")?;
        return Ok(Localization {
            value,
            state,
            devices: (!texts.is_empty()).then_some(texts),
        });
    }
    let (value, state) = parse_variant(localization)?;
    Ok(Localization {
        value: with_variables(value),
        state,
        devices: None,
    })
}

/// Read one language of a catalog: `wanted`, or the source language.
fn parse_catalog(content: &[u8], wanted: Option<&str>) -> Result<I18nResource, ParseError> {
    let root: Value =
        serde_json::from_slice(content).map_err(|e| ParseError::Json(e.to_string()))?;

    let root_obj = root
        .as_object()
        .ok_or_else(|| ParseError::InvalidFormat("Root must be a JSON object".into()))?;

    let source_language = root_obj
        .get("sourceLanguage")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let version = root_obj
        .get("version")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let strings = root_obj
        .get("strings")
        .and_then(|v| v.as_object())
        .ok_or_else(|| ParseError::InvalidFormat("Missing 'strings' dictionary".into()))?;

    // Every language of the file except the source language
    let is_source = |l: &str| {
        source_language
            .as_deref()
            .is_some_and(|s| same_locale(s, l))
    };
    let mut locales: Vec<String> = Vec::new();
    for language in strings
        .values()
        .filter_map(|def| def.get("localizations")?.as_object())
        .flat_map(|localizations| localizations.keys())
    {
        if !is_source(language) && !locales.contains(language) {
            locales.push(language.clone());
        }
    }
    locales.sort();
    let locale = match wanted {
        Some(wanted) if !is_source(wanted) => {
            let found = locales.iter().find(|l| same_locale(l, wanted)).cloned();
            Some(found.ok_or_else(|| missing_locale(wanted, &locales))?)
        }
        _ => source_language.clone(),
    };
    let reads_source = locale == source_language;

    let mut entries = IndexMap::new();
    for (key, def) in strings {
        let Some(def) = def.as_object() else {
            continue;
        };
        let localizations = def.get("localizations").and_then(|v| v.as_object());
        let in_language = |language: Option<&String>| {
            let localization = localizations?.get(language?)?;
            Some(
                parse_localization(localization)
                    .map_err(|problem| ParseError::InvalidFormat(format!("\"{key}\": {problem}"))),
            )
        };
        let own = in_language(locale.as_ref()).transpose()?;
        let absent = own.is_none();

        let mut entry = I18nEntry {
            key: key.clone(),
            translatable: def.get("shouldTranslate").and_then(|v| v.as_bool()),
            ..Default::default()
        };
        // A text without a localization in the source language is its own key.
        let mut source = EntryValue::Simple(key.clone());
        if !reads_source {
            if let Some(found) = in_language(source_language.as_ref()).transpose()? {
                source = found.value;
            }
            entry.source = Some(match &source {
                EntryValue::Plural(set) => {
                    let plural = set.other.clone();
                    entry.properties.insert("msgid_plural".into(), plural);
                    set.one.as_ref().unwrap_or(&set.other).clone()
                }
                EntryValue::Simple(text) => text.clone(),
                EntryValue::MultiVariablePlural(plurals) => plurals.pattern.clone(),
                EntryValue::Array(texts) => texts.join(ITEM_SEPARATOR),
                EntryValue::Select(_) => key.clone(),
            });
        }
        match own {
            Some(own) => {
                entry.value = own.value;
                entry.state = own.state;
                entry.device_variants = own.devices;
            }
            None if reads_source || entry.translatable == Some(false) => entry.value = source,
            None => {
                entry.state = Some(TranslationState::New);
                if matches!(source, EntryValue::Plural(_)) {
                    entry.value = EntryValue::Plural(PluralSet::default());
                }
            }
        }
        for (language, localization) in localizations.into_iter().flatten() {
            if Some(language) != locale.as_ref() {
                entry.properties.insert(
                    format!("{CATALOG_LANGUAGE}{language}"),
                    localization.to_string(),
                );
            }
        }
        if let Some(comment) = def.get("comment").and_then(|v| v.as_str()) {
            entry.comments.push(Comment {
                text: comment.to_string(),
                role: CommentRole::General,
                priority: None,
                annotates: None,
            });
        }
        entry.format_ext = Some(FormatExtension::Xcstrings(XcstringsExt {
            extraction_state: def
                .get("extractionState")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            version: None, // version is file-level, not entry-level
            absent,
            localization: locale
                .as_ref()
                .and_then(|locale| localizations?.get(locale))
                .cloned(),
            other_fields: def
                .iter()
                .filter(|(field, _)| !KNOWN_FIELDS.contains(&field.as_str()))
                .map(|(field, value)| (field.clone(), value.clone()))
                .collect(),
        }));
        entries.insert(key.clone(), entry);
    }

    Ok(I18nResource {
        metadata: ResourceMetadata {
            source_format: FormatId::Xcstrings,
            other_locales: locales
                .into_iter()
                .filter(|l| Some(l) != locale.as_ref())
                .collect(),
            locale,
            source_locale: source_language,
            format_ext: Some(FormatExtension::Xcstrings(XcstringsExt {
                extraction_state: None,
                version,
                ..Default::default()
            })),
            ..Default::default()
        },
        entries,
    })
}

// ─── Write helpers ────────────────────────────────────────────────────

fn string_unit_json(state: Option<&TranslationState>, value: &str) -> Value {
    let mut su = serde_json::Map::new();
    let st = state.map(state_to_str).unwrap_or("translated");
    su.insert("state".to_string(), Value::String(st.to_string()));
    su.insert("value".to_string(), Value::String(value.to_string()));
    Value::Object(su)
}

fn plural_set_to_json(ps: &PluralSet, state: Option<&TranslationState>) -> Value {
    let mut plural = serde_json::Map::new();
    let cats: &[(&str, &Option<String>)] = &[
        ("zero", &ps.zero),
        ("one", &ps.one),
        ("two", &ps.two),
        ("few", &ps.few),
        ("many", &ps.many),
    ];
    for (cat, val) in cats {
        if let Some(v) = val {
            let mut variant = serde_json::Map::new();
            variant.insert("stringUnit".to_string(), string_unit_json(state, v));
            plural.insert(cat.to_string(), Value::Object(variant));
        }
    }
    // 'other' is always present
    {
        let mut variant = serde_json::Map::new();
        variant.insert("stringUnit".to_string(), string_unit_json(state, &ps.other));
        plural.insert("other".to_string(), Value::Object(variant));
    }
    Value::Object(plural)
}

/// One language of an entry, as the catalog stores it.
fn localization_json(entry: &I18nEntry) -> Value {
    let state = entry.state.as_ref();
    let unit = |text: &str| json!({ "stringUnit": string_unit_json(state, text) });
    let variant = |value: &EntryValue| match value {
        EntryValue::Plural(set) => {
            json!({ "variations": { "plural": plural_set_to_json(set, state) } })
        }
        EntryValue::Simple(text) => unit(text),
        EntryValue::Array(texts) => unit(&texts.join(", ")),
        EntryValue::Select(select) => unit(
            select
                .cases
                .get("other")
                .map(String::as_str)
                .unwrap_or_default(),
        ),
        EntryValue::MultiVariablePlural(plurals) => unit(&plurals.pattern),
    };
    if let Some(devices) = entry.device_variants.as_ref().filter(|d| !d.is_empty()) {
        let mut texts: serde_json::Map<String, Value> = devices
            .iter()
            .map(|(device, value)| (device_type_to_key(device).to_string(), variant(value)))
            .collect();
        texts.insert("other".to_string(), variant(&entry.value));
        return json!({ "variations": { "device": texts } });
    }
    match &entry.value {
        EntryValue::MultiVariablePlural(plurals) => {
            let substitutions: serde_json::Map<String, Value> = plurals
                .variables
                .iter()
                .map(|(name, variable)| {
                    let mut substitution = serde_json::Map::new();
                    if let Some(number) = variable.arg_num {
                        substitution.insert("argNum".to_string(), json!(number));
                    }
                    if let Some(specifier) = &variable.format_specifier {
                        substitution.insert("formatSpecifier".to_string(), json!(specifier));
                    }
                    substitution.insert(
                        "variations".to_string(),
                        json!({ "plural": plural_set_to_json(&variable.plural_set, state) }),
                    );
                    (name.clone(), Value::Object(substitution))
                })
                .collect();
            let mut localization = unit(&plurals.pattern);
            localization["substitutions"] = Value::Object(substitutions);
            localization
        }
        // Only App Shortcuts have several phrases for one text.
        EntryValue::Array(texts)
            if matches!(entry.format_ext, Some(FormatExtension::Xcstrings(_))) =>
        {
            let state = state.map(state_to_str).unwrap_or("translated");
            json!({ "stringSet": { "state": state, "values": texts } })
        }
        value => variant(value),
    }
}

/// The localizations of an entry whose value is in `locale`.
fn localizations_json(
    entry: &I18nEntry,
    locale: &str,
    source_language: &str,
) -> serde_json::Map<String, Value> {
    let mut localizations = serde_json::Map::new();
    let is_source = same_locale(locale, source_language);
    let has_text = !entry.value.is_empty();

    // The source text. One that equals the key does not need a localization.
    let plural = entry.properties.get("msgid_plural");
    if let Some(source) = entry.source.as_ref().filter(|_| !(is_source && has_text)) {
        let value = match plural {
            Some(plural) => EntryValue::Plural(PluralSet {
                one: Some(source.clone()),
                other: plural.clone(),
                ..Default::default()
            }),
            None => EntryValue::Simple(source.clone()),
        };
        if plural.is_some() || *source != entry.key {
            let source_entry = I18nEntry {
                value,
                ..Default::default()
            };
            localizations.insert(
                source_language.to_string(),
                localization_json(&source_entry),
            );
        }
    }

    // The text itself, unless there is none in this language
    let catalog = match &entry.format_ext {
        Some(FormatExtension::Xcstrings(ext)) => Some(ext),
        _ => None,
    };
    let is_missing = match catalog {
        Some(ext) => {
            ext.absent
                && (!has_text
                    || matches!(&entry.value, EntryValue::Simple(text)
                        if *text == entry.key || Some(text) == entry.source.as_ref())
                    || entry.translatable == Some(false))
        }
        None => !has_text && entry.source.is_some(),
    };
    if !is_missing {
        let current = Localization {
            value: entry.value.clone(),
            state: entry.state,
            devices: entry.device_variants.clone(),
        };
        let original = catalog.and_then(|ext| ext.localization.as_ref());
        let original = original.filter(|json| parse_localization(json).is_ok_and(|l| l == current));
        let localization = original.cloned();
        localizations.insert(
            locale.to_string(),
            localization.unwrap_or_else(|| localization_json(entry)),
        );
    }

    // The languages that were not read, as they were
    for (property, localization) in &entry.properties {
        if let Some(language) = property.strip_prefix(CATALOG_LANGUAGE) {
            if let Ok(localization) = serde_json::from_str(localization) {
                localizations.insert(language.to_string(), localization);
            }
        }
    }
    localizations
}

// ─── Parser implementation ────────────────────────────────────────────

/// Whether a JSON file is a catalog, not only one with texts about them.
pub(super) fn is_catalog(content: &[u8]) -> bool {
    let is_group_of_groups = |strings: &Value| {
        let strings = strings.as_object();
        strings.is_some_and(|strings| strings.values().all(Value::is_object))
    };
    serde_json::from_slice(content).is_ok_and(|file: Value| {
        file["sourceLanguage"].is_string() && is_group_of_groups(&file["strings"])
    })
}

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension == ".xcstrings" {
            return Confidence::Definite;
        }
        if extension == ".json" && is_catalog(content) {
            return Confidence::High;
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        parse_catalog(content, None)
    }

    fn parse_locale(&self, content: &[u8], locale: &str) -> Result<I18nResource, ParseError> {
        parse_catalog(content, Some(locale))
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: true,
            comments: true,
            source_string: true,
            translatable_flag: true,
            translation_state: true,
            device_variants: true,
            multi_variable_plurals: true,
            multiple_languages: true,
            plain_messages: true,
            ..Default::default()
        }
    }
}

// ─── Writer implementation ────────────────────────────────────────────

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        let mut root = serde_json::Map::new();

        // A file that names no language is taken for an English one.
        let or_english = |language| if language == "und" { "en" } else { language };
        let locale = or_english(translation_language(resource)?);
        let source_lang = or_english(source_language(resource));
        root.insert(
            "sourceLanguage".to_string(),
            Value::String(source_lang.to_string()),
        );

        // strings
        let mut strings = serde_json::Map::new();

        for (key, entry) in &resource.entries {
            let catalog = match &entry.format_ext {
                Some(FormatExtension::Xcstrings(ext)) => ext.clone(),
                _ => XcstringsExt::default(),
            };
            let mut string_def = catalog.other_fields;

            let comment = all_comments(entry);
            if !comment.is_empty() {
                string_def.insert("comment".to_string(), Value::String(comment));
            }
            if let Some(state) = catalog.extraction_state {
                string_def.insert("extractionState".to_string(), Value::String(state));
            }
            // Only Xcode says so of a text that is to be translated.
            let is_catalog = matches!(entry.format_ext, Some(FormatExtension::Xcstrings(_)));
            if let Some(translatable) = entry.translatable.filter(|t| !t || is_catalog) {
                string_def.insert("shouldTranslate".to_string(), Value::Bool(translatable));
            }

            let localizations = localizations_json(entry, locale, source_lang);
            if !localizations.is_empty() {
                string_def.insert("localizations".to_string(), Value::Object(localizations));
            }

            strings.insert(key.clone(), Value::Object(string_def));
        }

        root.insert("strings".to_string(), Value::Object(strings));

        // version
        let version = resource
            .metadata
            .format_ext
            .as_ref()
            .and_then(|ext| match ext {
                FormatExtension::Xcstrings(x) => x.version.as_deref(),
                _ => None,
            })
            .unwrap_or("1.0");
        root.insert("version".to_string(), Value::String(version.to_string()));

        let json = serde_json::to_string_pretty(&Value::Object(root))
            .map_err(|e| WriteError::Serialization(e.to_string()))?;

        Ok(json.into_bytes())
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }

    /// "Plural variation requires referencing the number in the string."
    fn content_warnings(&self, resource: &I18nResource) -> Vec<DataLossWarning> {
        let is_refused = |entry: &&I18nEntry| match &entry.value {
            EntryValue::Plural(set) => {
                let has_number = |text: &String| NUMBER.is_match(&text.replace("%%", ""));
                !set.texts().into_iter().any(has_number)
            }
            _ => false,
        };
        let refused = resource.entries.values().filter(is_refused);
        let keys: Vec<String> = refused.map(|entry| entry.key.clone()).collect();
        if keys.is_empty() || resource.metadata.source_format == FormatId::Xcstrings {
            return Vec::new();
        }
        vec![DataLossWarning {
            severity: WarningSeverity::Error,
            message: format!(
                "{} entries have plural forms without their number, such as %lld. \
                 Xcode does not accept them: \"{}\"",
                keys.len(),
                keys[0]
            ),
            count: keys.len(),
            affected_keys: keys,
            lost_attribute: "numbers".to_string(),
        }]
    }
}
