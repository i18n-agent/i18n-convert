//! A comment about a text goes where the text goes, in every format that has comments.

use i18n_convert::formats::FormatRegistry;
use i18n_convert::ir::*;

fn read(format: &str, content: &str) -> I18nResource {
    let registry = FormatRegistry::new();
    let parser = &registry.get(format).unwrap().parser;
    let resource = parser.parse(content.as_bytes());
    resource.unwrap_or_else(|e| panic!("{format}: {e}\n{content}"))
}

fn comments<'a>(resource: &'a I18nResource, key: &str) -> Vec<&'a str> {
    let entry = resource.entries.get(key);
    let entry = entry.unwrap_or_else(|| panic!("no {key} in {:?}", resource.entries.keys()));
    let lines = entry.comments.iter().flat_map(|c| c.text.lines());
    lines.map(str::trim).collect()
}

/// One menu in every format: comments above and beside the texts, a group and a list
const MENUS: [(&str, &str); 11] = [
    (
        "yaml-plain",
        r##"# Of the file

# Of the group
nav:
  # Above
  home: Home # Beside
  # Of the list
  items:
    # Above the item
    - "One # 1" # Beside the item
    - Two
  count: '2 # items'
  long: |
    # Text
    key: value
  after: x # Of after

# Before a blank line

other: a#b
# At the end
"##,
    ),
    (
        "yaml-rails",
        r##"# Of the file

en:
  # Of the group
  nav:
    # Above
    home: Home # Beside
    # Of the list
    items:
    # Above the item
    - "One # 1" # Beside the item
    - Two
    count: '2 # items'
    long: >-
      # Text
      key: value
    after: x # Of after

  # Before a blank line

  other: a#b
  # At the end
"##,
    ),
    (
        "toml",
        r##"# Of the file

# Of the group
[nav]

# Above
home = "Home" # Beside
# Of the list
items = [
  # Above the item
  "One # 1", # Beside the item
  "Two",
]
count = "2 # items"
long = """
# Text
key = value"""
after = "x" # Of after

# Before a blank line

[last]
other = "a#b"
# At the end
"##,
    ),
    (
        "json5",
        r##"// Of the file

{
  // Of the group
  nav: {

    // Above
    home: "Home", // Beside
    /* Of the list */
    items: [
      // Above the item
      "One // 1", // Beside the item
      "Two",
    ],
    count: "2 // items",
    long: "# Text",
    after: "x", // Of after

    // Before a blank line

  },
  other: "a//b",
  // At the end
}
"##,
    ),
    (
        "hjson",
        r##"# Of the file

{
  # Of the group
  nav: {

    // Above
    home: "Home" # Beside
    /* Of the list */
    items: [
      # Above the item
      "One # 1" # Beside the item
      Two
    ]
    count: 2 # items
    long:
      '''
      # Text
      key: value
      '''
    after: "x" # Of after

    # Before a blank line

  }
  other: a#b
  # At the end
}
"##,
    ),
    (
        "javascript",
        r##"// Of the file

module.exports = {
  // Of the group
  nav: {

    // Above
    home: 'Home', // Beside
    /* Of the list */
    items: [
      // Above the item
      'One // 1', // Beside the item
      'Two',
    ],
    count: '2 // items',
    long: '# Text',
    after: 'x', // Of after

    // Before a blank line

  },
  other: 'a//b',
  // At the end
};
"##,
    ),
    (
        "typescript",
        r##"import type { Messages } from "./types";
// Of the file

const messages: Messages = {
  // Of the group
  nav: {
    // Above
    home: "Home", // Beside
    /* Of the list */
    items: [
      // Above the item
      "One // 1", // Beside the item
      "Two",
    ],
    count: "2 // items",
    long: "# Text",
    after: "x", // Of after

    // Before a blank line

  },
  other: "a//b",
  // At the end
};

export default messages;
"##,
    ),
    (
        "php-laravel",
        r##"<?php
// Of the file

return [
    // Of the group
    'nav' => [

        // Above
        'home' => 'Home', // Beside
        /* Of the list */
        'items' => [
            // Above the item
            'One // 1', # Beside the item
            'Two',
        ],
        'count' => '2 // items',
        'long' => '# Text',
        'after' => 'x', // Of after

        // Before a blank line

    ],
    'other' => 'a//b',
    // At the end
];
"##,
    ),
    (
        "neon",
        "# Of the file\n\n# Of the group\nnav:\n\n\t# Above\n\thome: Home # Beside\n\tcount: '2 # items'\n\tlong: \"# Text\"\n\tafter: x # Of after\n\n# Before a blank line\n\nother: a#b\n# At the end\n",
    ),
    (
        "ini",
        "; Of the file\n\n; Of the group\n[nav]\n\n; Above\nhome = Home\ncount = 2 # items\nlong = # Text\nafter = x\n\n; Before a blank line\n\n[last]\nother = a#b\n; At the end\n",
    ),
    (
        "ios-plist",
        r##"<?xml version="1.0" encoding="UTF-8"?>
<!-- Of the file -->
<plist version="1.0">
<dict>
  <!-- Of the group -->
  <key>nav</key>
  <dict>
    <!-- Above -->
    <key>home</key>
    <string>Home</string>
    <!-- Of the list -->
    <key>items</key>
    <array>
      <!-- Above the item -->
      <string>One</string>
      <string>Two</string>
    </array>
    <key>count</key>
    <string>2</string>
    <key>long</key>
    <string>x</string>
    <key>after</key>
    <string>x</string>
  </dict>
  <!-- Before a blank line -->

  <key>other</key>
  <string>x</string>
  <!-- At the end -->
</dict>
</plist>
"##,
    ),
];

