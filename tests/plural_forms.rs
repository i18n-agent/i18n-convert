//! A plural form is either in the output or in a warning, for every format.

use i18n_convert::convert::{check_conversion, prepare};
use i18n_convert::formats::{
    numbered_plural_forms, plural_form, po, qt_linguist, FormatParser, FormatRegistry, FormatWriter,
};
use i18n_convert::ir::*;
use indexmap::IndexMap;

fn arabic() -> PluralSet {
    PluralSet {
        zero: Some("لا ملفات".into()),
        one: Some("ملف واحد".into()),
        two: Some("ملفان".into()),
        few: Some("%d ملفات".into()),
        many: Some("%d ملفًا".into()),
        other: "%d ملف".into(),
        ..Default::default()
    }
}

fn resource(locale: Option<&str>, value: EntryValue) -> I18nResource {
    I18nResource {
        metadata: ResourceMetadata {
            source_format: FormatId::JsonStructured,
            locale: locale.map(String::from),
            ..Default::default()
        },
        entries: IndexMap::from([(
            "files".to_string(),
            I18nEntry {
                key: "files".into(),
                value,
                ..Default::default()
            },
        )]),
    }
}

fn plural_of(resource: &I18nResource) -> PluralSet {
    match &resource.entries.values().next().unwrap().value {
        EntryValue::Plural(set) => set.clone(),
        other => panic!("expected a plural, got {other:?}"),
    }
}

/// Everything the format stores, also inside a zipped workbook.
fn stored(format: &str, original: &I18nResource) -> String {
    let registry = FormatRegistry::new();
    let format = registry.get(format).unwrap();
    let bytes = format.writer.write(original).unwrap();
    let back = format.parser.parse(&bytes);
    format!("{}{:?}", String::from_utf8_lossy(&bytes), back.ok())
}

#[test]
fn no_format_drops_a_plural_form_without_a_warning() {
    let forms = ["لا ملفات", "ملف واحد", "ملفان", "%d ملفات", "%d ملفًا"];
    for locale in [Some("ar"), Some("en"), None] {
        let original = resource(locale, EntryValue::Plural(arabic()));
        for format in FormatRegistry::new().list() {
            let stored = stored(format.id, &original);
            let lost: Vec<_> = forms.iter().filter(|f| !stored.contains(**f)).collect();
            let warnings = check_conversion(&original, format.writer.as_ref());
            let warned = warnings.iter().any(|w| w.lost_attribute.contains("plural"));
            assert_eq!(
                !lost.is_empty(),
                warned,
                "{} for {locale:?}: lost {lost:?}, warnings {warnings:?}",
                format.id
            );
        }
    }
}

#[test]
fn no_format_drops_a_plural_variable_without_a_warning() {
    let variable = |name: &str| PluralVariable {
        name: name.into(),
        format_specifier: Some("d".into()),
        arg_num: None,
        plural_set: PluralSet {
            one: Some(format!("one {name}")),
            other: format!("many {name}"),
            ..Default::default()
        },
    };
    let original = resource(
        Some("en"),
        EntryValue::MultiVariablePlural(MultiVariablePlural {
            pattern: "%#@files@ in %#@folders@".into(),
            variables: IndexMap::from([
                ("files".to_string(), variable("files")),
                ("folders".to_string(), variable("folders")),
            ]),
        }),
    );
    for format in FormatRegistry::new().list() {
        let stored = stored(format.id, &original);
        let kept = stored.contains("one files") && stored.contains("many folders");
        let warnings = check_conversion(&original, format.writer.as_ref());
        let warned = warnings.iter().any(|w| w.lost_attribute == "plurals");
        assert_eq!(
            !kept, warned,
            "{}: kept {kept}, warnings {warnings:?}",
            format.id
        );
        assert!(!stored.contains("[unsupported]"), "{}", format.id);
    }
}

#[test]
fn a_po_file_has_all_arabic_forms_and_the_header_to_use_them() {
    let original = resource(Some("ar"), EntryValue::Plural(arabic()));
    assert!(check_conversion(&original, &po::Writer).is_empty());
    let written = String::from_utf8(po::Writer.write(&original).unwrap()).unwrap();
    for line in [
        "\"Language: ar\\n\"",
        "\"Content-Type: text/plain; charset=UTF-8\\n\"",
        "msgstr[0] \"لا ملفات\"",
        "msgstr[5] \"%d ملف\"",
    ] {
        assert!(written.contains(line), "{line} is missing in:\n{written}");
    }
    assert!(
        written.contains("\"Plural-Forms: nplurals=6; plural=("),
        "{written}"
    );
    let back = po::Parser.parse(written.as_bytes()).unwrap();
    assert_eq!(plural_of(&back), arabic());
    assert_eq!(back.metadata.locale.as_deref(), Some("ar"));
}

