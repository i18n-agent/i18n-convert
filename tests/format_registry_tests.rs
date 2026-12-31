use i18n_convert::formats::*;

#[test]
fn registry_has_all_tier1_formats() {
    let registry = FormatRegistry::new();
    let ids = [
        "android-xml",
        "xcstrings",
        "ios-strings",
        "stringsdict",
        "arb",
        "json",
        "i18next",
        "xliff",
        "po",
        "yaml-rails",
    ];
    for id in ids {
        assert!(registry.get(id).is_some(), "Missing format: {id}");
    }
}

#[test]
fn registry_list_formats_returns_all() {
    let registry = FormatRegistry::new();
    let formats = registry.list();
    assert_eq!(formats.len(), 32);
}

#[test]
fn format_entry_has_name_and_extensions() {
    let registry = FormatRegistry::new();
    let android = registry.get("android-xml").unwrap();
    assert_eq!(android.name, "Android XML");
    assert!(android.extensions.contains(&".xml"));
}

#[test]
fn detect_android_xml_by_content() {
    let registry = FormatRegistry::new();
    let content = br#"<?xml version="1.0"?><resources><string name="a">b</string></resources>"#;
    let results = registry.detect(".xml", content);
    assert_eq!(results[0].0, "android-xml");
    assert_eq!(results[0].1, Confidence::Definite);
}

#[test]
fn detect_xliff_not_android_xml() {
    let registry = FormatRegistry::new();
    let content = br#"<?xml version="1.0"?><xliff version="1.2"><file></file></xliff>"#;
    let results = registry.detect(".xml", content);
    assert_eq!(results[0].0, "xliff");
    assert_eq!(results[0].1, Confidence::Definite);
}

#[test]
fn detect_arb_by_locale_field() {
    let registry = FormatRegistry::new();
    let content = br#"{"@@locale": "en", "greeting": "Hello"}"#;
    let results = registry.detect(".arb", content);
    assert_eq!(results[0].0, "arb");
}

#[test]
fn detect_i18next_vs_json() {
    let registry = FormatRegistry::new();
    let content = br#"{"common": {"greeting_one": "item", "greeting_other": "items"}}"#;
    let results = registry.detect(".json", content);
    // i18next should rank higher than structured json due to _one/_other suffixes
    assert!(results.iter().any(|(id, _)| *id == "i18next"));
}

#[test]
fn detect_unknown_returns_empty() {
    let registry = FormatRegistry::new();
    let results = registry.detect(".xyz", b"random content");
    assert!(results.is_empty());
}

#[test]
fn detect_po_by_extension() {
    let registry = FormatRegistry::new();
    let results = registry.detect(".po", b"");
    assert_eq!(results[0].0, "po");
    assert_eq!(results[0].1, Confidence::Definite);
}

#[test]
fn detect_yaml_by_extension() {
    let registry = FormatRegistry::new();
    let content = b"en:\n  greeting: Hello";
    let results = registry.detect(".yml", content);
    assert!(results.iter().any(|(id, _)| *id == "yaml-rails"));
}

#[test]
fn detect_xcstrings_by_extension() {
    let registry = FormatRegistry::new();
    let results = registry.detect(".xcstrings", b"{}");
    assert_eq!(results[0].0, "xcstrings");
    assert_eq!(results[0].1, Confidence::Definite);
}

#[test]
fn detect_ios_strings_by_extension() {
    let registry = FormatRegistry::new();
    let results = registry.detect(".strings", b"");
    assert_eq!(results[0].0, "ios-strings");
    assert_eq!(results[0].1, Confidence::Definite);
}

#[test]
fn detect_stringsdict_by_extension() {
    let registry = FormatRegistry::new();
    let results = registry.detect(".stringsdict", b"");
    assert_eq!(results[0].0, "stringsdict");
    assert_eq!(results[0].1, Confidence::Definite);
}

#[test]
fn capabilities_android_xml_supports_plurals_and_arrays() {
    let registry = FormatRegistry::new();
    let android = registry.get("android-xml").unwrap();
    let caps = android.parser.capabilities();
    assert!(caps.plurals);
    assert!(caps.arrays);
    assert!(caps.comments);
    assert!(caps.translatable_flag);
    assert!(!caps.source_string);
    assert!(!caps.context);
}

#[test]
fn capabilities_xliff_supports_bilingual() {
    let registry = FormatRegistry::new();
    let xliff = registry.get("xliff").unwrap();
    let caps = xliff.parser.capabilities();
    assert!(caps.source_string);
    assert!(caps.translation_state);
    assert!(caps.comments);
    assert!(caps.context);
    assert!(caps.max_width);
    assert!(caps.alternatives);
}

#[test]
fn capabilities_ios_strings_minimal() {
    let registry = FormatRegistry::new();
    let ios = registry.get("ios-strings").unwrap();
    let caps = ios.parser.capabilities();
    assert!(!caps.plurals);
    assert!(!caps.arrays);
    assert!(caps.comments);
    assert!(!caps.context);
    assert!(!caps.source_string);
}

#[test]
fn parser_and_writer_capabilities_match() {
    let registry = FormatRegistry::new();
    for entry in registry.list() {
        let parser_caps = entry.parser.capabilities();
        let writer_caps = entry.writer.capabilities();
        assert_eq!(
            parser_caps, writer_caps,
            "Parser and writer capabilities mismatch for format: {}",
            entry.id
        );
    }
}

