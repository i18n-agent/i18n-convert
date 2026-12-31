use crate::formats::markdown::FRONT_MATTER;
use crate::formats::xcstrings::CATALOG_LANGUAGE;
use crate::formats::{
    guess_names, insert_unique, is_xliff1, nested_key, position, position_name, same_locale,
    source_language, split_groups, untangle, FormatWriter, InlineText, ITEM_SEPARATOR,
};
use crate::ir::*;
use indexmap::IndexMap;
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

/// Everything a conversion with this writer would lose.
pub fn check_conversion(
    resource: &I18nResource,
    writer: &(impl FormatWriter + ?Sized),
) -> Vec<DataLossWarning> {
    let written = prepare(resource.clone(), writer);
    let mut warnings = Vec::new();

    let format = resource.metadata.source_format;
    let is_translated = |entry: &&I18nEntry| !entry.obsolete && !is_untranslated(entry, format);
    let mut data = Vec::new();
    let mut untranslated = Vec::new();
    let mut items = Vec::new();
    for (key, entry) in &resource.entries {
        if is_data(entry, format) && !writer.keeps_data_of(format) {
            data.push(key.clone());
        }
        // A list can be written as its items, and an item in its list.
        let first_item = format!("{key}{}", position_name(0));
        let mut keys = [key, &first_item].into_iter();
        if entry.obsolete || keys.any(|key| written.entries.contains_key(key)) {
            continue;
        }
        let open = key
            .rfind('[')
            .filter(|open| position(&key[*open..]).is_some());
        let list = open.and_then(|open| written.entries.get(&key[..open]));
        let is_in_list = list.is_some_and(|list| matches!(list.value, EntryValue::Array(_)));
        match (is_translated(&entry), is_in_list) {
            (true, true) => {}
            (false, true) => items.push(key.clone()),
            // A list is left out as a whole.
            (true, false) if open.is_none() => {}
            _ => untranslated.push(key.clone()),
        }
    }
    let has_empty_form = |entry: &&I18nEntry| {
        matches!(entry.value, EntryValue::Plural(_))
            && entry.value.texts().iter().any(|text| text.is_empty())
    };
    let entries = resource.entries.values().filter(is_translated);
    let forms: Vec<String> = match writer.capabilities().source_string {
        true => Vec::new(),
        false => entries
            .filter(has_empty_form)
            .map(|e| e.key.clone())
            .collect(),
    };
    for (keys, what, attribute) in [
        (
            data,
            "are data of the program and no texts, and will be left out",
            "data",
        ),
        (
            untranslated,
            "are not translated and will be left out",
            "untranslated",
        ),
        (
            forms,
            "have plural forms without a text, which will be left out",
            "untranslated",
        ),
    ] {
        push_told(&mut warnings, keys, "entries", what, attribute);
    }
    let what = "are not translated and will have their source text";
    push_told(&mut warnings, items, "items of lists", what, "untranslated");

    // PO and Qt files have numbers for their plural forms.
    let has_numbers = matches!(format, FormatId::Po | FormatId::QtLinguist);
    let is_guess = |entry: &&I18nEntry| match &entry.value {
        EntryValue::Plural(set) => set.one.is_some() && entry.value.texts().len() > 2,
        _ => false,
    };
    let has_rule = resource.metadata.headers.contains_key("Plural-Forms");
    let is_known = resource.metadata.locale.is_some() || has_rule;
    if has_numbers && !is_known && !writer.keeps_data_of(format) {
        let entries = resource.entries.values().filter(is_guess);
        let keys: Vec<String> = entries.map(|entry| entry.key.clone()).collect();
        if !keys.is_empty() {
            warnings.push(DataLossWarning {
                severity: WarningSeverity::Error,
                message: format!(
                    "The file does not say its language, so the plural forms of {} entries are a guess",
                    keys.len()
                ),
                count: keys.len(),
                affected_keys: keys,
                lost_attribute: "languages".to_string(),
            });
        }
    }

    warnings.extend(check_data_loss(&written, &writer.capabilities()));
    if !writer.keeps_data_of(format) {
        let has_variants = |entry: &&I18nEntry| match &entry.format_ext {
            Some(FormatExtension::QtLinguist(ext)) => !ext.length_variants.is_empty(),
            _ => false,
        };
        let entries = written.entries.values().filter(has_variants);
        push_warning(
            &mut warnings,
            entries.map(|entry| entry.key.clone()).collect(),
            "shorter variants",
            WarningSeverity::Error,
        );
    }
    if !writer.keeps_tags_of(resource.metadata.source_format) {
        let has_tags =
            |entry: &&I18nEntry| entry.markup.as_ref().is_some_and(Markup::has_hidden_tags);
        let entries = written.entries.values().filter(has_tags);
        push_warning(
            &mut warnings,
            entries.map(|entry| entry.key.clone()).collect(),
            "inline tags",
            WarningSeverity::Error,
        );
        let names: Vec<String> = written
            .entries
            .values()
            .filter_map(unknown_reference)
            .collect();
        if let Some(first) = names.first() {
            let refers = |entry: &&I18nEntry| unknown_reference(entry).is_some();
            let entries = written.entries.values().filter(refers);
            warnings.push(DataLossWarning {
                severity: WarningSeverity::Error,
                message: format!(
                    "{} entries refer to texts in other files, such as {first}",
                    names.len()
                ),
                affected_keys: entries.map(|entry| entry.key.clone()).collect(),
                lost_attribute: "references".to_string(),
                count: names.len(),
            });
        }
    }
    warnings.extend(writer.content_warnings(&written));
    warnings
}