#[test]
fn the_third_polish_form_is_many() {
    let po_file = "msgid \"\"\nmsgstr \"\"\n\"Language: pl\\n\"\n\"Plural-Forms: nplurals=3; plural=(n==1 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2);\\n\"\n\nmsgid \"file\"\nmsgid_plural \"files\"\nmsgstr[0] \"plik\"\nmsgstr[1] \"pliki\"\nmsgstr[2] \"plików\"\n";
    let resource = po::Parser.parse(po_file.as_bytes()).unwrap();
    let set = plural_of(&resource);
    assert_eq!(set.one.as_deref(), Some("plik"));
    assert_eq!(set.few.as_deref(), Some("pliki"));
    assert_eq!(set.many.as_deref(), Some("plików"));
    assert_eq!(set.other, "plików", "the form other formats require");

    let written = String::from_utf8(po::Writer.write(&resource).unwrap()).unwrap();
    assert!(
        written.contains("msgstr[2] \"plików\"") && !written.contains("msgstr[3]"),
        "{written}"
    );
    assert!(check_conversion(&resource, &po::Writer).is_empty());
}

#[test]
fn a_form_for_fractions_is_only_a_note() {
    let russian = PluralSet {
        one: Some("%d файл".into()),
        few: Some("%d файла".into()),
        many: Some("%d файлов".into()),
        other: "%d файла (дробь)".into(),
        ..Default::default()
    };
    let warnings = check_conversion(
        &resource(Some("ru"), EntryValue::Plural(russian)),
        &po::Writer,
    );
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].severity, WarningSeverity::Info);
    assert!(
        warnings[0].message.contains("other"),
        "{}",
        warnings[0].message
    );
}

#[test]
fn an_unknown_language_is_named_as_the_reason() {
    let warnings = check_conversion(&resource(None, EntryValue::Plural(arabic())), &po::Writer);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].severity, WarningSeverity::Error);
    let message = &warnings[0].message;
    for part in ["zero", "two", "few", "many", "--locale"] {
        assert!(message.contains(part), "{part} is missing in: {message}");
    }
    assert_eq!(warnings[0].affected_keys, ["files"]);
}

#[test]
fn a_po_file_without_a_plural_header_loses_no_form() {
    let po_file = "msgid \"file\"\nmsgid_plural \"files\"\nmsgstr[0] \"a\"\nmsgstr[1] \"b\"\nmsgstr[2] \"c\"\n";
    let set = plural_of(&po::Parser.parse(po_file.as_bytes()).unwrap());
    assert_eq!(
        (set.one.as_deref(), set.few.as_deref(), set.other.as_str()),
        (Some("a"), Some("b"), "c")
    );
}

#[test]
fn a_qt_file_has_the_forms_qt_expects() {
    let original = resource(Some("ar"), EntryValue::Plural(arabic()));
    assert!(check_conversion(&original, &qt_linguist::Writer).is_empty());
    let written = qt_linguist::Writer.write(&original).unwrap();
    let text = String::from_utf8(written.clone()).unwrap();
    assert_eq!(text.matches("<numerusform>").count(), 6, "{text}");
    assert_eq!(
        plural_of(&qt_linguist::Parser.parse(&written).unwrap()),
        arabic()
    );

    // Hungarian has one form in Qt, whatever the number.
    let hungarian = PluralSet {
        one: Some("egy fájl".into()),
        other: "%n fájl".into(),
        ..Default::default()
    };
    let original = resource(Some("hu"), EntryValue::Plural(hungarian));
    let text = String::from_utf8(qt_linguist::Writer.write(&original).unwrap()).unwrap();
    assert_eq!(text.matches("<numerusform>").count(), 1, "{text}");
    let warnings = check_conversion(&original, &qt_linguist::Writer);
    assert!(warnings[0].message.contains("one"), "{warnings:?}");
}

