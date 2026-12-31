use i18n_convert::formats::FormatParser;
use i18n_convert::formats::FormatWriter;
use i18n_convert::formats::{android_xml, json_structured};
use i18n_convert::ir::*;

fn load_fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("tests/fixtures/android_xml/{name}")).unwrap()
}

#[test]
fn parse_simple_strings() {
    let content = load_fixture("simple.xml");
    let resource = android_xml::Parser.parse(&content).unwrap();
    assert_eq!(resource.entries.len(), 3);
    assert_eq!(
        resource.entries["app_name"].value,
        EntryValue::Simple("My App".to_string())
    );
    assert_eq!(resource.entries["untranslatable"].translatable, Some(false));
    // Comment should be captured
    assert!(!resource.entries["app_name"].comments.is_empty());
}

#[test]
fn parse_plurals() {
    let content = load_fixture("plurals.xml");
    let resource = android_xml::Parser.parse(&content).unwrap();
    match &resource.entries["items"].value {
        EntryValue::Plural(ps) => {
            assert_eq!(ps.zero, Some("No items".to_string()));
            assert_eq!(ps.one, Some("%d item".to_string()));
            assert_eq!(ps.other, "%d items");
        }
        _ => panic!("Expected Plural"),
    }
}

#[test]
fn parse_arrays() {
    let content = load_fixture("arrays.xml");
    let resource = android_xml::Parser.parse(&content).unwrap();
    match &resource.entries["planets"].value {
        EntryValue::Array(arr) => {
            assert_eq!(arr.len(), 3);
            assert_eq!(arr[0], "Mercury");
        }
        _ => panic!("Expected Array"),
    }
}

#[test]
fn roundtrip_full() {
    let content = load_fixture("full.xml");
    let resource = android_xml::Parser.parse(&content).unwrap();
    let written = android_xml::Writer.write(&resource).unwrap();
    let reparsed = android_xml::Parser.parse(&written).unwrap();

    assert_eq!(resource.entries.len(), reparsed.entries.len());
    for (key, entry) in &resource.entries {
        let reparsed_entry = &reparsed.entries[key];
        assert_eq!(
            entry.value, reparsed_entry.value,
            "Value mismatch for key: {key}"
        );
        assert_eq!(
            entry.translatable, reparsed_entry.translatable,
            "Translatable mismatch for key: {key}"
        );
    }
}

// ---------------------------------------------------------------------------
// Text rules of the resource compiler (aapt2). The expected XML in these tests
// was compiled with aapt2 and read back with `aapt2 dump resources`.
// ---------------------------------------------------------------------------

fn write_entries(entries: Vec<I18nEntry>) -> String {
    let resource = I18nResource {
        metadata: ResourceMetadata {
            source_format: FormatId::JsonStructured,
            ..Default::default()
        },
        entries: entries.into_iter().map(|e| (e.key.clone(), e)).collect(),
    };
    String::from_utf8(android_xml::Writer.write(&resource).unwrap()).unwrap()
}

fn written_string(text: &str) -> String {
    let xml = write_entries(vec![I18nEntry {
        key: "s".into(),
        value: EntryValue::Simple(text.into()),
        ..Default::default()
    }]);
    let line = xml.lines().find(|l| l.contains("<string ")).unwrap();
    line.trim().to_string()
}

fn parsed_string(body: &str) -> String {
    let xml = format!("<resources><string name=\"s\">{body}</string></resources>");
    match &android_xml::Parser.parse(xml.as_bytes()).unwrap().entries["s"].value {
        EntryValue::Simple(s) => s.clone(),
        other => panic!("expected a simple string, got {other:?}"),
    }
}

