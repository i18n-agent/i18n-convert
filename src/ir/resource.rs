use super::*;
use indexmap::IndexMap;

#[derive(Debug, Clone, PartialEq)]
pub struct I18nResource {
    pub metadata: ResourceMetadata,
    pub entries: IndexMap<String, I18nEntry>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResourceMetadata {
    pub source_format: FormatId,
    pub locale: Option<String>,
    pub source_locale: Option<String>,
    /// Languages the file also holds, whose texts are not in this resource.
    pub other_locales: Vec<String>,
    pub headers: IndexMap<String, String>,
    pub properties: IndexMap<String, String>,
    pub encoding: Option<String>,
    pub direction: Option<TextDirection>,
    pub created_at: Option<String>,
    pub modified_at: Option<String>,
    pub created_by: Option<String>,
    pub modified_by: Option<String>,
    pub tool_name: Option<String>,
    pub tool_version: Option<String>,
    pub format_ext: Option<FormatExtension>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FormatId {
    #[default]
    AndroidXml,
    Xcstrings,
    IosStrings,
    Stringsdict,
    Arb,
    JsonStructured,
    I18nextJson,
    Xliff1,
    Po,
    YamlRails,
    Xliff2,
    Resx,
    JavaProperties,
    PhpLaravel,
    QtLinguist,
    Csv,
    Toml,
    Ini,
    Json5,
    Hjson,
    Tmx,
    Srt,
    Excel,
    Markdown,
    // Tier 3
    IosPlist,
    JavaScript,
    TypeScript,
    Neon,
    PlainText,
    YamlPlain,
    // Vendor-specific
    IspringXliff,
    CaptivateXml,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextDirection {
    Ltr,
    Rtl,
    Auto,
}
