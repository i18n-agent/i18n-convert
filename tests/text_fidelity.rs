//! Every format must give back the text it was given. Each test runs over the
//! whole registry, so a format added later is covered without a new test.

use i18n_convert::convert::{check_conversion, prepare};
use i18n_convert::formats::{FormatEntry, FormatRegistry};
use i18n_convert::ir::*;
use indexmap::IndexMap;

/// Documents, not key/value files: they have no place for an arbitrary key.
const DOCUMENTS: &[&str] = &["srt", "markdown", "plain-text"];

const TEXTS: &[&str] = &[
    "Don't stop",
    "Say \"hi\"",
    "C:\\temp\\new",
    "Line one\nLine two",
    "Tab\there",
    "@home",
    "?why",
    "  two  spaces  ",
    "Fish & chips <now>",
    "no",
    "Yes",
    "on",
    "~",
    "null",
    "0123",
    "1.50",
    "12:30",
    "Note: read",
    "# not a comment",
    "a; b = c",
    "100% of %s",
    "{name} and {{x}}",
    "$HOME ${x}",
    "- item",
    "[a, b]",
    "{a: b}",
    "`code`",
    "one | two",
    "\\u0041",
    "caf\u{e9}\u{a0}!",
    "\u{65e5}\u{672c}\u{3000}\u{8a9e} \u{1f600}",
    "a,b",
    "'quoted'",
    "ends with \\",
    "*/ // <!-- -->",
    "Windows\r\nline",
    "separator\u{2028}here",
    "1,5",
    "1,000",
    ":symbol\u{3000}",
    "H<sub>2</sub>O <g id=\"1\">x</g>",
    "Bonjour\u{a0}! 5\u{202f}\u{20ac}",
    "_x0041_ and _x005F_",
    "%arg",
];

fn text_formats(registry: &FormatRegistry) -> Vec<&str> {
    registry
        .list()
        .iter()
        .map(|f| f.id)
        .filter(|id| !DOCUMENTS.contains(id))
        .collect()
}

fn resource(entries: impl IntoIterator<Item = I18nEntry>) -> I18nResource {
    I18nResource {
        metadata: ResourceMetadata {
            source_format: FormatId::JsonStructured,
            locale: Some("en".into()),
            source_locale: Some("en".into()),
            ..Default::default()
        },
        entries: entries.into_iter().map(|e| (e.key.clone(), e)).collect(),
    }
}

fn entry(key: &str, text: &str) -> I18nEntry {
    I18nEntry {
        key: key.into(),
        value: EntryValue::Simple(text.into()),
        ..Default::default()
    }
}

/// Names some formats cannot hold. Their writers warn about them.
fn is_rejected(format: &FormatEntry, key: &str, original: &I18nResource) -> bool {
    format
        .writer
        .content_warnings(original)
        .iter()
        .any(|w| w.lost_attribute == "names" && w.affected_keys.iter().any(|k| k == key))
}

/// Write `original` in every format, read it back, and collect what changed.
fn report(original: &I18nResource) -> Vec<String> {
    let registry = FormatRegistry::new();
    let mut failures = Vec::new();
    for id in text_formats(&registry) {
        let format = registry.get(id).unwrap();
        let bytes = match format.writer.write(original) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{id}: write failed: {e}"));
                continue;
            }
        };
        let back = match format.parser.parse(&bytes) {
            Ok(r) => r,
            Err(e) => {
                failures.push(format!("{id}: cannot read its own output: {e}"));
                continue;
            }
        };
        for (key, entry) in &original.entries {
            // INI has no agreed way to keep spaces at the ends of a value.
            let padded = matches!(&entry.value, EntryValue::Simple(s) if s.trim() != s);
            if is_rejected(format, key, original) || (id == "ini" && padded) {
                continue;
            }
            match back.entries.get(key) {
                None => failures.push(format!("{id}: key {key:?} is gone")),
                Some(b) if b.value != entry.value => failures.push(format!(
                    "{id}: {key:?} was {:?}, came back as {:?}",
                    entry.value, b.value
                )),
                _ => {}
            }
        }
        for key in back.entries.keys() {
            let names_warned = !format.writer.content_warnings(original).is_empty();
            if !original.entries.contains_key(key) && !names_warned {
                failures.push(format!("{id}: invented key {key:?}"));
            }
        }
    }
    failures
}