#[test]
fn writes_text_the_resource_compiler_accepts() {
    let cases = [
        ("Don't stop", r"Don\'t stop"),
        ("Say \"hi\"", r#"Say \"hi\""#),
        (r"C:\temp", r"C:\\temp"),
        ("One\nTwo\tthree", r"One\nTwo\tthree"),
        ("@string/home", r"\@string/home"),
        ("?attr/why", r"\?attr/why"),
        ("me@home, why?", "me@home, why?"),
        (" two  spaces ", r"\u0020two \u0020spaces\u0020"),
        ("caf\u{e9}\u{a0}!", r"café\u00A0!"),
        ("Fish & <b>chips</b>", "Fish &amp; &lt;b&gt;chips&lt;/b&gt;"),
        ("bell\u{7}", r"bell\u0007"),
    ];
    for (text, xml) in cases {
        assert_eq!(
            written_string(text),
            format!("<string name=\"s\">{xml}</string>"),
            "{text:?}"
        );
        assert_eq!(parsed_string(xml), text, "reading {xml}");
    }
}

#[test]
fn escapes_text_around_and_inside_placeholder_tags() {
    assert_eq!(
        written_string("Don't open <xliff:g id=\"file\">%1$s</xliff:g> & \"close\" "),
        r#"<string name="s">Don\'t open <xliff:g id="file">%1$s</xliff:g> &amp; \"close\"\u0020</string>"#
    );
}

#[test]
fn unclosed_placeholder_tag_is_written_as_text() {
    assert_eq!(
        written_string("Open <xliff:g id=\"file\">%1$s"),
        r#"<string name="s">Open &lt;xliff:g id=\"file\"&gt;%1$s</string>"#
    );
}

#[test]
fn escapes_plural_and_array_items() {
    let xml = write_entries(vec![
        I18nEntry {
            key: "p".into(),
            value: EntryValue::Plural(PluralSet {
                one: Some("isn't <xliff:g id=\"n\">%d</xliff:g>".into()),
                other: "aren't".into(),
                ..Default::default()
            }),
            ..Default::default()
        },
        I18nEntry {
            key: "a".into(),
            value: EntryValue::Array(vec!["can't".into()]),
            ..Default::default()
        },
    ]);
    assert!(
        xml.contains(r#"<item quantity="one">isn\'t <xliff:g id="n">%d</xliff:g></item>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<item quantity="other">aren\'t</item>"#),
        "{xml}"
    );
    assert!(xml.contains(r"<item>can\'t</item>"), "{xml}");
}

#[test]
fn reads_text_the_way_the_resource_compiler_does() {
    let cases = [
        (
            r"Line\nbreak \u2026 \@x \'q\'",
            "Line\nbreak \u{2026} @x 'q'",
        ),
        ("\"  padded  \"", "  padded  "),
        ("\"it's \"quoted", "it's quoted"),
        ("\n        wrapped\n        text\n    ", "wrapped text"),
        ("<![CDATA[<b>it\\'s</b>]]>", "<b>it's</b>"),
        (r"\uD83D\uDE00", "\u{1f600}"),
        ("un'escaped", "un'escaped"),
        // Only ASCII spaces collapse.
        (
            "5\u{a0}\u{20ac} \u{3000}a\u{3000}",
            "5\u{a0}\u{20ac} \u{3000}a\u{3000}",
        ),
        // The wrapper is a note for translators, not part of the text.
        ("Hi <xliff:g id=\"n\"> %1$s </xliff:g> !", "Hi %1$s !"),
    ];
    for (xml, text) in cases {
        assert_eq!(parsed_string(xml), text, "{xml}");
    }
}

#[test]
fn rejects_a_broken_unicode_escape() {
    let xml = br"<resources><string name='s'>\u12zz</string></resources>";
    let err = android_xml::Parser.parse(xml).unwrap_err().to_string();
    assert!(err.contains(r"\u12"), "{err}");
}

#[test]
fn styled_text_stays_markup_and_escaped_html_stays_text() {
    let xml = r##"<resources>
    <string name="styled">Don\'t <b>stop</b> <font color="#f00">now</font></string>
    <string name="html">Don\'t &lt;b&gt;stop&lt;/b&gt;</string>
    <string name="s2">Type &lt;br/&gt; for a <b>break</b></string>
    <string name="s3">Press &lt;Enter&gt; to <b>go</b> on</string>
    <plurals name="p">
        <item quantity="other"><b>%d</b> &lt; 5</item>
    </plurals>
</resources>"##;
    let resource = android_xml::Parser.parse(xml.as_bytes()).unwrap();
    assert_eq!(
        resource.entries["html"].value,
        EntryValue::Simple("Don't <b>stop</b>".into())
    );
    let written = String::from_utf8(android_xml::Writer.write(&resource).unwrap()).unwrap();
    for line in xml
        .lines()
        .filter(|l| l.contains("name=\"s") || l.contains("name=\"h") || l.contains("<item"))
    {
        assert!(
            written.contains(line.trim()),
            "missing {line}\nin {written}"
        );
    }
}

#[test]
fn marks_texts_with_several_unnumbered_placeholders() {
    // Without the attribute aapt2 stops: "multiple substitutions specified in
    // non-positional format".
    for text in ["%s and %d", "100% of 50% off", "%1$s and %d"] {
        assert_eq!(
            written_string(text),
            format!("<string name=\"s\" formatted=\"false\">{text}</string>")
        );
    }
    for text in ["%1$s and %2$d", "%d%% done", "%H:%M:%S", "%s", "50%"] {
        assert_eq!(
            written_string(text),
            format!("<string name=\"s\">{text}</string>")
        );
    }
}

#[test]
fn warns_about_names_android_does_not_accept() {
    let entry = |key: &str| I18nEntry {
        key: key.into(),
        ..Default::default()
    };
    let resource = I18nResource {
        metadata: ResourceMetadata::default(),
        entries: ["home.title", "größe", "_x-1", "Welcome back!", "1st", ""]
            .iter()
            .map(|k| (k.to_string(), entry(k)))
            .collect(),
    };
    let warnings = android_xml::Writer.content_warnings(&resource);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].severity, WarningSeverity::Error);
    assert_eq!(warnings[0].affected_keys, ["Welcome back!", "1st", ""]);
}

