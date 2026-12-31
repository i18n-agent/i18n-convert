//! Lists in nested files. Every text in them has a key such as `menu[0].title`,
//! and they are lists again where the format has them.

use i18n_convert::convert::{check_conversion, prepare};
use i18n_convert::formats::FormatRegistry;
use i18n_convert::ir::*;
use serde_json::{json, Value};

const NESTED: [&str; 11] = [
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
];
const FLAT: [&str; 10] = [
    "java-properties",
    "ios-strings",
    "csv",
    "excel",
    "resx",
    "po",
    "xliff",
    "xliff2",
    "neon",
    "ini",
];

fn lists() -> Value {
    json!({
        "group": {"inner": ["One text"]},
        "menu": [
            {"title": "Home", "links": ["Start", "News"]},
            {"title": "About", "links": ["Team"]}
        ],
        "mixed": ["Plain", {"deep": "Deep"}],
        "steps": ["First: go", "Second, stop"],
        "table": [["a1", "a2"], ["b1", "b2"]]
    })
}

fn read(format: &str, content: &[u8]) -> I18nResource {
    let registry = FormatRegistry::new();
    let parser = &registry.get(format).unwrap().parser;
    let text = String::from_utf8_lossy(content);
    parser
        .parse(content)
        .unwrap_or_else(|e| panic!("{format}: {e}\n{text}"))
}

/// Convert as the command does.
fn convert(resource: I18nResource, to: &str) -> Vec<u8> {
    let registry = FormatRegistry::new();
    let writer = &registry.get(to).unwrap().writer;
    let lost = check_conversion(&resource, writer.as_ref());
    let is_text = |w: &DataLossWarning| ["arrays", "untranslated"].contains(&&*w.lost_attribute);
    assert!(!lost.iter().any(is_text), "{to}: {lost:?}");
    writer.write(&prepare(resource, writer.as_ref())).unwrap()
}

#[test]
fn lists_survive_every_format() {
    let json = lists().to_string();
    for format in NESTED.into_iter().chain(FLAT) {
        let written = convert(read("json", json.as_bytes()), format);
        let back = convert(read(format, &written), "json");
        let back: Value = serde_json::from_slice(&back).unwrap();
        assert_eq!(
            back,
            lists(),
            "{format}: {}",
            String::from_utf8_lossy(&written)
        );
    }
}

#[test]
fn a_list_is_a_list_in_formats_that_have_them() {
    let written = |to: &str| {
        let json = br#"{"steps": ["Go", "Stop"]}"#;
        String::from_utf8(convert(read("json", json), to)).unwrap()
    };
    for (format, list) in [
        ("i18next", "\"steps\": [\n    \"Go\",\n    \"Stop\"\n  ]"),
        ("javascript", "steps: [\"Go\", \"Stop\"]"),
        ("typescript", "steps: [\"Go\", \"Stop\"]"),
        ("yaml-rails", "steps:\n  - Go\n  - Stop"),
        (
            "php-laravel",
            "'steps' => [\n        'Go',\n        'Stop',\n    ],",
        ),
        (
            "android-xml",
            "<string-array name=\"steps\">\n        <item>Go</item>",
        ),
        ("java-properties", "steps[0] = Go"),
        ("java-properties", "steps[1] = Stop"),
    ] {
        assert!(
            written(format).contains(list),
            "{format}: {}",
            written(format)
        );
    }
}

#[test]
fn lists_are_read_as_people_write_them() {
    for (format, file) in [
        ("yaml-rails", "en:\n  o:\n    - k: v1\n    - w1\n  e: []\n"),
        ("yaml-plain", "o:\n  - k: v1\n  - w1\ne: []\n"),
        ("toml", "e = []\n[[o]]\nk = \"v1\"\n[[o]]\nk = \"w1\"\n"),
        (
            "php-laravel",
            "<?php\nreturn ['o' => [['k' => 'v1'], 'w1'], 'e' => []];\n",
        ),
        (
            "php-laravel",
            "<?php\nreturn ['o' => array(array('k' => \"v1\"), \"w1\",), 'e' => []];\n",
        ),
        ("hjson", "{o: [{k: v1}, \"w1\"], e: []}"),
        (
            "javascript",
            "module.exports = {o: [{k: 'v1'}, 'w1'], e: []};",
        ),
    ] {
        let resource = read(format, file.as_bytes());
        let texts: Vec<&String> = resource
            .entries
            .values()
            .flat_map(|e| e.value.texts())
            .collect();
        assert_eq!(texts, ["v1", "w1"], "{format}");
        assert!(
            resource.entries.contains_key("o[0].k"),
            "{format}: {:?}",
            resource.entries.keys()
        );
    }
}

#[test]
fn an_android_list_is_one_again_after_its_translation() {
    let list = "<string-array name=\"sizes\">\n        <item>Small</item>\n        <item>Large</item>\n    </string-array>";
    let android = format!("<resources>{list}</resources>");
    for format in FLAT {
        let written = convert(read("android-xml", android.as_bytes()), format);
        let back = convert(read(format, &written), "android-xml");
        let back = String::from_utf8(back).unwrap();
        assert!(back.contains(list), "{format}: {back}");
    }
}

#[test]
fn a_list_that_is_partly_translated_has_all_items() {
    // The app takes a list as a whole and cannot fall back for one item.
    let xliff = r#"<xliff version="1.2" xmlns="urn:oasis:names:tc:xliff:document:1.2">
<file original="app" source-language="en" target-language="de" datatype="plaintext"><body>
<trans-unit id="sizes[0]"><source>Small</source><target>Klein</target></trans-unit>
<trans-unit id="sizes[1]"><source>Large</source></trans-unit>
<trans-unit id="menu[0].title"><source>Home</source><target>Start</target></trans-unit>
<trans-unit id="menu[1].title"><source>News</source></trans-unit>
<trans-unit id="days[0]"><source>Monday</source></trans-unit>
</body></file></xliff>"#;
    let resource = read("xliff", xliff.as_bytes());
    let registry = FormatRegistry::new();
    let writer = registry.get("json").unwrap().writer.as_ref();
    let lost = check_conversion(&resource, writer);
    let lost = lost.iter().find(|w| w.lost_attribute == "untranslated");
    assert_eq!(lost.unwrap().affected_keys, ["menu[1].title", "days[0]"]);
    let json = writer.write(&prepare(resource, writer)).unwrap();
    let json: Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(
        json,
        json!({"sizes": ["Klein", "Large"], "menu": [{"title": "Start"}]})
    );
}

#[test]
fn an_empty_list_has_no_text_to_lose() {
    let csv = convert(read("json", br#"{"a": "x", "tags": []}"#), "csv");
    assert_eq!(String::from_utf8(csv).unwrap(), "key,value\na,x\n");
}

#[test]
fn a_missing_item_does_not_move_the_others() {
    let file = b"a[1] = second\na[3].k = fourth\n";
    let json = convert(read("java-properties", file), "json");
    let json: Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(json, json!({"a": [null, "second", null, {"k": "fourth"}]}));
    // A number that is no position does not fill the memory.
    let file = b"a[4000000000] = x\n";
    let json = convert(read("java-properties", file), "json");
    assert!(String::from_utf8(json).unwrap().contains("4000000000"));
}

#[test]
fn an_arb_file_only_has_texts() {
    // Flutter's gen-l10n stops here as well.
    let registry = FormatRegistry::new();
    let file = br#"{"@@locale": "en", "steps": ["Go", "Stop"]}"#;
    let error = registry.get("arb").unwrap().parser.parse(file).unwrap_err();
    assert!(error.to_string().contains("steps"), "{error}");
}
