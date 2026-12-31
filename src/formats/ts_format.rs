use super::js_format::{
    expand_entries_to_flat, flatten_json_object, group_entries, read_object, write_value,
};
use super::*;
use indexmap::IndexMap;
use regex::Regex;
use std::sync::LazyLock;

pub struct Parser;
pub struct Writer;

// ---------------------------------------------------------------------------
// Export style & type annotation detection
// ---------------------------------------------------------------------------

static RE_EXPORT_DEFAULT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*export\s+default\b").expect("valid regex"));

static RE_EXPORT_CONST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*export\s+const\b").expect("valid regex"));

/// Detect `const <name>: <TypeAnnotation> = {` or similar patterns.
static RE_TYPE_ANNOTATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?:const|let|var)\s+\w+\s*:\s*([^=]+?)\s*=").expect("valid regex")
});

fn detect_export_style(text: &str) -> Option<String> {
    if RE_EXPORT_DEFAULT.is_match(text) {
        Some("export default".to_string())
    } else if RE_EXPORT_CONST.is_match(text) {
        Some("export const".to_string())
    } else {
        None
    }
}

fn detect_type_annotation(text: &str) -> Option<String> {
    RE_TYPE_ANNOTATION
        .captures(text)
        .map(|cap| cap.get(1).expect("group 1").as_str().trim().to_string())
}

// ---------------------------------------------------------------------------
// Trait implementations
// ---------------------------------------------------------------------------

impl FormatParser for Parser {
    fn detect(&self, extension: &str, content: &[u8]) -> Confidence {
        if extension != ".ts" {
            return Confidence::None;
        }
        // .ts is shared with Qt Linguist (XML). Check if content looks like JS/TS, not XML.
        let text = String::from_utf8_lossy(content);
        if text.contains("export default") || text.contains("export const") {
            Confidence::High
        } else if text.trim_start().starts_with('<') {
            // Looks like XML (Qt Linguist), not TypeScript
            Confidence::None
        } else {
            Confidence::Low
        }
    }

    fn parse(&self, content: &[u8]) -> Result<I18nResource, ParseError> {
        let text = std::str::from_utf8(content)
            .map_err(|e| ParseError::InvalidFormat(format!("Invalid UTF-8: {e}")))?;

        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(I18nResource {
                metadata: ResourceMetadata {
                    source_format: FormatId::TypeScript,
                    format_ext: Some(FormatExtension::TypeScript(TypeScriptExt::default())),
                    ..Default::default()
                },
                entries: IndexMap::new(),
            });
        }

        let export_style = detect_export_style(text);
        let type_annotation = detect_type_annotation(text);

        let (json_value, object) = read_object(text)?;

        let obj = json_value
            .as_object()
            .ok_or_else(|| ParseError::InvalidFormat("Root value is not an object".to_string()))?;

        let mut lists = IndexMap::new();
        let mut flat = IndexMap::new();
        flatten_json_object(obj, "", &mut flat, &mut lists);

        let mut entries = group_entries(&flat);
        entries.extend(lists);
        attach_comments(
            &mut entries,
            script_comments(object, false),
            CommentRole::Translator,
        );

        Ok(I18nResource {
            metadata: ResourceMetadata {
                source_format: FormatId::TypeScript,
                format_ext: Some(FormatExtension::TypeScript(TypeScriptExt {
                    export_style,
                    type_annotation,
                })),
                ..Default::default()
            },
            entries: from_nested(entries),
        })
    }

    fn capabilities(&self) -> FormatCapabilities {
        FormatCapabilities {
            plurals: true,
            arrays: true,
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
            nests_keys: true,
            ..Default::default()
        }
    }
}

impl FormatWriter for Writer {
    fn write(&self, resource: &I18nResource) -> Result<Vec<u8>, WriteError> {
        let (export_style, type_annotation) = match &resource.metadata.format_ext {
            Some(FormatExtension::TypeScript(ext)) => {
                let style = ext
                    .export_style
                    .clone()
                    .unwrap_or_else(|| "export default".to_string());
                let annotation = ext.type_annotation.clone();
                (style, annotation)
            }
            _ => ("export default".to_string(), None),
        };

        let entries = to_nested(resource);
        let flat = expand_entries_to_flat(&entries);
        let nested = nested_json(&flat, &entries);

        let inner_output = write_value(&nested, &entries, 0, '"', "");

        let mut output = String::new();

        match export_style.as_str() {
            "export const" => {
                if let Some(ref ann) = type_annotation {
                    output.push_str(&format!(
                        "const messages: {ann} = {inner_output};\n\nexport default messages;\n"
                    ));
                } else {
                    output.push_str(&format!("export const messages = {inner_output};\n"));
                }
            }
            _ => {
                // "export default" is the standard
                output.push_str(&format!("export default {inner_output};\n"));
            }
        }

        Ok(output.into_bytes())
    }

    fn capabilities(&self) -> FormatCapabilities {
        Parser.capabilities()
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::super::js_format::extract_object_literal;
    use super::*;

    #[test]
    fn test_strip_plural_suffix() {
        assert_eq!(strip_plural_suffix("items_one"), Some(("items", "one")));
        assert_eq!(strip_plural_suffix("items_other"), Some(("items", "other")));
        assert_eq!(strip_plural_suffix("items"), None);
        assert_eq!(strip_plural_suffix("_other"), None);
    }

    #[test]
    fn test_detect_export_style() {
        assert_eq!(
            detect_export_style("export default {};"),
            Some("export default".to_string())
        );
        assert_eq!(
            detect_export_style("export const messages = {};"),
            Some("export const".to_string())
        );
        assert_eq!(detect_export_style("var x = {};"), None);
    }

    #[test]
    fn test_detect_type_annotation() {
        assert_eq!(
            detect_type_annotation("const messages: Record<string, string> = {}"),
            Some("Record<string, string>".to_string())
        );
        assert_eq!(detect_type_annotation("export default {}"), None);
    }

    #[test]
    fn test_extract_object_literal() {
        assert_eq!(
            extract_object_literal("export default { a: 1 };"),
            Some("{ a: 1 }")
        );
    }

    #[test]
    fn test_clean_object_single_quotes() {
        let parsed = read_object("{ greeting: 'Hello' }").unwrap().0;
        assert_eq!(parsed["greeting"], "Hello");
    }

    #[test]
    fn test_clean_object_trailing_comma() {
        let parsed = read_object("{ greeting: \"Hello\", }").unwrap().0;
        assert_eq!(parsed["greeting"], "Hello");
    }
}
