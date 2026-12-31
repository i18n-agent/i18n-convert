use super::*;

pub struct Parser;
pub struct Writer;

// ---------------------------------------------------------------------------
// Parser helpers
// ---------------------------------------------------------------------------

/// Known column names that represent the "key" column.
const KEY_COLUMN_NAMES: &[&str] = &["key", "id", "name", "identifier", "msgid", "string_id"];

/// Known column names that represent a "comment" column.
const COMMENT_COLUMN_NAMES: &[&str] = &["comment", "comments", "note", "notes", "description"];

/// Check if a column holds the texts: a language code or a generic name.
fn is_locale_column(name: &str) -> bool {
    is_locale_code(name)
        || ["value", "text", "translation", "target"].contains(&name.to_lowercase().as_str())
}

/// Detect the delimiter by checking if the content has tabs.
fn detect_delimiter(content: &str, extension: &str) -> u8 {
    if extension == ".tsv" {
        return b'\t';
    }
    // Without a comma in the first line it is a tab, or the semicolon that Excel
    // writes where a comma stands in numbers.
    let first_line = content.lines().next().unwrap_or_default();
    let others = ['\t', ';'].into_iter().find(|c| first_line.contains(*c));
    match others {
        Some(delimiter) if !first_line.contains(',') => delimiter as u8,
        _ => b',',
    }
}

/// Tabs and no commas in the first line mean the file is a TSV.
fn infer_extension(content: &[u8]) -> &'static str {
    let first_line = std::str::from_utf8(strip_bom(content))
        .ok()
        .and_then(|s| s.lines().next())
        .unwrap_or_default();
    if first_line.contains('\t') && !first_line.contains(',') {
        ".tsv"
    } else {
        ".csv"
    }
}

/// Check if content starts with a UTF-8 BOM.
fn has_bom(content: &[u8]) -> bool {
    content.starts_with(&[0xEF, 0xBB, 0xBF])
}

/// Strip the UTF-8 BOM if present.
fn strip_bom(content: &[u8]) -> &[u8] {
    if has_bom(content) {
        &content[3..]
    } else {
        content
    }
}