/// A reference to another text that this file does not have
fn unknown_reference(entry: &I18nEntry) -> Option<String> {
    let markup = entry.markup.as_ref()?;
    let mut tags = markup.tags.iter();
    let tag = tags.find(|t| t.xml.starts_with(['@', '?']) && t.text.as_ref() == Some(&t.xml))?;
    Some(tag.xml.clone())
}

/// Take out what the target has no place for: entries that are obsolete, and
/// those without a translation, whose empty text would hide the source text.
/// Where it has no lists, each item becomes an entry. A
/// file in which nothing is translated, such as a `.pot`, is one in its source
/// language.
pub fn prepare(mut resource: I18nResource, writer: &(impl FormatWriter + ?Sized)) -> I18nResource {
    let target = writer.capabilities();
    if !target.obsolete_entries {
        resource.entries.retain(|_, entry| !entry.obsolete);
    }
    let format = resource.metadata.source_format;
    let has_repeated_texts =
        matches!(format, FormatId::Xliff2 | FormatId::Tmx) || is_xliff1(format);
    if has_repeated_texts && !target.repeated_texts {
        merge_repeated(&mut resource.entries);
    }
    // The title of a document can be in its front matter.
    if let (Some(FormatExtension::Markdown(ext)), false) = (
        &mut resource.metadata.format_ext,
        writer.keeps_data_of(format),
    ) {
        if let Some(front_matter) = ext.front_matter.take() {
            let entry = I18nEntry {
                key: FRONT_MATTER.to_string(),
                value: EntryValue::Simple(format!("---\n{front_matter}\n---")),
                ..Default::default()
            };
            resource.entries.shift_insert(0, entry.key.clone(), entry);
        }
    }
    // A catalog written back as a catalog has a place for the lists of Xcode.
    let is_catalog = resource.metadata.source_format == FormatId::Xcstrings;
    let keeps_lists = target.arrays || is_catalog && target.multiple_languages;
    let entries = std::mem::take(&mut resource.entries);
    resource.entries = if keeps_lists {
        join_items(entries, format)
    } else {
        let mut items = IndexMap::new();
        for item in entries.into_values().flat_map(items_of) {
            insert_unique(&mut items, None, item);
        }
        items
    };
    if !writer.keeps_data_of(format) {
        resource.entries.retain(|_, entry| !is_data(entry, format));
    }
    if target.nests_keys && !target.dots_nest {
        untangle(&mut resource.entries);
    }
    if target.dots_nest && resource.metadata.source_format != FormatId::YamlRails {
        for entry in resource.entries.values_mut() {
            let names = entry.path.take().unwrap_or_else(|| guess_names(&entry.key));
            let names = names.iter().flat_map(|name| split_groups(name));
            entry.path = Some(names.map(str::to_string).collect());
        }
    }
    if target.source_string {
        return resource;
    }
    let source = source_language(&resource).to_string();
    let locale = resource.metadata.locale.as_deref();
    let is_translation = locale.is_some_and(|locale| !same_locale(locale, &source));
    let is_untranslated = |entry: &I18nEntry| is_untranslated(entry, format);
    if !is_translation && resource.entries.values().all(is_untranslated) {
        resource.metadata.locale = Some(source);
        for entry in resource.entries.values_mut() {
            use_source(entry);
        }
    } else {
        resource.entries.retain(|_, entry| !is_untranslated(entry));
    }
    for entry in resource.entries.values_mut() {
        if let EntryValue::Plural(set) = &mut entry.value {
            drop_empty_forms(set);
        }
    }
    resource
}

