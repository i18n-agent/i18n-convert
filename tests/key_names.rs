//! Names with a dot of their own in nested files: `home.title` for react-intl,
//! `Sign in now.` for Laravel. The app looks for them as they are.

use i18n_convert::convert::{check_conversion, prepare};
use i18n_convert::formats::FormatRegistry;
use i18n_convert::ir::*;
use serde_json::{json, Value};

const NESTED: [&str; 12] = [
    "json",
    "i18next",
    "json5",
    "hjson",
    "javascript",
    "typescript",
    "yaml-rails",
    "yaml-plain",
    "toml",
    "php-laravel",
    "ios-plist",
    "neon",
];

fn read(format: &str, content: &[u8]) -> I18nResource {
    let registry = FormatRegistry::new();
    let parser = &registry.get(format).unwrap().parser;
    let text = String::from_utf8_lossy(content);
    parser
        .parse(content)
        .unwrap_or_else(|e| panic!("{format}: {e}\n{text}"))
}

/// Convert as the command does, and also tell what it warns about.
fn convert(resource: I18nResource, to: &str) -> (String, Vec<String>) {
    let registry = FormatRegistry::new();
    let writer = &registry.get(to).unwrap().writer;
    let lost = check_conversion(&resource, writer.as_ref());
    let written = writer.write(&prepare(resource, writer.as_ref())).unwrap();
    let lost = lost.into_iter().map(|w| w.lost_attribute).collect();
    (String::from_utf8(written).unwrap(), lost)
}

fn to_json(resource: I18nResource) -> Value {
    serde_json::from_str(&convert(resource, "json").0).unwrap()
}

#[test]
fn a_name_keeps_its_dots() {
    let names = json!({
        "3.14": "Pi",
        "Loading...": "Lädt...",
        "Sign in now.": "Jetzt anmelden.",
        "errors": {"Not found.": "Nicht gefunden.", "api.timeout": "Zu spät"},
        "home": "Start",
        "home.title": "Startseite",
        "steps": [{"a.b": "Eins"}, "Zwei"]
    });
    for format in NESTED {
        let (written, lost) = convert(read("json", names.to_string().as_bytes()), format);
        let expected = match format {
            // Rails takes every dot of `t("home.title")` for a separator.
            "yaml-rails" => {
                assert_eq!(lost, ["nested names"], "{format}");
                continue;
            }
            _ => &names,
        };
        assert_eq!(lost, Vec::<String>::new(), "{format}");
        let back = to_json(read(format, written.as_bytes()));
        assert_eq!(&back, expected, "{format}: {written}");
    }
}

#[test]
fn a_name_keeps_its_brackets() {
    let names = json!({"Option [1]": "a", "sizes[0]": "b", "list": ["c"]});
    for format in NESTED.into_iter().filter(|format| *format != "neon") {
        let (written, _) = convert(read("json", names.to_string().as_bytes()), format);
        let back = to_json(read(format, written.as_bytes()));
        assert_eq!(back, names, "{format}: {written}");
    }
}

#[test]
fn a_name_keeps_its_dots_as_people_write_it() {
    let expected = json!({"Sign in.": "x", "a": {"b.c": "y"}, "home.title": "Home"});
    for (format, file) in [
        (
            "yaml-plain",
            "home.title: Home\n\"Sign in.\": x\na:\n  b.c: y\n",
        ),
        (
            "toml",
            "\"home.title\" = \"Home\"\n\"Sign in.\" = \"x\"\n[a]\n\"b.c\" = \"y\"\n",
        ),
        (
            "hjson",
            "{\n  home.title: Home\n  \"Sign in.\": x\n  a: {b.c: y}\n}",
        ),
        ("neon", "home.title: Home\n\"Sign in.\": x\na:\n\tb.c: y\n"),
        (
            "php-laravel",
            "<?php\nreturn ['home.title' => 'Home', 'Sign in.' => 'x', 'a' => ['b.c' => 'y']];\n",
        ),
        (
            "typescript",
            "export default { 'home.title': 'Home', 'Sign in.': 'x', a: { 'b.c': 'y' } };\n",
        ),
    ] {
        let resource = read(format, file.as_bytes());
        // Other formats and the validator still find the text under its full key.
        assert!(resource.entries.contains_key("a.b.c"), "{format}");
        assert_eq!(resource.entries["home.title"].key, "home.title", "{format}");
        assert_eq!(to_json(resource), expected, "{format}");
    }
}