fn assert_kept(original: &I18nResource) {
    let failures = report(original);
    assert!(
        failures.is_empty(),
        "{} problems:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn texts_survive_every_format() {
    assert_kept(&resource(
        TEXTS
            .iter()
            .enumerate()
            .map(|(i, t)| entry(&format!("key_{i:02}"), t)),
    ));
}

#[test]
fn keys_survive_every_format() {
    // Whole sentences are normal keys in gettext and Apple files.
    let keys = [
        "Don't have an account?",
        "Say \"hi\"",
        "a = b",
        "Total: %d",
        "# hash",
        "! bang",
        "C:\\dir",
        "%@ items",
        "\u{e9}t\u{e9}",
        "yes",
        "no",
        "null",
        "Fish & <chips>",
        "- dash",
        "key;semi",
        "*star",
        "@at",
        "a, b",
        "{x}",
    ];
    assert_kept(&resource(keys.iter().map(|k| entry(k, "text"))));
}

#[test]
fn comments_never_change_the_texts() {
    let comments = [
        "plain note",
        "don't touch",
        "a -- b",
        "a --- b",
        "php ?> html",
        "ends with -",
        "x */ y",
        "line one\nline_two = 2",
        "line one\n\"k\" = \"v\";",
        "windows\r\nline",
        "</note> & <b>",
        "--> <x>",
        "ends with \\",
    ];
    assert_kept(&resource(comments.iter().enumerate().map(|(i, c)| {
        I18nEntry {
            comments: vec![Comment {
                text: c.to_string(),
                role: CommentRole::General,
                priority: None,
                annotates: None,
            }],
            ..entry(&format!("key_{i:02}"), &format!("text {i:02}"))
        }
    })));
}

#[test]
fn all_comments_are_kept() {
    let comment = |text: &str| Comment {
        text: text.into(),
        role: CommentRole::Developer,
        priority: None,
        annotates: None,
    };
    let original = resource([I18nEntry {
        comments: vec![comment("FIRST"), comment("SECOND")],
        ..entry("key", "text")
    }]);
    let mut failures = Vec::new();
    for format in FormatRegistry::new().list() {
        if !format.writer.capabilities().comments {
            continue;
        }
        let bytes = format.writer.write(&original).unwrap();
        let back = format!("{:?}", format.parser.parse(&bytes).unwrap());
        if !(back.contains("FIRST") && back.contains("SECOND")) {
            failures.push(format!(
                "{}: {}",
                format.id,
                String::from_utf8_lossy(&bytes)
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn plural_texts_are_escaped_like_plain_texts() {
    let text = "%d: don't \"stop\" & C:\\x\n@home";
    let plural = |s: &str| PluralSet {
        one: Some(format!("1 {s}")),
        other: s.to_string(),
        ..Default::default()
    };
    let original = resource([I18nEntry {
        key: "items".into(),
        value: EntryValue::Plural(plural(text)),
        ..Default::default()
    }]);
    let registry = FormatRegistry::new();
    let mut failures = Vec::new();
    for id in text_formats(&registry) {
        let format = registry.get(id).unwrap();
        // An ARB text is an ICU message, and stays one when it is read.
        if !format.writer.capabilities().plurals || id == "arb" {
            continue;
        }
        let bytes = format.writer.write(&original).unwrap();
        let back = match format.parser.parse(&bytes) {
            Ok(r) => r.entries,
            Err(e) => {
                failures.push(format!("{id}: cannot read its own output: {e}"));
                continue;
            }
        };
        let forms = back.get("items").map(|e| e.value.clone());
        match forms {
            Some(EntryValue::Plural(p))
                if p.one.as_deref() == Some(&format!("1 {text}")) && p.other == text => {}
            other => failures.push(format!(
                "{id}: came back as {other:?} from {}",
                String::from_utf8_lossy(&bytes)
            )),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn array_items_are_escaped_like_plain_texts() {
    let items = vec!["don't".to_string(), "a, b".into(), " \"x\" & <y>".into()];
    let original = resource([I18nEntry {
        key: "list".into(),
        value: EntryValue::Array(items.clone()),
        ..Default::default()
    }]);
    let registry = FormatRegistry::new();
    let mut failures = Vec::new();
    for id in text_formats(&registry) {
        let format = registry.get(id).unwrap();
        if !format.writer.capabilities().arrays {
            continue;
        }
        let bytes = format.writer.write(&original).unwrap();
        let back: IndexMap<String, I18nEntry> = format.parser.parse(&bytes).unwrap().entries;
        let got = back.get("list").map(|e| e.value.clone());
        if got != Some(EntryValue::Array(items.clone())) {
            failures.push(format!("{id}: came back as {got:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A format that claims to support something is not warned about, so if its
/// writer leaves it out the user loses it without being told.
#[test]
fn formats_write_what_they_claim_to_support() {
    let simple = |e: I18nEntry| I18nEntry {
        source: e.source.clone().or(Some("source text".into())),
        ..I18nEntry {
            key: "key".into(),
            value: EntryValue::Simple("text".into()),
            ..e
        }
    };
    type Claim = (&'static str, fn(&FormatCapabilities) -> bool, I18nEntry);
    let claims: Vec<Claim> = vec![
        (
            "comments",
            |c| c.comments,
            simple(I18nEntry {
                comments: vec![Comment {
                    text: "MARKER".into(),
                    role: CommentRole::Developer,
                    priority: None,
                    annotates: None,
                }],
                ..Default::default()
            }),
        ),
        (
            "context",
            |c| c.context,
            simple(I18nEntry {
                contexts: vec![ContextEntry {
                    context_type: ContextType::Disambiguation,
                    value: "MARKER".into(),
                    purpose: None,
                }],
                ..Default::default()
            }),
        ),
        (
            "source_string",
            |c| c.source_string,
            simple(I18nEntry {
                source: Some("MARKER".into()),
                ..Default::default()
            }),
        ),
        (
            "max_width",
            |c| c.max_width,
            simple(I18nEntry {
                max_width: Some(74123),
                ..Default::default()
            }),
        ),
        (
            "device_variants",
            |c| c.device_variants,
            simple(I18nEntry {
                device_variants: Some(IndexMap::from([(
                    DeviceType::Tablet,
                    EntryValue::Simple("MARKER".into()),
                )])),
                ..Default::default()
            }),
        ),
        (
            "alternatives",
            |c| c.alternatives,
            simple(I18nEntry {
                alternatives: vec![AlternativeTranslation {
                    value: "MARKER".into(),
                    source: None,
                    match_quality: None,
                    origin: None,
                    alt_type: None,
                }],
                ..Default::default()
            }),
        ),
        (
            "source_references",
            |c| c.source_references,
            simple(I18nEntry {
                source_references: vec![SourceRef {
                    file: "MARKER".into(),
                    line: Some(1),
                }],
                ..Default::default()
            }),
        ),
        (
            "custom_properties",
            |c| c.custom_properties,
            simple(I18nEntry {
                properties: IndexMap::from([("note".to_string(), "MARKER".to_string())]),
                ..Default::default()
            }),
        ),
        (
            "select_gender",
            |c| c.select_gender,
            I18nEntry {
                key: "key".into(),
                value: EntryValue::Select(SelectSet {
                    variable: "sex".into(),
                    cases: IndexMap::from([
                        ("male".to_string(), "MARKER".to_string()),
                        ("other".to_string(), "they".to_string()),
                    ]),
                }),
                ..Default::default()
            },
        ),
        (
            "arrays",
            |c| c.arrays,
            I18nEntry {
                key: "key".into(),
                value: EntryValue::Array(vec!["one".into(), "MARKER".into()]),
                ..Default::default()
            },
        ),
    ];
    let registry = FormatRegistry::new();
    let mut failures = Vec::new();
    for format in registry.list() {
        for (name, claimed, entry) in &claims {
            if !claimed(&format.writer.capabilities()) {
                continue;
            }
            // These two keep only the properties their own parser made.
            if *name == "custom_properties" && DOCUMENTS.contains(&format.id) {
                continue;
            }
            // In two languages, so that there is a place for a source text
            let mut original = resource([entry.clone()]);
            original.metadata.locale = Some("de".into());
            let bytes = format.writer.write(&original).unwrap();
            let marker = if *name == "max_width" {
                "74123"
            } else {
                "MARKER"
            };
            let written = String::from_utf8_lossy(&bytes).contains(marker)
                || format
                    .parser
                    .parse(&bytes)
                    .is_ok_and(|r| format!("{r:?}").contains(marker));
            if !written {
                failures.push(format!("{}: {name}", format.id));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "claimed but not written:\n{}",
        failures.join("\n")
    );
}

#[test]
fn a_key_that_starts_another_key_is_kept_or_warned_about() {
    let original = resource([
        entry("settings", "Settings"),
        entry("settings.title", "Your settings"),
    ]);
    let registry = FormatRegistry::new();
    for id in text_formats(&registry) {
        let format = registry.get(id).unwrap();
        let warned = check_conversion(&original, format.writer.as_ref())
            .iter()
            .any(|w| w.lost_attribute == "nested names");
        let prepared = prepare(original.clone(), format.writer.as_ref());
        let kept = format.writer.write(&prepared).is_ok_and(|bytes| {
            let back = format.parser.parse(&bytes).unwrap().entries;
            original
                .entries
                .iter()
                .all(|(k, e)| back.get(k).is_some_and(|b| b.value == e.value))
        });
        assert_eq!(!kept, warned, "{id}: kept {kept}, warned {warned}");
    }
}

#[test]
fn a_file_is_recognized_whatever_its_texts_are() {
    let texts = TEXTS.iter().chain(&[
        "\" = \"",
        "x;",
        "<xliff version=\"1.2\">",
        "<xliff version=\"2.0\" xmlns=\"urn:oasis:names:tc:xliff:document:2.0\">",
        "module.exports = {}",
        "msgid and msgstr",
        "<tmx version=\"1.4\">",
        "<!DOCTYPE TS><TS version=\"2.1\">",
        "<resources><string name=\"a\"/>",
        "<root><resheader/></root>",
        "<plist><dict/></plist>",
        "00:00:01,000 --> 00:00:02,000",
        "\n[section]\na = b\n",
        "<?php return [",
        "\"@@locale\" \"sourceLanguage\" \"strings\"",
        "name_one\" name_other\"",
    ]);
    let original = resource(
        texts
            .enumerate()
            .map(|(i, t)| entry(&format!("key_{i:02}"), t)),
    );
    let registry = FormatRegistry::new();
    let mut failures = Vec::new();
    // Without a plural, i18next is JSON like any other.
    for id in text_formats(&registry)
        .into_iter()
        .filter(|id| *id != "i18next")
    {
        let format = registry.get(id).unwrap();
        let bytes = format.writer.write(&original).unwrap();
        for extension in format.extensions {
            let found = registry.detect(extension, &bytes);
            if found.first().map(|(id, _)| *id) != Some(id) {
                failures.push(format!("{id} as {extension}: {found:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn files_with_a_byte_order_mark_and_in_utf_16_can_be_read() {
    // Windows programs write the mark, and `genstrings` writes UTF-16.
    let original = resource([
        entry("greeting", "Gr\u{fc}\u{df}e \u{1f600}"),
        entry("title", "T"),
    ]);
    let registry = FormatRegistry::new();
    let mut failures = Vec::new();
    for id in text_formats(&registry)
        .into_iter()
        .filter(|id| *id != "excel")
    {
        let format = registry.get(id).unwrap();
        let bytes = format.writer.write(&original).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        let utf16 = |to_bytes: fn(u16) -> [u8; 2]| -> Vec<u8> {
            let units = std::iter::once(0xFEFF).chain(text.encode_utf16());
            units.flat_map(to_bytes).collect()
        };
        for (name, content) in [
            ("a mark", [b"\xEF\xBB\xBF", bytes.as_slice()].concat()),
            ("UTF-16LE", utf16(u16::to_le_bytes)),
            ("UTF-16BE", utf16(u16::to_be_bytes)),
        ] {
            let found = registry.detect(format.extensions[0], &content);
            let plain = registry.detect(format.extensions[0], &bytes);
            if found.first() != plain.first() {
                failures.push(format!("{id} with {name}: detected as {found:?}"));
            }
            match format.parser.parse(&content) {
                Ok(read)
                    if read.entries["greeting"].value == original.entries["greeting"].value => {}
                other => failures.push(format!("{id} with {name}: {other:?}")),
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
