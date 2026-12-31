//! Correct files that only some tools write, and texts that are rare. None of
//! them may lose a text, or come out in a way that the target's reader refuses.

use i18n_convert::convert::{check_conversion, prepare};
use i18n_convert::formats::{FormatRegistry, ParseError};
use i18n_convert::ir::*;

fn try_read(format: &str, content: &str) -> Result<I18nResource, ParseError> {
    let registry = FormatRegistry::new();
    let parser = &registry.get(format).unwrap().parser;
    parser.parse(content.as_bytes())
}

fn read(format: &str, content: &str) -> I18nResource {
    try_read(format, content).unwrap_or_else(|e| panic!("{format}: {e}\n{content}"))
}

fn write(resource: I18nResource, to: &str) -> String {
    let registry = FormatRegistry::new();
    let writer = &registry.get(to).unwrap().writer;
    let bytes = writer.write(&prepare(resource, writer.as_ref())).unwrap();
    String::from_utf8(bytes).unwrap()
}

fn convert(from: &str, content: &str, to: &str) -> String {
    write(read(from, content), to)
}

fn warnings(from: &str, content: &str, to: &str) -> Vec<String> {
    let registry = FormatRegistry::new();
    let writer = &registry.get(to).unwrap().writer;
    let lost = check_conversion(&read(from, content), writer.as_ref());
    lost.into_iter().map(|w| w.message).collect()
}

fn texts(resource: &I18nResource) -> Vec<String> {
    let entries = resource.entries.values();
    entries
        .flat_map(|e| e.value.texts().into_iter().cloned())
        .collect()
}

// ─── XML ─────────────────────────────────────────────────────────────────────

const XLIFF: &str = r#"<xliff version="1.2" xmlns="urn:oasis:names:tc:xliff:document:1.2">"#;

fn xliff(body: &str) -> String {
    format!(
        r#"{XLIFF}<file source-language="en" target-language="de" datatype="plaintext" original="x"><body>{body}</body></file></xliff>"#
    )
}

fn qt(messages: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><!DOCTYPE TS><TS version="2.1" language="de_DE"><context><name>Win</name>{messages}</context></TS>"#
    )
}

#[test]
fn lines_of_a_windows_file_end_as_xml_says() {
    // An XML reader sees one line feed, in texts and in tags.
    for (format, file) in [
        ("android-xml", "<resources>\n<string name=\"a\">\"one\ntwo\"</string>\n</resources>\n".to_string()),
        ("xliff", xliff("<trans-unit id=\"a\"><source>a\nb</source><target>one\ntwo</target></trans-unit>")),
        ("qt", qt("<message><source>a\nb</source><translation>one\ntwo</translation></message>")),
        ("resx", "<root><data name=\"a\" xml:space=\"preserve\"><value>one\ntwo</value></data></root>".to_string()),
        ("tmx", "<tmx version=\"1.4\"><header srclang=\"en\"/><body><tu tuid=\"a\"><tuv xml:lang=\"en\"><seg>one\ntwo</seg></tuv></tu></body></tmx>".to_string()),
        ("ios-plist", "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>a</key><string>one\ntwo</string></dict></plist>".to_string()),
    ] {
        let resource = read(format, &file.replace('\n', "\r\n"));
        assert_eq!(texts(&resource), ["one\ntwo"], "{format}");
    }
    let android = "<resources>\r\n<string name=\"h\">Visit <a\r\n href=\"https://example.com\">site</a></string>\r\n</resources>\r\n";
    let written = convert("android-xml", android, "android-xml");
    assert!(
        written.contains("Visit <a\n href=\"https://example.com\">site</a>"),
        "{written}"
    );
}

#[test]
fn a_text_can_start_with_a_zero_width_space() {
    for text in ["\u{feff}OK", "\u{feff}<b>Hi</b> there"] {
        let android =
            format!("<resources>\n    <string name=\"a\">{text}</string>\n</resources>\n");
        let written = convert("android-xml", &android, "android-xml");
        assert!(
            written.contains(&format!("<string name=\"a\">{text}</string>")),
            "{written}"
        );
        assert_eq!(texts(&read("android-xml", &android)), [text]);
    }
}

#[test]
fn a_prefix_can_be_declared_for_one_file_of_an_xliff_document() {
    let file = format!(
        r#"{XLIFF}<file source-language="en" target-language="de" datatype="plaintext" original="x" xmlns:mq="MQXliff"><body><trans-unit id="a"><source>a<mq:ch val=" "/>b</source><target>c<mq:ch val=" "/>d</target></trans-unit></body></file></xliff>"#
    );
    let written = convert("xliff", &file, "xliff");
    assert!(written.contains("xmlns:mq=\"MQXliff\""), "{written}");
}

#[test]
fn a_segmented_source_stays_with_its_translation() {
    // The segments in the target refer to it.
    let segments = r#"<seg-source><mrk mtype="seg" mid="1">One.</mrk></seg-source>"#;
    let unit = format!(
        r#"<trans-unit id="1"><source>One.</source>{segments}<target><mrk mtype="seg" mid="1">Eins.</mrk></target></trans-unit>"#
    );
    let written = convert("xliff", &xliff(&unit), "xliff");
    let expected = format!("<source>One.</source>\n        {segments}\n        <target>");
    assert!(written.contains(&expected), "{written}");
}