#[test]
fn a_comment_is_read_with_the_text_that_it_is_about() {
    for (format, menu) in MENUS {
        let resource = read(format, menu);
        // INI and property lists have no comments beside a text.
        let beside = !["ini", "ios-plist"].contains(&format);
        let mut home = vec!["Of the group", "Above"];
        home.extend(beside.then_some("Beside"));
        assert_eq!(comments(&resource, "nav.home"), home, "{format}");
        let mut items = vec!["Of the list", "Above the item"];
        items.extend(beside.then_some("Beside the item"));
        // A list with comments in it can be one text or several.
        for list in ["nav.items", "nav.items[0]"] {
            if resource.entries.contains_key(list) {
                assert_eq!(comments(&resource, list), items, "{format}");
            }
        }
        let after = Vec::from_iter(beside.then_some("Of after"));
        assert_eq!(comments(&resource, "nav.after"), after, "{format}");
        let other = match resource.entries.contains_key("other") {
            true => "other",
            false => "last.other",
        };
        for key in ["nav.count", "nav.long", other] {
            assert!(comments(&resource, key).is_empty(), "{format}: {key}");
        }
    }
}

#[test]
fn a_comment_beside_a_text_is_not_about_the_next_one() {
    let strings = "\"a\" = \"A\"; // Of a\n\"b\" = \"B\"; /* Of b */\n/* Of c */\n\"c\" = \"C\";\n";
    let android = "<resources>\n<string name=\"a\">A</string> <!-- Of a -->\n<string name=\"b\">B</string><!-- Of b -->\n<!-- Of c -->\n<string name=\"c\">C</string>\n</resources>";
    for (format, file) in [("ios-strings", strings), ("android-xml", android)] {
        let resource = read(format, file);
        for key in ["a", "b", "c"] {
            assert_eq!(comments(&resource, key), [format!("Of {key}")], "{format}");
        }
    }
}

#[test]
fn a_comment_in_an_android_list_is_about_the_list() {
    let android = "<resources><!-- Of days --><string-array name=\"days\"><!-- Short --><item>Mo</item><!-- Not Tues --><item>Tu</item></string-array><plurals name=\"files\"><!-- In a dialog --><item quantity=\"other\">%d</item></plurals></resources>";
    let resource = read("android-xml", android);
    assert_eq!(
        comments(&resource, "days"),
        ["Of days", "Short", "Not Tues"]
    );
    assert_eq!(comments(&resource, "files"), ["In a dialog"]);
}

#[test]
fn a_name_without_a_value_is_a_text_as_well() {
    let resource = read("yaml-plain", "a: # Of a\nb: x\nc: # Of c\n");
    for (key, expected) in [("a", vec!["Of a"]), ("b", vec![]), ("c", vec!["Of c"])] {
        assert_eq!(comments(&resource, key), expected);
    }
}

#[test]
fn a_group_without_texts_keeps_its_comment_to_itself() {
    for (format, file) in [
        ("yaml-plain", "# Of a\na:\nb: x\n"),
        ("yaml-plain", "# Of a\na: {}\nb: x\n"),
        ("json5", "{\n// Of a\na: {},\nb: \"x\"}"),
        (
            "javascript",
            "module.exports = {\n// Of a\na: {},\nb: \"x\"}",
        ),
        ("toml", "# Of a\n[a]\n[b]\nb = \"x\"\n"),
        ("ini", "; Of a\n[a]\n[b]\nb = x\n"),
        (
            "php-laravel",
            "<?php\nreturn [\n// Of a\n'a' => [],\n'b' => 'x'];",
        ),
    ] {
        let resource = read(format, file);
        let entry = resource.entries.values().last().unwrap();
        assert!(entry.key.ends_with('b'), "{format}: {entry:?}");
        assert!(entry.comments.is_empty(), "{format}: {entry:?}");
    }
}

#[test]
fn a_stringsdict_comment_is_about_its_key() {
    let file = r#"<plist version="1.0"><dict>
<!-- In the title -->
<key>files</key><dict><key>NSStringLocalizedFormatKey</key><string>%#@n@</string><key>n</key><dict><key>NSStringFormatSpecTypeKey</key><string>NSStringPluralRuleType</string><key>NSStringFormatValueTypeKey</key><string>d</string><!-- Rare --><key>one</key><string>%d file</string><key>other</key><string>%d files</string></dict></dict>
</dict></plist>"#;
    let resource = read("stringsdict", file);
    assert_eq!(comments(&resource, "files"), ["In the title", "Rare"]);
}
