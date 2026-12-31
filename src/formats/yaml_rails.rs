use super::*;
use regex::Regex;
use std::sync::LazyLock;

pub struct Parser;
pub struct Writer;

/// CLDR plural categories recognized by Rails i18n
const PLURAL_KEYS: &[&str] = &["zero", "one", "two", "few", "many", "other"];

/// Check if all keys in a YAML mapping are plural categories
fn is_plural_mapping(mapping: &serde_yaml::Mapping) -> bool {
    if mapping.is_empty() {
        return false;
    }
    // Must have "other" key and all keys must be plural categories
    let has_other = mapping.iter().any(|(k, _)| k.as_str() == Some("other"));
    if !has_other {
        return false;
    }
    mapping.iter().all(|(k, v)| {
        if let Some(key_str) = k.as_str() {
            PLURAL_KEYS.contains(&key_str) && is_leaf_value(v)
        } else {
            false
        }
    })
}

/// Check if a YAML value is a leaf (string, number, bool, null) — not a mapping or sequence
fn is_leaf_value(value: &serde_yaml::Value) -> bool {
    matches!(
        value,
        serde_yaml::Value::String(_)
            | serde_yaml::Value::Number(_)
            | serde_yaml::Value::Bool(_)
            | serde_yaml::Value::Null
    )
}

/// Convert a serde_yaml::Value to a string representation
fn value_to_string(value: &serde_yaml::Value) -> String {
    match value {
        serde_yaml::Value::String(s) => s.clone(),
        serde_yaml::Value::Number(n) => n.to_string(),
        serde_yaml::Value::Bool(b) => b.to_string(),
        serde_yaml::Value::Null => String::new(),
        _ => String::new(),
    }
}

static RE_YAML_PLACEHOLDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"%\{([^}]+)\}").expect("valid regex pattern"));

/// Extract %{name} style placeholders from a string
fn extract_placeholders(text: &str) -> Vec<Placeholder> {
    RE_YAML_PLACEHOLDER
        .captures_iter(text)
        .enumerate()
        .map(|(i, cap)| {
            let name = cap
                .get(1)
                .expect("regex group 1 always captures")
                .as_str()
                .to_string();
            let original = cap
                .get(0)
                .expect("regex group 0 always captures")
                .as_str()
                .to_string();
            Placeholder {
                name,
                original_syntax: original,
                placeholder_type: None,
                position: Some(i),
                example: None,
                description: None,
                format: None,
                optional_parameters: None,
            }
        })
        .collect()
}

/// Recursively flatten a YAML mapping into IR entries.
/// `prefix` is the dot-separated key prefix (excluding the locale root).
fn flatten_yaml(
    mapping: &serde_yaml::Mapping,
    prefix: &str,
    entries: &mut IndexMap<String, I18nEntry>,
) {
    for (key, value) in mapping {
        let Some(key_str) = yaml_key(key) else {
            continue;
        };

        let full_key = join_key(prefix, &key_str);

        match value {
            serde_yaml::Value::Mapping(child_map) => {
                if is_plural_mapping(child_map) {
                    // This is a plural group — create a PluralSet entry
                    let mut plural_set = PluralSet::default();
                    let mut all_placeholders = Vec::new();

                    for (pk, pv) in child_map {
                        if let Some(pk_str) = pk.as_str() {
                            let val = value_to_string(pv);
                            let mut phs = extract_placeholders(&val);
                            all_placeholders.append(&mut phs);
                            match pk_str {
                                "zero" => plural_set.zero = Some(val),
                                "one" => plural_set.one = Some(val),
                                "two" => plural_set.two = Some(val),
                                "few" => plural_set.few = Some(val),
                                "many" => plural_set.many = Some(val),
                                "other" => plural_set.other = val,
                                _ => {}
                            }
                        }
                    }

                    // Deduplicate placeholders by name
                    let mut seen = std::collections::HashSet::new();
                    all_placeholders.retain(|p| seen.insert(p.name.clone()));

                    entries.insert(
                        full_key.clone(),
                        I18nEntry {
                            key: full_key,
                            value: EntryValue::Plural(plural_set),
                            placeholders: all_placeholders,
                            ..Default::default()
                        },
                    );
                } else {
                    // Recurse into nested mapping
                    flatten_yaml(child_map, &full_key, entries);
                }
            }
            // A list of more than texts: each item gets a key of its own.
            serde_yaml::Value::Sequence(seq) if !seq.iter().all(is_leaf_value) => {
                let items = seq.iter().enumerate();
                let group = items.map(|(i, item)| (position_name(i).into(), item.clone()));
                flatten_yaml(&group.collect(), &full_key, entries);
            }
            serde_yaml::Value::Sequence(seq) => {
                // Convert YAML arrays to EntryValue::Array
                let items: Vec<String> = seq.iter().map(value_to_string).collect();
                entries.insert(
                    full_key.clone(),
                    I18nEntry {
                        key: full_key,
                        value: EntryValue::Array(items),
                        ..Default::default()
                    },
                );
            }
            _ => {
                // Leaf value → Simple entry
                let text = value_to_string(value);
                let placeholders = extract_placeholders(&text);
                entries.insert(
                    full_key.clone(),
                    I18nEntry {
                        key: full_key,
                        value: EntryValue::Simple(text),
                        placeholders,
                        ..Default::default()
                    },
                );
            }
        }
    }
}