#[test]
fn a_translation_can_be_nothing_but_a_tag() {
    let unit = r#"<trans-unit id="ph"><source><x id="I"/></source><target><x id="I"/></target></trans-unit>"#;
    let written = convert("xliff", &xliff(unit), "xliff");
    assert!(
        written.contains(r#"<target><x id="I"/></target>"#),
        "{written}"
    );
}

#[test]
fn half_a_translation_is_not_shown_in_an_app() {
    let file = r#"<xliff version="2.0" xmlns="urn:oasis:names:tc:xliff:document:2.0" srcLang="en" trgLang="de"><file id="f"><unit id="u"><segment><source>One. </source><target>Eins. </target></segment><segment><source>Two.</source></segment></unit><unit id="v"><segment><source>Save</source><target>Sichern</target></segment></unit></file></xliff>"#;
    let written = convert("xliff2", file, "json");
    assert_eq!(written, "{\n  \"v\": \"Sichern\"\n}\n");
    assert!(warnings("xliff2", file, "json")[0].starts_with("1 entries are not translated"));
    // A translator can go on with it.
    assert!(convert("xliff2", file, "xliff").contains("Eins. "));
}

#[test]
fn each_language_of_an_xliff_document_is_one_of_its_own() {
    let part = |language: &str, id: &str, text: &str| {
        format!(
            r#"<file source-language="en" target-language="{language}" datatype="plaintext" original="{language}"><body><trans-unit id="{id}"><source>s</source><target>{text}</target></trans-unit></body></file>"#
        )
    };
    let file = format!(
        "{XLIFF}{}{}{}</xliff>",
        part("fr", "save", "Enregistrer"),
        part("de", "save", "Sichern"),
        part("de", "open", "Öffnen")
    );
    let resource = read("xliff", &file);
    assert_eq!(resource.metadata.locale.as_deref(), Some("fr"));
    assert_eq!(resource.metadata.other_locales, ["de"]);
    assert_eq!(texts(&resource), ["Enregistrer"]);
    let registry = FormatRegistry::new();
    let parser = &registry.get("xliff").unwrap().parser;
    let german = parser.parse_locale(file.as_bytes(), "de").unwrap();
    assert_eq!(texts(&german), ["Sichern", "Öffnen"]);
    assert!(parser.parse_locale(file.as_bytes(), "ja").is_err());
}

#[test]
fn a_context_survives_xliff() {
    let po = "msgid \"\"\nmsgstr \"\"\n\"Language: de\\n\"\n\nmsgctxt \"menu\"\nmsgid \"Save\"\nmsgstr \"Speichern\"\n";
    let back = convert("xliff", &convert("po", po, "xliff"), "po");
    assert!(
        back.contains("msgctxt \"menu\"\nmsgid \"Save\"\nmsgstr \"Speichern\"\n"),
        "{back}"
    );
    let ts = qt("<message><source>Open</source><translation>Offen</translation></message>");
    let back = convert("xliff", &convert("qt", &ts, "xliff"), "qt");
    assert!(
        back.contains("<name>Win</name>\n    <message>\n      <source>Open</source>"),
        "{back}"
    );
}

fn tmx(units: &str) -> String {
    format!(
        r#"<tmx version="1.4"><header srclang="en" segtype="sentence" o-tmf="x" adminlang="en" datatype="plaintext" creationtool="x" creationtoolversion="1"/><body>{units}</body></tmx>"#
    )
}

#[test]
fn a_translation_is_never_written_as_the_source_text() {
    let region = tmx(
        r#"<tu tuid="a"><tuv xml:lang="en-US"><seg>Save</seg></tuv><tuv xml:lang="de-DE"><seg>Speichern</seg></tuv></tu>"#,
    );
    let resource = read("tmx", &region);
    assert_eq!(resource.metadata.locale.as_deref(), Some("de-DE"));
    assert_eq!(resource.entries["a"].source.as_deref(), Some("Save"));
    let without = tmx(
        r#"<tu tuid="a"><tuv xml:lang="en"><seg>Save</seg></tuv><tuv xml:lang="de"><seg>Speichern</seg></tuv></tu><tu tuid="b"><tuv xml:lang="de"><seg>Abbrechen</seg></tuv></tu>"#,
    );
    for format in ["xliff", "xliff2"] {
        let written = convert("tmx", &without, format);
        assert!(!written.contains("<source>Abbrechen"), "{written}");
        assert!(written.contains("<target>Abbrechen</target>"), "{written}");
    }
}

// ─── Qt ──────────────────────────────────────────────────────────────────────

#[test]
fn qt_messages_can_differ_in_their_comment() {
    let ts = qt(
        r#"<message><source>Open</source><comment>verb</comment><translation>Öffnen</translation></message><message><source>Open</source><comment>adjective</comment><translation>Offen</translation></message>"#,
    );
    let back = convert("qt", &ts, "qt");
    for (comment, text) in [("verb", "Öffnen"), ("adjective", "Offen")] {
        let message = format!("<message>\n      <source>Open</source>\n      <translation>{text}</translation>\n      <comment>{comment}</comment>");
        assert!(back.contains(&message), "{back}");
    }
    let po = convert("qt", &ts, "po");
    let names: Vec<&str> = po.lines().filter(|l| l.starts_with("msgctxt")).collect();
    assert_eq!(
        names,
        ["msgctxt \"Win|verb\"", "msgctxt \"Win|adjective\""],
        "{po}"
    );
    assert_eq!(texts(&read("json", &convert("qt", &ts, "json"))).len(), 2);
}

#[test]
fn a_comment_does_not_change_what_qt_looks_for() {
    // `<comment>` is a part of the name of a message, `<extracomment>` is not.
    let android = "<resources>\n    <!-- Toolbar -->\n    <string name=\"save\">Sichern</string>\n</resources>\n";
    let written = convert("android-xml", android, "qt");
    assert!(
        written.contains("<extracomment>Toolbar</extracomment>"),
        "{written}"
    );
    assert!(!written.contains("<comment>"), "{written}");
    let ts = qt("<message><source>Open</source><extracomment>Toolbar</extracomment><translation>Offen</translation></message>");
    assert!(convert("qt", &ts, "qt").contains("<extracomment>Toolbar</extracomment>"));
    assert!(convert("qt", &ts, "android-xml").contains("<!-- Toolbar -->"));
}

#[test]
fn an_empty_plural_form_keeps_its_place() {
    let ts = r#"<?xml version="1.0"?><!DOCTYPE TS><TS version="2.1" language="ru_RU"><context><name>M</name><message numerus="yes"><source>%n f</source><translation><numerusform>ONE</numerusform><numerusform/><numerusform>MANY</numerusform></translation></message></context></TS>"#;
    let back = convert("qt", ts, "qt");
    let forms: Vec<&str> = back
        .lines()
        .filter(|l| l.contains("numerusform"))
        .map(str::trim)
        .collect();
    assert_eq!(
        forms,
        [
            "<numerusform>ONE</numerusform>",
            "<numerusform></numerusform>",
            "<numerusform>MANY</numerusform>"
        ]
    );
    // An app falls back to `other` where a form is missing, but shows an empty one.
    let android = convert("qt", ts, "android-xml");
    assert!(!android.contains("quantity=\"few\""), "{android}");
}

#[test]
fn the_longest_variant_is_the_text() {
    let ts = qt(
        r#"<message><source>S</source><translation variants="yes"><lengthvariant>Long</lengthvariant><lengthvariant>Sh</lengthvariant></translation></message>"#,
    );
    assert_eq!(texts(&read("qt", &ts)), ["Long"]);
    let back = convert("qt", &ts, "qt");
    assert!(back.contains("<translation variants=\"yes\">"), "{back}");
    assert!(
        back.contains("<lengthvariant>Long</lengthvariant>"),
        "{back}"
    );
    assert!(back.contains("<lengthvariant>Sh</lengthvariant>"), "{back}");
}

#[test]
fn qt_knows_the_old_language_codes() {
    use i18n_convert::formats::numbered_plural_forms;
    for (old, new) in [
        ("sh", "sr"),
        ("mo", "ro"),
        ("iw", "he"),
        ("ji", "yi"),
        ("in", "id"),
    ] {
        for format in [FormatId::QtLinguist, FormatId::Po] {
            let forms = |locale| numbered_plural_forms(format, locale);
            assert_eq!(forms(old), forms(new), "{old} {format:?}");
        }
    }
}

// ─── gettext ─────────────────────────────────────────────────────────────────

#[test]
fn a_blank_line_means_nothing_in_a_po_file() {
    let header = "# Our app\nmsgid \"\"\nmsgstr \"\"\n\"Language: de\\n\"\n";
    let together = format!("{header}#: a.c:1\nmsgid \"a\"\nmsgstr \"A\"\n#. Toolbar\nmsgctxt \"x\"\nmsgid \"b\"\nmsgstr \"B\"\nmsgid \"c\"\nmsgid_plural \"cs\"\nmsgstr[0] \"C\"\nmsgstr[1] \"CC\"\n#~ msgid \"d\"\n#~ msgstr \"D\"\n#~ msgid \"e\"\n#~ msgstr \"E\"\n");
    let resource = read("po", &together);
    assert_eq!(resource.entries.len(), 5);
    assert_eq!(resource.entries["x\u{4}b"].comments[0].text, "Toolbar");
    let obsolete: Vec<bool> = resource.entries.values().map(|e| e.obsolete).collect();
    assert_eq!(obsolete, [false, false, false, true, true]);
    let apart =
        format!("{header}\n# Of a translator\n\nmsgid \"a\"\n\nmsgstr \"A\"\n\n# The end\n");
    let resource = read("po", &apart);
    assert_eq!(texts(&resource), ["A"]);
    assert_eq!(resource.entries["a"].comments[0].text, "Of a translator");
    assert!(write(resource, "po").starts_with("# Our app\n"));
}

#[test]
fn a_catalog_from_a_po_file_goes_back_to_one() {
    let po = "msgid \"\"\nmsgstr \"\"\n\"Language: de\\n\"\n\nmsgctxt \"menu\"\nmsgid \"Save\"\nmsgstr \"Speichern\"\n";
    let catalog = convert("po", po, "xcstrings");
    let registry = FormatRegistry::new();
    let parser = &registry.get("xcstrings").unwrap().parser;
    let german = parser.parse_locale(catalog.as_bytes(), "de").unwrap();
    let back = write(german, "po");
    assert!(
        back.contains("msgctxt \"menu\"\nmsgid \"Save\"\nmsgstr \"Speichern\"\n"),
        "{back}"
    );
    let json = "{\"menu\\u0004Save\": \"Speichern\"}";
    let back = convert("json", json, "po");
    assert!(
        back.contains("msgctxt \"menu\"\nmsgid \"Save\"\n"),
        "{back}"
    );
}

#[test]
fn the_empty_key_of_xcode_is_no_second_header() {
    let catalog = r#"{"sourceLanguage":"de","strings":{"":{},"Save":{"localizations":{"de":{"stringUnit":{"state":"translated","value":"Sichern"}}}}},"version":"1.0"}"#;
    let po = convert("xcstrings", catalog, "po");
    assert_eq!(po.matches("msgid \"\"").count(), 1, "{po}");
    assert!(warnings("json", "{\"\": \"Text\"}", "po")[0].contains("without a name"));
}

#[test]
fn hebrew_can_have_a_form_for_tens() {
    let po = "msgid \"\"\nmsgstr \"\"\n\"Language: he\\n\"\n\"Plural-Forms: nplurals=4; plural=(n == 1) ? 0 : ((n == 2) ? 1 : ((n > 10 && n % 10 == 0) ? 2 : 3));\\n\"\n\nmsgid \"d\"\nmsgid_plural \"ds\"\nmsgstr[0] \"A\"\nmsgstr[1] \"B\"\nmsgstr[2] \"TENS\"\nmsgstr[3] \"D\"\n";
    let android = convert("po", po, "android-xml");
    assert!(
        android.contains("<item quantity=\"many\">TENS</item>"),
        "{android}"
    );
}

// ─── Android ─────────────────────────────────────────────────────────────────

#[test]
fn an_android_name_can_be_a_text_a_plural_and_a_list() {
    // `R.string.items`, `R.plurals.items` and `R.array.items`
    let file = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<resources>\n    <string name=\"items\">Items</string>\n    <plurals name=\"items\">\n        <item quantity=\"other\">%d items</item>\n    </plurals>\n    <string-array name=\"items\">\n        <item>x</item>\n    </string-array>\n</resources>\n";
    assert_eq!(convert("android-xml", file, "android-xml"), file);
    assert_eq!(
        texts(&read("android-xml", file)),
        ["Items", "%d items", "x"]
    );
}

#[test]
fn an_android_item_can_be_a_text() {
    let file = "<resources><item type=\"string\" name=\"alt\">Alt</item><item type=\"dimen\" name=\"w\">4dp</item></resources>";
    let written = convert("android-xml", file, "android-xml");
    assert!(
        written.contains("<string name=\"alt\">Alt</string>"),
        "{written}"
    );
    assert!(!written.contains("4dp"), "{written}");
}

// ─── Plural texts ────────────────────────────────────────────────────────────

#[test]
fn a_text_can_be_cardinal_and_ordinal() {
    let file = "{\n  \"f_one\": \"a friend\",\n  \"f_ordinal_one\": \"{{count}}st friend\",\n  \"f_ordinal_other\": \"{{count}}th friend\",\n  \"f_other\": \"friends\"\n}\n";
    assert_eq!(convert("i18next", file, "i18next"), file);
}

#[test]
fn a_text_can_have_the_name_of_a_plural() {
    // i18next takes `item` where no number is given.
    let file = "{\n  \"item\": \"Item\",\n  \"item_one\": \"one item\",\n  \"item_other\": \"{{count}} items\"\n}\n";
    for format in [
        "i18next",
        "javascript",
        "typescript",
        "yaml-plain",
        "neon",
        "ini",
    ] {
        let written = convert("i18next", file, format);
        assert_eq!(
            texts(&read(format, &written)).len(),
            3,
            "{format}: {written}"
        );
        assert_eq!(
            convert(format, &written, "i18next"),
            file,
            "{format}: {written}"
        );
    }
}

#[test]
fn the_forms_of_an_order_are_not_those_of_a_number() {
    let file = r#"{"p_ordinal_one": "{{count}}st", "p_ordinal_two": "{{count}}nd", "p_ordinal_few": "{{count}}rd", "p_ordinal_other": "{{count}}th"}"#;
    for format in [
        "android-xml",
        "po",
        "xcstrings",
        "stringsdict",
        "yaml-rails",
        "qt",
    ] {
        let told = warnings("i18next", file, format);
        assert!(
            told.iter().any(|w| w.contains("(1st, 2nd)")),
            "{format}: {told:?}"
        );
    }
    assert!(warnings("i18next", file, "i18next").is_empty());
}

#[test]
fn a_message_with_its_own_plurals_is_told_where_it_is_plain_text() {
    let file = r#"{"@@locale": "de", "a": "{count, plural, one{eine} other{viele}}", "b": "Hallo {name}"}"#;
    for format in ["android-xml", "ios-strings", "xcstrings", "qt"] {
        let told = warnings("arb", file, format);
        assert!(
            told.iter()
                .any(|w| w.starts_with("1 entries are ICU messages")),
            "{format}: {told:?}"
        );
    }
    assert!(!warnings("arb", file, "json")
        .iter()
        .any(|w| w.contains("ICU")));
}

#[test]
fn a_catalog_needs_the_number_in_its_plurals() {
    // Xcode refuses "Delete file?" and "Delete files?" as forms of one text.
    let plural = |one: &str, other: &str| {
        format!(
            r#"<resources><plurals name="d"><item quantity="one">{one}</item><item quantity="other">{other}</item></plurals></resources>"#
        )
    };
    for (one, other) in [
        ("Delete file?", "Delete files?"),
        ("{{count}} file", "{{count}} files"),
        ("%s file", "%s files"),
        ("100%% of one", "100%% of all"),
    ] {
        let told = warnings("android-xml", &plural(one, other), "xcstrings");
        assert!(
            told.iter().any(|w| w.contains("without their number")),
            "{one}: {told:?}"
        );
    }
    for (one, other) in [
        ("One file", "%d files"),
        ("%1$s has one", "%1$s has %2$d"),
        ("%.1f km", "%.1f km"),
    ] {
        let told = warnings("android-xml", &plural(one, other), "xcstrings");
        assert!(
            !told.iter().any(|w| w.contains("number")),
            "{one}: {told:?}"
        );
    }
}

#[test]
fn a_stringsdict_text_says_which_argument_is_the_number() {
    // As `xcstringstool compile` writes them
    let plural = |one: &str, other: &str| {
        format!(
            r#"<resources><plurals name="k"><item quantity="one">{one}</item><item quantity="other">{other}</item></plurals></resources>"#
        )
    };
    for (one, other, key, texts_written) in [
        ("%d file", "%d files", "%#@k@", ["%d file", "%d files"]),
        (
            "%@ has %d file",
            "%@ has %d files",
            "%2$#@k@",
            ["%1$@ has %2$d file", "%1$@ has %2$d files"],
        ),
        (
            "%@ has a file in %@",
            "%@ has %d files in %@",
            "%2$#@k@",
            ["%1$@ has a file in %3$@", "%1$@ has %2$d files in %3$@"],
        ),
        (
            "%2$d by %1$@",
            "%2$d by %1$@",
            "%2$#@k@",
            ["%2$d by %1$@", "%2$d by %1$@"],
        ),
        // One form can leave the position to the other.
        (
            "One file",
            "%2$d files",
            "%2$#@k@",
            ["One file", "%2$d files"],
        ),
        (
            "%d file",
            "%2$d files in %1$@",
            "%2$#@k@",
            ["%2$d file", "%2$d files in %1$@"],
        ),
    ] {
        let written = convert("android-xml", &plural(one, other), "stringsdict");
        assert!(
            written.contains(&format!("<string>{key}</string>")),
            "{written}"
        );
        assert_eq!(texts(&read("stringsdict", &written)), texts_written);
        // Reading it gives a plural again, and writing that the same file.
        assert_eq!(convert("stringsdict", &written, "stringsdict"), written);
    }
}

#[test]
fn a_plural_can_be_about_the_second_argument() {
    // Foundation shows "1 file" for the arguments 7 and 1.
    let form = |text: &str| format!("<string>{text}</string>");
    let file = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>k</key><dict><key>NSStringLocalizedFormatKey</key>{}<key>files</key><dict><key>NSStringFormatSpecTypeKey</key>{}<key>NSStringFormatValueTypeKey</key>{}<key>one</key>{}<key>other</key>{}</dict></dict></dict></plist>",
        form("%2$#@files@"), form("NSStringPluralRuleType"), form("d"), form("%d file"), form("%d files")
    );
    let written = convert("stringsdict", &file, "stringsdict");
    assert!(written.contains("<string>%2$#@k@</string>"), "{written}");
    assert!(written.contains("<string>%2$d files</string>"), "{written}");
    assert!(convert("stringsdict", &file, "xcstrings").contains("\"%2$d files\""));
}

