use super::*;
use regex::{Captures, Regex};
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::LazyLock;

pub struct Parser;
pub struct Writer;

/// Keys that are stringsdict metadata, not plural categories.
const META_KEYS: &[&str] = &["NSStringFormatSpecTypeKey", "NSStringFormatValueTypeKey"];

/// A variable in the text: `%#@files@`, or `%2$#@files@` for the second argument
static VARIABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"%(?:(\d+)\$)?#@([^@]*)@").expect("valid regex"));

/// Parse a plist Dictionary representing a single variable's plural rules.
fn parse_variable_dict(name: &str, dict: &plist::Dictionary) -> Result<PluralVariable, ParseError> {
    let format_spec_type = dict
        .get("NSStringFormatSpecTypeKey")
        .and_then(|v| v.as_string())
        .map(|s| s.to_string());

    // Validate that it's a plural rule type (the only type we support)
    if let Some(ref spec_type) = format_spec_type {
        if spec_type != "NSStringPluralRuleType" {
            return Err(ParseError::InvalidFormat(format!(
                "Unsupported NSStringFormatSpecTypeKey: {spec_type}"
            )));
        }
    }

    let format_specifier = dict
        .get("NSStringFormatValueTypeKey")
        .and_then(|v| v.as_string())
        .map(|s| s.to_string());

    let mut plural_set = PluralSet::default();

    for (key, value) in dict.iter() {
        if META_KEYS.contains(&key.as_str()) {
            continue;
        }
        let text = value.as_string().unwrap_or("").to_string();
        match key.as_str() {
            "zero" => plural_set.zero = Some(text),
            "one" => plural_set.one = Some(text),
            "two" => plural_set.two = Some(text),
            "few" => plural_set.few = Some(text),
            "many" => plural_set.many = Some(text),
            "other" => plural_set.other = text,
            _ => {
                // Unknown keys are ignored (future-proofing)
            }
        }
    }

    Ok(PluralVariable {
        name: name.to_string(),
        format_specifier,
        arg_num: None,
        plural_set,
    })
}

