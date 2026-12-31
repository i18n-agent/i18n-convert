//! The comments of files whose parsers skip them. A comment is about the text beside
//! it, or else about the next one below. One above a group or in a list is about the
//! first text there. What is above a blank line or at the end is about the file.

use super::*;
use quick_xml::events::Event;
use quick_xml::reader::Reader;

/// Comments on their way to the texts that they are about
#[derive(Default)]
pub(crate) struct Comments {
    /// The comments, each with the key of its text
    pub found: Vec<(String, String)>,
    above: Vec<String>,
    /// Above the names of the groups that are open
    groups: Vec<Vec<String>>,
    /// The text that ends on this line
    beside: Option<String>,
    /// The last text in the current group
    last: Option<String>,
}

impl Comments {
    /// Read a comment with its marker.
    pub fn add(&mut self, comment: &str) {
        let text = comment_text(comment);
        match &self.beside {
            _ if text.is_empty() => {}
            Some(key) => self.found.push((key.clone(), text)),
            None => self.above.push(text),
        }
    }

    /// Go on to the next line.
    pub fn next_line(&mut self) {
        self.beside = None;
    }

    pub fn blank_line(&mut self) {
        self.next_line();
        self.above.clear();
    }

    pub fn open_group(&mut self) {
        self.groups.push(std::mem::take(&mut self.above));
        self.beside = None;
        self.last = None;
    }

    /// Open a group where the one before it ends.
    pub fn next_group(&mut self) {
        self.groups.clear();
        self.open_group();
    }

    pub fn close_group(&mut self) {
        self.groups.pop();
        self.above.clear();
        self.beside = Some(self.last.clone().unwrap_or_default());
    }

    pub fn text(&mut self, key: &str) {
        let groups = self.groups.iter_mut().flat_map(std::mem::take);
        let above = groups.chain(std::mem::take(&mut self.above));
        self.found.extend(above.map(|text| (key.to_string(), text)));
        self.beside = Some(key.to_string());
        self.last = self.beside.clone();
    }

    /// What looked like a group is a name without a value.
    fn empty_text(&mut self, key: &str) {
        let above = self.groups.pop().unwrap_or_default();
        self.found
            .extend(above.into_iter().map(|text| (key.to_string(), text)));
    }
}

/// The text of a comment without its markers
fn comment_text(comment: &str) -> String {
    let marked = |text: &str| text.trim().to_string();
    if let Some(text) = comment.strip_prefix("/*") {
        let lines = text.strip_suffix("*/").unwrap_or(text).lines();
        let lines: Vec<&str> = lines
            .map(|line| line.trim().trim_start_matches('*').trim())
            .collect();
        return marked(&lines.join("\n"));
    }
    match comment.strip_prefix("//") {
        Some(text) => marked(text),
        None => marked(comment.trim_start_matches(['#', ';'])),
    }
}

/// Give the entries their comments. A plural has those of all its forms, and a list
/// those of its items.
pub(crate) fn attach_comments(
    entries: &mut IndexMap<String, I18nEntry>,
    comments: Vec<(String, String)>,
    role: CommentRole,
) {
    for (key, text) in comments {
        // The key of the plural for `files_one` and `files.one`, and of the list for
        // `items[0]`
        let plurals = [
            strip_plural_suffix(&key).map(|(plural, _)| plural),
            key.rsplit_once('.').map(|(plural, _)| plural),
        ];
        let list = key.rfind('[').map(|open| &key[..open]);
        let is_owner = |owner: &&str| match entries.get(*owner).map(|entry| &entry.value) {
            Some(EntryValue::Plural(_)) => plurals.contains(&Some(owner)),
            Some(EntryValue::Array(_)) => list == Some(owner),
            _ => false,
        };
        let owner = match entries.contains_key(&key) {
            true => Some(key.clone()),
            false => {
                let mut owners = plurals.into_iter().chain([list]).flatten();
                owners.find(is_owner).map(str::to_string)
            }
        };
        // The rest is about numbers and other things that are no texts.
        if let Some(entry) = owner.and_then(|key| entries.get_mut(&key)) {
            entry.comments.push(Comment {
                text,
                role,
                priority: None,
                annotates: None,
            });
        }
    }
}