#[test]
fn plural_variables_can_change_places() {
    let plural = |number: u8, one: &str, other: &str| {
        format!(
            r#"{{"argNum": {number}, "formatSpecifier": "lld", "variations": {{"plural": {{"one": {{"stringUnit": {{"state": "translated", "value": "{one}"}}}}, "other": {{"stringUnit": {{"state": "translated", "value": "{other}"}}}}}}}}}}"#
        )
    };
    let catalog = format!(
        r#"{{"sourceLanguage": "de", "strings": {{"k": {{"localizations": {{"de": {{"stringUnit": {{"state": "translated", "value": "%#@folders@ mit %#@files@"}}, "substitutions": {{"files": {}, "folders": {}}}}}}}}}}}, "version": "1.0"}}"#,
        plural(1, "%arg Datei", "%arg Dateien"),
        plural(2, "%arg Ordner", "%arg Ordnern")
    );
    let written = convert("xcstrings", &catalog, "stringsdict");
    let key = "<string>%2$#@folders@ mit %1$#@files@</string>";
    assert!(written.contains(key), "{written}");
    assert_eq!(convert("stringsdict", &written, "stringsdict"), written);
    assert!(convert("stringsdict", &written, "xcstrings").contains("\"%#@folders@ mit %#@files@\""));
}

