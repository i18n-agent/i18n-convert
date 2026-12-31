//! A String Catalog holds many languages. Every text has to end up under its
//! own one, and a text that is not there must not become an empty one.

use i18n_convert::convert::{check_conversion, prepare};
use i18n_convert::formats::{po, xcstrings, xliff1, FormatParser, FormatRegistry, FormatWriter};
use i18n_convert::ir::*;
use serde_json::{json, Value};

/// English is the source language and has no localizations of its own, which is
/// how Xcode writes texts that are used as keys.
fn catalog() -> Value {
    let unit = |text: &str| json!({"stringUnit": {"state": "translated", "value": text}});
    json!({
        "sourceLanguage": "en",
        "version": "1.0",
        "strings": {
            "Cancel": {},
            "Open %@": {"localizations": {"de": unit("Öffnen"), "fr": unit("Ouvrir %@")}},
            "Close": {"localizations": {"fr": unit("Fermer")}},
            "ACME": {"shouldTranslate": false},
            "title": {"localizations": {"en": unit("Welcome"), "de": unit("Willkommen")}},
            "files": {"localizations": {
                "en": {"variations": {"plural": {"one": unit("%lld file"), "other": unit("%lld files")}}},
                "de": {"variations": {"plural": {"one": unit("%lld Datei"), "other": unit("%lld Dateien")}}}
            }}
        }
    })
}

fn read(catalog: &Value, locale: Option<&str>) -> I18nResource {
    let bytes = serde_json::to_vec(catalog).unwrap();
    match locale {
        Some(locale) => xcstrings::Parser.parse_locale(&bytes, locale).unwrap(),
        None => xcstrings::Parser.parse(&bytes).unwrap(),
    }
}

fn write(resource: &I18nResource) -> Value {
    serde_json::from_slice(&xcstrings::Writer.write(resource).unwrap()).unwrap()
}

fn text(resource: &I18nResource, key: &str) -> String {
    match &resource.entries[key].value {
        EntryValue::Simple(s) => s.clone(),
        other => panic!("{key}: expected a simple text, got {other:?}"),
    }
}

#[test]
fn a_missing_source_text_is_the_key_and_never_another_language() {
    let resource = read(&catalog(), None);
    assert_eq!(resource.metadata.locale.as_deref(), Some("en"));
    assert_eq!(text(&resource, "Open %@"), "Open %@");
    assert_eq!(text(&resource, "Cancel"), "Cancel");
    assert_eq!(text(&resource, "title"), "Welcome");
    assert_eq!(resource.metadata.other_locales, ["de", "fr"]);
}

#[test]
fn a_catalog_written_back_is_the_same_catalog() {
    for locale in [None, Some("de"), Some("fr")] {
        let original = catalog();
        assert_eq!(
            write(&read(&original, locale)),
            original,
            "read as {locale:?}"
        );
    }
}

#[test]
fn one_language_can_be_read() {
    let german = read(&catalog(), Some("de"));
    assert_eq!(german.metadata.locale.as_deref(), Some("de"));
    assert_eq!(german.metadata.source_locale.as_deref(), Some("en"));
    assert_eq!(german.metadata.other_locales, ["fr"]);
    assert_eq!(text(&german, "Open %@"), "Öffnen");
    assert_eq!(german.entries["Open %@"].source.as_deref(), Some("Open %@"));
    assert_eq!(german.entries["title"].source.as_deref(), Some("Welcome"));
    // Not translated yet, which is not the same as an empty translation.
    assert_eq!(text(&german, "Close"), "");
    assert_eq!(german.entries["Close"].state, Some(TranslationState::New));
    // Not to be translated: the source text is the text.
    assert_eq!(text(&german, "ACME"), "ACME");

    let bytes = serde_json::to_vec(&catalog()).unwrap();
    let error = xcstrings::Parser
        .parse_locale(&bytes, "ja")
        .unwrap_err()
        .to_string();
    assert!(error.contains("ja") && error.contains("de"), "{error}");
}