/// Reconstruct nested YAML structure from the entries.
fn unflatten_to_yaml(resource: &I18nResource) -> serde_yaml::Value {
    let mut root = serde_yaml::Mapping::new();

    for (key, entry) in to_nested(resource) {
        insert_nested(&mut root, &split_key(&key), &entry.value);
    }

    restore_lists(serde_yaml::Value::Mapping(root))
}

/// Insert a value into a nested YAML mapping at the given key path.
fn insert_nested(mapping: &mut serde_yaml::Mapping, parts: &[String], value: &EntryValue) {
    if parts.is_empty() {
        return;
    }

    let key = yaml_string(&parts[0]);

    if parts.len() == 1 {
        // Leaf — insert the value
        let yaml_value = entry_value_to_yaml(value);
        mapping.insert(key, yaml_value);
    } else {
        // Intermediate — ensure a mapping exists and recurse
        let child = mapping
            .entry(key)
            .or_insert_with(|| serde_yaml::Value::Mapping(serde_yaml::Mapping::new()));

        if let serde_yaml::Value::Mapping(ref mut child_map) = child {
            insert_nested(child_map, &parts[1..], value);
        }
    }
}

/// Convert an IR EntryValue to a serde_yaml::Value
fn entry_value_to_yaml(value: &EntryValue) -> serde_yaml::Value {
    match value {
        EntryValue::Simple(s) => yaml_string(s),
        EntryValue::Plural(plural_set) => {
            let mut m = serde_yaml::Mapping::new();
            if let Some(ref zero) = plural_set.zero {
                m.insert(yaml_string("zero"), yaml_string(zero));
            }
            if let Some(ref one) = plural_set.one {
                m.insert(yaml_string("one"), yaml_string(one));
            }
            if let Some(ref two) = plural_set.two {
                m.insert(yaml_string("two"), yaml_string(two));
            }
            if let Some(ref few) = plural_set.few {
                m.insert(yaml_string("few"), yaml_string(few));
            }
            if let Some(ref many) = plural_set.many {
                m.insert(yaml_string("many"), yaml_string(many));
            }
            m.insert(yaml_string("other"), yaml_string(&plural_set.other));
            serde_yaml::Value::Mapping(m)
        }
        EntryValue::Array(items) => {
            let seq: Vec<serde_yaml::Value> = items.iter().map(|s| yaml_string(s)).collect();
            serde_yaml::Value::Sequence(seq)
        }
        EntryValue::Select(ss) => yaml_string(
            ss.cases
                .get("other")
                .map(String::as_str)
                .unwrap_or_default(),
        ),
        EntryValue::MultiVariablePlural(mvp) => yaml_string(&mvp.pattern),
    }
}

/// Whether a line of YAML is at the start of a group that is in no other one
fn is_outer_name(line: &&str) -> bool {
    let is_mark = ["---", "..."].contains(&line.trim_end());
    !line.trim_end().is_empty() && !line.starts_with([' ', '\t', '#', '%']) && !is_mark
}