fn rewritten(xml: &str) -> String {
    let resource = android_xml::Parser.parse(xml.as_bytes()).unwrap();
    String::from_utf8(android_xml::Writer.write(&resource).unwrap()).unwrap()
}

#[test]
fn spaces_around_tags_read_the_way_the_resource_compiler_reads_them() {
    // Next to a style tag they stay, next to a placeholder tag they collapse.
    let cases = [
        ("  <b> x </b> y  ", " <b> x </b> y "),
        ("x<b>y  </b>  z", "x<b>y </b> z"),
        ("<xliff:g id=\"n\"> %1$s </xliff:g> ", "%1$s"),
        ("a <xliff:g id=\"n\"> %1$s</xliff:g>", "a %1$s"),
    ];
    for (xml, text) in cases {
        assert_eq!(parsed_string(xml), text, "{xml}");
        let file = format!("<resources><string name=\"s\">{xml}</string></resources>");
        let written = rewritten(&file);
        let again = android_xml::Parser.parse(written.as_bytes()).unwrap();
        assert_eq!(
            again.entries["s"].value,
            EntryValue::Simple(text.into()),
            "{written}"
        );
    }
}

#[test]
fn all_product_variants_of_a_string_are_kept() {
    let xml = r#"<resources>
    <string name="rotate" product="tablet">Rotate your tablet</string>
    <string name="rotate" product="default">Rotate your phone</string>
</resources>"#;
    let resource = android_xml::Parser.parse(xml.as_bytes()).unwrap();
    let keys: Vec<&String> = resource.entries.keys().collect();
    assert_eq!(keys, ["tablet/rotate", "rotate"]);
    assert!(android_xml::Writer.content_warnings(&resource).is_empty());
    let written = rewritten(xml);
    for line in xml.lines() {
        assert!(written.contains(line), "missing {line} in {written}");
    }
}