#[test]
fn a_po_file_of_one_language_has_its_source_and_its_plurals() {
    let german = read(&catalog(), Some("de"));
    let written = String::from_utf8(po::Writer.write(&german).unwrap()).unwrap();
    for part in [
        "\"Language: de\\n\"",
        "msgid \"Welcome\"\nmsgstr \"Willkommen\"",
        "msgid \"%lld file\"\nmsgid_plural \"%lld files\"\nmsgstr[0] \"%lld Datei\"\nmsgstr[1] \"%lld Dateien\"",
    ] {
        assert!(written.contains(part), "{part}\nis missing in\n{written}");
    }
}

#[test]
fn other_languages_are_named_in_a_warning() {
    let resource = read(&catalog(), None);
    for format in FormatRegistry::new().list() {
        let warnings = check_conversion(&resource, format.writer.as_ref());
        let languages: Vec<_> = warnings
            .iter()
            .filter(|w| w.lost_attribute == "languages")
            .collect();
        if format.id == "xcstrings" {
            assert!(warnings.is_empty(), "{warnings:?}");
        } else {
            assert_eq!(languages.len(), 1, "{}", format.id);
            let message = &languages[0].message;
            assert!(message.contains("de, fr"), "{message}");
        }
        assert!(!warnings
            .iter()
            .any(|w| w.lost_attribute == "custom properties"));
    }
}

#[test]
fn a_bilingual_file_becomes_a_catalog_with_both_languages() {
    let xliff = r#"<xliff version="1.2" xmlns="urn:oasis:names:tc:xliff:document:1.2"><file original="a" source-language="en" target-language="de" datatype="plaintext"><body><trans-unit id="title"><source>Welcome</source><target>Willkommen</target></trans-unit><trans-unit id="Close"><source>Close</source></trans-unit></body></file></xliff>"#;
    let written = write(&xliff1::Parser.parse(xliff.as_bytes()).unwrap());
    assert_eq!(written["sourceLanguage"], "en");
    let title = &written["strings"]["title"]["localizations"];
    assert_eq!(title["en"]["stringUnit"]["value"], "Welcome");
    assert_eq!(title["de"]["stringUnit"]["value"], "Willkommen");
    // No German text yet, and the key already is the English one.
    assert_eq!(written["strings"]["Close"], json!({}));

    let po_file =
        "msgid \"\"\nmsgstr \"\"\n\"Language: de\\n\"\n\nmsgid \"Close\"\nmsgstr \"Schließen\"\n";
    let written = write(&po::Parser.parse(po_file.as_bytes()).unwrap());
    assert_eq!(written["sourceLanguage"], "en");
    assert_eq!(
        written["strings"]["Close"]["localizations"]["de"]["stringUnit"]["value"],
        "Schließen"
    );
}