#[test]
fn comments_stay_with_names_that_have_dots() {
    for (format, file) in [
        ("yaml-plain", "# The start page\nhome.title: Home\n"),
        ("yaml-plain", "# The start page\n\"home.title\": Home\n"),
        (
            "javascript",
            "module.exports = {\n  // The start page\n  \"home.title\": \"Home\"\n};\n",
        ),
        ("neon", "# The start page\nhome.title: Home\n"),
        (
            "php-laravel",
            "<?php\n\nreturn [\n    // The start page\n    'home.title' => 'Home',\n];\n",
        ),
    ] {
        let resource = read(format, file.as_bytes());
        let comments = &resource.entries["home.title"].comments;
        assert_eq!(comments[0].text, "The start page", "{format}");
        // Plain YAML has no comments yet, which the command warns about.
        if format != "yaml-plain" {
            assert_eq!(convert(resource, format).0, file);
        }
    }
}

#[test]
fn a_plural_text_keeps_the_dots_of_its_name() {
    let names = json!({"cart.items_one": "{{count}} item", "cart.items_other": "{{count}} items"});
    let resource = read("i18next", names.to_string().as_bytes());
    assert!(matches!(
        resource.entries["cart.items"].value,
        EntryValue::Plural(_)
    ));
    for format in ["i18next", "javascript", "typescript", "yaml-plain", "neon"] {
        let (written, _) = convert(resource.clone(), format);
        let back = convert(read(format, written.as_bytes()), "i18next").0;
        let back: Value = serde_json::from_str(&back).unwrap();
        assert_eq!(back, names, "{format}: {written}");
    }
}

#[test]
fn a_sentence_is_one_name() {
    let strings = r#"
"Sign in now." = "a";
"Loading..." = "b";
"Go. Then stop" = "c";
"Version 1.2 is out" = "d";
"Option [1]" = "e";
"menu.title" = "f";
"menu.Sign in" = "g";
"menu.links[0]" = "h";
"#;
    let expected = json!({
        "Sign in now.": "a",
        "Loading...": "b",
        "Go. Then stop": "c",
        "Version 1.2 is out": "d",
        "Option [1]": "e",
        "menu": {"title": "f", "Sign in": "g", "links": ["h"]}
    });
    for format in NESTED {
        let (written, _) = convert(read("ios-strings", strings.as_bytes()), format);
        let back = to_json(read(format, written.as_bytes()));
        assert_eq!(back, expected, "{format}: {written}");
    }
    let (ini, _) = convert(read("ios-strings", strings.as_bytes()), "ini");
    assert!(ini.starts_with("Sign in now. = a\n"), "{ini}");
    assert!(ini.contains("[menu]\ntitle = f\n"), "{ini}");
}

#[test]
fn rails_gets_groups_for_names_with_dots() {
    let json = br#"{"home.title": "Home", "errors": {"api.timeout": "Late", "Not found.": "x"}}"#;
    let (rails, lost) = convert(read("json", json), "yaml-rails");
    assert_eq!(lost, Vec::<String>::new());
    assert_eq!(
        rails,
        "en:\n  errors:\n    Not found.: x\n    api:\n      timeout: Late\n  home:\n    title: Home\n"
    );
}

#[test]
fn a_text_with_the_name_of_a_group_is_kept_or_told() {
    let csv = b"key,value\nhome,Home\nhome.title,Title\n";
    let (json, lost) = convert(read("csv", csv), "json");
    assert_eq!(lost, Vec::<String>::new());
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json, json!({"home": "Home", "home.title": "Title"}));
    let (_, lost) = convert(read("csv", csv), "yaml-rails");
    assert_eq!(lost, ["nested names"]);
}

#[test]
fn two_texts_under_one_key_both_stay() {
    let names = json!({"a": {"b": "nested"}, "a.b": "flat"});
    assert_eq!(to_json(read("json", names.to_string().as_bytes())), names);
}