/// Parse CSV content into an I18nResource.
/// Reads the column of `wanted`, or the first language column.
fn parse_csv(
    content: &[u8],
    extension: &str,
    wanted: Option<&str>,
) -> Result<I18nResource, ParseError> {
    let bom_present = has_bom(content);
    let clean_content = strip_bom(content);

    let text = std::str::from_utf8(clean_content)
        .map_err(|e| ParseError::InvalidFormat(format!("Invalid UTF-8: {e}")))?;

    let delimiter = detect_delimiter(text, extension);

    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .flexible(true)
        .has_headers(true)
        .from_reader(clean_content);

    // Read headers
    let headers = reader
        .headers()
        .map_err(|e| ParseError::InvalidFormat(format!("Failed to read CSV headers: {e}")))?
        .clone();

    if headers.is_empty() {
        return Err(ParseError::InvalidFormat(
            "CSV file has no headers".to_string(),
        ));
    }

    // Find key column, value column, and comment column
    let mut key_col: Option<usize> = None;
    let mut value_col: Option<usize> = None;
    let mut comment_col: Option<usize> = None;
    let mut value_col_name: Option<String> = None;
    let mut key_col_name: Option<String> = None;

    // First pass: find key and comment columns
    for (i, header) in headers.iter().enumerate() {
        let lower = header.to_lowercase().trim().to_string();
        if key_col.is_none() && KEY_COLUMN_NAMES.contains(&lower.as_str()) {
            key_col = Some(i);
            key_col_name = Some(header.trim().to_string());
        }
        if comment_col.is_none() && COMMENT_COLUMN_NAMES.contains(&lower.as_str()) {
            comment_col = Some(i);
        }
    }

    // The language columns
    let columns: Vec<(usize, String)> = headers
        .iter()
        .enumerate()
        .filter(|(i, header)| {
            Some(*i) != key_col && Some(*i) != comment_col && is_locale_code(header.trim())
        })
        .map(|(i, header)| (i, header.trim().to_string()))
        .collect();
    if let (Some(wanted), false) = (wanted, columns.is_empty()) {
        let available: Vec<String> = columns.iter().map(|(_, l)| l.clone()).collect();
        let (i, name) = columns
            .iter()
            .find(|(_, l)| same_locale(l, wanted))
            .ok_or_else(|| missing_locale(wanted, &available))?;
        value_col = Some(*i);
        value_col_name = Some(name.clone());
    }

    // Second pass: find value column (first non-key, non-comment column that looks like a locale or value)
    for (i, header) in headers.iter().enumerate() {
        if value_col.is_some() {
            break;
        }
        if Some(i) == key_col || Some(i) == comment_col {
            continue;
        }
        let trimmed = header.trim();
        if is_locale_column(trimmed) {
            value_col = Some(i);
            value_col_name = Some(trimmed.to_string());
            break;
        }
    }

    // Fallback: if no key column found, use column 0
    if key_col.is_none() {
        key_col = Some(0);
        key_col_name = Some(headers.get(0).unwrap_or("key").trim().to_string());
    }

    // Fallback: if no value column found, use the first column that isn't key or comment
    if value_col.is_none() {
        for i in 0..headers.len() {
            if Some(i) != key_col && Some(i) != comment_col {
                value_col = Some(i);
                value_col_name = Some(headers.get(i).unwrap_or("value").trim().to_string());
                break;
            }
        }
    }

    let key_col = key_col
        .ok_or_else(|| ParseError::InvalidFormat("Could not determine key column".to_string()))?;
    let value_col = value_col
        .ok_or_else(|| ParseError::InvalidFormat("Could not determine value column".to_string()))?;

    // The value column names its language, if it is a language column
    let locale = columns
        .iter()
        .find(|(i, _)| *i == value_col)
        .map(|(_, l)| l.clone())
        .or(wanted.map(str::to_string));
    // In a table, an empty cell beside the first language is a missing translation.
    let is_translation = columns.iter().skip(1).any(|(i, _)| *i == value_col);
    let other_locales = columns
        .into_iter()
        .filter(|(i, _)| *i != value_col)
        .map(|(_, l)| l)
        .collect();

    // Parse records
    let mut entries = IndexMap::new();

    for result in reader.records() {
        let record =
            result.map_err(|e| ParseError::InvalidFormat(format!("CSV parse error: {e}")))?;

        let key = record.get(key_col).unwrap_or("").trim().to_string();
        if key.is_empty() {
            continue; // Skip rows with empty keys
        }

        let value = record.get(value_col).unwrap_or("").to_string();

        let is_missing = is_translation && value.is_empty();
        let mut entry = I18nEntry {
            key: key.clone(),
            state: is_missing.then_some(TranslationState::NeedsTranslation),
            value: EntryValue::Simple(value),
            ..Default::default()
        };

        // Add comment if present
        if let Some(cc) = comment_col {
            if let Some(comment_text) = record.get(cc) {
                let comment_text = comment_text.trim().to_string();
                if !comment_text.is_empty() {
                    entry.comments.push(Comment {
                        text: comment_text,
                        role: CommentRole::General,
                        priority: None,
                        annotates: None,
                    });
                }
            }
        }

        entries.insert(key, entry);
    }

    let delimiter_char = char::from(delimiter);

    Ok(I18nResource {
        metadata: ResourceMetadata {
            source_format: FormatId::Csv,
            locale,
            other_locales,
            format_ext: Some(FormatExtension::Csv(CsvExt {
                delimiter: Some(delimiter_char),
                key_column: key_col_name,
                value_column: value_col_name,
                has_bom: Some(bom_present),
            })),
            ..Default::default()
        },
        entries,
    })
}

