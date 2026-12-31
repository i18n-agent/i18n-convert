//! `--locale` names the language of a file, or picks one out of several.

use std::process::{Command, Output};

fn convert(input: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_i18n-convert"))
        .arg(input)
        .args(args)
        .env("I18N_CONVERT_NO_FOOTER", "1")
        .output()
        .unwrap()
}

fn file(name: &str, content: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, content).unwrap();
    (dir, path)
}

const ARABIC: &str = r#"<resources><plurals name="files">
<item quantity="zero">z</item><item quantity="one">o</item><item quantity="two">t</item>
<item quantity="few">f</item><item quantity="many">m</item><item quantity="other">r</item>
</plurals></resources>"#;

#[test]
fn a_named_language_keeps_all_plural_forms() {
    let (_dir, path) = file("strings.xml", ARABIC);

    let unnamed = convert(&path, &["--to", "po", "--dry-run"]);
    let warning = String::from_utf8_lossy(&unnamed.stderr).to_string();
    assert!(
        warning.contains("[ERROR]") && warning.contains("--locale"),
        "{warning}"
    );

    let named = convert(&path, &["--to", "po", "--locale", "ar"]);
    let (out, err) = (
        String::from_utf8_lossy(&named.stdout),
        String::from_utf8_lossy(&named.stderr),
    );
    assert!(named.status.success() && err.is_empty(), "{err}");
    assert!(
        out.contains("nplurals=6") && out.contains("msgstr[5] \"r\""),
        "{out}"
    );
}

#[test]
fn picks_a_language_or_says_which_ones_there_are() {
    let (_dir, path) = file("texts.csv", "key,en,de\nhello,Hello,Hallo\n");
    let german = convert(&path, &["--to", "json", "--locale", "de", "--force"]);
    assert!(String::from_utf8_lossy(&german.stdout).contains("Hallo"));

    let first = convert(&path, &["--to", "json", "--dry-run"]);
    let warning = String::from_utf8_lossy(&first.stderr).to_string();
    assert!(
        warning.contains("also has de") && warning.contains("--locale"),
        "{warning}"
    );

    let japanese = convert(&path, &["--to", "json", "--locale", "ja"]);
    assert!(!japanese.status.success());
    let error = String::from_utf8_lossy(&japanese.stderr).to_string();
    assert!(error.contains("ja") && error.contains("en, de"), "{error}");
}

#[test]
fn a_picked_language_is_not_asked_for_again() {
    let (_dir, path) = file("texts.csv", "key,en,de,fr\nhello,Hello,Hallo,Bonjour\n");
    let german = convert(&path, &["--to", "json", "--locale", "de"]);
    let error = String::from_utf8_lossy(&german.stderr);
    assert!(german.status.success() && error.is_empty(), "{error}");
}

#[test]
fn stopping_at_a_warning_is_not_a_success() {
    // Without a terminal there is nobody to answer the question.
    let (_dir, path) = file("texts.csv", "key,en,de\nhello,Hello,Hallo\n");
    let output = Command::new(env!("CARGO_BIN_EXE_i18n-convert"))
        .arg(&path)
        .args(["--to", "json"])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("--force"), "{error}");
}

#[test]
fn texts_without_a_translation_are_left_out_of_an_app_file() {
    let (_dir, path) = file("de.po", "msgid \"Open\"\nmsgstr \"\"\n\nmsgid \"Close\"\nmsgstr \"Zu\"\n\n#~ msgid \"Old\"\n#~ msgstr \"Alt\"\n");
    let json = convert(&path, &["--to", "json", "--force"]);
    let text = String::from_utf8_lossy(&json.stdout);
    assert_eq!(
        text.split_whitespace().collect::<String>(),
        "{\"Close\":\"Zu\"}"
    );
    let warnings = String::from_utf8_lossy(&json.stderr);
    assert!(
        warnings.contains("1 entries are not translated"),
        "{warnings}"
    );
}