#[test]
fn empty_items_and_untranslatable_lists_are_kept() {
    let xml = r#"<resources>
    <string-array name="codes" translatable="false"><item/><item>b</item></string-array>
    <plurals name="p" translatable="false"><item quantity="one"/><item quantity="other">x</item></plurals>
</resources>"#;
    let resource = android_xml::Parser.parse(xml.as_bytes()).unwrap();
    let items = EntryValue::Array(vec![String::new(), "b".into()]);
    assert_eq!(resource.entries["codes"].value, items);
    assert_eq!(resource.entries["codes"].translatable, Some(false));
    assert_eq!(resource.entries["p"].translatable, Some(false));
    let written = rewritten(xml);
    assert_eq!(
        written.matches("translatable=\"false\"").count(),
        2,
        "{written}"
    );
}

#[test]
fn tags_stay_when_a_program_changes_the_texts() {
    let xml = r#"<resources xmlns:xliff="urn:oasis:names:tc:xliff:document:1.2">
    <string name="s">Hi <b>dear</b> <xliff:g id="n">%1$s</xliff:g></string>
    <plurals name="p"><item quantity="other"><i>it\'s</i> it</item></plurals>
</resources>"#;
    let mut resource = android_xml::Parser.parse(xml.as_bytes()).unwrap();
    for entry in resource.entries.values_mut() {
        entry.change_texts(|text| format!("[{}]", text.replace('i', "'")));
    }
    assert_eq!(
        resource.entries["s"].value,
        EntryValue::Simple("[H' <b>dear</b> %1$s]".into())
    );
    let written = String::from_utf8(android_xml::Writer.write(&resource).unwrap()).unwrap();
    for part in [
        r#">[H\' <b>dear</b> <xliff:g id="n">%1$s</xliff:g>]</string>"#,
        r#"<item quantity="other">[<i>\'t\'s</i> \'t]</item>"#,
    ] {
        assert!(written.contains(part), "missing {part} in {written}");
    }
}

#[test]
fn notes_for_android_studio_are_kept() {
    let xml = r#"<resources xmlns:tools="http://schemas.android.com/tools" tools:locale="en">
    <string name="a" tools:ignore="MissingTranslation">Text</string>
</resources>"#;
    let written = rewritten(xml);
    for line in xml.lines() {
        assert!(written.contains(line), "missing {line} in {written}");
    }
}

#[test]
fn references_stay_references_and_read_as_their_text() {
    let xml = r#"<resources>
    <string name="ok">@android:string/ok</string>
    <string name="title">@string/name</string>
    <string name="name">Don\'t</string>
    <string name="at">\@string/name</string>
    <string name="handle">@home</string>
    <string-array name="list">
        <item>@string/name</item>
        <item>Two</item>
    </string-array>
</resources>"#;
    let mut resource = android_xml::Parser.parse(xml.as_bytes()).unwrap();
    assert_eq!(
        resource.entries["title"].value,
        EntryValue::Simple("Don't".into())
    );
    assert_eq!(
        resource.entries["at"].value,
        EntryValue::Simple("@string/name".into())
    );
    let list = EntryValue::Array(vec!["Don't".into(), "Two".into()]);
    assert_eq!(resource.entries["list"].value, list);
    for line in xml.lines().filter(|line| !line.contains("@home")) {
        assert!(
            rewritten(xml).contains(line),
            "missing {line} in {}",
            rewritten(xml)
        );
    }
    // A program that changes the texts leaves them alone.
    for entry in resource.entries.values_mut() {
        entry.change_texts(|text| format!("[{text}]"));
    }
    let written = String::from_utf8(android_xml::Writer.write(&resource).unwrap()).unwrap();
    for line in [
        ">@string/name</string>",
        "<item>@string/name</item>",
        ">[Don\\'t]<",
    ] {
        assert!(written.contains(line), "missing {line} in {written}");
    }
    // Other formats cannot follow a reference to another file.
    let warnings = i18n_convert::convert::check_conversion(&resource, &json_structured::Writer);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].affected_keys, ["ok"]);
    assert!(i18n_convert::convert::check_conversion(&resource, &android_xml::Writer).is_empty());
    let refers: Vec<bool> = resource
        .entries
        .values()
        .map(I18nEntry::only_refers)
        .collect();
    assert_eq!(refers, [true, true, false, false, false, false]);
}