/// An app has a text once that a document has in several places, with all comments on
/// it.
fn merge_repeated(entries: &mut IndexMap<String, I18nEntry>) {
    // The id in the document. `insert_unique` made the key of it.
    fn id_of(entry: &I18nEntry) -> &str {
        let key = entry.key.as_str();
        let in_part = |part: &String| key.strip_prefix(part)?.strip_prefix('/');
        let numbered = || {
            let (id, number) = key.strip_suffix(')')?.rsplit_once(" (")?;
            number.parse::<usize>().ok().map(|_| id)
        };
        let id = entry.part.as_ref().and_then(in_part);
        id.or_else(numbered).unwrap_or(key)
    }
    let mut repeated: HashSet<String> = HashSet::new();
    let mut comments: Vec<(String, Vec<Comment>)> = Vec::new();
    for entry in entries.values() {
        let first = entries.get(id_of(entry)).filter(|first| {
            first.key != entry.key
                && first.value == entry.value
                && first.source == entry.source
                && first.contexts == entry.contexts
        });
        if let Some(first) = first {
            repeated.insert(entry.key.clone());
            comments.push((first.key.clone(), entry.comments.clone()));
        }
    }
    for (key, comments) in comments {
        add_comments(&mut entries[&key], comments);
    }
    entries.retain(|key, _| !repeated.contains(key));
}

/// Add the comments that an entry does not have.
fn add_comments(entry: &mut I18nEntry, comments: impl IntoIterator<Item = Comment>) {
    for comment in comments {
        if !entry.comments.iter().any(|own| own.text == comment.text) {
            entry.comments.push(comment);
        }
    }
}

/// Take out the forms without a text, where an app would show nothing instead of
/// the one for most numbers.
fn drop_empty_forms(set: &mut PluralSet) {
    let forms = [
        &mut set.many,
        &mut set.few,
        &mut set.two,
        &mut set.one,
        &mut set.zero,
    ];
    let mut some_text = None;
    for form in forms {
        *form = form.take().filter(|text| !text.is_empty());
        some_text = some_text.or(form.clone());
    }
    if let (true, Some(text)) = (set.other.is_empty(), some_text) {
        set.other = text;
    }
}

/// Whether there is no text to show in an app. In a text of several segments, some
/// can be missing, which XLIFF 2.0 files are read with.
fn is_untranslated(entry: &I18nEntry, format: FormatId) -> bool {
    let needs_translation = entry.state == Some(TranslationState::NeedsTranslation);
    if matches!(format, FormatId::Csv | FormatId::Excel) {
        return needs_translation;
    }
    let is_unfinished = match format {
        FormatId::Xliff2 => needs_translation,
        // msgfmt leaves these out.
        FormatId::Po => entry.flags.iter().any(|flag| flag == "fuzzy"),
        _ => false,
    };
    entry.source.is_some() && (entry.value.is_empty() || is_unfinished)
}

/// Whether an entry of a `.resx` file is an image or a size
fn is_data(entry: &I18nEntry, format: FormatId) -> bool {
    format == FormatId::Resx && entry.translatable == Some(false)
}

/// The items of a list as entries of their own, `sizes[0]` and `sizes[1]`. A
/// format with lists makes one of them again.
fn items_of(mut entry: I18nEntry) -> Vec<I18nEntry> {
    let EntryValue::Array(texts) = &mut entry.value else {
        return vec![entry];
    };
    let texts = std::mem::take(texts);
    let markup = entry.markup.take().and_then(|markup| match markup.value {
        Some(EntryValue::Array(texts)) => Some((texts, markup.tags)),
        _ => None,
    });
    // Each item gets the tags in it.
    let mut marked = InlineText::default();
    let marked_texts = markup.map(|(texts, tags)| {
        marked.tags = tags;
        texts
    });
    let source = entry.source.take();
    let sources = source.as_deref().map(|source| {
        let sources: Vec<&str> = source.split(ITEM_SEPARATOR).collect();
        // The list can have fewer items in the source language.
        (sources, source.replace(ITEM_SEPARATOR, "\n"))
    });
    let item = |(position, text): (usize, String)| {
        let name = position_name(position);
        let markup = marked_texts.as_ref().and_then(|texts| {
            marked.text = texts.get(position)?.clone();
            let InlineText { text, tags } = InlineText::join([&marked].into_iter()).ok()?;
            (!tags.is_empty()).then(|| Markup {
                value: Some(EntryValue::Simple(text)),
                source: None,
                tags,
            })
        });
        let source = sources.as_ref().map(|(sources, all)| {
            let own = sources.get(position).copied();
            own.unwrap_or(all).to_string()
        });
        I18nEntry {
            key: format!("{}{name}", entry.key),
            path: entry.path.clone().map(|names| [names, vec![name]].concat()),
            value: EntryValue::Simple(text),
            source,
            markup,
            ..entry.clone()
        }
    };
    texts.into_iter().enumerate().map(item).collect()
}