/// Where a string ends that starts with this quote. A backslash hides the next
/// character.
pub(crate) fn end_of_string(code: &str, quote: char) -> Option<usize> {
    let mut is_hidden = false;
    let end = code.char_indices().skip(1).find(|(_, c)| {
        let is_end = *c == quote && !is_hidden;
        is_hidden = *c == '\\' && !is_hidden;
        is_end
    });
    end.map(|(end, _)| end + 1)
}

/// What a script or a JSON file has next
#[derive(PartialEq)]
enum Next {
    Name,
    Value,
    End,
}

/// The comments in the first object of a script, a JSON5 or an HJSON file
pub(crate) fn script_comments(script: &str, is_hjson: bool) -> Vec<(String, String)> {
    let mut comments = Comments::default();
    // The groups and lists around a place by their keys, and the place in a list
    let mut open: Vec<(String, Option<usize>)> = Vec::new();
    let mut key = String::new();
    let mut next = Next::End;
    let mut rest = script;
    loop {
        let code = rest.trim_start();
        let breaks = rest[..rest.len() - code.len()].matches('\n').count();
        match breaks {
            0 => {}
            1 => comments.next_line(),
            _ => comments.blank_line(),
        }
        let Some(first) = code.chars().next() else {
            break;
        };
        let is_comment =
            code.starts_with("//") || code.starts_with("/*") || is_hjson && first == '#';
        // HJSON needs no comma at the end of a line.
        let is_member = next == Next::End && breaks > 0 && !is_comment;
        let starts_member = first == ',' || is_member && !":}]".contains(first);
        if starts_member {
            match open.last_mut() {
                Some((list, Some(position))) => {
                    *position += 1;
                    key = join_key(list, &position_name(*position));
                    next = Next::Value;
                }
                _ => next = Next::Name,
            }
        }
        let in_list = matches!(open.last(), Some((_, Some(_))));
        let end = match first {
            _ if code.starts_with("/*") => code[2..].find("*/").map(|end| end + 4),
            _ if is_comment => code.find('\n'),
            '\'' if is_hjson && code.starts_with("'''") => code[3..].find("'''").map(|end| end + 6),
            '"' | '\'' | '`' => end_of_string(code, first),
            ',' | ':' | '{' | '}' | '[' | ']' => Some(1),
            // A text without quotes goes to the end of the line.
            _ if is_hjson && next == Next::Value => {
                code.find(|c| "\n}]".contains(c) || c == ',' && in_list)
            }
            _ => code.find(|c: char| c.is_whitespace() || ",:{}[]\"'`/".contains(c)),
        };
        let end = end.unwrap_or(code.len()).max(first.len_utf8());
        let token = &code[..end];
        rest = &code[end..];
        match first {
            _ if is_comment => comments.add(token),
            '{' | '[' => {
                if open.is_empty() {
                    // What is above the object is about the file.
                    comments.blank_line();
                }
                comments.open_group();
                let is_list = first == '[';
                open.push((key.clone(), is_list.then_some(0)));
                next = Next::Name;
                if is_list {
                    key = join_key(&key, &position_name(0));
                    next = Next::Value;
                }
            }
            '}' | ']' => {
                open.pop();
                comments.close_group();
                next = Next::End;
                if open.is_empty() {
                    break;
                }
            }
            ',' => {}
            ':' => next = Next::Value,
            _ if next == Next::Name => {
                let name = match first {
                    '"' | '\'' => json5::from_str(token).unwrap_or_default(),
                    _ => token.to_string(),
                };
                let group = open.last().map_or("", |(group, _)| group);
                key = join_key(group, &name);
                next = Next::End;
            }
            _ if next == Next::Value => {
                comments.text(&key);
                next = Next::End;
            }
            _ => {}
        }
    }
    comments.found
}

/// A group or a list of a YAML file that is open
struct Level {
    /// Where its members start
    column: usize,
    group: String,
    /// The number of items of a list so far
    items: Option<usize>,
}