/// Parse a single entry dict (the value for a top-level key).
fn parse_entry_dict(key: &str, dict: &plist::Dictionary) -> Result<I18nEntry, ParseError> {
    let format_key = dict
        .get("NSStringLocalizedFormatKey")
        .and_then(|v| v.as_string())
        .ok_or_else(|| {
            ParseError::InvalidFormat(format!("Entry '{key}' missing NSStringLocalizedFormatKey"))
        })?
        .to_string();

    // The number of the argument goes to the variable, as in a String Catalog.
    let mut positions: HashMap<&str, u32> = HashMap::new();
    let mut var_names = Vec::new();
    for variable in VARIABLE.captures_iter(&format_key) {
        let name = variable.get(2).expect("group 2").as_str();
        let position = variable.get(1).and_then(|n| n.as_str().parse().ok());
        positions.extend(position.map(|position| (name, position)));
        var_names.push(name);
    }
    let pattern = VARIABLE.replace_all(&format_key, "%#@$2@").into_owned();

    // Parse all variable dicts from the entry
    let mut variables = IndexMap::new();
    for (sub_key, sub_value) in dict.iter() {
        if sub_key == "NSStringLocalizedFormatKey" {
            continue;
        }
        if let plist::Value::Dictionary(var_dict) = sub_value {
            let mut var = parse_variable_dict(sub_key, var_dict)?;
            var.arg_num = positions.get(sub_key.as_str()).copied();
            variables.insert(sub_key.to_string(), var);
        }
    }

    // Determine whether this is a single-variable plural or multi-variable plural.
    // Single-variable: format key is exactly `%#@varname@` (one variable, nothing else)
    let is_single_var =
        variables.len() == 1 && var_names.len() == 1 && pattern == format!("%#@{}@", var_names[0]);

    let mut format_ext = None;
    let value = if variables.is_empty() {
        EntryValue::Simple(format_key)
    } else if is_single_var {
        // Single variable → flatten to EntryValue::Plural
        let var = variables
            .into_values()
            .next()
            .expect("len == 1 checked above");
        let mut set = var.plural_set;
        format_ext = Some(FormatExtension::Stringsdict(StringsdictExt {
            position: var.arg_num,
            format_specifier: var.format_specifier,
            ..Default::default()
        }));
        // Without the variable, the texts have to say which argument is the number.
        if let Some(position) = var.arg_num.filter(|position| *position > 1) {
            for text in set.texts_mut() {
                *text = with_positions(text, position);
            }
        }
        EntryValue::Plural(set)
    } else {
        // Multi-variable → EntryValue::MultiVariablePlural
        EntryValue::MultiVariablePlural(MultiVariablePlural { pattern, variables })
    };

    Ok(I18nEntry {
        key: key.to_string(),
        value,
        format_ext,
        ..Default::default()
    })
}

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension == ".stringsdict" {
            return Confidence::Definite;
        }
        if extension == ".plist" || extension == ".xml" {
            if let Ok(s) = std::str::from_utf8(content) {
                if s.contains("NSStringLocalizedFormatKey") {
                    return Confidence::Definite;
                }
            }
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        let plist_value = plist::Value::from_reader_xml(Cursor::new(xml_lines(content)))
            .map_err(|e| ParseError::Xml(format!("Failed to parse plist XML: {e}")))?;

        let root_dict = plist_value.as_dictionary().ok_or_else(|| {
            ParseError::InvalidFormat("Root plist value is not a dictionary".to_string())
        })?;

        let mut entries = IndexMap::new();

        for (key, value) in root_dict.iter() {
            match value {
                plist::Value::Dictionary(entry_dict) => {
                    let entry = parse_entry_dict(key, entry_dict)?;
                    entries.insert(key.to_string(), entry);
                }
                _ => {
                    return Err(ParseError::InvalidFormat(format!(
                        "Expected dictionary for key '{}', got {:?}",
                        key,
                        value.as_string().unwrap_or("<non-string>")
                    )));
                }
            }
        }

        // All that is in an entry is about its text.
        let comments = plist_comments(&xml_lines(content)).into_iter();
        let comments = comments.map(|(key, text)| {
            let names = split_key(&key).into_iter();
            (names.take(1).collect(), text)
        });
        attach_comments(&mut entries, comments.collect(), CommentRole::General);

        Ok(I18nResource {
            metadata: ResourceMetadata {
                source_format: FormatId::Stringsdict,
                ..Default::default()
            },
            entries,
        })
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: true,
            arrays: false,
            comments: false,
            context: false,
            source_string: false,
            translatable_flag: false,
            translation_state: false,
            max_width: false,
            device_variants: false,
            select_gender: false,
            nested_keys: false,
            inline_markup: false,
            alternatives: false,
            source_references: false,
            custom_properties: false,
            multi_variable_plurals: true,
            plain_messages: true,
            ..Default::default()
        }
    }
}

// ─── Writer ───────────────────────────────────────────────────────────────────

/// Write a PluralVariable into a plist Dictionary.
fn write_variable_dict(var: &PluralVariable) -> plist::Dictionary {
    let specifier = var.format_specifier.as_deref().unwrap_or("d");
    // A String Catalog calls the number of the variable `%arg`.
    let argument = match var.arg_num {
        Some(position) => format!("%{position}${specifier}"),
        None => format!("%{specifier}"),
    };
    let set = &var.plural_set;
    let forms = [
        ("zero", set.zero.as_ref()),
        ("one", set.one.as_ref()),
        ("two", set.two.as_ref()),
        ("few", set.few.as_ref()),
        ("many", set.many.as_ref()),
        ("other", Some(&set.other)),
    ];
    let mut dict = plist::Dictionary::new();
    dict.insert(
        "NSStringFormatSpecTypeKey".to_string(),
        "NSStringPluralRuleType".into(),
    );
    dict.insert("NSStringFormatValueTypeKey".to_string(), specifier.into());
    for (name, text) in forms {
        if let Some(text) = text {
            dict.insert(name.to_string(), text.replace("%arg", &argument).into());
        }
    }
    dict
}

/// Name the variable after the key where Foundation can read that. With a dot, a
/// space or a letter like "ö" in the name it shows the raw format, or crashes.
fn derive_var_name(key: &str) -> String {
    let readable = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if !key.is_empty() && key.chars().all(readable) {
        key.to_string()
    } else {
        "value".to_string()
    }
}

/// The placeholder for a number that Xcode finds in a plural text
pub(super) static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"%(?:\d+\$)?[-+0#']*\d*(?:\.\d+)?((?:hh|h|ll|l|q|z|t|j)?[diouxXfFeEgGaA])")
        .expect("valid regex")
});

