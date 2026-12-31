//! What the formats with groups and lists share. The key of a text has the names
//! of its groups and its positions in lists: `menu.items[0].title`.

use crate::ir::*;
use indexmap::IndexMap;
use serde_json::{Map, Value};
use std::collections::HashSet;

/// The position in a name such as `[0]`
pub(crate) fn position(name: &str) -> Option<usize> {
    let digits = name.strip_prefix('[')?.strip_suffix(']')?;
    let is_number = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    let is_written_so = digits == "0" || !digits.starts_with('0');
    digits.parse().ok().filter(|_| is_number && is_written_so)
}

/// The names of the items of a list
pub(crate) fn position_name(position: usize) -> String {
    format!("[{position}]")
}

/// Between the source texts of the items of a list, which an entry has as one text.
/// An item can have line breaks.
pub(crate) const ITEM_SEPARATOR: &str = "\u{2029}";

/// Stand for a dot and a bracket in a name, and for the name that is empty. The dots
/// of a key that `join_key` made are the ends of groups.
const DOT: &str = "\u{FB000}";
const BRACKET: &str = "\u{FB001}";
const EMPTY: &str = "\u{FB002}";

/// Add a name to the key of its group.
pub(crate) fn join_key(group: &str, name: &str) -> String {
    if position(name).is_some() {
        return format!("{group}{name}");
    }
    let name = match name {
        "" => EMPTY.to_string(),
        _ => name.replace('.', DOT).replace('[', BRACKET),
    };
    match group {
        "" => name,
        _ => format!("{group}.{name}"),
    }
}

pub(crate) fn plain(name: &str) -> String {
    name.replace(DOT, ".")
        .replace(BRACKET, "[")
        .replace(EMPTY, "")
}

/// The names in a key that `join_key` made
pub(crate) fn split_key(key: &str) -> Vec<String> {
    let mut names = Vec::new();
    for member in key.split('.') {
        // A bracket at the start is a name in the file itself, which is no list.
        let positions = member.match_indices('[').map(|(open, _)| open);
        let mut start = 0;
        for end in positions.filter(|open| *open > 0).chain([member.len()]) {
            names.push(plain(&member[start..end]));
            start = end;
        }
    }
    names
}

/// The positions in a name from a flat file: `items[0][1]` is an item of a list in
/// a list.
pub(crate) fn split_positions(name: &str) -> Vec<&str> {
    let mut positions = Vec::new();
    let mut rest = name;
    while let Some(open) = rest.rfind('[').filter(|open| *open > 0) {
        // "Option [1]" is a text.
        let is_item = !rest[..open].ends_with(char::is_whitespace);
        if !is_item || position(&rest[open..]).is_none() {
            break;
        }
        positions.push(&rest[open..]);
        rest = &rest[..open];
    }
    positions.push(rest);
    positions.reverse();
    positions
}

/// Take the group off a key from a flat file: `menu` and `title`. In a key such
/// as `Sign in. Then go`, the dot is a part of the text.
pub(crate) fn split_group(key: &str) -> Option<(&str, &str)> {
    let (group, name) = key.split_once('.')?;
    let is_group = !group.is_empty() && !group.contains(char::is_whitespace);
    let is_text = name.is_empty() || name.starts_with(|c: char| c == '.' || c.is_whitespace());
    (is_group && !is_text).then_some((group, name))
}

/// Split a key or a name at the dots that end a group.
pub(crate) fn split_groups(key: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut rest = key;
    while let Some((group, name)) = split_group(rest) {
        names.push(group);
        rest = name;
    }
    names.push(rest);
    names
}

/// The names in a key from a flat file
pub(crate) fn guess_names(key: &str) -> Vec<String> {
    let names = split_groups(key).into_iter().flat_map(split_positions);
    names.map(str::to_string).collect()
}

/// The key of an entry for `split_key`
pub(crate) fn nested_key(entry: &I18nEntry) -> String {
    match &entry.path {
        Some(names) => key_from(names),
        None => key_from(&guess_names(&entry.key)),
    }
}