/// Make lists again of what `items_of` took apart. The app takes a list as a
/// whole, so an item that is not translated gets its source text.
fn join_items(
    entries: IndexMap<String, I18nEntry>,
    format: FormatId,
) -> IndexMap<String, I18nEntry> {
    let mut lists: HashMap<String, BTreeMap<usize, &I18nEntry>> = HashMap::new();
    // Names of something else, such as a list with groups in it
    let mut others: HashSet<String> = HashSet::new();
    for entry in entries.values() {
        let nested = nested_key(entry);
        let is_text = matches!(entry.value, EntryValue::Simple(_))
            && !entry.markup.as_ref().is_some_and(Markup::has_hidden_tags);
        // A name can be `[0]`, without a list.
        for (open, _) in nested.match_indices('[').filter(|(open, _)| *open > 0) {
            let list = nested[..open].to_string();
            match position(&nested[open..]).filter(|_| is_text) {
                Some(position) => {
                    lists.entry(list).or_default().insert(position, entry);
                }
                None => {
                    others.insert(list);
                }
            }
        }
        others.insert(nested);
    }
    lists.retain(|name, items| items.keys().copied().eq(0..items.len()) && !others.contains(name));
    if lists.is_empty() {
        return entries;
    }
    // The place of a list is that of its first item.
    let mut joined: HashMap<&str, Option<I18nEntry>> = HashMap::new();
    for items in lists.values() {
        joined.extend(items.values().map(|item| (item.key.as_str(), None)));
        joined.insert(&items[&0].key, Some(join(items.values().copied(), format)));
    }
    let entries = entries.values().filter_map(|entry| {
        let list = joined.remove(entry.key.as_str());
        list.unwrap_or_else(|| Some(entry.clone()))
    });
    entries.map(|entry| (entry.key.clone(), entry)).collect()
}

/// One entry with the texts of all items
fn join<'a>(items: impl Iterator<Item = &'a I18nEntry> + Clone, format: FormatId) -> I18nEntry {
    let is_missing = |item: &&I18nEntry| is_untranslated(item, format);
    let translated = items.clone().find(|item| !is_missing(item));
    // Some files have the name of an item for its source text.
    let is_unknown = |item: &I18nEntry| item.source.as_ref() == Some(&item.key);
    let has_gap = items.clone().filter(is_missing).any(is_unknown);
    let text = |item: &I18nEntry| match &item.source {
        // Without all of its texts, the list is not translated.
        _ if has_gap => String::new(),
        Some(source) if translated.is_some() && is_missing(&item) => source.clone(),
        _ => item.value.plain_text(),
    };
    let sources: Option<Vec<String>> = items.clone().map(|item| item.source.clone()).collect();
    let texts = items.clone().map(text).collect();
    let mut list = items.clone().next().expect("a list has items").clone();
    for item in items {
        add_comments(&mut list, item.comments.clone());
    }
    if let Some(translated) = translated.filter(|_| !has_gap) {
        list.state = translated.state;
        list.flags = translated.flags.clone();
    }
    list.key = list
        .key
        .strip_suffix("[0]")
        .unwrap_or(&list.key)
        .to_string();
    if let Some(names) = &mut list.path {
        names.pop();
    }
    list.value = EntryValue::Array(texts);
    list.source = sources.map(|sources| sources.join(ITEM_SEPARATOR));
    list
}

/// Make the source text the text of an entry.
fn use_source(entry: &mut I18nEntry) {
    entry.fill_from_source();
    entry.source = None;
    entry.state = None;
    entry.properties.shift_remove("msgid_plural");
}

/// Formats with their own plurals. A message in one of them is there on purpose.
const PLAIN_FORMATS: [FormatId; 8] = [
    FormatId::AndroidXml,
    FormatId::IosStrings,
    FormatId::Stringsdict,
    FormatId::Xcstrings,
    FormatId::QtLinguist,
    FormatId::Resx,
    FormatId::PhpLaravel,
    FormatId::YamlRails,
];