#[test]
fn texts_that_vary_by_device_and_number_are_kept() {
    let unit = |text: &str| json!({"stringUnit": {"state": "translated", "value": text}});
    let plural = |one: &str, other: &str| json!({"variations": {"plural": {"one": unit(one), "other": unit(other)}}});
    let original = json!({
        "sourceLanguage": "en", "version": "1.0",
        "strings": {
            "taps": {"localizations": {"en": {"variations": {"device": {
                "mac": plural("%lld click", "%lld clicks"),
                "other": plural("%lld tap", "%lld taps")
            }}}}},
            "Start ${applicationName}": {"localizations": {"en": {"stringSet": {
                "state": "translated", "values": ["Start ${applicationName}", "Open ${applicationName}"]
            }}}}
        }
    });
    let resource = read(&original, None);
    match &resource.entries["taps"].value {
        EntryValue::Plural(set) => assert_eq!(set.other, "%lld taps"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        resource.entries["Start ${applicationName}"].value,
        EntryValue::Array(vec![
            "Start ${applicationName}".into(),
            "Open ${applicationName}".into()
        ])
    );
    assert_eq!(write(&resource), original);
}

#[test]
fn a_variation_it_does_not_know_is_an_error() {
    let original = json!({"sourceLanguage": "en", "version": "1.0", "strings": {"Save": {"localizations": {
        "en": {"variations": {"width": {"20": {"stringUnit": {"state": "translated", "value": "S"}}}}}
    }}}});
    let bytes = serde_json::to_vec(&original).unwrap();
    let error = xcstrings::Parser.parse(&bytes).unwrap_err().to_string();
    assert!(error.contains("Save") && error.contains("width"), "{error}");
}

/// Write a catalog in one language in another format, as the command does.
fn convert(catalog: &Value, locale: &str, to: &str) -> String {
    let registry = FormatRegistry::new();
    let writer = &registry.get(to).unwrap().writer;
    let resource = prepare(read(catalog, Some(locale)), writer.as_ref());
    String::from_utf8(writer.write(&resource).unwrap()).unwrap()
}

fn unit(text: &str) -> Value {
    json!({"stringUnit": {"state": "translated", "value": text}})
}

fn plural(one: &str, other: &str) -> Value {
    json!({"variations": {"plural": {"one": unit(one), "other": unit(other)}}})
}

#[test]
fn keys_come_back_from_the_translator() {
    // Two keys read "Open" in English. As one gettext entry, one would be lost.
    let original = json!({"sourceLanguage": "en", "version": "1.0", "strings": {
        "open_button": {"localizations": {"en": unit("Open"), "de": unit("Öffnen")}},
        "open_state": {"localizations": {"en": unit("Open"), "de": unit("Offen")}},
        "%lld files": {"localizations": {"en": plural("%lld file", "%lld files"), "de": plural("%lld Datei", "%lld Dateien")}},
        "Close": {"localizations": {"de": unit("Schließen")}}
    }});
    for to in ["po", "qt", "xliff", "xliff2", "tmx"] {
        let written = convert(&original, "de", to);
        let registry = FormatRegistry::new();
        let back = registry
            .get(to)
            .unwrap()
            .parser
            .parse(written.as_bytes())
            .unwrap();
        let mut keys: Vec<&String> = back.entries.keys().collect();
        keys.sort();
        assert_eq!(
            keys,
            ["%lld files", "Close", "open_button", "open_state"],
            "{to}"
        );
        assert_eq!(text(&back, "open_state"), "Offen", "{to}");
        if ["po", "qt"].contains(&to) {
            assert_eq!(write(&back), original, "{to}");
        }
    }
    let po = convert(&original, "de", "po");
    assert!(
        po.contains("msgid \"Close\"") && !po.contains("msgctxt \"Close\""),
        "{po}"
    );
}

#[test]
fn what_is_not_translated_yet_stays_that_way() {
    let original = json!({"sourceLanguage": "en", "version": "1.0", "strings": {
        "count": {"localizations": {"en": plural("%lld file", "%lld files")}},
        "title": {"localizations": {"en": unit("Title"), "de": unit("Titel")}}
    }});
    let po = convert(&original, "de", "po");
    assert!(
        po.contains("msgid_plural \"%lld files\"\nmsgstr[0] \"\"\nmsgstr[1] \"\""),
        "{po}"
    );
    assert_eq!(write(&po::Parser.parse(po.as_bytes()).unwrap()), original);
    // An empty text would hide the English one.
    for to in [
        "android-xml",
        "ios-strings",
        "json",
        "i18next",
        "java-properties",
    ] {
        let written = convert(&original, "de", to);
        assert!(
            written.contains("Titel") && !written.contains("count"),
            "{to}: {written}"
        );
        let german = read(&original, Some("de"));
        let registry = FormatRegistry::new();
        let warnings = check_conversion(&german, registry.get(to).unwrap().writer.as_ref());
        let left_out = warnings
            .iter()
            .find(|w| w.lost_attribute == "untranslated")
            .unwrap();
        assert_eq!(left_out.affected_keys, ["count"], "{to}");
    }
}

#[test]
fn a_translation_into_an_unknown_language_is_not_written_as_another() {
    let po = |language: &str| {
        format!("msgid \"\"\nmsgstr \"\"\n{language}\"X: y\\n\"\n\nmsgid \"Save\"\nmsgstr \"Enregistrer\"\n")
    };
    let xliff = r#"<xliff version="1.2" xmlns="urn:oasis:names:tc:xliff:document:1.2"><file original="a" source-language="en" datatype="plaintext"><body><trans-unit id="title"><source>Welcome</source><target>Willkommen</target></trans-unit></body></file></xliff>"#;
    let registry = FormatRegistry::new();
    for (from, content) in [
        ("po", po("")),
        ("po", po("\"Language: \\n\"\n")),
        ("xliff", xliff.to_string()),
    ] {
        let parser = &registry.get(from).unwrap().parser;
        let resource = parser.parse(content.as_bytes()).unwrap();
        for to in ["xcstrings", "tmx"] {
            let error = registry
                .get(to)
                .unwrap()
                .writer
                .write(&resource)
                .unwrap_err();
            assert!(
                error.to_string().contains("--locale"),
                "{from} to {to}: {error}"
            );
        }
        let named = parser.parse_locale(content.as_bytes(), "fr").unwrap();
        assert!(registry.get("tmx").unwrap().writer.write(&named).is_ok());
    }
    let english = r#"<tmx version="1.4"><header srclang="en" datatype="plaintext" segtype="sentence" adminlang="en" creationtool="x" creationtoolversion="1" o-tmf="x"/><body><tu tuid="a"><tuv xml:lang="en"><seg>Hello</seg></tuv></tu></body></tmx>"#;
    let error = registry
        .get("tmx")
        .unwrap()
        .parser
        .parse_locale(english.as_bytes(), "de")
        .unwrap_err();
    assert!(
        error.to_string().contains("de") && error.to_string().contains("en"),
        "{error}"
    );
}

#[test]
fn plural_variables_become_the_arguments_of_a_stringsdict() {
    let variable = |number: u32, one: &str, other: &str| json!({"argNum": number, "formatSpecifier": "lld", "variations": {"plural": {"one": unit(one), "other": unit(other)}}});
    let original = json!({"sourceLanguage": "en", "version": "1.0", "strings": {"summary": {"localizations": {"en": {
        "stringUnit": {"state": "translated", "value": "%#@files@ in %#@folders@"},
        "substitutions": {"files": variable(1, "%arg file", "%arg files"), "folders": variable(2, "%arg folder", "%arg folders")}
    }}}}});
    let written = convert(&original, "en", "stringsdict");
    // What `xcstringstool compile` writes for this catalog
    for part in [
        "%1$#@files@ in %2$#@folders@",
        "%1$lld file<",
        "%2$lld folders<",
    ] {
        assert!(written.contains(part), "{part} is missing in\n{written}");
    }
    assert!(!written.contains("%arg"), "{written}");
}

#[test]
fn everything_xcode_writes_comes_back() {
    let state = |state: &str, value: &str| json!({"stringUnit": {"state": state, "value": value}});
    let original = json!({"sourceLanguage": "en", "version": "1.1", "strings": {
        // A comment Xcode made, and a state for each form
        "%lld files": {"comment": "Number of files", "isCommentAutoGenerated": true, "extractionState": "manual", "localizations": {
            "en": {"variations": {"plural": {"zero": state("new", ""), "one": state("needs_review", "%lld file"), "other": state("translated", "%lld files")}}},
            "de": {"variations": {"plural": {"one": state("new", "x"), "other": state("translated", "y")}}}
        }},
        // Variables that differ by device
        "summary": {"localizations": {"en": {
            "substitutions": {"files": {"argNum": 1, "formatSpecifier": "lld", "variations": {"plural": {"one": unit("%arg file"), "other": unit("%arg files")}}}},
            "variations": {"device": {"iphone": state("needs_review", "Tap to open %#@files@"), "other": unit("Click to open")}}
        }}},
        "Open ${applicationName}": {"localizations": {"en": {"stringSet": {"state": "translated", "values": ["Open ${applicationName}", "Show ${applicationName}"]}}}}
    }});
    for locale in [None, Some("de")] {
        let resource = read(&original, locale);
        assert_eq!(write(&resource), original, "read as {locale:?}");
        let warnings = check_conversion(&resource, &xcstrings::Writer);
        assert!(warnings.is_empty(), "{warnings:?}");
    }
    // A changed text is written, and nothing else changes.
    let mut resource = read(&original, None);
    resource.entries["%lld files"].value = EntryValue::Simple("files".into());
    let written = write(&resource);
    let entry = &written["strings"]["%lld files"];
    assert_eq!(entry["localizations"]["en"]["stringUnit"]["value"], "files");
    assert_eq!(entry["isCommentAutoGenerated"], true);
}
