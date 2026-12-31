# i18n-convert

[![CI](https://github.com/i18n-agent/i18n-convert/actions/workflows/ci.yml/badge.svg)](https://github.com/i18n-agent/i18n-convert/actions/workflows/ci.yml)
[![license](https://img.shields.io/github/license/i18n-agent/i18n-convert)](LICENSE)

Cross-platform localization file format converter — 32 formats, zero dependencies beyond the binary.

## The Problem

Every platform has its own localization format. Moving translations between Android XML, iOS Strings, XLIFF, PO, JSON, YAML, and 26 other formats means writing custom scripts, losing metadata, or paying for a SaaS tool.

## The Solution

One binary. Any format in, any format out. Lossless round-trips where possible, data loss warnings where not.

```bash
i18n-convert messages.json --to android-xml -o strings.xml
```

## Need to translate, not just convert?

i18n-convert changes the **shape** of your localization files. If you also need to translate their **content** with AI quality, [i18nagent.ai](https://i18nagent.ai/mcp-translation-server?utm_source=readme&utm_medium=cta_block&utm_campaign=i18n_convert) is the MCP server we built for that — plug it into Claude or another MCP-aware AI tool and translate across the same 32 formats with multi-model AI quality.

Same author. Same audience. Same formats.

## Installation

### npm (recommended)

```bash
npm install -g @i18n-agent/i18n-convert
```

### Homebrew

```bash
brew tap i18n-agent/tap
brew install i18n-convert
```

### Download binary

Download the latest release for your platform from [GitHub Releases](https://github.com/i18n-agent/i18n-convert/releases/latest).

**macOS (Apple Silicon):**
```bash
curl -L https://github.com/i18n-agent/i18n-convert/releases/latest/download/i18n-convert-aarch64-apple-darwin.tar.gz | tar xz
sudo mv i18n-convert /usr/local/bin/
```

**macOS (Intel):**
```bash
curl -L https://github.com/i18n-agent/i18n-convert/releases/latest/download/i18n-convert-x86_64-apple-darwin.tar.gz | tar xz
sudo mv i18n-convert /usr/local/bin/
```

**Linux (x64):**
```bash
curl -L https://github.com/i18n-agent/i18n-convert/releases/latest/download/i18n-convert-x86_64-unknown-linux-gnu.tar.gz | tar xz
sudo mv i18n-convert /usr/local/bin/
```

**Linux (ARM):**
```bash
curl -L https://github.com/i18n-agent/i18n-convert/releases/latest/download/i18n-convert-aarch64-unknown-linux-gnu.tar.gz | tar xz
sudo mv i18n-convert /usr/local/bin/
```

**Windows:**

Download `i18n-convert-x86_64-pc-windows-msvc.zip` from [Releases](https://github.com/i18n-agent/i18n-convert/releases/latest), extract, and add to your PATH.

### Build from source

```bash
git clone https://github.com/i18n-agent/i18n-convert.git
cd i18n-convert
cargo build --release
# Binary at target/release/i18n-convert
```

## Usage

### Basic conversion

```bash
# Auto-detect input format, convert to Android XML
i18n-convert en.json --to android-xml -o strings.xml

# Convert iOS strings to PO
i18n-convert Localizable.strings --to po -o messages.po

# Convert XLIFF to YAML
i18n-convert translations.xliff --to yaml-rails -o en.yml

# Output to stdout (pipe-friendly)
i18n-convert messages.po --to json
```

### Data loss warnings

When converting between formats with different capabilities, `i18n-convert` warns you before data is lost:

```bash
$ i18n-convert plurals.po --to csv
Data loss warnings:
  [ERROR] 3 entries have plurals that will be lost
  [WARN] 3 entries have source strings that will be lost

Proceed? [y/N]
```

Use `--force` to skip prompts, or `--dry-run` to see warnings without writing. Answering no, or running without a terminal, writes nothing and exits with 1.

### Languages

PO and Qt number their plural forms, and the language decides which number is which. The converter takes it from the file, or from its name or folder (`de.json`, `messages_pt_BR.properties`, `values-ar/strings.xml`, `de.lproj/Localizable.strings`). All six Arabic forms get their place and the header to select them:

```bash
$ i18n-convert values-ar/strings.xml --to po -o ar.po
Language: ar (from the path)
```

`--locale` names the language of any other file:

```bash
i18n-convert strings.xml --to po --locale ar -o ar.po
```

It also picks one language out of a file that has several: a String Catalog, a TMX file, an XLIFF document, or a CSV or Excel table with a column per language.

```bash
i18n-convert Localizable.xcstrings --to po --locale de -o de.po
```

Converting a PO, XLIFF or Qt file to an app format such as Android XML or JSON leaves out the entries that are not translated yet, so the app falls back to the source language. A file without any translation, such as a `.pot`, becomes a file in its source language.

### Texts, lists and comments

Every text is written the way the target platform reads it. An apostrophe, which Android XML needs escaped, arrives as an apostrophe:

```bash
$ i18n-convert en.json --to android-xml
<?xml version="1.0" encoding="utf-8"?>
<resources>
    <string name="title">It\'s new</string>
</resources>
```

A list keeps every text in formats without lists: `sizes` becomes `sizes[0]` and `sizes[1]`, and a list again on the way back, also a `<string-array>` in Android XML.

A key with dots of its own, such as `"Sign in now."` or the flat `"home.title"` of react-intl, stays one key in every nested format. Rails YAML gets groups, which is how `t("home.title")` finds it.

A comment goes with the text it is about: the one beside it or below it, or the first one in the group or list below it. The id of an XLIFF unit is a comment in a PO file, `#. id: greeting`, so each translation finds its unit again on the way back.

A Markdown document becomes one text per section, with its heading. Translate the PO or XLIFF file and convert it back to Markdown, and you have the document in another language.

### List all formats

```bash
i18n-convert --list-formats
```

### CLI flags

| Flag | Description |
|------|-------------|
| `--to <format>` | Target format (required) |
| `-o <file>` | Output file (default: stdout) |
| `--locale <code>` | Language to read, or the language the file is in |
| `--force` | Skip data loss confirmation |
| `--dry-run` | Show warnings without writing |
| `--verbose` | Show conversion details |
| `--list-formats` | List all supported formats |

## Supported Formats (32)

### Mobile & Desktop

| Format | ID | Extensions |
|--------|----|------------|
| Android XML | `android-xml` | `.xml` |
| Xcode String Catalog | `xcstrings` | `.xcstrings` |
| iOS Strings | `ios-strings` | `.strings` |
| iOS Stringsdict | `stringsdict` | `.stringsdict` |
| iOS Property List | `ios-plist` | `.plist` |
| Flutter ARB | `arb` | `.arb` |
| Qt Linguist | `qt` | `.ts` |

### Web & Frameworks

| Format | ID | Extensions |
|--------|----|------------|
| Structured JSON | `json` | `.json` |
| i18next JSON | `i18next` | `.json` |
| JSON5 | `json5` | `.json5` |
| HJSON | `hjson` | `.hjson` |
| YAML (Rails) | `yaml-rails` | `.yml` `.yaml` |
| YAML (Plain) | `yaml-plain` | `.yml` `.yaml` |
| JavaScript | `javascript` | `.js` |
| TypeScript | `typescript` | `.ts` |
| PHP/Laravel | `php-laravel` | `.php` |
| NEON | `neon` | `.neon` |

### Standards & Exchange

| Format | ID | Extensions |
|--------|----|------------|
| XLIFF 1.2 | `xliff` | `.xliff` `.xlf` |
| XLIFF 2.0 | `xliff2` | `.xliff` `.xlf` |
| Gettext PO | `po` | `.po` `.pot` |
| TMX | `tmx` | `.tmx` |
| .NET RESX | `resx` | `.resx` |
| Java Properties | `java-properties` | `.properties` |

### Data & Other

| Format | ID | Extensions |
|--------|----|------------|
| CSV | `csv` | `.csv` `.tsv` |
| Excel | `excel` | `.xlsx` `.xls` |
| TOML | `toml` | `.toml` |
| INI | `ini` | `.ini` |
| SRT Subtitles | `srt` | `.srt` |
| Markdown | `markdown` | `.md` |
| Plain Text | `plain-text` | `.txt` |

### Vendor-Specific

| Format | ID | Extensions |
|--------|----|------------|
| iSpring Suite XLIFF | `ispring-xliff` | `.xliff` `.xlf` |
| Adobe Captivate XML | `captivate-xml` | `.xml` |

## Architecture

All conversions go through a central **Intermediate Representation (IR)**:

```
Source Format  →  Parser  →  IR (I18nResource)  →  Writer  →  Target Format
```

The IR preserves:
- Translation entries with keys and values
- Plurals (zero/one/two/few/many/other)
- Arrays, select/gender, multi-variable plurals
- Comments with roles (developer, translator, extracted)
- Source strings, translation state, max-width constraints
- Inline tags such as `<g>`, `<x/>` and `<b>`, apart from the text around them
- Format-specific extensions for lossless round-trips

## Adding a New Format

1. **Add the format ID** to `src/ir/resource.rs` (`FormatId` enum)

2. **Add the format extension** to `src/ir/extensions.rs` (`FormatExtension` enum + struct)

3. **Create the parser/writer** at `src/formats/your_format.rs`:

```rust
use super::*;

pub struct Parser;
pub struct Writer;

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        // Return Definite/High/Low/None based on extension + content inspection
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        // Parse bytes into IR
    }

    fn capabilities(&self) -> FormatCapabilities {
        // Declare what your format supports
        FormatCapabilities {
            plurals: false,
            nested_keys: true,
            comments: false,
            // ... see src/ir/capabilities.rs
            ..Default::default()
        }
    }
}

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        // Convert IR back to bytes
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }
}
```

4. **Register it** in `src/formats/mod.rs`:

```rust
pub mod your_format;

// In FormatRegistry::new():
Self::register(
    &mut formats,
    "your-format",
    "Your Format Name",
    &[".ext"],
    your_format::Parser,
    your_format::Writer,
);
```

5. **Add tests** at `tests/roundtrip_your_format.rs` with fixtures in `tests/fixtures/your_format/`

6. **Run the full suite:**

```bash
cargo fmt
cargo clippy -- -D warnings
cargo test
```

## Contributing

- Open issues for bugs or feature requests.
- PRs welcome, especially for adding new formats.
- Run `cargo test` before submitting.

## License

MIT License - see [LICENSE](LICENSE) file.

Built by [i18nagent.ai](https://i18nagent.ai)