pub(crate) fn key_from(names: &[String]) -> String {
    let add = |group: String, name: &String| join_key(&group, name);
    names.iter().fold(String::new(), add)
}

/// Give entries below a text a name of their own: `"a.b"` beside `a`. A name
/// cannot hold a text and a group.
pub(crate) fn untangle(entries: &mut IndexMap<String, I18nEntry>) {
    let texts: HashSet<String> = entries.values().map(nested_key).collect();
    for entry in entries.values_mut() {
        let key = nested_key(entry);
        let mut groups = key.match_indices(['.', '[']).map(|(end, _)| &key[..end]);
        let Some(text) = groups.find(|group| texts.contains(*group)) else {
            continue;
        };
        let start = text.rfind('.').map_or(0, |dot| dot + 1);
        let mut names = match start {
            0 => Vec::new(),
            _ => split_key(&key[..start - 1]),
        };
        names.push(plain(&key[start..]));
        entry.path = Some(names);
    }
}

/// The entries for a nested file, by their keys for `split_key`
pub(crate) fn to_nested(resource: &I18nResource) -> IndexMap<String, &I18nEntry> {
    let entries = resource.entries.values();
    entries.map(|entry| (nested_key(entry), entry)).collect()
}

/// The entries of a nested file, which come by the keys that `join_key` made
pub(crate) fn from_nested(nested: IndexMap<String, I18nEntry>) -> IndexMap<String, I18nEntry> {
    let mut entries = IndexMap::with_capacity(nested.len());
    for (nested_key, mut entry) in nested {
        let key = plain(&nested_key);
        // A file can have `a.b` and a `b` in `a`.
        let others = (2..).map(|number| format!("{key} ({number})"));
        let mut keys = std::iter::once(key.clone()).chain(others);
        let is_free = |key: &String| !entries.contains_key(key);
        entry.key = keys.find(is_free).expect("one of the keys is free");
        let names = split_key(&nested_key);
        entry.path = Some(names).filter(|names| *names != guess_names(&entry.key));
        entries.insert(entry.key.clone(), entry);
    }
    entries
}

/// A value of a format with groups and lists
pub(crate) trait Nested: Sized {
    /// Stands for an item that is missing.
    fn nothing() -> Self;
    fn from_list(items: Vec<Self>) -> Self;
    fn from_group(members: Vec<(String, Self)>) -> Self;
    /// The members of a group. Any other value comes back as it is.
    fn into_group(self) -> Result<Vec<(String, Self)>, Self>;
}

/// Make a list of every group in a file in which all names are positions.
pub(crate) fn restore_lists<T: Nested>(file: T) -> T {
    match file.into_group() {
        Ok(members) => {
            let members = members.into_iter();
            let members = members.map(|(name, member)| (name, restore_list(member)));
            T::from_group(members.collect())
        }
        Err(value) => value,
    }
}

fn restore_list<T: Nested>(value: T) -> T {
    let members = match value.into_group() {
        Ok(members) => members,
        Err(value) => return value,
    };
    let members: Vec<(String, T)> = members
        .into_iter()
        .map(|(name, member)| (name, restore_list(member)))
        .collect();
    let positions: Option<Vec<usize>> = members.iter().map(|(name, _)| position(name)).collect();
    let positions = positions.unwrap_or_default();
    let length = positions
        .iter()
        .max()
        .map_or(0, |last| last.saturating_add(1));
    // A position far away from the others is a number that someone wrote.
    if length == 0 || length > members.len() + 1000 {
        return T::from_group(members);
    }
    let mut items: Vec<T> = (0..length).map(|_| T::nothing()).collect();
    for (position, (_, member)) in positions.into_iter().zip(members) {
        items[position] = member;
    }
    T::from_list(items)
}

impl Nested for Value {
    fn nothing() -> Self {
        Value::Null
    }

    fn from_list(items: Vec<Self>) -> Self {
        Value::Array(items)
    }

    fn from_group(members: Vec<(String, Self)>) -> Self {
        Value::Object(members.into_iter().collect())
    }