const TEMPLATES: [(&str, &str); 4] = [
    ("messages.pot", "msgid \"\"\nmsgstr \"Language: \\n\"\n\nmsgid \"Save\"\nmsgstr \"\"\n\nmsgid \"%d file\"\nmsgid_plural \"%d files\"\nmsgstr[0] \"\"\nmsgstr[1] \"\"\n"),
    ("messages.xlf", r#"<xliff version="1.2" xmlns="urn:oasis:names:tc:xliff:document:1.2"><file source-language="en" datatype="plaintext" original="a"><body><trans-unit id="Save"><source>Save</source></trans-unit></body></file></xliff>"#),
    ("messages2.xlf", r#"<xliff version="2.0" xmlns="urn:oasis:names:tc:xliff:document:2.0" srcLang="en"><file id="f"><unit id="Save"><segment><source>Save</source></segment></unit></file></xliff>"#),
    ("app.ts", r#"<!DOCTYPE TS><TS version="2.1"><context><name></name><message><source>Save</source><translation type="unfinished"></translation></message></context></TS>"#),
];

#[test]
fn a_file_without_translations_is_one_in_its_source_language() {
    for (name, content) in TEMPLATES {
        let (_dir, path) = file(name, content);
        for args in [
            &["--to", "i18next"][..],
            &["--to", "i18next", "--locale", "en"],
        ] {
            let output = convert(&path, args);
            let texts = String::from_utf8_lossy(&output.stdout);
            let warnings = String::from_utf8_lossy(&output.stderr);
            assert!(
                texts.contains("\"Save\": \"Save\""),
                "{name}: {texts}{warnings}"
            );
            assert!(!warnings.contains("source strings"), "{name}: {warnings}");
            if name.ends_with(".pot") {
                assert!(texts.contains("\"%d file_other\": \"%d files\""), "{texts}");
            }
        }
        // In another language there is nothing yet.
        let german = convert(&path, &["--to", "i18next", "--locale", "de", "--force"]);
        let texts = String::from_utf8_lossy(&german.stdout);
        assert_eq!(texts.trim(), "{}", "{name}");
    }
}

#[test]
fn the_name_of_a_file_tells_its_language() {
    let run = |path: &std::path::Path, args: &[&str]| {
        let output = convert(path, args);
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).to_string();
        let code = output.status.code().unwrap();
        (code, text(&output.stdout), text(&output.stderr))
    };
    let dir = tempfile::tempdir().unwrap();
    let android = "<resources><plurals name=\"f\"><item quantity=\"zero\">z</item><item quantity=\"one\">o</item><item quantity=\"two\">t</item><item quantity=\"few\">f</item><item quantity=\"many\">m</item><item quantity=\"other\">r</item></plurals></resources>";
    let write = |path: &str, content: &str| {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        path
    };
    // All six forms of Arabic have a place in gettext, which needs the language.
    let path = write("res/values-ar/strings.xml", android);
    let (code, out, err) = run(&path, &["--to", "po"]);
    assert_eq!(
        (code, err.as_str()),
        (0, "Language: ar (from the path)\n"),
        "{out}"
    );
    assert!(
        out.contains("nplurals=6") && out.contains("msgstr[5] \"r\""),
        "{out}"
    );
    for (path, language) in [
        ("de.json", "de"),
        ("Errors_de.properties", "de"),
        ("it.json", "it"),
        ("i18n/ml/app.json", "ml"),
        // i18next has a file for each part of the program.
        ("locales/de/hr.json", "de"),
        ("locales/de/common.fr.json", "de"),
        ("app.pt-BR.json", "pt-BR"),
        ("locales/fr/app.json", "fr"),
        ("strings_zh_Hant.json", "zh_Hant"),
        ("ja.lproj/Localizable.json", "ja"),
        ("values-pt-rBR/x.json", "pt-BR"),
        ("values-b+sr+Latn/x.json", "sr-Latn"),
        ("messages_it.json", "it"),
        ("values-in/x.json", "in"),
        ("locales/am.json", "am"),
        ("it/LC_MESSAGES/app.json", "it"),
        // These say nothing about the language.
        ("strings.json", "en"),
        ("in/strings.json", "en"),
        ("sign_in.json", "en"),
        ("user_id.json", "en"),
        ("Base.lproj/a.json", "en"),
        ("values-night/a.json", "en"),
        ("values/a.json", "en"),
        ("src/ts/messages.json", "en"),
        ("ml/labels.json", "en"),
        ("buttons-lg.json", "en"),
        ("analytics_ga.json", "en"),
        ("hr/strings.json", "en"),
    ] {
        let is_properties = path.ends_with(".properties");
        let text = match is_properties {
            true => "save=x",
            false => r#"{"save": "x"}"#,
        };
        let path = write(path, text);
        let (_, out, _) = run(&path, &["--to", "yaml-rails"]);
        assert_eq!(out, format!("{language}:\n  save: x\n"), "{path:?}");
    }
    // What the file says itself counts more, and --locale most of all.
    let po = "msgid \"\"\nmsgstr \"Language: fr\\n\"\n\nmsgid \"a\"\nmsgstr \"b\"\n";
    let path = write("de/app.po", po);
    let (_, out, _) = run(&path, &["--to", "yaml-rails", "--force"]);
    assert!(out.starts_with("fr:"), "{out}");
    let (_, out, _) = run(&path, &["--to", "yaml-rails", "--force", "--locale", "es"]);
    assert!(out.starts_with("es:"), "{out}");
}