#[test]
fn tells_which_forms_a_format_numbers_for_a_language() {
    let forms = |format, locale| numbered_plural_forms(format, locale);
    assert_eq!(forms(FormatId::Po, "cs").unwrap(), ["one", "few", "other"]);
    assert_eq!(
        forms(FormatId::Po, "pl_PL").unwrap(),
        ["one", "few", "many"]
    );
    assert_eq!(forms(FormatId::Po, "ja").unwrap(), ["other"]);
    // Qt has rules of its own.
    assert_eq!(forms(FormatId::QtLinguist, "he").unwrap(), ["one", "other"]);
    assert_eq!(forms(FormatId::QtLinguist, "hu").unwrap(), ["other"]);
    // Not a language it knows, and not a format that numbers its forms
    assert_eq!(forms(FormatId::Po, "xx"), None);
    assert_eq!(forms(FormatId::QtLinguist, "xx"), None);
    assert_eq!(forms(FormatId::I18nextJson, "cs"), None);
}

#[test]
fn tells_the_form_of_a_number() {
    for (locale, number, form) in [
        ("de", 1, "one"),
        ("fr", 0, "one"),
        ("ru", 21, "one"),
        ("pl-PL", 22, "few"),
        ("ja", 1, "other"),
    ] {
        assert_eq!(plural_form(locale, number), Some(form), "{locale} {number}");
    }
    assert_eq!(plural_form("xx", 1), None);
}

// ─── PO files as other tools write them ──────────────────────────────────────

/// A PO file with one plural entry, whose forms read "0", "1", "2" and so on.
fn po_file(language: &str, header: &str, count: usize) -> String {
    let mut file = String::from("msgid \"\"\nmsgstr \"\"\n");
    if !language.is_empty() {
        file.push_str(&format!("\"Language: {language}\\n\"\n"));
    }
    if !header.is_empty() {
        file.push_str(&format!("\"Plural-Forms: {header}\\n\"\n"));
    }
    file.push_str("\nmsgid \"file\"\nmsgid_plural \"files\"\n");
    for i in 0..count {
        file.push_str(&format!("msgstr[{i}] \"{i}\"\n"));
    }
    file
}

const LATVIAN: &str = "nplurals=3; plural=(n%10==1 && n%100!=11 ? 0 : n != 0 ? 1 : 2);";

#[test]
fn a_po_file_keeps_all_its_forms_whatever_its_header_says() {
    let cases = [
        // Seen in GLib: a line break that was escaped twice
        ("ta", "nplurals=2; plural=(n!=1);\\\\n", 2),
        // The placeholders of xgettext
        ("", "nplurals=INTEGER; plural=EXPRESSION;", 2),
        ("de", "plural=(n != 1); nplurals=2;", 2),
        ("de", "nplurals=2; plural=n != 1", 2),
        // More forms than the header announces
        ("ru", "nplurals=2; plural=(n != 1);", 3),
        ("lv", LATVIAN, 3),
        (
            "cy",
            "nplurals=4; plural=(n==1) ? 0 : (n==2) ? 1 : (n != 8 && n != 11) ? 2 : 3;",
            4,
        ),
        ("es", "nplurals=3; plural=(n==0 ? 0 : n==1 ? 1 : 2);", 3),
        ("oc", "nplurals=2; plural=(n > 1);", 2),
        ("xx", "nplurals=3; plural=(n==0 ? 0 : n==1 ? 1 : 2);", 3),
        ("", "", 3),
        ("", "", 6),
    ];
    for (language, header, count) in cases {
        let file = po_file(language, header, count);
        let resource = po::Parser.parse(file.as_bytes()).unwrap();
        let written = String::from_utf8(po::Writer.write(&resource).unwrap()).unwrap();
        for i in 0..count {
            let line = format!("msgstr[{i}] \"{i}\"");
            assert!(
                written.contains(&line),
                "{language} {header}: no {line} in\n{written}"
            );
        }
        assert!(!written.contains(&format!("msgstr[{count}]")), "{written}");
        assert_eq!(
            written.contains("Plural-Forms"),
            !header.is_empty(),
            "{written}"
        );
        let warnings = check_conversion(&resource, &po::Writer);
        assert!(warnings.is_empty(), "{language} {header}: {warnings:?}");
    }
}

/// The text a form gets from a PO file, as in `one=0 other=1`.
fn named(language: &str, header: &str, count: usize) -> String {
    let file = po_file(language, header, count);
    describe(&plural_of(&po::Parser.parse(file.as_bytes()).unwrap()))
}