// ─── The rest ────────────────────────────────────────────────────────────────

#[test]
fn a_broken_hjson_file_is_an_error() {
    for file in ["{s:[}", "{s:[", "{s:[a,", "[", "{s:{"] {
        let file = file.to_string();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn({
            let file = file.clone();
            move || sender.send(try_read("hjson", &file).is_err())
        });
        let result = receiver.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(result, Ok(true), "{file}");
    }
}

#[test]
fn a_workbook_has_every_text_as_it_is() {
    let texts_of = |text: &str| {
        let json = serde_json::json!({ "a": text }).to_string();
        let registry = FormatRegistry::new();
        let excel = registry.get("excel").unwrap();
        let bytes = excel.writer.write(&read("json", &json)).unwrap();
        texts(&excel.parser.parse(&bytes).unwrap())
    };
    for text in ["file_xml 版", "_x", "_x版版版版_", "_x0041_", "_x00é1_"] {
        assert_eq!(texts_of(text), [text]);
    }
}

#[test]
fn every_language_of_a_table_is_one() {
    let table = "key,en,hsb,pt-rBR,notes\na,A,H,P,n\n";
    let resource = read("csv", table);
    assert_eq!(resource.metadata.other_locales, ["hsb", "pt-rBR"]);
    assert_eq!(texts(&resource), ["A"]);
}

#[test]
fn a_text_and_a_group_can_have_one_name() {
    let csv = "key,value\nErrors,Errors\nErrors.Required,Required\nx.y,1\nx.y.z,2\nx.y.w[0],3\n";
    let expected = serde_json::json!({
        "Errors": "Errors",
        "Errors.Required": "Required",
        "x": {"y": "1", "y.z": "2", "y.w": ["3"]}
    });
    for format in [
        "json",
        "json5",
        "hjson",
        "toml",
        "ios-plist",
        "php-laravel",
        "yaml-plain",
    ] {
        assert!(warnings("csv", csv, format).is_empty(), "{format}");
        let written = convert("csv", csv, format);
        let json = convert(format, &written, "json");
        let json: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(json, expected, "{format}: {written}");
    }
    // Rails looks for `Errors.Required` in a group.
    assert!(warnings("csv", csv, "yaml-rails")[0].contains("named like a group"));
}

#[test]
fn a_fuzzy_text_is_not_one_to_show() {
    // msgfmt leaves it out as well.
    let po = "msgid \"\"\nmsgstr \"Language: de\\n\"\n\n#, fuzzy\nmsgid \"Save\"\nmsgstr \"Laden\"\n\nmsgid \"Close\"\nmsgstr \"Zu\"\n";
    assert_eq!(convert("po", po, "json"), "{\n  \"Close\": \"Zu\"\n}\n");
    assert!(warnings("po", po, "json")[0].starts_with("1 entries are not translated"));
    assert!(convert("po", po, "xliff").contains("Laden"));
    assert!(convert("po", po, "po").contains("#, fuzzy\nmsgid \"Save\"\nmsgstr \"Laden\""));
}

#[test]
fn only_resx_gets_the_data_of_resx() {
    let resx = "<root><data name=\"a\" xml:space=\"preserve\"><value>Text</value></data><data name=\"logo\" type=\"System.Resources.ResXFileRef, System.Windows.Forms\"><value>logo.png;System.Drawing.Bitmap</value></data><data name=\"&gt;&gt;b.Name\" xml:space=\"preserve\"><value>b</value></data></root>";
    assert_eq!(convert("resx", resx, "json"), "{\n  \"a\": \"Text\"\n}\n");
    let told = warnings("resx", resx, "json");
    assert!(
        told[0].starts_with("2 entries are data of the program"),
        "{told:?}"
    );
    assert_eq!(
        texts(&read("resx", &convert("resx", resx, "resx"))).len(),
        3
    );
}

#[test]
fn i18next_finds_a_text_by_its_context() {
    // `t("Open", { context: "verb" })` looks for `Open_verb`.
    let po = "msgid \"\"\nmsgstr \"Language: de\\nPlural-Forms: nplurals=2; plural=(n != 1);\\n\"\n\nmsgctxt \"verb\"\nmsgid \"Open\"\nmsgstr \"Öffnen\"\n\nmsgctxt \"menu\"\nmsgid \"file\"\nmsgid_plural \"files\"\nmsgstr[0] \"Datei\"\nmsgstr[1] \"Dateien\"\n";
    let json = convert("po", po, "i18next");
    assert_eq!(
        json,
        "{\n  \"Open_verb\": \"Öffnen\",\n  \"file_menu_one\": \"Datei\",\n  \"file_menu_other\": \"Dateien\"\n}\n"
    );
    assert!(!warnings("po", po, "i18next")
        .iter()
        .any(|w| w.contains("context")));
}

#[test]
fn an_empty_cell_of_a_table_is_not_translated() {
    // An empty text would hide the default one in an app.
    let csv = "key,en,fr\nsave,Save,Enregistrer\nhint,Hint,\n";
    let registry = FormatRegistry::new();
    let parser = &registry.get("csv").unwrap().parser;
    let french = parser.parse_locale(csv.as_bytes(), "fr").unwrap();
    let writer = registry.get("android-xml").unwrap().writer.as_ref();
    let told = check_conversion(&french, writer);
    assert!(told[0].message.starts_with("1 entries are not translated"));
    let written = write(french, "android-xml");
    assert!(!written.contains("hint"), "{written}");
    // The first language is the one with the texts.
    let english = convert("csv", "key,en,fr\nsave,,x\n", "json");
    assert_eq!(english, "{\n  \"save\": \"\"\n}\n");
}