/// The comments of a YAML or NEON file
pub(crate) fn yaml_comments(text: &str) -> Vec<(String, String)> {
    let mut comments = Comments::default();
    let mut levels: Vec<Level> = Vec::new();
    // A name without a value: a group if the next line is one of its members
    let mut waiting: Option<(usize, String)> = None;
    let mut rest = text;
    while !rest.is_empty() {
        let line_end = rest.find('\n').map_or(rest.len(), |end| end + 1);
        let line = &rest[..line_end];
        let start = line.len() - line.trim_start().len();
        comments.next_line();
        let content = line.trim();
        if content.is_empty() || content.starts_with('#') || ["---", "..."].contains(&content) {
            match content.starts_with('#') {
                true => comments.add(content),
                false => comments.blank_line(),
            }
            rest = &rest[line_end..];
            continue;
        }

        let is_item = |text: &str| {
            let text = text.strip_prefix('-');
            text.is_some_and(|text| text.is_empty() || text.starts_with(char::is_whitespace))
        };
        let mut column = start;
        let starts_item = is_item(&rest[column..]);
        if let Some((at, key)) = waiting.take() {
            if column > at || column == at && starts_item {
                levels.push(Level {
                    column,
                    group: key,
                    items: None,
                });
            } else {
                comments.empty_text(&key);
            }
        }
        let is_over = |level: &Level| {
            level.column > column || level.column == column && level.items.is_some() && !starts_item
        };
        while levels.last().is_some_and(is_over) {
            levels.pop();
            comments.close_group();
            comments.next_line();
        }

        let member = |levels: &[Level], name: &str| {
            let group = levels.last().map_or("", |level| &level.group);
            join_key(group, name)
        };
        let mut key = String::new();
        // `- - a: b` is an item in a list in a list.
        while is_item(&rest[column..]) {
            let is_first = levels.last().is_none_or(|level| level.column != column);
            if is_first {
                // The item before this one was the start of a list.
                comments.open_group();
                levels.push(Level {
                    column,
                    group: key.clone(),
                    items: None,
                });
            }
            let level = levels.last_mut().expect("a list has a level");
            let position = level.items.map_or(0, |items| items + 1);
            level.items = Some(position);
            key = member(&levels, &position_name(position));
            let after = &rest[column + 1..line_end];
            column += 1 + after.len() - after.trim_start().len();
        }
        let is_in_list = !key.is_empty();
        let mut end = column;
        if let Some((name, length)) = read_name(&rest[column..line_end]) {
            if is_in_list {
                comments.open_group();
                levels.push(Level {
                    column,
                    group: key,
                    items: None,
                });
            }
            key = member(&levels, &name);
            end += length;
        }
        let mut value = rest[end..line_end].trim_start();
        // `&name` and `!type` are about the value behind them.
        while value.starts_with(['&', '!']) {
            let after = value.split_once(char::is_whitespace);
            value = after.map_or("", |(_, value)| value.trim_start());
        }
        end = line_end - value.len();
        if value.is_empty() || value.starts_with('#') {
            if value.starts_with('#') {
                comments.add(value);
            }
            comments.open_group();
            waiting = Some((column, key));
            rest = &rest[line_end..];
            continue;
        }
        comments.text(&key);
        end += end_of_yaml_value(&rest[end..], column, &mut comments);
        rest = &rest[end..];
        // What is left of the line is a comment.
        let line_end = rest.find('\n').map_or(rest.len(), |end| end + 1);
        if rest[..line_end].trim_start().starts_with('#') {
            comments.add(rest[..line_end].trim());
        }
        rest = &rest[line_end..];
    }
    if let Some((_, key)) = waiting {
        comments.empty_text(&key);
    }
    comments.found
}

/// The name at the start of a line and where its value starts
fn read_name(line: &str) -> Option<(String, usize)> {
    let is_end = |rest: &str| {
        let rest = rest.strip_prefix(':');
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    };
    let quote = line.chars().next().filter(|c| ['"', '\''].contains(c));
    if let Some(quote) = quote {
        let end = end_of_yaml_string(line, quote)?;
        let colon = end + line[end..].len() - line[end..].trim_start().len();
        let name: String = serde_yaml::from_str(&line[..end]).ok()?;
        return is_end(&line[colon..]).then_some((name, colon + 1));
    }
    let mut colons = line.match_indices(':').map(|(colon, _)| colon);
    let colon = colons.find(|colon| is_end(&line[*colon..]))?;
    let name = line[..colon].trim_end();
    // `a # b: c` is a text with a comment.
    (!name.contains(" #") && !name.starts_with(['{', '['])).then(|| (name.to_string(), colon + 1))
}