fn describe(set: &PluralSet) -> String {
    let mut parts: Vec<String> = [
        ("zero", set.zero.as_ref()),
        ("one", set.one.as_ref()),
        ("two", set.two.as_ref()),
        ("few", set.few.as_ref()),
        ("many", set.many.as_ref()),
        ("other", Some(&set.other)),
    ]
    .into_iter()
    .filter_map(|(name, text)| Some(format!("{name}={}", text?)))
    .collect();
    parts.extend(
        set.exact_matches
            .iter()
            .map(|(n, text)| format!("={n}={text}")),
    );
    parts.join(" ")
}

#[test]
fn a_form_for_one_number_does_not_become_the_general_one() {
    let with_zero = "nplurals=3; plural=(n==0 ? 0 : n==1 ? 1 : 2);";
    for language in ["es", "en", "it", "xx", ""] {
        assert_eq!(
            named(language, with_zero, 3),
            "zero=0 one=1 other=2",
            "{language}"
        );
    }
    // CLDR's Latvian `zero` is also for 10 to 20, where "no files" is wrong.
    assert_eq!(named("lv", LATVIAN, 3), "zero=1 one=0 other=1 =0=2");
    let welsh = "nplurals=4; plural=(n==1) ? 0 : (n==2) ? 1 : (n != 8 && n != 11) ? 2 : 3;";
    assert_eq!(
        named("cy", welsh, 4),
        "zero=2 one=0 two=1 few=2 many=2 other=2 =8=3 =11=3"
    );
    // Filipino counts most numbers as "one". The file has it for 1.
    assert_eq!(
        named("fil", "nplurals=2; plural=(n > 1);", 2),
        "one=0 other=1"
    );
    assert_eq!(
        named("is", "nplurals=2; plural=(n != 1);", 2),
        "one=0 other=1"
    );
    // KDE's Serbian has a text without a number for 1, and another for 21 and 31.
    let serbian = "nplurals=4; plural=n==1? 3 : n%10==1 && n%100!=11 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2;";
    assert_eq!(named("sr", serbian, 4), "one=0 few=1 other=2 =1=3");
    assert_eq!(named("ru", "nplurals=3; plural=(n%10==1 && n%100!=11 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2);", 3), "one=0 few=1 many=2 other=2");
}

#[test]
fn a_form_for_exact_numbers_is_only_kept_where_there_is_one() {
    let resource = po::Parser
        .parse(po_file("lv", LATVIAN, 3).as_bytes())
        .unwrap();
    for format in FormatRegistry::new().list() {
        let warnings = check_conversion(&resource, format.writer.as_ref());
        let lost = warnings.iter().any(|w| w.lost_attribute.contains("plural"));
        let keeps = ["arb", "po", "qt"].contains(&format.id);
        assert_eq!(lost, !keeps, "{}: {warnings:?}", format.id);
    }
}

#[test]
fn a_named_language_decides_what_the_numbers_mean() {
    let latvian = po_file("", LATVIAN, 3);
    let named = po::Parser.parse_locale(latvian.as_bytes(), "lv").unwrap();
    assert_eq!(named.metadata.locale.as_deref(), Some("lv"));
    assert_eq!(describe(&plural_of(&named)), "zero=1 one=0 other=1 =0=2");

    let forms =
        "<numerusform>0</numerusform><numerusform>1</numerusform><numerusform>2</numerusform>";
    let qt = format!(
        "<!DOCTYPE TS><TS version=\"2.1\"><context><name>A</name><message numerus=\"yes\"><source>%n</source><translation>{forms}</translation></message></context></TS>"
    );
    let irish = qt_linguist::Parser
        .parse_locale(qt.as_bytes(), "ga")
        .unwrap();
    assert_eq!(
        describe(&plural_of(&irish)),
        "one=0 two=1 few=2 many=2 other=2"
    );
}

#[test]
fn qt_languages_without_a_cldr_rule_keep_their_forms() {
    let set = PluralSet {
        one: Some("a".into()),
        other: "b".into(),
        ..Default::default()
    };
    // Occitan and Latin have two forms in Qt, Maori has three.
    for (language, forms) in [("oc", "ab"), ("la", "ab"), ("mi", "abb"), ("ja", "b")] {
        let original = resource(Some(language), EntryValue::Plural(set.clone()));
        let text = String::from_utf8(qt_linguist::Writer.write(&original).unwrap()).unwrap();
        let written: String = text
            .split("<numerusform>")
            .skip(1)
            .map(|f| f.split('<').next().unwrap())
            .collect();
        assert_eq!(written, forms, "{language}");
    }
}

