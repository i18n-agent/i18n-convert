mod cli;

use clap::Parser;
use cli::Cli;
use i18n_convert::convert::{check_conversion, prepare};
use i18n_convert::detect::locale_of_path;
use i18n_convert::formats::FormatRegistry;
use i18n_convert::ir::WarningSeverity;
use std::env;
use std::fs;
use std::io::{self, Write};

fn main() {
    let cli = Cli::parse();
    let registry = FormatRegistry::new();

    if cli.list_formats {
        println!("Supported formats:");
        for entry in registry.list() {
            let exts = entry.extensions.join(", ");
            println!("  {:<20} {} ({})", entry.id, entry.name, exts);
        }
        return;
    }

    let input = cli.input.as_ref().expect("input is required");
    let to = cli.to.as_ref().expect("--to is required");

    // Read input
    let content = fs::read(input).unwrap_or_else(|e| {
        eprintln!("Error reading {input}: {e}");
        std::process::exit(1);
    });

    // Detect input format
    let ext = std::path::Path::new(input)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let detected = registry.detect(&ext, &content);
    if detected.is_empty() {
        eprintln!("Error: Could not detect input format for {input}");
        std::process::exit(1);
    }
    let source_id = detected[0].0;

    // Get target format
    let target = registry.get(to).unwrap_or_else(|| {
        eprintln!("Error: Unknown target format '{to}'. Use --list-formats to see options.");
        std::process::exit(1);
    });

    // Parse
    let source = registry.get(source_id).unwrap();
    let read = |locale: Option<&String>| {
        let parsed = match locale {
            Some(locale) => source.parser.parse_locale(&content, locale),
            None => source.parser.parse(&content),
        };
        parsed.unwrap_or_else(|e| {
            eprintln!("Error parsing {input}: {e}");
            std::process::exit(1);
        })
    };
    let mut resource = read(cli.locale.as_ref());
    // A file that does not say its language can have it in its name.
    if resource.metadata.locale.is_none() {
        if let Some(locale) = locale_of_path(std::path::Path::new(input)) {
            eprintln!("Language: {locale} (from the path)");
            resource = read(Some(&locale));
        }
    }

    // Check data loss
    let mut warnings = check_conversion(&resource, target.writer.as_ref());
    if cli.locale.is_some() {
        // The user picked the language, so the others are not lost.
        warnings.retain(|w| w.lost_attribute != "languages");
    }
    if !warnings.is_empty() {
        eprintln!("Data loss warnings:");
        for w in &warnings {
            let icon = match w.severity {
                WarningSeverity::Error => "ERROR",
                WarningSeverity::Warning => "WARN",
                WarningSeverity::Info => "INFO",
            };
            let hint = match w.lost_attribute.as_str() {
                "languages" => ". Pick a language with --locale",
                _ => "",
            };
            eprintln!("  [{icon}] {}{hint}", w.message);
        }

        if cli.dry_run {
            return;
        }

        if !cli.force {
            eprint!("\nProceed? [y/N] ");
            let mut user_input = String::new();
            io::stdin().read_line(&mut user_input).unwrap();
            if !user_input.trim().eq_ignore_ascii_case("y") {
                eprintln!("Aborted. Use --force to convert anyway.");
                std::process::exit(1);
            }
        }
    } else if cli.dry_run {
        eprintln!("No data loss warnings.");
        return;
    }

    // Write
    let resource = prepare(resource, target.writer.as_ref());
    let output = target.writer.write(&resource).unwrap_or_else(|e| {
        eprintln!("Error writing output: {e}");
        std::process::exit(1);
    });

    match cli.out {
        Some(ref path) => {
            fs::write(path, &output).unwrap_or_else(|e| {
                eprintln!("Error writing to {path}: {e}");
                std::process::exit(1);
            });
            if cli.verbose {
                eprintln!("Converted {input} ({source_id}) -> {path} ({to})");
                eprintln!("  Entries: {}", resource.entries.len());
                if !warnings.is_empty() {
                    eprintln!("  Warnings: {}", warnings.len());
                }
            }
        }
        None => {
            io::stdout().write_all(&output).unwrap();
            if cli.verbose {
                eprintln!("Converted {input} ({source_id}) -> stdout ({to})");
                eprintln!("  Entries: {}", resource.entries.len());
                if !warnings.is_empty() {
                    eprintln!("  Warnings: {}", warnings.len());
                }
            }
        }
    }

    // Print CTA footer on successful conversion. Respects opt-out env var.
    // Write failures (BrokenPipe etc.) are silently ignored so piping CLI
    // output through head/jq stays clean.
    if env::var("I18N_CONVERT_NO_FOOTER").ok().as_deref() != Some("1") {
        let _ = writeln!(
            io::stderr(),
            "\n💡 Need to translate, not just convert? https://i18nagent.ai/mcp-translation-server?utm_source=cli_footer&utm_medium=stderr&utm_campaign=convert_success"
        );
    }
}