// ---------------------------------------------------------------------------
// Writer helpers
// ---------------------------------------------------------------------------

fn write_csv(resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
    // Determine column names from metadata
    let (key_col_name, value_col_name, delimiter) =
        if let Some(FormatExtension::Csv(ext)) = &resource.metadata.format_ext {
            let kc = ext.key_column.clone().unwrap_or_else(|| "key".to_string());
            let vc = ext
                .value_column
                .clone()
                .unwrap_or_else(|| "value".to_string());
            let delim = ext
                .delimiter
                .and_then(|c| u8::try_from(c).ok())
                .unwrap_or(b',');
            (kc, vc, delim)
        } else {
            // Use locale from metadata if available
            let vc = resource
                .metadata
                .locale
                .clone()
                .unwrap_or_else(|| "value".to_string());
            ("key".to_string(), vc, b',')
        };

    // Check if any entries have comments
    let has_comments = resource.entries.values().any(|e| !e.comments.is_empty());

    let mut wtr = csv::WriterBuilder::new()
        .delimiter(delimiter)
        .from_writer(Vec::new());

    // Write header
    if has_comments {
        wtr.write_record([&key_col_name, &value_col_name, "comment"])
            .map_err(|e| WriteError::Serialization(format!("CSV write error: {e}")))?;
    } else {
        wtr.write_record([&key_col_name, &value_col_name])
            .map_err(|e| WriteError::Serialization(format!("CSV write error: {e}")))?;
    }

    // Write entries
    for (_key, entry) in &resource.entries {
        let value_str = match &entry.value {
            EntryValue::Simple(s) => s.clone(),
            EntryValue::Plural(ps) => ps.other.clone(),
            EntryValue::Array(arr) => arr.join(", "),
            EntryValue::Select(ss) => ss.cases.values().next().cloned().unwrap_or_default(),
            EntryValue::MultiVariablePlural(mvp) => mvp.pattern.clone(),
        };

        if has_comments {
            let comment = all_comments(entry);
            wtr.write_record([&entry.key, &value_str, &comment])
                .map_err(|e| WriteError::Serialization(format!("CSV write error: {e}")))?;
        } else {
            wtr.write_record([&entry.key, &value_str])
                .map_err(|e| WriteError::Serialization(format!("CSV write error: {e}")))?;
        }
    }

    wtr.flush()
        .map_err(|e| WriteError::Serialization(format!("CSV flush error: {e}")))?;

    let output = wtr
        .into_inner()
        .map_err(|e| WriteError::Serialization(format!("CSV finalize error: {e}")))?;

    Ok(output)
}

// ---------------------------------------------------------------------------
// Trait implementations
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension == ".csv" {
            return Confidence::High;
        }
        if extension == ".tsv" {
            return Confidence::High;
        }
        if let Ok(s) = std::str::from_utf8(strip_bom(content)) {
            // Look for CSV-like header with known column names
            if let Some(first_line) = s.lines().next() {
                let lower = first_line.to_lowercase();
                let has_key_col = KEY_COLUMN_NAMES.iter().any(|&k| lower.contains(k));
                if has_key_col {
                    return Confidence::Low;
                }
            }
        }
        Confidence::None
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        parse_csv(content, infer_extension(content), None)
    }

    fn parse_locale(&self, content: &[u8], locale: &str) -> Result<I18nResource, ParseError> {
        parse_csv(content, infer_extension(content), Some(locale))
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: false,
            arrays: false,
            comments: true,
            context: false,
            source_string: false,
            translatable_flag: false,
            translation_state: false,
            max_width: false,
            device_variants: false,
            select_gender: false,
            nested_keys: true,
            inline_markup: false,
            alternatives: false,
            source_references: false,
            custom_properties: false,
            ..Default::default()
        }
    }
}

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        write_csv(resource)
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }
}
