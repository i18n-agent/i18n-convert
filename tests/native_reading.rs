//! Files as other tools write them. The expected texts are what each format's
//! own reader returns (plutil, java.util.Properties, php, node, Ruby, .NET).

use i18n_convert::convert::check_conversion;
use i18n_convert::formats::FormatRegistry;
use i18n_convert::ir::*;

fn read(format: &str, content: &str) -> Vec<(String, String)> {
    FormatRegistry::new()
        .get(format)
        .unwrap()
        .parser
        .parse(content.as_bytes())
        .unwrap_or_else(|e| panic!("{format}: {e}"))
        .entries
        .values()
        .map(|e| match &e.value {
            EntryValue::Simple(s) => (e.key.clone(), s.clone()),
            other => panic!("{format}: expected a simple text, got {other:?}"),
        })
        .collect()
}

fn convert(from: &str, content: &str, to: &str) -> String {
    let registry = FormatRegistry::new();
    let resource = registry
        .get(from)
        .unwrap()
        .parser
        .parse(content.as_bytes())
        .unwrap();
    String::from_utf8(registry.get(to).unwrap().writer.write(&resource).unwrap()).unwrap()
}

#[test]
fn decodes_the_escapes_of_each_format() {
    let cases = [
        ("ios-strings", r#""Say \"hi\"" = "Don\'t \\ \U00e9\r";"#, "Say \"hi\"", "Don't \\ \u{e9}\r"),
        ("java-properties", r"k = Don\'t \u00e9 \\", "k", "Don't \u{e9} \\"),
        ("po", "msgid \"k\"\nmsgstr \"a\\r\\n\\\"b\\\"\"\n", "k", "a\r\n\"b\""),
        ("php-laravel", "<?php\nreturn ['k' => 'Don\\'t \\n'];", "k", "Don't \\n"),
        ("javascript", r"module.exports = { k: 'Don\'t \x41' };", "k", "Don't A"),
        ("typescript", r"export default { k: 'Don\'t \x41' };", "k", "Don't A"),
        ("neon", "k: 'don''t'", "k", "don't"),
        ("neon", r#"k: "a\nb \u00e9 \"q\"""#, "k", "a\nb \u{e9} \"q\""),
        ("neon", "k: text # comment", "k", "text"),
        ("neon", "k: \"x\ty\"", "k", "x\ty"),
        ("ios-strings", r#""k" = "\101\040B\f\UD83C\UDF89";"#, "k", "A B\u{c}\u{1f389}"),
        ("java-properties", r"k = \uD83C\uDF89", "k", "\u{1f389}"),
        ("ios-strings", "CFBundleName\n=\n\"Uhr\"\n;", "CFBundleName", "Uhr"),
        ("ios-strings", r#""k" = "\U0001F600\U000Abc";"#, "k", "\u{1f600}\nbc"),
        ("javascript", "module.exports = {\"k\": \"x\u{2028}y\"};", "k", "x\u{2028}y"),
        ("typescript", "export default {\"k\": \"x\u{2029}y\"};", "k", "x\u{2029}y"),
        ("neon", "\"a: b\": text", "a: b", "text"),
        ("resx", "<root><data name=\"Fish &amp; chips\"><value><![CDATA[<b>x</b>]]></value></data></root>", "Fish & chips", "<b>x</b>"),
        ("yaml-plain", "404: Not found", "404", "Not found"),
        ("yaml-rails", "en:\n  404: Not found", "404", "Not found"),
    ];
    for (format, content, key, text) in cases {
        assert_eq!(
            read(format, content),
            [(key.to_string(), text.to_string())],
            "{format}: {content}"
        );
    }
}

#[test]
fn scripts_with_any_character_can_be_read() {
    // An emoji used to crash the reader, and an apostrophe in a comment hid the
    // end of the object.
    for (format, export) in [
        ("javascript", "module.exports ="),
        ("typescript", "export default"),
    ] {
        let script = format!(
            "// don't translate {{\n{export} {{\n  // it's a greeting\n  a: '\u{1f600} caf\u{e9}',\n  b: \"x, }}\", // }}\n}};\n"
        );
        assert_eq!(
            read(format, &script),
            [
                ("a".into(), "\u{1f600} caf\u{e9}".into()),
                ("b".into(), "x, }".into())
            ],
            "{format}"
        );
    }
}

#[test]
fn a_backslash_does_not_continue_a_comment() {
    let content = "# path C:\\dir\\\nkey = value\n";
    assert_eq!(
        read("java-properties", content),
        [("key".into(), "value".into())]
    );
}

fn xliff(source: &str, target: &str) -> String {
    format!(
        "<?xml version=\"1.0\"?><xliff version=\"1.2\" xmlns=\"urn:oasis:names:tc:xliff:document:1.2\"><file original=\"a\" source-language=\"en\" target-language=\"de\" datatype=\"plaintext\"><body><trans-unit id=\"Fish &amp; chips\"><source>{source}</source><target>{target}</target></trans-unit></body></file></xliff>"
    )
}

#[test]
fn xliff_reads_as_text_and_keeps_its_inline_tags() {
    // `equiv-text` is the text a tag stands for. Angular writes it for all.
    let target = r#"Hallo <g id="1">fett</g> <x id="2" equiv-text="{{name}}"/> &lt;sub&gt;"#;
    let file = xliff("x", target);
    assert_eq!(
        read("xliff", &file),
        [("Fish & chips".into(), "Hallo fett {{name}} <sub>".into())]
    );
    // Markup stays markup, text stays text, also in the vendor variants.
    for format in ["xliff", "ispring-xliff", "captivate-xml"] {
        let written = convert("xliff", &file, format);
        assert!(written.contains(target), "{format}: {written}");
        assert!(written.contains("id=\"Fish &amp; chips\""), "{written}");
        assert_eq!(inline_warnings("xliff", &file, format), 0, "{format}");
    }
    // Elsewhere the tags of a bold word are gone, which has to be said.
    for format in ["json", "xliff2", "tmx", "po"] {
        let written = convert("xliff", &file, format);
        assert!(
            !written.contains("id=\"1\"") && !written.contains("lt;g"),
            "{written}"
        );
        assert_eq!(inline_warnings("xliff", &file, format), 1, "{format}");
    }
}

fn inline_warnings(from: &str, content: &str, to: &str) -> usize {
    let registry = FormatRegistry::new();
    let resource = registry
        .get(from)
        .unwrap()
        .parser
        .parse(content.as_bytes())
        .unwrap();
    check_conversion(&resource, registry.get(to).unwrap().writer.as_ref())
        .iter()
        .filter(|w| w.lost_attribute == "inline tags")
        .count()
}

#[test]
fn the_marks_and_native_codes_of_translation_tools_read_as_their_text() {
    let segments =
        r#"<mrk mtype="seg" mid="1">Hallo.</mrk> <mrk mtype="seg" mid="2">Tschüss.</mrk>"#;
    let file = xliff("x", segments);
    assert_eq!(read("xliff", &file)[0].1, "Hallo. Tschüss.");
    assert_eq!(
        inline_warnings("xliff", &file, "json"),
        0,
        "no text is lost"
    );
    assert!(convert("xliff", &file, "xliff").contains(segments));

    let codes = r#"Klicken Sie <bpt i="1">&lt;b&gt;</bpt>hier<ept i="1">&lt;/b&gt;</ept>, <ph x="1">{0}</ph> Dateien"#;
    let tmx = format!(
        r#"<tmx version="1.4"><header srclang="en" datatype="html" segtype="sentence" adminlang="en" creationtool="x" creationtoolversion="1" o-tmf="x"/><body><tu tuid="k"><tuv xml:lang="en"><seg>x</seg></tuv><tuv xml:lang="de"><seg>{codes}</seg></tuv></tu></body></tmx>"#
    );
    assert_eq!(
        read("tmx", &tmx),
        [("k".into(), "Klicken Sie <b>hier</b>, {0} Dateien".into())]
    );
    assert!(convert("tmx", &tmx, "tmx").contains(codes));
}

#[test]
fn xliff2_codes_read_as_the_data_they_stand_for() {
    let target = r#"Hallo <pc id="1" dataRefStart="b" dataRefEnd="e">Welt</pc>, <ph id="2" equiv="NAME" disp="{{name}}"/><cp hex="0007"/>"#;
    let file = format!(
        r#"<xliff xmlns="urn:oasis:names:tc:xliff:document:2.0" version="2.0" srcLang="en" trgLang="de"><file id="f"><unit id="k"><originalData><data id="b">&lt;b&gt;</data><data id="e">&lt;/b&gt;</data></originalData><segment><source>x</source><target>{target}</target></segment></unit></file></xliff>"#
    );
    assert_eq!(
        read("xliff2", &file),
        [("k".into(), "Hallo <b>Welt</b>, {{name}}\u{7}".into())]
    );
    let written = convert("xliff2", &file, "xliff2");
    assert!(written.contains(target), "{written}");
    assert!(
        written.contains(r#"<data id="b">&lt;b&gt;</data>"#),
        "{written}"
    );
}

#[test]
fn prefixes_in_inline_tags_stay_declared() {
    let file = r#"<xliff version="1.2" xmlns="urn:oasis:names:tc:xliff:document:1.2" xmlns:sdl="http://sdl.com/x"><file original="a" source-language="en" target-language="de" datatype="plaintext"><body><trans-unit id="k"><source>x</source><target><mrk mtype="x-sdl-comment" sdl:cid="7">y</mrk></target></trans-unit></body></file></xliff>"#;
    let written = convert("xliff", file, "xliff");
    assert!(
        written.contains("xmlns:sdl=\"http://sdl.com/x\""),
        "{written}"
    );
    assert!(written.contains("sdl:cid=\"7\""), "{written}");
}

#[test]
fn a_changed_text_does_not_bring_the_old_tags_back() {
    let registry = FormatRegistry::new();
    let format = registry.get("xliff").unwrap();
    let file = xliff("x", r#"Hallo <g id="1">fett</g>"#);
    let mut resource = format.parser.parse(file.as_bytes()).unwrap();
    resource.entries[0].value = EntryValue::Simple("Neu < alt".into());
    let written = String::from_utf8(format.writer.write(&resource).unwrap()).unwrap();
    assert!(
        written.contains("<target>Neu &lt; alt</target>"),
        "{written}"
    );
}

#[test]
fn a_tag_in_plain_text_is_not_markup() {
    let written = convert("json", r#"{"k": "press <g id=\"1\">here</g>"}"#, "xliff");
    assert!(written.contains("press &lt;g id="), "{written}");
}

#[test]
fn xliff_ignores_the_indentation_of_a_pretty_printed_file() {
    let file = xliff("x", "\n        Hallo Welt\n      ");
    assert_eq!(read("xliff", &file)[0].1, "Hallo Welt");
    assert_eq!(read("xliff", &xliff("x", " Hallo "))[0].1, " Hallo ");
}

fn xliff2(unit: &str) -> String {
    format!(
        r#"<xliff xmlns="urn:oasis:names:tc:xliff:document:2.0" xmlns:mtc="urn:oasis:names:tc:xliff:matches:2.0" version="2.0" srcLang="en" trgLang="de"><file id="f">{unit}</file></xliff>"#
    )
}

#[test]
fn xliff2_joins_the_segments_of_a_unit() {
    let file = xliff2(
        r#"<unit id="k"><segment><source>One.</source><target>Eins.</target></segment><ignorable><source> </source></ignorable><segment><source>Two.</source><target>Zwei.</target></segment></unit>"#,
    );
    assert_eq!(read("xliff2", &file), [("k".into(), "Eins. Zwei.".into())]);
    let written = convert("xliff2", &file, "xliff2");
    assert!(written.contains("<source>One. Two.</source>"), "{written}");
}

#[test]
fn xliff2_suggestions_are_not_part_of_the_translation() {
    let file = xliff2(
        r##"<unit id="k"><mtc:matches><mtc:match ref="#1"><source>My friend</source><target>Mein Freund</target></mtc:match></mtc:matches><segment><source>My best friend</source><target>Mein bester Freund</target></segment></unit>"##,
    );
    assert_eq!(
        read("xliff2", &file),
        [("k".into(), "Mein bester Freund".into())]
    );
}

#[test]
fn a_half_translated_unit_is_not_a_finished_one() {
    let file = xliff2(
        r#"<unit id="k"><segment state="final"><source>Saved.</source><target>Gespeichert.</target></segment><segment><source>Please wait.</source></segment></unit>"#,
    );
    let registry = FormatRegistry::new();
    let parser = &registry.get("xliff2").unwrap().parser;
    let entry = &parser.parse(file.as_bytes()).unwrap().entries["k"];
    assert_eq!(entry.state, Some(TranslationState::NeedsTranslation));
}

#[test]
fn entries_with_the_same_name_are_all_kept() {
    let unit = |id: &str, text: &str| {
        format!(
            r#"<unit id="{id}" name="title"><segment><source>x</source><target>{text}</target></segment></unit>"#
        )
    };
    let file = xliff2(&(unit("u1", "Start") + &unit("u2", "Ende")));
    let texts = [
        ("u1".to_string(), "Start".to_string()),
        ("u2".into(), "Ende".into()),
    ];
    assert_eq!(read("xliff2", &file), texts);

    // Xcode exports one <file> for each table, and tables share keys.
    let file = |name: &str, text: &str| {
        format!(
            r#"<file original="{name}" source-language="en" target-language="de" datatype="plaintext"><body><trans-unit id="Cancel"><source>Cancel</source><target>{text}</target></trans-unit></body></file>"#
        )
    };
    let xliff = format!(
        r#"<xliff version="1.2" xmlns="urn:oasis:names:tc:xliff:document:1.2">{}{}</xliff>"#,
        file("App.strings", "Abbrechen"),
        file("Shop.strings", "Kündigen")
    );
    assert_eq!(
        read("xliff", &xliff),
        [
            ("Cancel".into(), "Abbrechen".into()),
            ("Shop.strings/Cancel".into(), "Kündigen".into())
        ]
    );
}

#[test]
fn qt_control_characters_are_read() {
    let file = r#"<!DOCTYPE TS><TS version="2.1" language="de"><context><name></name><message><source>k</source><translation>a<byte value="x7f"/>b</translation></message></context></TS>"#;
    assert_eq!(read("qt", file), [("k".into(), "a\u{7f}b".into())]);
}

#[test]
fn an_undefined_entity_is_an_error_and_not_an_empty_text() {
    let files = [
        ("xliff", xliff("x", "Hallo&nbsp;Welt")),
        ("resx", "<root><data name=\"k\"><value>Hallo&nbsp;Welt</value></data></root>".into()),
        ("android-xml", "<resources><string name=\"k\">Hallo&nbsp;Welt</string></resources>".into()),
        ("qt", "<!DOCTYPE TS><TS version=\"2.1\"><context><name></name><message><source>k</source><translation>Hallo&nbsp;Welt</translation></message></context></TS>".into()),
    ];
    let registry = FormatRegistry::new();
    for (format, file) in files {
        let result = registry.get(format).unwrap().parser.parse(file.as_bytes());
        assert!(result.is_err(), "{format} dropped the text: {result:?}");
    }
}

#[test]
fn key_value_files_convert_to_bilingual_formats_with_their_keys_and_texts() {
    let json = r#"{"home.title": "Welcome"}"#;
    // The schemas of XLIFF require <source>, a source language and a file name.
    let written = convert("json", json, "xliff");
    assert!(written.contains("<source>Welcome</source>"), "{written}");
    assert!(
        written.contains("source-language=\"und\"") && written.contains("original="),
        "{written}"
    );
    let written = convert("json", json, "xliff2");
    assert!(
        written.contains("<source>Welcome</source>") && written.contains("srcLang=\"und\""),
        "{written}"
    );
    // Qt finds a message by its source.
    let written = convert("json", json, "qt");
    assert!(written.contains("<source>home.title</source>"), "{written}");
    assert!(
        written.contains("<translation>Welcome</translation>"),
        "{written}"
    );
}

#[test]
fn a_gettext_context_does_not_break_xml_files() {
    // gettext joins context and text with U+0004, which XML does not allow.
    let po = "msgid \"\"\nmsgstr \"Language: de\\n\"\n\nmsgctxt \"menu\"\nmsgid \"Open\"\nmsgstr \"Öffnen\"\n";
    let registry = FormatRegistry::new();
    for format in registry.list() {
        let written = convert("po", po, "json");
        assert!(written.contains("Öffnen"));
        let resource = registry
            .get("po")
            .unwrap()
            .parser
            .parse(po.as_bytes())
            .unwrap();
        let bytes = format.writer.write(&resource).unwrap();
        if bytes.starts_with(b"<?xml") {
            let text = String::from_utf8(bytes).unwrap();
            assert!(!text.contains('\u{4}'), "{}: {text}", format.id);
            assert!(
                text.contains("menu") && text.contains("Öffnen"),
                "{}: {text}",
                format.id
            );
        }
    }
}

#[test]
fn a_control_character_in_a_text_is_an_error_where_xml_cannot_hold_it() {
    let registry = FormatRegistry::new();
    let resource = registry
        .get("json")
        .unwrap()
        .parser
        .parse(br#"{"bell": "ding\u0007"}"#)
        .unwrap();
    for id in [
        "xliff",
        "xliff2",
        "tmx",
        "resx",
        "ispring-xliff",
        "captivate-xml",
        "ios-plist",
    ] {
        let error = registry
            .get(id)
            .unwrap()
            .writer
            .write(&resource)
            .unwrap_err()
            .to_string();
        assert!(error.contains("U+0007"), "{id}: {error}");
    }
    // Android and Qt have their own way to write it.
    for id in ["android-xml", "qt"] {
        let format = registry.get(id).unwrap();
        let bytes = format.writer.write(&resource).unwrap();
        assert!(!bytes.contains(&7), "{id}");
        assert_eq!(
            format.parser.parse(&bytes).unwrap().entries["bell"].value,
            EntryValue::Simple("ding\u{7}".into())
        );
    }
}

#[test]
fn xliff2_ids_are_valid_tokens_and_the_keys_come_back() {
    let json = r#"{"Welcome to %s": "a", "area_m²": "b", "home.title": "c", "key-1": "d"}"#;
    let written = convert("json", json, "xliff2");
    assert!(written.contains("<unit id=\"home.title\">"), "{written}");
    let ids: Vec<&str> = written
        .split("<unit id=\"")
        .skip(1)
        .map(|u| u.split('"').next().unwrap())
        .collect();
    let is_token = |id: &&str| {
        id.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-:".contains(c))
    };
    assert!(ids.iter().all(is_token), "{ids:?}");
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), 4, "{ids:?}");
    let mut keys: Vec<String> = read("xliff2", &written)
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["Welcome to %s", "area_m²", "home.title", "key-1"]);
}

#[test]
fn a_file_with_sources_does_not_label_them_with_the_target_language() {
    let po = "msgid \"\"\nmsgstr \"Language: de\\n\"\n\nmsgid \"Quit\"\nmsgstr \"Beenden\"\n";
    let qt = r#"<!DOCTYPE TS><TS version="2.1" language="de"><context><name></name><message><source>Quit</source><translation>Beenden</translation></message></context></TS>"#;
    for (from, content) in [("po", po), ("qt", qt)] {
        let tmx = convert(from, content, "tmx");
        assert!(tmx.contains("srclang=\"en\""), "{from}: {tmx}");
        assert_eq!(
            read("tmx", &tmx),
            [("Quit".into(), "Beenden".into())],
            "{from}"
        );
        for (to, attribute) in [
            ("xliff", "source-language=\"en\""),
            ("xliff2", "srcLang=\"en\""),
            ("ispring-xliff", "source-language=\"en\""),
            ("captivate-xml", "source-language=\"en\""),
        ] {
            let written = convert(from, content, to);
            assert!(written.contains(attribute), "{from} to {to}: {written}");
        }
    }
}

#[test]
fn the_header_of_a_file_is_not_a_comment_on_its_first_text() {
    let registry = FormatRegistry::new();
    let files = [
        ("android-xml", "<!-- Copyright -->\n<resources>\n\n    <!-- one -->\n    <!-- two -->\n    <string name=\"k\">x</string>\n</resources>"),
        ("ios-strings", "/* Copyright */\n\n/* one */\n// two\n\"k\" = \"x\";\n"),
        ("ios-strings", "// Copyright\n\n// one\n// two\n\"k\" = \"x\";\n"),
        ("php-laravel", "<?php\nreturn [\n    // Copyright\n\n    // one\n    /* two */\n    'k' => 'x',\n];\n"),
    ];
    for (format, file) in files {
        let parser = &registry.get(format).unwrap().parser;
        let resource = parser.parse(file.as_bytes()).unwrap();
        let comments: Vec<&str> = resource.entries["k"]
            .comments
            .iter()
            .map(|c| c.text.as_str())
            .collect();
        assert_eq!(comments.join("\n"), "one\ntwo", "{format}: {file}");
    }
}

#[test]
fn inline_tags_stay_when_a_program_changes_the_texts() {
    let target = r#"Hallo <g id="1">fett</g> <x id="2" equiv-text="{{name}}"/>"#;
    let registry = FormatRegistry::new();
    let format = registry.get("xliff").unwrap();
    let mut resource = format.parser.parse(xliff("x", target).as_bytes()).unwrap();
    resource.entries[0].change_texts(|text| format!("[{}]", text.to_uppercase()));
    assert_eq!(
        resource.entries[0].value,
        EntryValue::Simple("[HALLO FETT {{name}}]".into())
    );
    let written = String::from_utf8(format.writer.write(&resource).unwrap()).unwrap();
    let expected =
        r#"<target>[HALLO <g id="1">FETT</g> <x id="2" equiv-text="{{name}}"/>]</target>"#;
    assert!(written.contains(expected), "{written}");
}

#[test]
fn xml_files_have_no_raw_carriage_return() {
    // An XML reader has to turn "\r\n" into "\n".
    let registry = FormatRegistry::new();
    let json = br#"{"k": "Windows\r\nline"}"#;
    let resource = registry.get("json").unwrap().parser.parse(json).unwrap();
    for format in registry.list() {
        let bytes = format.writer.write(&resource).unwrap();
        if bytes.starts_with(b"<?xml") {
            assert!(!bytes.contains(&b'\r'), "{}", format.id);
            let back = format.parser.parse(&bytes).unwrap();
            assert_eq!(
                back.entries["k"].value, resource.entries["k"].value,
                "{}",
                format.id
            );
        }
    }
}

#[test]
fn the_name_of_the_original_file_survives_a_change_of_xliff_version() {
    let unit = r#"<unit id="k"><segment><source>x</source><target>y</target></segment></unit>"#;
    let file = xliff2(unit).replace("id=\"f\"", "id=\"f\" original=\"app/messages.json\"");
    let older = convert("xliff2", &file, "xliff");
    assert!(older.contains("original=\"app/messages.json\""), "{older}");
    let newer = convert("xliff", &older, "xliff2");
    assert!(newer.contains("original=\"app/messages.json\""), "{newer}");
}

#[test]
fn groups_that_yaml_merges_have_their_texts() {
    let file = "base: &base\n  save: Save\n  close: Close\ndialog:\n  <<: *base\n  close: Leave\n";
    let rails = format!("en:\n  {}\n", file.trim_end().replace('\n', "\n  "));
    for (format, file) in [("yaml-plain", file), ("yaml-rails", &rails)] {
        let registry = FormatRegistry::new();
        let parser = &registry.get(format).unwrap().parser;
        let resource = parser.parse(file.as_bytes()).unwrap();
        let text = |key: &str| resource.entries.get(key).map(|e| e.value.texts());
        assert_eq!(
            text("dialog.save"),
            Some(vec![&"Save".to_string()]),
            "{format}"
        );
        assert_eq!(
            text("dialog.close"),
            Some(vec![&"Leave".to_string()]),
            "{format}"
        );
        assert_eq!(resource.entries.len(), 4, "{format}");
    }
}

#[test]
fn a_text_that_is_not_to_be_translated_keeps_its_mark() {
    let android = r#"<resources><string name="app" translatable="false">Shoebox</string><string name="a">Hi</string></resources>"#;
    for format in ["android-xml", "xcstrings", "xliff", "xliff2"] {
        let written = convert("android-xml", android, format);
        let registry = FormatRegistry::new();
        let parser = &registry.get(format).unwrap().parser;
        let resource = parser.parse(written.as_bytes()).unwrap();
        let marks = ["app", "a"].map(|key| resource.entries[key].translatable);
        assert_eq!(marks, [Some(false), None], "{format}: {written}");
    }
}