// ─── Two entries that look like one ──────────────────────────────────────────

#[test]
fn the_old_text_of_an_obsolete_entry_belongs_to_it() {
    // `msgmerge --previous` and `msgattrib --clear-fuzzy` write such a file.
    let po = "msgid \"\"\nmsgstr \"\"\n\"Language: de\\n\"\n\nmsgid \"Active\"\nmsgstr \"Aktiv\"\n\n#~| msgid \"Old\"\n#~ msgid \"Older\"\n#~ msgstr \"Alter\"\n";
    assert_eq!(convert("po", po, "json"), "{\n  \"Active\": \"Aktiv\"\n}\n");
    let back = convert("po", po, "po");
    assert!(back.contains("\nmsgid \"Active\"\n"), "{back}");
    assert!(
        back.contains("#~| msgid \"Old\"\n#~ msgid \"Older\""),
        "{back}"
    );
}

#[test]
fn a_message_that_qt_no_longer_has_does_not_hide_one_that_it_has() {
    let ts = qt(
        r#"<message><source>Open</source><comment>old hint</comment><translation type="vanished">Oeffnen</translation></message><message><source>Open</source><translation>Oeffnen</translation></message><message><source>Open</source><comment>verb</comment><translation>Oeffnen</translation></message>"#,
    );
    let resource = read("qt", &ts);
    let active: Vec<&str> = resource
        .entries
        .values()
        .filter(|e| !e.obsolete)
        .map(|e| e.key.as_str())
        .collect();
    assert_eq!(active, ["Win\u{4}Open", "Win\u{4}Open\u{4}verb"]);
    let back = write(resource, "qt");
    assert_eq!(back.matches("<message>").count(), 3, "{back}");
    let ids = qt(
        r#"<message id="old"><source>A</source><translation type="obsolete">a</translation></message><message id="new"><source>A</source><translation>b</translation></message>"#,
    );
    let back = convert("qt", &ids, "qt");
    assert!(
        back.contains("<message id=\"old\">") && back.contains("<message id=\"new\">"),
        "{back}"
    );
    let po = "msgid \"\"\nmsgstr \"Language: de\\n\"\n\n#~ msgid \"A\"\n#~ msgstr \"alt\"\n\nmsgid \"A\"\nmsgstr \"neu\"\n";
    assert_eq!(convert("po", po, "json"), "{\n  \"A\": \"neu\"\n}\n");
    assert!(convert("po", po, "po").contains("#~ msgstr \"alt\""));
}

#[test]
fn units_with_one_name_stay_apart_in_gettext() {
    let unit = |id: &str, text: &str| {
        format!(
            r#"<trans-unit id="{id}"><source>Open</source><target>{text}</target><context-group><context context-type="x-disambiguation">menu</context></context-group></trans-unit>"#
        )
    };
    let po = convert(
        "xliff",
        &xliff(&(unit("a", "Öffnen") + &unit("b", "Offen"))),
        "po",
    );
    let names: Vec<&str> = po.lines().filter(|l| l.starts_with("msgctxt")).collect();
    assert_eq!(names, ["msgctxt \"a\"", "msgctxt \"b\""], "{po}");
}

#[test]
fn a_key_can_look_like_a_kind_of_android() {
    let json = r#"{"string/title": "a", "title": "b"}"#;
    let written = convert("json", json, "android-xml");
    assert!(
        written.contains("name=\"string/title\"") && written.contains("name=\"title\""),
        "{written}"
    );
}

#[test]
fn every_text_has_a_key_of_its_own() {
    let json = r#"{"k": ["real"], "k[0]": "literal", "Items ": [{"name": "x"}], "": {"title": "y"}, "[0]": "z"}"#;
    let po = convert("json", json, "po");
    for text in ["real", "literal", "x", "y", "z"] {
        assert!(po.contains(&format!("msgstr \"{text}\"")), "{text}: {po}");
    }
    let back: serde_json::Value = serde_json::from_str(&convert("json", json, "json")).unwrap();
    assert_eq!(
        back,
        serde_json::from_str::<serde_json::Value>(json).unwrap()
    );
}

#[test]
fn each_file_of_an_xliff_document_keeps_its_texts() {
    // Xcode finds the texts by the file.
    let part = |file: &str, units: &[(&str, &str)]| {
        let unit = |(id, text): &(&str, &str)| {
            format!(
                r#"<trans-unit id="{id}"><source>{id}</source><target>{text}</target></trans-unit>"#
            )
        };
        let units: String = units.iter().map(unit).collect();
        format!(
            r#"<file original="App/{file}.strings" source-language="en" target-language="de" datatype="plaintext"><body>{units}</body></file>"#
        )
    };
    let document = format!(
        "{XLIFF}{}{}</xliff>",
        part("Localizable", &[("title", "Titel"), ("save", "Sichern")]),
        part("InfoPlist", &[("CFBundleName", "Name"), ("title", "Kopf")])
    );
    for format in ["xliff", "xliff2"] {
        let written = convert("xliff", &document, format);
        let back = read(format, &written);
        let files: Vec<(&str, &str)> = back
            .entries
            .values()
            .map(|e| {
                (
                    e.source.as_deref().unwrap(),
                    e.part.as_deref().unwrap_or(""),
                )
            })
            .collect();
        assert_eq!(written.matches("<file ").count(), 2, "{written}");
        assert_eq!(
            files.iter().map(|f| f.0).collect::<Vec<_>>(),
            ["title", "save", "CFBundleName", "title"],
            "{written}"
        );
        assert!(
            !written.contains("App/InfoPlist.strings/title"),
            "{written}"
        );
        assert_eq!(convert(format, &written, format), written);
    }
}

// ─── What the user has to know ───────────────────────────────────────────────

#[test]
fn a_text_in_place_of_a_missing_one_is_told() {
    let list = xliff(
        r#"<trans-unit id="days[0]"><source>Monday</source><target>Montag</target></trans-unit><trans-unit id="days[1]"><source>Tuesday</source></trans-unit>"#,
    );
    let told = warnings("xliff", &list, "android-xml");
    assert!(
        told[0].starts_with("1 items of lists are not translated"),
        "{told:?}"
    );
    let po = "msgid \"\"\nmsgstr \"Language: de\\nPlural-Forms: nplurals=2; plural=(n != 1);\\n\"\n\nmsgid \"a file\"\nmsgid_plural \"files\"\nmsgstr[0] \"eine Datei\"\nmsgstr[1] \"\"\n";
    let told = warnings("po", po, "android-xml");
    assert!(
        told[0].starts_with("1 entries have plural forms without a text"),
        "{told:?}"
    );
    let options = "msgid \"\"\nmsgstr \"Language: de\\n\"\n\nmsgid \"Option\"\nmsgstr \"Wahl\"\n\nmsgid \"Option[s]\"\nmsgstr \"\"\n";
    let told = warnings("po", options, "json");
    assert!(
        told[0].starts_with("1 entries are not translated"),
        "{told:?}"
    );
}

#[test]
fn shorter_variants_are_kept_or_told() {
    let ts = r#"<?xml version="1.0"?><!DOCTYPE TS><TS version="2.1" language="de_DE"><context><name>M</name><message numerus="yes"><source>%n f</source><translation><numerusform variants="yes"><lengthvariant>%n Datei</lengthvariant><lengthvariant>%n D.</lengthvariant></numerusform><numerusform>%n Dateien</numerusform></translation></message></context></TS>"#;
    let back = convert("qt", ts, "qt");
    assert!(
        back.contains("<lengthvariant>%n D.</lengthvariant>"),
        "{back}"
    );
    assert_eq!(convert("qt", &back, "qt"), back);
    let told = warnings("qt", ts, "json");
    assert!(
        told.iter().any(|w| w.contains("shorter variants")),
        "{told:?}"
    );
}