/// Any placeholder with its position and its type, and `%%`, which is none
static ARGUMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"%%|%(?:(\d+)\$)?[-+0#']*\d*(?:\.\d+)?((?:hh|h|ll|l|q|z|t|j)?[@a-zA-Z])")
        .expect("valid regex")
});

/// Which argument is the number, and its type: 2 and `lld` for `%@ has %lld
/// files`. Without a number, `%@` means that it is passed as an object.
fn number_argument(set: &PluralSet) -> (u32, String) {
    let forms = [&set.zero, &set.one, &set.two, &set.few, &set.many];
    let texts = std::iter::once(&set.other).chain(forms.into_iter().flatten());
    let is_object = |argument: &Captures| argument.get(2).is_some_and(|t| t.as_str() == "@");
    let has_position = |argument: &Captures| argument.get(1).is_some();
    let find = |is_wanted: &dyn Fn(&Captures) -> bool| {
        texts.clone().find_map(|text| {
            let arguments = ARGUMENT.captures_iter(text).filter(|a| &a[0] != "%%");
            let (i, found) = arguments.enumerate().find(|(_, a)| is_wanted(a))?;
            let position = found.get(1).and_then(|n| n.as_str().parse().ok());
            let position = position.or(u32::try_from(i + 1).ok())?;
            Some((position, found[2].to_string()))
        })
    };
    // One form can leave the position to the others.
    let kinds: [&dyn Fn(&Captures) -> bool; 3] = [&is_count, &is_number, &is_object];
    let mut found = kinds.into_iter().filter_map(|is_kind| {
        let positioned = find(&|argument| is_kind(argument) && has_position(argument));
        positioned.or_else(|| find(is_kind))
    });
    found.next().unwrap_or_else(|| (1, "d".to_string()))
}

fn is_number(argument: &Captures) -> bool {
    NUMBER.is_match(&argument[0])
}

/// "%1$.1f MB in %2$d files" is about the files: a count is a whole number.
fn is_count(argument: &Captures) -> bool {
    is_number(argument) && argument[0].ends_with(['d', 'i', 'u', 'o', 'x', 'X'])
}

