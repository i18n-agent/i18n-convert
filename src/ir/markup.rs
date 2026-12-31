//! Texts with inline tags, such as `<g id="1">` in XLIFF.

use super::{EntryValue, I18nEntry, PluralSet};

/// Each tag in a text is one character of a private use plane, from here on.
const FIRST_TAG: u32 = 0xFA000;

/// The value and the source of an entry with their inline tags, each of which is
/// one character. The entry itself holds what they read as. A writer uses the
/// markup as long as it still reads as the text of the entry.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Markup {
    pub value: Option<EntryValue>,
    pub source: Option<String>,
    pub tags: Vec<InlineTag>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct InlineTag {
    /// The tag as the file has it
    pub xml: String,
    /// What it reads as. Nothing if it stands for something that the text does
    /// not show, such as bold type or a placeholder without a name.
    pub text: Option<String>,
}

impl InlineTag {
    /// The character that stands for a tag, if there are that many.
    pub(crate) fn character(index: usize) -> Option<char> {
        char::from_u32(FIRST_TAG.checked_add(u32::try_from(index).ok()?)?)
    }

    pub(crate) fn find(tags: &[InlineTag], character: char) -> Option<&InlineTag> {
        let index = (character as u32).checked_sub(FIRST_TAG)?;
        tags.get(index as usize)
    }

    /// Put something in the place of each tag of a text.
    pub(crate) fn replace(
        text: &str,
        tags: &[InlineTag],
        with: impl Fn(&InlineTag) -> &str,
    ) -> String {
        let mut replaced = String::with_capacity(text.len());
        for character in text.chars() {
            match Self::find(tags, character) {
                Some(tag) => replaced.push_str(with(tag)),
                None => replaced.push(character),
            }
        }
        replaced
    }

    /// What a text with tags reads as
    pub(crate) fn plain(text: &str, tags: &[InlineTag]) -> String {
        Self::replace(text, tags, |tag| tag.text.as_deref().unwrap_or_default())
    }
}

impl Markup {
    /// The value without its tags
    pub(crate) fn plain_value(&self) -> Option<EntryValue> {
        let mut value = self.value.clone()?;
        for text in value.texts_mut() {
            *text = InlineTag::plain(text, &self.tags);
        }
        Some(value)
    }

    /// Whether there are tags that the plain texts do not show.
    pub fn has_hidden_tags(&self) -> bool {
        let is_hidden = |c| InlineTag::find(&self.tags, c).is_some_and(|tag| tag.text.is_none());
        let value = self.value.iter().flat_map(EntryValue::texts);
        value
            .chain(&self.source)
            .flat_map(|text| text.chars())
            .any(is_hidden)
    }
}

impl I18nEntry {
    /// The value with its inline tags, unless a program changed the value since.
    pub(crate) fn tagged_value(&self) -> Option<(&EntryValue, &[InlineTag])> {
        let markup = self.markup.as_ref()?;
        let is_current = markup.plain_value().as_ref() == Some(&self.value);
        Some((markup.value.as_ref()?, markup.tags.as_slice())).filter(|_| is_current)
    }

    /// Whether the text only names another one, such as `@string/title` on Android.
    pub fn only_refers(&self) -> bool {
        let Some((value, tags)) = self.tagged_value() else {
            return false;
        };
        let refers = |text: &&String| {
            let mut tags = text.chars().map(|c| InlineTag::find(tags, c));
            let first = tags.next().flatten();
            first.is_some_and(|tag| tag.xml.starts_with(['@', '?'])) && tags.next().is_none()
        };
        let texts = value.texts();
        !texts.is_empty() && texts.iter().all(refers)
    }

    /// Take the source text for a translation that is missing.
    pub fn fill_from_source(&mut self) {
        let Some(source) = self.source.clone() else {
            return;
        };
        let plural = self.properties.get("msgid_plural").cloned();
        self.value = match (&self.value, plural) {
            // Qt has one source text for all forms.
            (EntryValue::Plural(_), None) => EntryValue::Plural(PluralSet {
                one: Some(source.clone()),
                other: source,
                ..Default::default()
            }),
            (_, Some(other)) => EntryValue::Plural(PluralSet {
                one: Some(source),
                other,
                ..Default::default()
            }),
            (_, None) => EntryValue::Simple(source),
        };
        if let Some(markup) = &mut self.markup {
            markup.value = markup.source.clone().map(EntryValue::Simple);
        }
    }

    /// Change every text of the value and keep the inline tags. `change` sees a
    /// tag as one character of a private use plane, and has to leave it in place.
    /// It does not get a text that is nothing but tags.
    pub fn change_texts(&mut self, mut change: impl FnMut(&str) -> String) {
        let has_tags = self.tagged_value().is_some();
        let markup = self.markup.as_mut().filter(|_| has_tags);
        let Some(markup) = markup else {
            for text in self.value.texts_mut() {
                *text = change(text);
            }
            return;
        };
        let has_text = |text: &str| {
            text.chars()
                .any(|c| InlineTag::find(&markup.tags, c).is_none())
        };
        for text in markup.value.iter_mut().flat_map(EntryValue::texts_mut) {
            if has_text(text) {
                *text = change(text);
            }
        }
        if let Some(value) = markup.plain_value() {
            self.value = value;
        }
    }
}
