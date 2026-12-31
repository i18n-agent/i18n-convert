#[derive(Debug, Clone, PartialEq, Default)]
pub struct FormatCapabilities {
    pub plurals: bool,
    pub arrays: bool,
    pub comments: bool,
    pub context: bool,
    pub source_string: bool,
    pub translatable_flag: bool,
    pub translation_state: bool,
    pub max_width: bool,
    pub device_variants: bool,
    pub select_gender: bool,
    pub nested_keys: bool,
    pub inline_markup: bool,
    pub alternatives: bool,
    pub source_references: bool,
    pub custom_properties: bool,
    /// `a.b` is written as `b` inside `a`, so `a` cannot have a text as well.
    pub nests_keys: bool,
    /// Its readers take every dot of a key for the end of a group.
    pub dots_nest: bool,
    /// One text with several plural variables ("%d files in %d folders").
    pub multi_variable_plurals: bool,
    /// A context is a part of the key, as in `Open_verb`.
    pub named_contexts: bool,
    /// Several languages in one file.
    pub multiple_languages: bool,
    /// A plural form for one number, such as `=0`.
    pub exact_plurals: bool,
    /// Plural forms for an order, such as "1st" and "2nd".
    pub ordinal_plurals: bool,
    /// Its own reader shows a message such as `{n, plural, one {...}}` as it is.
    pub plain_messages: bool,
    /// Entries that the program no longer uses.
    pub obsolete_entries: bool,
    /// The same text in several places of a document.
    pub repeated_texts: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DataLossWarning {
    pub severity: WarningSeverity,
    pub message: String,
    pub affected_keys: Vec<String>,
    pub lost_attribute: String,
    pub count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarningSeverity {
    Info,
    Warning,
    Error,
}