    fn into_group(self) -> Result<Vec<(String, Self)>, Self> {
        match self {
            Value::Object(group) => Ok(group.into_iter().collect()),
            other => Err(other),
        }
    }
}

impl Nested for serde_yaml::Value {
    fn nothing() -> Self {
        serde_yaml::Value::Null
    }

    fn from_list(items: Vec<Self>) -> Self {
        serde_yaml::Value::Sequence(items)
    }

    fn from_group(members: Vec<(String, Self)>) -> Self {
        let members = members
            .into_iter()
            .map(|(name, member)| (name.into(), member));
        serde_yaml::Value::Mapping(members.collect())
    }

    fn into_group(self) -> Result<Vec<(String, Self)>, Self> {
        let name = |(name, _): &(serde_yaml::Value, serde_yaml::Value)| name.is_string();
        match self {
            serde_yaml::Value::Mapping(group)
                if group.clone().iter().all(|(n, _)| n.is_string()) =>
            {
                let members = group.into_iter().filter(name);
                Ok(members
                    .filter_map(|(name, member)| Some((name.as_str()?.to_string(), member)))
                    .collect())
            }
            other => Err(other),
        }
    }
}

impl Nested for toml::Value {
    fn nothing() -> Self {
        toml::Value::String(String::new())
    }

    fn from_list(items: Vec<Self>) -> Self {
        toml::Value::Array(items)
    }

    fn from_group(members: Vec<(String, Self)>) -> Self {
        toml::Value::Table(members.into_iter().collect())
    }

    fn into_group(self) -> Result<Vec<(String, Self)>, Self> {
        match self {
            toml::Value::Table(group) => Ok(group.into_iter().collect()),
            other => Err(other),
        }
    }
}

impl Nested for plist::Value {
    fn nothing() -> Self {
        plist::Value::String(String::new())
    }

    fn from_list(items: Vec<Self>) -> Self {
        plist::Value::Array(items)
    }

    fn from_group(members: Vec<(String, Self)>) -> Self {
        plist::Value::Dictionary(members.into_iter().collect())
    }

    fn into_group(self) -> Result<Vec<(String, Self)>, Self> {
        match self {
            plist::Value::Dictionary(group) => Ok(group.into_iter().collect()),
            other => Err(other),
        }
    }
}

/// The texts of a JSON list, or its items as a group if they are more than texts
pub(crate) fn json_list(items: &[Value]) -> Result<Vec<String>, Map<String, Value>> {
    let text = |item: &Value| match item {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(value) => Some(value.to_string()),
        Value::Null => Some(String::new()),
        Value::Array(_) | Value::Object(_) => None,
    };
    let texts: Option<Vec<String>> = items.iter().map(text).collect();
    texts.ok_or_else(|| {
        let items = items.iter().enumerate();
        items
            .map(|(i, item)| (position_name(i), item.clone()))
            .collect()
    })
}

/// Nested JSON from texts by key, and the lists among the entries.
pub(crate) fn nested_json(
    texts: &IndexMap<String, String>,
    entries: &IndexMap<String, &I18nEntry>,
) -> Value {
    let mut root = Map::new();
    for (key, text) in texts {
        insert_json(&mut root, &split_key(key), Value::from(text.as_str()));
    }
    for (key, entry) in entries {
        if let EntryValue::Array(items) = &entry.value {
            insert_json(&mut root, &split_key(key), Value::from(items.as_slice()));
        }
    }
    restore_lists(Value::Object(root))
}

/// A name cannot hold a text and a group. `check_data_loss` warns about that.
fn insert_json(group: &mut Map<String, Value>, names: &[String], value: Value) {
    let [name, rest @ ..] = names else {
        return;
    };
    if rest.is_empty() {
        group.insert(name.to_string(), value);
        return;
    }
    let empty = || Value::Object(Map::new());
    let member = group.entry(name.to_string()).or_insert_with(empty);
    if let Value::Object(member) = member {
        insert_json(member, rest, value);
    }
}
