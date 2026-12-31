use indexmap::IndexMap;

#[derive(Debug, Clone, PartialEq)]
pub enum EntryValue {
    Simple(String),
    Plural(PluralSet),
    Array(Vec<String>),
    Select(SelectSet),
    MultiVariablePlural(MultiVariablePlural),
}

impl EntryValue {
    /// All texts
    pub fn texts(&self) -> Vec<&String> {
        match self {
            EntryValue::Simple(text) => vec![text],
            EntryValue::Array(texts) => texts.iter().collect(),
            EntryValue::Plural(set) => set.texts(),
            EntryValue::Select(select) => select.cases.values().collect(),
            EntryValue::MultiVariablePlural(plural) => {
                let variables = plural.variables.values();
                let forms = variables.flat_map(|variable| variable.plural_set.texts());
                std::iter::once(&plural.pattern).chain(forms).collect()
            }
        }
    }

    /// All texts, to change them
    pub fn texts_mut(&mut self) -> Vec<&mut String> {
        match self {
            EntryValue::Simple(text) => vec![text],
            EntryValue::Array(texts) => texts.iter_mut().collect(),
            EntryValue::Plural(set) => set.texts_mut(),
            EntryValue::Select(select) => select.cases.values_mut().collect(),
            EntryValue::MultiVariablePlural(plural) => {
                let variables = plural.variables.values_mut();
                let forms = variables.flat_map(|variable| variable.plural_set.texts_mut());
                std::iter::once(&mut plural.pattern).chain(forms).collect()
            }
        }
    }

    /// The one text for a format that has no place for the others: for plurals,
    /// it is the text for most numbers.
    pub fn plain_text(&self) -> String {
        match self {
            EntryValue::Simple(text) => text.clone(),
            EntryValue::Plural(set) => set.other.clone(),
            EntryValue::Array(texts) => texts.join(", "),
            EntryValue::Select(set) => set.cases.get("other").cloned().unwrap_or_default(),
            EntryValue::MultiVariablePlural(text) => text.pattern.clone(),
        }
    }

    /// Whether it has no text at all, which is how an untranslated entry looks.
    pub fn is_empty(&self) -> bool {
        self.texts().into_iter().all(String::is_empty)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PluralSet {
    pub zero: Option<String>,
    pub one: Option<String>,
    pub two: Option<String>,
    pub few: Option<String>,
    pub many: Option<String>,
    pub other: String,
    pub exact_matches: IndexMap<u64, String>,
    pub range_matches: Vec<PluralRange>,
    pub ordinal: bool,
}

impl Default for PluralSet {
    fn default() -> Self {
        Self {
            zero: None,
            one: None,
            two: None,
            few: None,
            many: None,
            other: String::new(),
            exact_matches: IndexMap::new(),
            range_matches: Vec::new(),
            ordinal: false,
        }
    }
}

impl PluralSet {
    /// All forms
    pub fn texts(&self) -> Vec<&String> {
        let names = [&self.zero, &self.one, &self.two, &self.few, &self.many];
        let names = names.into_iter().flatten().chain([&self.other]);
        let ranges = self.range_matches.iter().map(|range| &range.value);
        names
            .chain(self.exact_matches.values())
            .chain(ranges)
            .collect()
    }

    /// All forms, to change them
    pub fn texts_mut(&mut self) -> Vec<&mut String> {
        let names = [
            &mut self.zero,
            &mut self.one,
            &mut self.two,
            &mut self.few,
            &mut self.many,
        ];
        let names = names.into_iter().flatten().chain([&mut self.other]);
        let ranges = self.range_matches.iter_mut().map(|range| &mut range.value);
        names
            .chain(self.exact_matches.values_mut())
            .chain(ranges)
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PluralRange {
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub inclusive: bool,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SelectSet {
    pub variable: String,
    pub cases: IndexMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MultiVariablePlural {
    pub pattern: String,
    pub variables: IndexMap<String, PluralVariable>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PluralVariable {
    pub name: String,
    pub format_specifier: Option<String>,
    pub arg_num: Option<u32>,
    pub plural_set: PluralSet,
}