#[test]
fn a_comment_stays_with_every_kind_of_text() {
    let android = "<resources>\n<!-- About a -->\n<string name=\"a\">A</string>\n<!-- About b -->\n<plurals name=\"b\"><item quantity=\"one\">%d B</item><item quantity=\"other\">%d Bs</item></plurals>\n<!-- About c -->\n<string-array name=\"c\"><item>C</item><item>D</item></string-array>\n<!-- About e.f -->\n<string name=\"e.f\">F</string>\n</resources>";
    let registry = FormatRegistry::new();
    for format in registry.list() {
        let told = warnings("android-xml", android, format.id);
        let written = format.writer.write(&prepare(
            read("android-xml", android),
            format.writer.as_ref(),
        ));
        let resource = format.parser.parse(&written.unwrap()).unwrap();
        let comments = |entry: &I18nEntry| {
            let comments = entry.comments.iter().map(|c| c.text.trim().to_string());
            comments.collect::<Vec<_>>().join(" ")
        };
        let found: Vec<String> = resource.entries.values().map(comments).collect();
        let lost: Vec<&str> = ["About a", "About b", "About c", "About e.f"]
            .into_iter()
            .filter(|comment| !found.iter().any(|found| found.contains(comment)))
            .collect();
        let is_told = told.iter().any(|w| w.contains("comments"));
        assert!(
            lost.is_empty() || is_told,
            "{}: {lost:?} {found:?}",
            format.id
        );
    }
}

// ─── Lists, tables and scripts ───────────────────────────────────────────────

#[test]
fn an_item_of_a_list_can_have_two_lines() {
    let unit = |values: [&str; 2]| serde_json::json!({"stringSet": {"state": "translated", "values": values}});
    let catalog = serde_json::json!({"sourceLanguage": "en", "version": "1.0", "strings": {"p": {"localizations": {
        "en": unit(["Line one\nline two", "Second"]), "de": unit(["Erste", "Zweite"])
    }}}})
    .to_string();
    let registry = FormatRegistry::new();
    let parser = &registry.get("xcstrings").unwrap().parser;
    let german = parser.parse_locale(catalog.as_bytes(), "de").unwrap();
    let xliff = read("xliff", &write(german, "xliff"));
    let sources: Vec<&str> = xliff
        .entries
        .values()
        .filter_map(|e| e.source.as_deref())
        .collect();
    assert_eq!(sources, ["Line one\nline two", "Second"]);
}

#[test]
fn a_unit_can_name_the_source_language_with_its_region() {
    let units = tmx(
        r#"<tu tuid="a"><tuv xml:lang="en-US"><seg>Color</seg></tuv><tuv xml:lang="de"><seg>Farbe</seg></tuv></tu><tu tuid="b"><tuv xml:lang="en"><seg>Save</seg></tuv><tuv xml:lang="de"><seg>Sichern</seg></tuv></tu>"#,
    );
    let resource = read("tmx", &units);
    assert_eq!(resource.metadata.locale.as_deref(), Some("de"));
    assert_eq!(resource.entries["a"].source.as_deref(), Some("Color"));
    // British English is a translation of the English in the same unit.
    let british = tmx(
        r#"<tu tuid="a"><tuv xml:lang="en"><seg>Color</seg></tuv><tuv xml:lang="en-GB"><seg>Colour</seg></tuv></tu>"#,
    );
    assert_eq!(texts(&read("tmx", &british)), ["Colour"]);
}