/// Give every placeholder its position, where the number is not the first one.
fn with_positions(text: &str, number: u32) -> String {
    let mut others = (1..).filter(|position| *position != number);
    let has_count = ARGUMENT.captures_iter(text).any(|a| is_count(&a));
    let mut has_number = false;
    let add = |argument: &Captures| {
        let whole = &argument[0];
        if whole == "%%" || argument.get(1).is_some() {
            return whole.to_string();
        }
        let is_number = if has_count { is_count } else { is_number };
        let is_the_number = is_number(argument) && !has_number;
        has_number |= is_the_number;
        let position = match is_the_number {
            true => number,
            false => others.next().expect("numbers do not end"),
        };
        format!("%{position}${}", &whole[1..])
    };
    ARGUMENT.replace_all(text, add).into_owned()
}

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        let mut root = plist::Dictionary::new();

        for (key, entry) in &resource.entries {
            let entry_dict = match &entry.value {
                EntryValue::Plural(plural_set) => {
                    // Single-variable plural → reconstruct stringsdict structure
                    let var_name = derive_var_name(key);
                    let (mut position, mut format_specifier) = number_argument(plural_set);
                    if let Some(FormatExtension::Stringsdict(ext)) = &entry.format_ext {
                        position = ext.position.unwrap_or(1);
                        format_specifier = ext.format_specifier.clone().unwrap_or(format_specifier);
                    }
                    let mut plural_set = plural_set.clone();
                    let mut key = format!("%#@{var_name}@");
                    if position > 1 {
                        key = format!("%{position}$#@{var_name}@");
                        for text in plural_set.texts_mut() {
                            *text = with_positions(text, position);
                        }
                    }

                    let var = PluralVariable {
                        name: var_name.clone(),
                        format_specifier: Some(format_specifier),
                        arg_num: None,
                        plural_set,
                    };

                    let mut dict = plist::Dictionary::new();
                    dict.insert(
                        "NSStringLocalizedFormatKey".to_string(),
                        plist::Value::String(key),
                    );
                    dict.insert(
                        var_name,
                        plist::Value::Dictionary(write_variable_dict(&var)),
                    );
                    dict
                }
                EntryValue::MultiVariablePlural(mvp) => {
                    let add_position = |variable: &Captures| {
                        let name = &variable[2];
                        match mvp.variables.get(name).and_then(|v| v.arg_num) {
                            Some(position) => format!("%{position}$#@{name}@"),
                            None => variable[0].to_string(),
                        }
                    };
                    let key = VARIABLE.replace_all(&mvp.pattern, add_position);
                    let mut dict = plist::Dictionary::new();
                    dict.insert(
                        "NSStringLocalizedFormatKey".to_string(),
                        plist::Value::String(key.into_owned()),
                    );
                    for (var_name, var) in &mvp.variables {
                        dict.insert(
                            var_name.clone(),
                            plist::Value::Dictionary(write_variable_dict(var)),
                        );
                    }
                    dict
                }
                EntryValue::Simple(text) => {
                    // Simple strings get wrapped: format key is just the text
                    // (no variable references needed)
                    let mut dict = plist::Dictionary::new();
                    dict.insert(
                        "NSStringLocalizedFormatKey".to_string(),
                        plist::Value::String(text.clone()),
                    );
                    dict
                }
                _ => {
                    eprintln!(
                        "Warning: skipping entry '{key}' with unsupported value type for stringsdict"
                    );
                    continue;
                }
            };

            root.insert(xml_key(key), plist::Value::Dictionary(entry_dict));
        }

        let plist_value = plist::Value::Dictionary(root);
        let mut buf = Vec::new();
        plist_value
            .to_writer_xml(&mut buf)
            .map_err(|e| WriteError::Serialization(format!("Failed to write plist XML: {e}")))?;

        finish_xml(buf)
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extract_variable_names(pattern: &str) -> Vec<String> {
        let variables = VARIABLE.captures_iter(pattern);
        variables.map(|variable| variable[2].to_string()).collect()
    }

    #[test]
    fn test_extract_variable_names_single() {
        let names = extract_variable_names("%#@items@");
        assert_eq!(names, vec!["items"]);
    }

    #[test]
    fn test_extract_variable_names_multi() {
        let names = extract_variable_names("%#@files@ in %#@folders@");
        assert_eq!(names, vec!["files", "folders"]);
    }

    #[test]
    fn test_extract_variable_names_none() {
        let names = extract_variable_names("Hello world");
        assert!(names.is_empty());
    }

    #[test]
    fn test_extract_variable_names_with_text_around() {
        let names = extract_variable_names("You have %#@count@ new %#@type@.");
        assert_eq!(names, vec!["count", "type"]);
    }

    #[test]
    fn test_infer_format_specifier_integer() {
        let ps = PluralSet {
            one: Some("%d item".to_string()),
            other: "%d items".to_string(),
            ..Default::default()
        };
        assert_eq!(number_argument(&ps).1, "d");
    }

    #[test]
    fn test_infer_format_specifier_long_long() {
        let ps = PluralSet {
            one: Some("%lld item".to_string()),
            other: "%lld items".to_string(),
            ..Default::default()
        };
        assert_eq!(number_argument(&ps).1, "lld");
    }

    #[test]
    fn test_infer_format_specifier_string() {
        let ps = PluralSet {
            other: "Hello %@".to_string(),
            ..Default::default()
        };
        // %@ is Obj-C string format
        assert_eq!(number_argument(&ps).1, "@");
    }

    #[test]
    fn test_infer_format_specifier_default() {
        let ps = PluralSet {
            other: "No format here".to_string(),
            ..Default::default()
        };
        assert_eq!(number_argument(&ps).1, "d");
    }

    #[test]
    fn test_detect_stringsdict_extension() {
        let parser = Parser;
        assert_eq!(parser.detect(".stringsdict", b""), Confidence::Definite);
    }

    #[test]
    fn test_detect_plist_with_content() {
        let parser = Parser;
        let content = b"<plist><dict><key>NSStringLocalizedFormatKey</key></dict></plist>";
        assert_eq!(parser.detect(".plist", content), Confidence::Definite);
    }

    #[test]
    fn test_detect_unrelated() {
        let parser = Parser;
        assert_eq!(parser.detect(".json", b"{}"), Confidence::None);
    }
}