#[test]
fn json_with_code_in_a_text_is_json() {
    let registry = FormatRegistry::new();
    for json in [r#"{"hint": "\"a\" = \"b\";"}"#, r#"{"sep":" = ","a":"x;"}"#] {
        let found = registry.detect(".json", json.as_bytes());
        assert_eq!(found[0].0, "json", "{found:?}");
    }
}

#[test]
fn a_text_about_captivate_does_not_make_a_captivate_file() {
    let file = |tool: &str| {
        format!(
            r#"<xliff version="1.2"><file original="{tool}" source-language="en"><body><trans-unit id="k"><source>Stories that captivate</source></trans-unit></body></file></xliff>"#
        )
    };
    let registry = FormatRegistry::new();
    assert_eq!(
        registry.detect(".xml", file("site").as_bytes())[0].0,
        "xliff"
    );
    assert_eq!(
        registry.detect(".xml", file("Captivate_1").as_bytes())[0].0,
        "captivate-xml"
    );
}

#[test]
fn placeholder_tags_do_not_make_android_texts_an_xliff_file() {
    let file = r#"<resources xmlns:xliff="urn:oasis:names:tc:xliff:document:1.2"><string name="a">Hi <xliff:g id="n">%1$s</xliff:g></string></resources>"#;
    let registry = FormatRegistry::new();
    let found = registry.detect(".xml", file.as_bytes());
    assert_eq!(found[0].0, "android-xml");
    assert!(found[1..].iter().all(|f| f.1 < found[0].1), "{found:?}");
}

#[test]
fn a_broken_file_is_still_one_of_its_format() {
    // Its own parser can say what is wrong. Any other would find nothing in it.
    let registry = FormatRegistry::new();
    for (extension, content, id) in [
        (
            ".json",
            "{\n  \"a\": \"x: y\",\n  \"b\": \"msgid msgstr\"\n  \"c\": \"z\"\n}",
            "json",
        ),
        (".json", "\"a\": \"x\"}", "json"),
        (".json", "", "json"),
        (".md", "Use `msgid` and `msgstr`.\n", "markdown"),
        (
            ".ts",
            "export const po = `msgid \"a\"\nmsgstr \"b\"`;",
            "typescript",
        ),
        (
            ".ts",
            "const xml = '<!DOCTYPE TS><TS version=\"2.1\">';",
            "typescript",
        ),
    ] {
        let found = registry.detect(extension, content.as_bytes());
        assert_eq!(
            found.first().map(|f| f.0),
            Some(id),
            "{extension} {content}: {found:?}"
        );
    }
    // Without a known extension, the content decides.
    let po = b"msgid \"a\"\nmsgstr \"b\"\n";
    for extension in ["", ".txt", ".out"] {
        assert_eq!(registry.detect(extension, po)[0].0, "po");
    }
}

#[test]
fn every_extension_of_a_format_is_known() {
    let registry = FormatRegistry::new();
    for format in registry.list() {
        for extension in format.extensions {
            let found = registry.detect(extension, b"msgid \"a\"\nmsgstr \"b\"\n");
            let others = found
                .iter()
                .filter(|(id, _)| *id == "po" && format.id != "po");
            assert!(
                others.count() == 0 || [".xml", ".txt"].contains(extension),
                "{extension}"
            );
        }
    }
}

#[test]
fn a_yaml_file_with_several_groups_is_not_one_of_rails() {
    let registry = FormatRegistry::new();
    for (content, id) in [
        ("en:\n  a: b\n", "yaml-rails"),
        ("# Dutch\n---\nnl:\n  a: b\n\n  c:\n  - d\n", "yaml-rails"),
        ("\"no\":\n  a: b\n", "yaml-rails"),
        ("zh-Hant:\n  a: |\n    b: c\n", "yaml-rails"),
        // "app" is no language, and Rails has nothing beside the language.
        ("app:\n  a: b\n", "yaml-plain"),
        ("app:\n  a: b\nmenu:\n  c: d\n", "yaml-plain"),
        ("en:\n  a: b\nde:\n  a: c\n", "yaml-plain"),
        ("it: this\nis: that\n", "yaml-plain"),
        ("en: English\n", "yaml-plain"),
    ] {
        let found = registry.detect(".yml", content.as_bytes());
        assert_eq!(found[0].0, id, "{content}: {found:?}");
        let parsed = registry.get(id).unwrap().parser.parse(content.as_bytes());
        assert!(!parsed.unwrap().entries.is_empty(), "{content}");
    }
}

#[test]
fn texts_about_catalogs_are_no_catalog() {
    let registry = FormatRegistry::new();
    for content in [
        r#"{"sourceLanguage": "Source language", "strings": "Strings"}"#,
        r#"{"sourceLanguage": "Source language", "strings": {"title": "Strings"}}"#,
        r#"{"help": {"sourceLanguage": "a", "strings": "b"}}"#,
    ] {
        assert_eq!(registry.detect(".json", content.as_bytes())[0].0, "json");
    }
    let catalog = br#"{"sourceLanguage": "en", "strings": {"Hi": {}}, "version": "1.0"}"#;
    assert_eq!(registry.detect(".json", catalog)[0].0, "xcstrings");
}