#[test]
fn a_header_from_hell_is_an_error_and_not_a_crash() {
    let nested = format!(
        "nplurals=2; plural={}n{};",
        "(".repeat(100_000),
        ")".repeat(100_000)
    );
    for header in [nested.as_str(), "nplurals=4000000000; plural=0;"] {
        let file = po_file("de", header, 2);
        let resource = po::Parser.parse(file.as_bytes()).unwrap();
        assert_eq!(describe(&plural_of(&resource)), "one=0 other=1");
    }
    let file = "msgid \"a\"\nmsgid_plural \"b\"\nmsgstr[4000000000] \"c\"\n";
    assert!(po::Parser.parse(file.as_bytes()).is_err());
}

#[test]
fn the_plural_source_text_survives_a_trip_through_qt() {
    let file = "msgid \"\"\nmsgstr \"\"\n\"Language: de\\n\"\n\nmsgid \"%n mouse\"\nmsgid_plural \"%n mice\"\nmsgstr[0] \"%n Maus\"\nmsgstr[1] \"%n Mäuse\"\n";
    let resource = po::Parser.parse(file.as_bytes()).unwrap();
    let qt = qt_linguist::Writer.write(&resource).unwrap();
    let back = po::Writer
        .write(&qt_linguist::Parser.parse(&qt).unwrap())
        .unwrap();
    let text = String::from_utf8(back).unwrap();
    assert!(text.contains("msgid_plural \"%n mice\""), "{text}");
}

#[test]
fn an_obsolete_entry_does_not_replace_the_active_one() {
    let file = "msgid \"\"\nmsgstr \"\"\n\"Language: fr\\n\"\n\nmsgid \"Open\"\nmsgstr \"Ouvrir\"\n\n#~ msgctxt \"state\"\n#~ msgid \"Open\"\n#~ msgstr \"Ouvert\"\n\n#~ msgid \"Open\"\n#~ msgstr \"Ouvre\"\n\n#~ msgid \"file\"\n#~ msgid_plural \"files\"\n#~ msgstr[0] \"fichier\"\n#~ msgstr[1] \"fichiers\"\n";
    let resource = po::Parser.parse(file.as_bytes()).unwrap();
    let written = String::from_utf8(po::Writer.write(&resource).unwrap()).unwrap();
    for part in [
        "\nmsgid \"Open\"\nmsgstr \"Ouvrir\"",
        "#~ msgctxt \"state\"\n#~ msgid \"Open\"\n#~ msgstr \"Ouvert\"",
        "#~ msgid \"Open\"\n#~ msgstr \"Ouvre\"",
        "#~ msgid_plural \"files\"\n#~ msgstr[0] \"fichier\"\n#~ msgstr[1] \"fichiers\"",
    ] {
        assert!(written.contains(part), "{part}\nis missing in\n{written}");
    }
}

#[test]
fn a_format_without_plurals_gets_the_text_for_most_numbers() {
    let po = "msgid \"\"\nmsgstr \"Language: de\\nPlural-Forms: nplurals=2; plural=(n != 1);\\n\"\n\nmsgid \"file\"\nmsgid_plural \"files\"\nmsgstr[0] \"Datei\"\nmsgstr[1] \"Dateien\"\n";
    let registry = FormatRegistry::new();
    let resource = registry.get("po").unwrap().parser.parse(po.as_bytes());
    let resource = resource.unwrap();
    for format in registry.list() {
        let has_plurals = format.writer.capabilities().plurals;
        if has_plurals || format.id == "excel" {
            continue;
        }
        let written = prepare(resource.clone(), format.writer.as_ref());
        let written = format.writer.write(&written).unwrap();
        let written = String::from_utf8(written).unwrap();
        assert!(written.contains("Dateien"), "{}: {written}", format.id);
    }
}

#[test]
fn no_english_plural_is_made_up_for_a_key() {
    let po = stored("po", &resource(Some("ar"), EntryValue::Plural(arabic())));
    assert!(
        po.contains("msgid \"files\"\nmsgid_plural \"files\"\n"),
        "{po}"
    );
}