#[test]
fn a_comment_in_a_script_belongs_to_the_key_below_it() {
    let object = "{\n  home: {\n    // Of the start page\n    title: \"Home\",\n  },\n  settings: {\n    // Of the settings\n    title: \"Settings\", // The page\n    // How many\n    items_one: \"{{count}} item\",\n    items_other: \"{{count}} items\",\n    list: [\n      { title: \"a\" },\n      // Of the second\n      { title: \"b\" },\n    ],\n    /**\n     * From Monday\n     */\n    days: [\"Mo\", \"Tu\"],\n    // Far away\n\n    \"it's\": \"x\",\n  },\n}";
    for (format, start) in [
        ("typescript", "export default "),
        ("javascript", "module.exports = "),
    ] {
        let resource = read(format, &format!("{start}{object};\n"));
        let comment = |key: &str| {
            let comments = resource.entries[key].comments.iter();
            comments.map(|c| c.text.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(comment("home.title"), ["Of the start page"], "{format}");
        assert_eq!(
            comment("settings.title"),
            ["Of the settings", "The page"],
            "{format}"
        );
        assert_eq!(comment("settings.items"), ["How many"], "{format}");
        assert_eq!(
            comment("settings.list[0].title"),
            Vec::<&str>::new(),
            "{format}"
        );
        assert_eq!(
            comment("settings.list[1].title"),
            ["Of the second"],
            "{format}"
        );
        assert_eq!(comment("settings.days"), ["From Monday"], "{format}");
        assert_eq!(comment("settings.it's"), Vec::<&str>::new(), "{format}");
        let back = write(resource, format);
        for lines in [
            "    // How many\n    items_one: ",
            "// Of the second\n        title: \"b\"",
            "    // From Monday\n    days: ",
        ] {
            assert_eq!(back.matches(lines).count(), 1, "{lines}: {back}");
        }
        assert_eq!(convert(format, &back, format), back);
    }
}

#[test]
fn large_files_do_not_take_minutes() {
    let start = std::time::Instant::now();
    let lines = |line: &dyn Fn(usize) -> String| (0..20_000).map(line).collect::<String>();
    let script = format!(
        "// Texts\nexport default {{\n{}}};\n",
        lines(&|i| format!("  key_{i}: \"Text {i}\",\n"))
    );
    assert_eq!(read("typescript", &script).entries.len(), 20_000);
    assert_eq!(read("javascript", &script).entries.len(), 20_000);
    let units = tmx(&lines(&|i| {
        format!(
            r#"<tu><tuv xml:lang="en"><seg>OK</seg></tuv><tuv xml:lang="de"><seg>ok {i}</seg></tuv></tu>"#
        )
    }));
    assert_eq!(read("tmx", &units).entries.len(), 20_000);
    let items: Vec<String> = (0..20_000).map(|i| format!("Text {i}")).collect();
    let list = serde_json::json!({ "list": items }).to_string();
    assert_eq!(convert("json", &list, "csv").lines().count(), 20_001);
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

// ─── One text in two places ──────────────────────────────────────────────────

#[test]
fn a_text_that_two_files_of_a_document_share_stays_in_both() {
    let file = |name: &str, note: &str, state: &str| {
        format!(
            r#"<file original="{name}" source-language="en" target-language="de" datatype="plaintext"><body><trans-unit id="ok"><source>OK</source><target state="{state}">OK</target><note>{note}</note></trans-unit></body></file>"#
        )
    };
    let document = format!(
        "{XLIFF}{}{}</xliff>",
        file("Login.strings", "On the button", "translated"),
        file(
            "Settings.strings",
            "In the dialog",
            "needs-review-translation"
        )
    );
    for format in ["xliff", "xliff2"] {
        let written = convert("xliff", &document, format);
        for part in [
            "Login.strings",
            "Settings.strings",
            "On the button",
            "In the dialog",
            "needs-review",
        ] {
            assert!(written.contains(part), "{part}: {written}");
        }
        assert_eq!(convert(format, &written, format), written);
    }
    // An app has the text once, with what both files say about it.
    assert_eq!(
        convert("xliff", &document, "json"),
        "{\n  \"ok\": \"OK\"\n}\n"
    );
    let android = convert("xliff", &document, "android-xml");
    assert_eq!(android.matches("<string ").count(), 1, "{android}");
    assert!(
        android.contains("On the button") && android.contains("In the dialog"),
        "{android}"
    );
}

#[test]
fn the_files_of_an_xliff_2_document_need_no_original() {
    let file = |id: &str, text: &str| {
        format!(
            r#"<file id="{id}"><unit id="title"><segment><source>Title</source><target>{text}</target></segment></unit></file>"#
        )
    };
    let document = format!(
        r#"<xliff xmlns="urn:oasis:names:tc:xliff:document:2.0" version="2.0" srcLang="en" trgLang="de">{}{}</xliff>"#,
        file("home", "Start"),
        file("settings", "Einstellungen")
    );
    let written = convert("xliff2", &document, "xliff2");
    for line in [
        r#"<file id="home">"#,
        r#"<file id="settings">"#,
        r#"<unit id="title">"#,
    ] {
        assert!(written.contains(line), "{line}: {written}");
    }
    assert_eq!(written.matches(r#"<unit id="title">"#).count(), 2);
    assert_eq!(convert("xliff2", &written, "xliff2"), written);
    let one = document.replace(&file("settings", "Einstellungen"), "");
    assert!(convert("xliff2", &one, "xliff2").contains(r#"<file id="home">"#));
}

#[test]
fn a_memory_keeps_what_it_knows_about_a_text() {
    let unit = |attributes: &str, inside: &str| {
        format!(
            r#"<tu tuid="a" creationdate="20200101T000000Z" usagecount="3"><prop type="x-context">menu</prop><tuv xml:lang="en"><seg>Save</seg></tuv><tuv xml:lang="de" {attributes}>{inside}<seg>Sichern</seg></tuv></tu>"#
        )
    };
    let file = tmx(&unit(
        r#"changedate="20210101T000000Z""#,
        r#"<note>Checked</note><prop type="x-mt-origin">DeepL</prop>"#,
    ));
    let written = convert("tmx", &file, "tmx");
    for part in [
        r#"creationdate="20200101T000000Z""#,
        r#"usagecount="3""#,
        r#"<prop type="x-context">menu</prop>"#,
        r#"<tuv xml:lang="de" changedate="20210101T000000Z">"#,
        r#"<prop type="x-mt-origin">DeepL</prop>"#,
        "<note>Checked</note>",
    ] {
        assert!(written.contains(part), "{part}: {written}");
    }
    assert_eq!(convert("tmx", &written, "tmx"), written);
    let told = warnings("tmx", &file, "json");
    assert!(
        told.iter().any(|w| w.contains("custom properties")),
        "{told:?}"
    );
}

#[test]
fn a_language_that_a_memory_has_no_text_for_is_an_error() {
    let file = tmx(
        r#"<tu tuid="a"><tuv xml:lang="en-US"><seg>Color</seg></tuv><tuv xml:lang="de"><seg>Farbe</seg></tuv></tu>"#,
    );
    let registry = FormatRegistry::new();
    let parser = &registry.get("tmx").unwrap().parser;
    let read = |locale: &str| parser.parse_locale(file.as_bytes(), locale);
    let error = read("en-AU").unwrap_err().to_string();
    assert!(error.contains("no en-AU in this file"), "{error}");
    assert_eq!(texts(&read("en_us").unwrap()), ["Color"]);
}

// ─── Lists of several entries ────────────────────────────────────────────────

#[test]
fn a_list_has_what_is_known_about_all_its_items() {
    let properties = "# Shown first\nsteps[0]=Open\n# The verb\nsteps[1]=Record\n";
    let android = convert("java-properties", properties, "android-xml");
    assert!(
        android.contains("Shown first") && android.contains("The verb"),
        "{android}"
    );
}

#[test]
fn a_list_is_translated_if_any_item_is() {
    let po = |first: &str, second: &str| {
        format!("msgid \"\"\nmsgstr \"Language: de\\n\"\n\n{first}\n\n{second}\n")
    };
    let item = |i: usize, source: &str, text: &str, flags: &str| {
        format!("{flags}msgctxt \"days[{i}]\"\nmsgid \"{source}\"\nmsgstr \"{text}\"")
    };
    let keyed = |po: String| po.replace("Language: de\\n", "Language: de\\nX-Keys: msgctxt\\n");
    // A fuzzy text is not one to show, wherever it is in the list.
    for (first, second, shown) in [
        ("#, fuzzy\n", "", ["Monday", "Dienstag"]),
        ("", "#, fuzzy\n", ["Montag", "Tuesday"]),
    ] {
        let file = keyed(po(
            &item(0, "Monday", "Montag", first),
            &item(1, "Tuesday", "Dienstag", second),
        ));
        let android = convert("po", &file, "android-xml");
        for text in shown {
            assert!(
                android.contains(&format!("<item>{text}</item>")),
                "{android}"
            );
        }
        let told = warnings("po", &file, "android-xml");
        assert!(told[0].starts_with("1 items of lists"), "{told:?}");
    }
    // A name is no text. Without a source text, there is nothing to fill the gap.
    let names = po(
        "msgid \"tips[0]\"\nmsgstr \"Eins\"",
        "msgid \"tips[1]\"\nmsgstr \"\"",
    );
    let android = convert("po", &names, "android-xml");
    assert!(!android.contains("tips"), "{android}");
    let told = warnings("po", &names, "android-xml");
    assert!(
        told[0].contains("not translated and will be left out"),
        "{told:?}"
    );
}

#[test]
fn a_list_can_refer_to_texts_in_other_files() {
    let android = r#"<resources><string name="ok">OK</string><string-array name="b"><item>@string/ok</item><item>@string/cancel_from_library</item></string-array></resources>"#;
    let told = warnings("android-xml", android, "po");
    assert!(
        told.iter()
            .any(|w| w.contains("@string/cancel_from_library")),
        "{told:?}"
    );
    assert!(convert("android-xml", android, "po").contains("msgstr \"OK\""));
}

// ─── gettext ─────────────────────────────────────────────────────────────────

#[test]
fn the_previous_plural_and_context_stay_apart() {
    let previous = "#| msgctxt \"old menu\"\n#| msgid \"\"\n#| \"one \"\n#| \"file\"\n#| msgid_plural \"\"\n#| \"many \"\n#| \"files\"\n";
    let po = format!("msgid \"\"\nmsgstr \"\"\n\"Language: de\\n\"\n\"Plural-Forms: nplurals=2; plural=(n != 1);\\n\"\n\n#, fuzzy\n{previous}msgid \"a file\"\nmsgid_plural \"files\"\nmsgstr[0] \"Datei\"\nmsgstr[1] \"Dateien\"\n");
    let written = convert("po", &po, "po");
    for line in [
        "#| msgctxt \"old menu\"",
        "#| msgid \"one file\"",
        "#| msgid_plural \"many files\"",
    ] {
        assert!(written.contains(line), "{line}: {written}");
    }
    assert_eq!(convert("po", &written, "po"), written);
    let told = warnings("po", &po, "xliff");
    assert!(!told.iter().any(|w| w.contains("properties")), "{told:?}");
}

#[test]
fn qt_messages_are_found_by_their_id() {
    let message = |id: &str, source: &str, text: &str| {
        format!(
            r#"<message id="{id}"><source>{source}</source><translation>{text}</translation></message>"#
        )
    };
    let ts = qt(&(message("app-title", "", "Titre") + &message("menu.open", "Open", "Ouvrir")));
    let po = convert("qt", &ts, "po");
    for entry in [
        "msgctxt \"app-title\"\nmsgid \"\"\nmsgstr \"Titre\"",
        "msgctxt \"menu.open\"\nmsgid \"Open\"\nmsgstr \"Ouvrir\"",
    ] {
        assert!(po.contains(entry), "{po}");
    }
    let back = convert("po", &po, "qt");
    assert!(
        back.contains(r#"<message id="app-title">"#)
            && back.contains(r#"<message id="menu.open">"#),
        "{back}"
    );
    let told = warnings("qt", &ts, "po");
    assert!(!told.iter().any(|w| w.contains("name")), "{told:?}");
}

#[test]
fn the_ids_of_xliff_units_survive_gettext() {
    let units = |id: &str| {
        xliff(&format!(
            r#"<trans-unit id="{id}"><source>Save</source><target>Sichern</target><note>Button</note></trans-unit>"#
        ))
    };
    let po = convert("xliff", &units("a1b2"), "po");
    // gettext still finds the text by its source text.
    assert!(
        po.contains("#. id: a1b2\nmsgid \"Save\"\nmsgstr \"Sichern\""),
        "{po}"
    );
    assert_eq!(convert("po", &po, "po"), po);
    let back = convert("po", &po, "xliff");
    assert!(back.contains(r#"<trans-unit id="a1b2""#), "{back}");
    assert!(!back.contains("id: a1b2"), "{back}");
    let plain = convert("xliff", &units("Save"), "po");
    assert!(
        !plain.contains("id:") && !plain.contains("X-Keys"),
        "{plain}"
    );
    // In other files, such a comment is one of the developer.
    let other =
        "msgid \"\"\nmsgstr \"Language: de\\n\"\n\n#. id: 5\nmsgid \"Save\"\nmsgstr \"Sichern\"\n";
    assert_eq!(
        convert("po", other, "json"),
        "{\n  \"Save\": \"Sichern\"\n}\n"
    );
}

#[test]
fn three_forms_without_a_language_are_a_guess() {
    let po = |header: &str| {
        format!("msgid \"\"\nmsgstr \"MIME-Version: 1.0\\n{header}\"\n\nmsgid \"file\"\nmsgid_plural \"files\"\nmsgstr[0] \"a\"\nmsgstr[1] \"b\"\nmsgstr[2] \"c\"\n")
    };
    let is_told = |header: &str| {
        let told = warnings("po", &po(header), "i18next");
        told.iter().any(|w| w.contains("does not say its language"))
    };
    assert!(is_told(""));
    assert!(!is_told("Language: ru\\n"));
    assert!(!is_told("Plural-Forms: nplurals=3; plural=(n%10==1 && n%100!=11 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2);\\n"));
    let po = po("");
    assert!(warnings("po", &po, "po").is_empty());
}

// ─── Apple ───────────────────────────────────────────────────────────────────

#[test]
fn the_number_of_a_stringsdict_plural_can_be_in_no_form() {
    // Foundation shows "Ann and others liked it" for "Ann" and 5.
    let string = |text: &str| format!("<string>{text}</string>");
    let file = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>liked_by</key><dict><key>NSStringLocalizedFormatKey</key>{}<key>others</key><dict><key>NSStringFormatSpecTypeKey</key>{}<key>NSStringFormatValueTypeKey</key>{}<key>one</key>{}<key>other</key>{}</dict></dict></dict></plist>"#,
        string("%2$#@others@"),
        string("NSStringPluralRuleType"),
        string("lu"),
        string("%1$@ liked it"),
        string("%1$@ and others liked it")
    );
    let written = convert("stringsdict", &file, "stringsdict");
    assert!(
        written.contains("<string>%2$#@liked_by@</string>"),
        "{written}"
    );
    assert!(written.contains("<string>lu</string>"), "{written}");
}

#[test]
fn a_count_is_a_whole_number() {
    let android = r#"<resources><plurals name="upload"><item quantity="one">%1$.1f MB in %2$d file</item><item quantity="other">%1$.1f MB in %2$d files</item></plurals></resources>"#;
    let written = convert("android-xml", android, "stringsdict");
    assert!(
        written.contains("<string>%2$#@upload@</string>"),
        "{written}"
    );
    assert!(written.contains("<string>d</string>"), "{written}");
}

// ─── Names and texts that a build refuses ────────────────────────────────────

#[test]
fn android_names_are_names_in_java_as_well() {
    let json = r#"{"class": "a", "continue": "b", "classes": "c"}"#;
    let told = warnings("json", json, "android-xml");
    assert!(
        told[0].starts_with("2 entries have names Android does not accept"),
        "{told:?}"
    );
    // The code has one name for all of these, and finds one text.
    let json = r#"{"save_all": "a", "save-all": "b", "save.all": "c", "save": "d"}"#;
    let told = warnings("json", json, "android-xml");
    assert!(
        told[0].starts_with("3 entries have the same name"),
        "{told:?}"
    );
}

#[test]
fn a_percent_sign_is_not_always_a_placeholder() {
    // Lint reads `% a` as one and ends the build.
    let json = r#"{"a": "25% aujourd'hui", "b": "50 % de rabais", "c": "%s: 25% aujourd'hui", "d": "100%"}"#;
    let android = convert("json", json, "android-xml");
    let is_plain = |name: &str| android.contains(&format!("name=\"{name}\" formatted=\"false\""));
    assert_eq!(
        ["a", "b", "c", "d"].map(is_plain),
        [true, true, true, false],
        "{android}"
    );
}

#[test]
fn a_resx_text_can_say_that_it_is_one() {
    let resx = r#"<root><data name="a" type="System.String, mscorlib"><value>Text</value></data><data name="b" type="System.Int32, mscorlib"><value>5</value></data></root>"#;
    assert_eq!(convert("resx", resx, "json"), "{\n  \"a\": \"Text\"\n}\n");
}

// ─── INI and scripts ─────────────────────────────────────────────────────────

#[test]
fn an_ini_file_is_read_as_its_program_does() {
    let json = |ini: &str| {
        let json = convert("ini", ini, "json");
        serde_json::from_str::<serde_json::Value>(&json).unwrap()
    };
    // `:` is a separator as well, and a text can have `=` in it.
    assert_eq!(
        json("[a]\nsum: 1 + 1 = 2\nmenu:file = File\n"),
        serde_json::json!({"a": {"sum": "1 + 1 = 2", "menu:file": "File"}})
    );
    // Python writes the next line of a text further in.
    assert_eq!(
        json("[a]\nlong = one\n  two\n  = three\nnext = x\n"),
        serde_json::json!({"a": {"long": "one\ntwo\n= three", "next": "x"}})
    );
    // Joomla and PHP have every text in quotes.
    let quoted = "SAVE=\"Save\"\nSAY=\"Say \\\"hi\\\"\"\nEMPTY=\"\"\n";
    assert_eq!(
        json(quoted),
        serde_json::json!({"SAVE": "Save", "SAY": "Say \"hi\"", "EMPTY": ""})
    );
    assert_eq!(convert("ini", quoted, "ini"), quoted);
    let error = try_read("ini", "[a]\nkey = x\nno separator\n").unwrap_err();
    assert!(error.to_string().contains("line 3"), "{error}");
}

#[test]
fn a_script_is_read_from_what_it_exports() {
    let json = |format: &str, script: &str| convert(format, script, "json");
    for (format, script) in [
        ("javascript", "const extra = {};\nexport default { a: 'x' };"),
        ("javascript", "const extra = { b: 1 };\nconst texts = { a: 'x' };\nmodule.exports = texts;"),
        ("typescript", "import { M } from './m';\ninterface T { b: string }\nconst texts: M = { a: 'x' };\nexport default texts;"),
        ("typescript", "import { M } from './m';\nexport const texts: M = { a: 'x' } as const;"),
        ("typescript", "export default defineMessages({ a: 'x' });"),
        ("javascript", "// { b: 1 }\nexports.texts = { a: 'x' };"),
    ] {
        assert_eq!(json(format, script), "{\n  \"a\": \"x\"\n}\n", "{script}");
    }
    let two = "export const en = { a: 'x' };\nexport const de = { a: 'y' };\n";
    let error = try_read("typescript", two).unwrap_err().to_string();
    assert!(error.contains("en, de"), "{error}");
}

#[test]
fn neon_lists_on_one_line_are_no_texts() {
    for value in ["[One, Two]", "{a: b}"] {
        assert!(try_read("neon", &format!("items: {value}\n")).is_err());
    }
}