static ICU_MESSAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\{\s*[\w.]+\s*,\s*(?:plural|select|selectordinal)\s*,").expect("valid regex")
});

/// Check for potential data loss when converting an IR resource to a target format.
/// Compares what the IR contains against what the target format supports.
pub fn check_data_loss(
    resource: &I18nResource,
    target: &FormatCapabilities,
) -> Vec<DataLossWarning> {
    let mut warnings = Vec::new();

    let mut plural_keys = Vec::new();
    let mut exact_keys = Vec::new();
    let mut ordinal_keys = Vec::new();
    let mut message_keys = Vec::new();
    let is_plain =
        target.plain_messages && !PLAIN_FORMATS.contains(&resource.metadata.source_format);
    let mut array_keys = Vec::new();
    let mut comment_keys = Vec::new();
    let mut context_keys = Vec::new();
    let mut source_keys = Vec::new();
    let mut state_keys = Vec::new();
    let mut width_keys = Vec::new();
    let mut device_keys = Vec::new();
    let mut select_keys = Vec::new();
    let mut alt_keys = Vec::new();
    let mut ref_keys = Vec::new();
    let mut prop_keys = Vec::new();

    // A catalog written back as a catalog keeps everything.
    let is_same_catalog =
        target.multiple_languages && resource.metadata.source_format == FormatId::Xcstrings;

    for (_, entry) in &resource.entries {
        let keeps_plural = match entry.value {
            EntryValue::Plural(_) => target.plurals,
            EntryValue::MultiVariablePlural(_) => target.multi_variable_plurals,
            _ => true,
        };
        if !keeps_plural {
            plural_keys.push(entry.key.clone());
        }
        let has_exact_form = match &entry.value {
            EntryValue::Plural(set) => {
                !set.exact_matches.is_empty() || !set.range_matches.is_empty()
            }
            _ => false,
        };
        if target.plurals && !target.exact_plurals && has_exact_form {
            exact_keys.push(entry.key.clone());
        }
        let is_ordinal = matches!(&entry.value, EntryValue::Plural(set) if set.ordinal);
        if target.plurals && !target.ordinal_plurals && is_ordinal {
            ordinal_keys.push(entry.key.clone());
        }
        let mut texts = entry.value.texts().into_iter();
        if is_plain && texts.any(|text| ICU_MESSAGE.is_match(text)) {
            message_keys.push(entry.key.clone());
        }
        if !target.arrays && !is_same_catalog && matches!(entry.value, EntryValue::Array(_)) {
            array_keys.push(entry.key.clone());
        }
        if !target.comments && !entry.comments.is_empty() {
            comment_keys.push(entry.key.clone());
        }
        let is_lost = |context: &ContextEntry| {
            !target.named_contexts || context.context_type != ContextType::Disambiguation
        };
        if !target.context && entry.contexts.iter().any(is_lost) {
            context_keys.push(entry.key.clone());
        }
        if !target.source_string && entry.source.is_some() {
            source_keys.push(entry.key.clone());
        }
        if !target.translation_state && entry.state.is_some() {
            state_keys.push(entry.key.clone());
        }
        if !target.max_width && entry.max_width.is_some() {
            width_keys.push(entry.key.clone());
        }
        if !target.device_variants && entry.device_variants.is_some() {
            device_keys.push(entry.key.clone());
        }
        if !target.select_gender && matches!(entry.value, EntryValue::Select(_)) {
            select_keys.push(entry.key.clone());
        }
        if !target.alternatives && !entry.alternatives.is_empty() {
            alt_keys.push(entry.key.clone());
        }
        if !target.source_references && !entry.source_references.is_empty() {
            ref_keys.push(entry.key.clone());
        }
        // The other languages of a catalog are reported below. The plural source
        // text of a PO entry goes with its source text.
        let mut properties = entry
            .properties
            .keys()
            .filter(|p| !p.starts_with(CATALOG_LANGUAGE) && *p != "msgid_plural")
            // What a PO entry was before is only of use there.
            .filter(|p| !p.starts_with("previous_msg"));
        if !target.custom_properties && properties.next().is_some() {
            prop_keys.push(entry.key.clone());
        }
    }

    if target.nests_keys {
        let nested: Vec<String> = resource.entries.values().map(nested_key).collect();
        let mut taken: HashSet<&str> = nested
            .iter()
            .flat_map(|key| key.match_indices(['.', '[']).map(|(end, _)| &key[..end]))
            .collect();
        let entries = resource.entries.keys().zip(&nested);
        let keys: Vec<String> = entries
            .filter(|(_, nested)| !taken.insert(nested))
            .map(|(key, _)| key.clone())
            .collect();
        if let Some(first) = keys.first() {
            warnings.push(DataLossWarning {
                severity: WarningSeverity::Error,
                message: format!(
                    "{} entries are named like a group of other entries, such as \"{first}\". \
                     A nested file has no place for both",
                    keys.len()
                ),
                count: keys.len(),
                affected_keys: keys,
                lost_attribute: "nested names".to_string(),
            });
        }
    }

    let languages = &resource.metadata.other_locales;
    if !languages.is_empty() && !is_same_catalog {
        let read = resource
            .metadata
            .locale
            .as_deref()
            .unwrap_or("one language");
        warnings.push(DataLossWarning {
            severity: WarningSeverity::Error,
            message: format!(
                "Only {read} is converted, the file also has {}",
                languages.join(", ")
            ),
            affected_keys: Vec::new(),
            lost_attribute: "languages".to_string(),
            count: languages.len(),
        });
    }

    push_warning(
        &mut warnings,
        plural_keys,
        "plurals",
        WarningSeverity::Error,
    );
    if !exact_keys.is_empty() {
        let count = exact_keys.len();
        warnings.push(DataLossWarning {
            severity: WarningSeverity::Error,
            message: format!(
                "{count} entries have a plural form for a single number that will be lost"
            ),
            affected_keys: exact_keys,
            lost_attribute: "plural forms".to_string(),
            count,
        });
    }
    for (keys, what, attribute) in [
        (
            ordinal_keys,
            "have forms for an order (1st, 2nd) that will be read as forms for a number",
            "plural forms",
        ),
        (
            message_keys,
            "are ICU messages, which the app will show as they are",
            "messages",
        ),
    ] {
        if !keys.is_empty() {
            let count = keys.len();
            warnings.push(DataLossWarning {
                severity: WarningSeverity::Error,
                message: format!("{count} entries {what}"),
                affected_keys: keys,
                lost_attribute: attribute.to_string(),
                count,
            });
        }
    }
    push_warning(&mut warnings, array_keys, "arrays", WarningSeverity::Error);
    push_warning(
        &mut warnings,
        select_keys,
        "select/gender",
        WarningSeverity::Error,
    );
    push_warning(
        &mut warnings,
        comment_keys,
        "comments",
        WarningSeverity::Warning,
    );
    push_warning(
        &mut warnings,
        context_keys,
        "context",
        WarningSeverity::Warning,
    );
    push_warning(
        &mut warnings,
        source_keys,
        "source strings",
        WarningSeverity::Warning,
    );
    push_warning(
        &mut warnings,
        state_keys,
        "translation state",
        WarningSeverity::Info,
    );
    push_warning(
        &mut warnings,
        width_keys,
        "max width constraints",
        WarningSeverity::Info,
    );
    push_warning(
        &mut warnings,
        device_keys,
        "device variants",
        WarningSeverity::Error,
    );
    push_warning(
        &mut warnings,
        alt_keys,
        "alternative translations",
        WarningSeverity::Info,
    );
    push_warning(
        &mut warnings,
        ref_keys,
        "source references",
        WarningSeverity::Info,
    );
    push_warning(
        &mut warnings,
        prop_keys,
        "custom properties",
        WarningSeverity::Info,
    );

    warnings
}

/// Tell what happens to entries that are not written as they are.
fn push_told(
    warnings: &mut Vec<DataLossWarning>,
    keys: Vec<String>,
    subject: &str,
    what: &str,
    attribute: &str,
) {
    if !keys.is_empty() {
        let count = keys.len();
        warnings.push(DataLossWarning {
            severity: WarningSeverity::Warning,
            message: format!("{count} {subject} {what}"),
            affected_keys: keys,
            lost_attribute: attribute.to_string(),
            count,
        });
    }
}

fn push_warning(
    warnings: &mut Vec<DataLossWarning>,
    keys: Vec<String>,
    attr: &str,
    sev: WarningSeverity,
) {
    if !keys.is_empty() {
        let count = keys.len();
        warnings.push(DataLossWarning {
            severity: sev,
            message: format!("{count} entries have {attr} that will be lost"),
            affected_keys: keys,
            lost_attribute: attr.to_string(),
            count,
        });
    }
}