/// Whether all texts are in one group with the name of a language.
pub(super) fn is_rails(text: &str) -> bool {
    let mut names = text.lines().filter(is_outer_name);
    let Some((name, rest)) = names.next().and_then(|line| line.split_once(':')) else {
        return false;
    };
    let is_group = matches!(rest.trim_start().chars().next(), None | Some('#' | '{'));
    is_group && is_locale_code(name.trim_matches(['"', '\''])) && names.next().is_none()
}

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension == ".yml" || extension == ".yaml" {
            if let Ok(s) = std::str::from_utf8(content) {
                if is_rails(s) {
                    return Confidence::High;
                }
            }
            return Confidence::Low;
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        let text = std::str::from_utf8(content)
            .map_err(|e| ParseError::InvalidFormat(format!("Invalid UTF-8: {e}")))?;

        let yaml_value = read_yaml(text)?;

        let root_mapping = yaml_value
            .as_mapping()
            .ok_or_else(|| ParseError::Yaml("Expected a YAML mapping at root".to_string()))?;

        // Rails convention: exactly one top-level key which is the locale code
        if root_mapping.len() != 1 {
            return Err(ParseError::Yaml(format!(
                "Expected exactly one top-level locale key, found {}",
                root_mapping.len()
            )));
        }

        let (locale_key, locale_value) =
            root_mapping.iter().next().expect("len == 1 checked above");
        let locale = locale_key
            .as_str()
            .ok_or_else(|| ParseError::Yaml("Locale key must be a string".to_string()))?
            .to_string();

        let translations_mapping = locale_value
            .as_mapping()
            .ok_or_else(|| ParseError::Yaml("Locale value must be a mapping".to_string()))?;

        let mut entries = IndexMap::new();
        flatten_yaml(translations_mapping, "", &mut entries);
        // What is above the language is about the file.
        let mut lines = text.split_inclusive('\n');
        if lines.any(|line| is_outer_name(&line)) {
            let texts: String = lines.collect();
            attach_comments(&mut entries, yaml_comments(&texts), CommentRole::General);
        }

        Ok(I18nResource {
            metadata: ResourceMetadata {
                source_format: FormatId::YamlRails,
                locale: Some(locale),
                format_ext: Some(FormatExtension::YamlRails(YamlRailsExt {})),
                ..Default::default()
            },
            entries: from_nested(entries),
        })
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: true,
            arrays: true,
            comments: false,
            context: false,
            source_string: false,
            translatable_flag: false,
            translation_state: false,
            max_width: false,
            device_variants: false,
            select_gender: false,
            nested_keys: true,
            inline_markup: false,
            alternatives: false,
            source_references: false,
            custom_properties: false,
            nests_keys: true,
            dots_nest: true,
            plain_messages: true,
            ..Default::default()
        }
    }
}

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        let locale = resource.metadata.locale.as_deref().unwrap_or("en");

        // Wrap in locale root key
        let mut root = serde_yaml::Mapping::new();
        root.insert(yaml_string(locale), unflatten_to_yaml(resource));

        write_yaml(root)
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::{FormatParser, FormatWriter};

    #[test]
    fn test_detect_yml_with_locale() {
        let parser = Parser;
        let content = b"en:\n  greeting: Hello\n";
        assert_eq!(parser.detect(".yml", content), Confidence::High);
    }

    #[test]
    fn test_detect_yaml_with_locale() {
        let parser = Parser;
        let content = b"ja:\n  greeting: Hello\n";
        assert_eq!(parser.detect(".yaml", content), Confidence::High);
    }

    #[test]
    fn test_detect_yml_without_locale() {
        let parser = Parser;
        let content = b"some_key:\n  value: test\n";
        assert_eq!(parser.detect(".yml", content), Confidence::Low);
    }

    #[test]
    fn test_detect_non_yaml() {
        let parser = Parser;
        let content = b"en:\n  greeting: Hello\n";
        assert_eq!(parser.detect(".json", content), Confidence::None);
    }

    #[test]
    fn test_parse_simple() {
        let parser = Parser;
        let content = b"en:\n  greeting: Hello\n  farewell: Goodbye\n";
        let resource = parser.parse(content).unwrap();

        assert_eq!(resource.metadata.locale, Some("en".to_string()));
        assert_eq!(resource.metadata.source_format, FormatId::YamlRails);
        assert_eq!(resource.entries.len(), 2);

        let greeting = &resource.entries["greeting"];
        assert_eq!(greeting.value, EntryValue::Simple("Hello".to_string()));

        let farewell = &resource.entries["farewell"];
        assert_eq!(farewell.value, EntryValue::Simple("Goodbye".to_string()));
    }

    #[test]
    fn test_parse_nested() {
        let parser = Parser;
        let content = b"en:\n  common:\n    greeting: Hello\n    farewell: Goodbye\n";
        let resource = parser.parse(content).unwrap();

        assert_eq!(resource.entries.len(), 2);
        assert_eq!(
            resource.entries["common.greeting"].value,
            EntryValue::Simple("Hello".to_string())
        );
        assert_eq!(
            resource.entries["common.farewell"].value,
            EntryValue::Simple("Goodbye".to_string())
        );
    }

    #[test]
    fn test_parse_plurals() {
        let parser = Parser;
        let content = b"en:\n  items:\n    one: one item\n    other: \"%{count} items\"\n";
        let resource = parser.parse(content).unwrap();

        assert_eq!(resource.entries.len(), 1);
        match &resource.entries["items"].value {
            EntryValue::Plural(ps) => {
                assert_eq!(ps.one, Some("one item".to_string()));
                assert_eq!(ps.other, "%{count} items".to_string());
            }
            other => panic!("Expected Plural, got {other:?}"),
        }
    }

    #[test]
    fn test_parse_interpolation() {
        let parser = Parser;
        let content = b"en:\n  greeting: \"Hello, %{name}!\"\n";
        let resource = parser.parse(content).unwrap();

        let entry = &resource.entries["greeting"];
        assert_eq!(entry.placeholders.len(), 1);
        assert_eq!(entry.placeholders[0].name, "name");
        assert_eq!(entry.placeholders[0].original_syntax, "%{name}");
    }

    #[test]
    fn test_write_simple() {
        let writer = Writer;
        let mut entries = IndexMap::new();
        entries.insert(
            "greeting".to_string(),
            I18nEntry {
                key: "greeting".to_string(),
                value: EntryValue::Simple("Hello".to_string()),
                ..Default::default()
            },
        );

        let resource = I18nResource {
            metadata: ResourceMetadata {
                source_format: FormatId::YamlRails,
                locale: Some("en".to_string()),
                ..Default::default()
            },
            entries,
        };

        let output = writer.write(&resource).unwrap();
        let text = std::str::from_utf8(&output).unwrap();
        assert!(text.contains("en:"));
        assert!(text.contains("greeting: Hello"));
    }

    #[test]
    fn test_roundtrip_simple() {
        let parser = Parser;
        let writer = Writer;
        let input = b"en:\n  greeting: Hello\n  farewell: Goodbye\n";
        let resource = parser.parse(input).unwrap();
        let output = writer.write(&resource).unwrap();
        let resource2 = parser.parse(&output).unwrap();

        assert_eq!(resource.metadata.locale, resource2.metadata.locale);
        assert_eq!(resource.entries.len(), resource2.entries.len());
        for (key, entry) in &resource.entries {
            assert_eq!(entry.value, resource2.entries[key].value);
        }
    }

    #[test]
    fn test_is_plural_mapping() {
        // Valid plural mapping
        let mut m = serde_yaml::Mapping::new();
        m.insert(
            serde_yaml::Value::String("one".to_string()),
            serde_yaml::Value::String("one item".to_string()),
        );
        m.insert(
            serde_yaml::Value::String("other".to_string()),
            serde_yaml::Value::String("%{count} items".to_string()),
        );
        assert!(is_plural_mapping(&m));

        // Missing "other" — not plural
        let mut m2 = serde_yaml::Mapping::new();
        m2.insert(
            serde_yaml::Value::String("one".to_string()),
            serde_yaml::Value::String("one item".to_string()),
        );
        assert!(!is_plural_mapping(&m2));

        // Non-plural keys — not plural
        let mut m3 = serde_yaml::Mapping::new();
        m3.insert(
            serde_yaml::Value::String("title".to_string()),
            serde_yaml::Value::String("Title".to_string()),
        );
        m3.insert(
            serde_yaml::Value::String("other".to_string()),
            serde_yaml::Value::String("other".to_string()),
        );
        assert!(!is_plural_mapping(&m3));
    }

    #[test]
    fn test_plural_with_nested_mapping_not_detected() {
        // If "other" value is a mapping, it should not be detected as plural
        let mut m = serde_yaml::Mapping::new();
        m.insert(
            serde_yaml::Value::String("one".to_string()),
            serde_yaml::Value::String("one item".to_string()),
        );
        let mut nested = serde_yaml::Mapping::new();
        nested.insert(
            serde_yaml::Value::String("key".to_string()),
            serde_yaml::Value::String("val".to_string()),
        );
        m.insert(
            serde_yaml::Value::String("other".to_string()),
            serde_yaml::Value::Mapping(nested),
        );
        assert!(!is_plural_mapping(&m));
    }

    #[test]
    fn test_extract_placeholders() {
        let phs = extract_placeholders("Hello, %{name}! You have %{count} items.");
        assert_eq!(phs.len(), 2);
        assert_eq!(phs[0].name, "name");
        assert_eq!(phs[1].name, "count");
    }

    #[test]
    fn test_extract_no_placeholders() {
        let phs = extract_placeholders("Hello, world!");
        assert!(phs.is_empty());
    }
}