/// Where a quoted string of YAML ends. In single quotes, two are one.
fn end_of_yaml_string(text: &str, quote: char) -> Option<usize> {
    if quote == '"' {
        return end_of_string(text, quote);
    }
    let mut end = 1;
    loop {
        end += text[end..].find('\'')? + 1;
        match text[end..].starts_with('\'') {
            true => end += 1,
            false => return Some(end),
        }
    }
}

/// Where a value ends that can go on for several lines, before a comment beside it
fn end_of_yaml_value(text: &str, column: usize, comments: &mut Comments) -> usize {
    let line_end = text.find('\n').map_or(text.len(), |end| end + 1);
    match text.chars().next() {
        Some(quote @ ('"' | '\'')) => end_of_yaml_string(text, quote).unwrap_or(line_end),
        Some('{' | '[') => {
            let mut depth = 0;
            let mut rest = text;
            while let Some(c) = rest.chars().next() {
                let length = match c {
                    '"' | '\'' => end_of_yaml_string(rest, c).unwrap_or(rest.len()),
                    '#' => {
                        let end = rest.find('\n').unwrap_or(rest.len());
                        comments.add(&rest[..end]);
                        end
                    }
                    _ => c.len_utf8(),
                };
                depth += i32::from("{[".contains(c)) - i32::from("}]".contains(c));
                rest = &rest[length..];
                if depth == 0 {
                    break;
                }
            }
            text.len() - rest.len()
        }
        first => {
            let is_block = matches!(first, Some('|' | '>'));
            let marks = [" #", "\t#"].iter();
            let comment = marks.filter_map(|mark| text[..line_end].find(mark)).min();
            if let (Some(comment), false) = (comment, is_block) {
                return comment;
            }
            // The lines that are further in are a part of the text.
            let mut end = line_end;
            while end < text.len() {
                let line = &text[end..];
                let line = &line[..line.find('\n').map_or(line.len(), |end| end + 1)];
                let indent = line.len() - line.trim_start().len();
                let is_part = line.trim().is_empty() || indent > column;
                if !is_part || !is_block && line.trim_start().starts_with('#') {
                    break;
                }
                end += line.len();
            }
            // Blank lines at the end are between this text and the next one.
            let text = text[..end].trim_end();
            text.len()
        }
    }
}

/// The comments of a property list
pub(crate) fn plist_comments(xml: &[u8]) -> Vec<(String, String)> {
    let mut reader = Reader::from_reader(xml);
    let mut comments = Comments::default();
    let mut groups: Vec<String> = Vec::new();
    let mut key = String::new();
    // The parser of the texts reports errors.
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Comment(text) => comments.add(&format!("//{}", String::from_utf8_lossy(&text))),
            Event::Text(space) => match space.iter().filter(|b| **b == b'\n').count() {
                0 => {}
                1 => comments.next_line(),
                _ => comments.blank_line(),
            },
            Event::Start(tag) => match tag.name().as_ref() {
                b"plist" => {}
                b"dict" | b"array" => {
                    if groups.is_empty() {
                        comments.blank_line();
                    }
                    comments.open_group();
                    groups.push(key.clone());
                }
                b"key" => {
                    let name = reader.read_text(tag.name()).unwrap_or_default();
                    let name = quick_xml::escape::unescape(&name).unwrap_or_default();
                    key = join_key(groups.last().map_or("", String::as_str), &name);
                }
                _ => {
                    comments.text(&key);
                    comments.next_line();
                    if reader.read_to_end(tag.name()).is_err() {
                        break;
                    }
                }
            },
            Event::Empty(_) => {
                comments.text(&key);
                comments.next_line();
            }
            Event::End(tag) if [&b"dict"[..], b"array"].contains(&tag.name().as_ref()) => {
                // The items of a list have no names.
                key = groups.pop().unwrap_or_default();
                comments.close_group();
                comments.next_line();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    comments.found
}
