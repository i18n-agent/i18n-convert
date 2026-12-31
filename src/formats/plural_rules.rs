//! gettext and Qt number their plural forms (`msgstr[2]`, the third
//! `<numerusform>`), all other formats name them (`few`). What a number stands
//! for depends on the language, and in gettext on the header of the file.

use crate::ir::{DataLossWarning, EntryValue, FormatId, I18nResource, PluralSet, WarningSeverity};

/// CLDR plural rules for whole numbers. `plural` is a C expression, as in a
/// gettext header: it turns a number into an index into `forms`.
struct Rule {
    languages: &'static str,
    forms: &'static [&'static str],
    plural: &'static str,
}

const ONE_OTHER: &[&str] = &["one", "other"];
const SLAVIC: &str = "n % 10 == 1 && n % 100 != 11 ? 0 \
    : n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 12 || n % 100 > 14) ? 1 : 2";

/// CLDR 49. `tests/fixtures/cldr/plurals.json` has the numbers it lists for
/// every language, and a test below checks them all.
const RULES: &[Rule] = &[
    Rule {
        languages: "af an asa ast az bal bem bez bg brx ca ce cgg chr ckb da de dv ee el en eo \
            es et eu fi fo fur fy gl gsw ha haw hu ia ie io it jgo jmc ka kaj kcg kk kkj kl ks \
            ksb ku ky lb lg lij lld mas mgo ml mn mr nah nb nd ne nl nn nnh no nr ny nyn om or \
            os pap ps pt-pt rm rof rwk saq sc scn sd sdh seh sn so sq ss ssy st sv sw syr ta te \
            teo tig tk tn tr ts ug ur uz ve vec vo vun wae xh xog yi",
        forms: ONE_OTHER,
        plural: "n != 1",
    },
    Rule {
        languages: "ak am as bho bn csw doi fa ff fr gu guw hi hy kab kn kok ln mg nso pa pcm \
            pt si tg ti wa zu",
        forms: ONE_OTHER,
        plural: "n > 1",
    },
    Rule {
        languages: "bm bo dz hnj id ig ii ja jbo jv jw kde kea km ko lkt lo ms my nqo osa sah \
            ses sg su th to tpi vi wo yo yue zh",
        forms: &["other"],
        plural: "0",
    },
    Rule {
        languages: "he iu naq sat se sma smi smj smn sms",
        forms: &["one", "two", "other"],
        plural: "n == 1 ? 0 : n == 2 ? 1 : 2",
    },
    Rule {
        languages: "blo cv ksh lag",
        forms: &["zero", "one", "other"],
        plural: "n == 0 ? 0 : n == 1 ? 1 : 2",
    },
    // Must come before Serbo-Croatian: a file that does not name its language
    // is read as the first one whose numbers match.
    Rule {
        languages: "be ru uk",
        forms: &["one", "few", "many"],
        plural: SLAVIC,
    },
    Rule {
        languages: "bs hr sh sr",
        forms: &["one", "few", "other"],
        plural: SLAVIC,
    },
    Rule {
        languages: "pl",
        forms: &["one", "few", "many"],
        plural: "n == 1 ? 0 \
            : n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 12 || n % 100 > 14) ? 1 : 2",
    },
    Rule {
        languages: "cs sk",
        forms: &["one", "few", "other"],
        plural: "n == 1 ? 0 : n >= 2 && n <= 4 ? 1 : 2",
    },
    Rule {
        languages: "lt",
        forms: &["one", "few", "other"],
        plural: "n % 10 == 1 && (n % 100 < 11 || n % 100 > 19) ? 0 \
            : n % 10 >= 2 && (n % 100 < 11 || n % 100 > 19) ? 1 : 2",
    },
    Rule {
        languages: "lv prg",
        forms: &["zero", "one", "other"],
        plural: "n % 10 == 0 || (n % 100 >= 11 && n % 100 <= 19) ? 0 : n % 10 == 1 ? 1 : 2",
    },
    Rule {
        languages: "mo ro",
        forms: &["one", "few", "other"],
        plural: "n == 1 ? 0 : n == 0 || (n % 100 >= 1 && n % 100 <= 19) ? 1 : 2",
    },
    Rule {
        languages: "dsb hsb sl",
        forms: &["one", "two", "few", "other"],
        plural: "n % 100 == 1 ? 0 : n % 100 == 2 ? 1 : n % 100 == 3 || n % 100 == 4 ? 2 : 3",
    },
    Rule {
        languages: "ar ars",
        forms: &["zero", "one", "two", "few", "many", "other"],
        plural: "n == 0 ? 0 : n == 1 ? 1 : n == 2 ? 2 \
            : n % 100 >= 3 && n % 100 <= 10 ? 3 : n % 100 >= 11 ? 4 : 5",
    },
    Rule {
        languages: "is mk",
        forms: ONE_OTHER,
        plural: "n % 10 != 1 || n % 100 == 11",
    },
    Rule {
        languages: "ceb fil tl",
        forms: ONE_OTHER,
        plural: "n % 10 == 4 || n % 10 == 6 || n % 10 == 9",
    },
    Rule {
        languages: "ga",
        forms: &["one", "two", "few", "many", "other"],
        plural: "n == 1 ? 0 : n == 2 ? 1 : n >= 3 && n <= 6 ? 2 : n >= 7 && n <= 10 ? 3 : 4",
    },
    Rule {
        languages: "gd",
        forms: &["one", "two", "few", "other"],
        plural: "n == 1 || n == 11 ? 0 : n == 2 || n == 12 ? 1 : n >= 3 && n <= 19 ? 2 : 3",
    },
    Rule {
        languages: "cy",
        forms: &["zero", "one", "two", "few", "many", "other"],
        plural: "n == 0 ? 0 : n == 1 ? 1 : n == 2 ? 2 : n == 3 ? 3 : n == 6 ? 4 : 5",
    },
    Rule {
        languages: "mt",
        forms: &["one", "two", "few", "many", "other"],
        plural: "n == 1 ? 0 : n == 2 ? 1 : n == 0 || (n % 100 >= 3 && n % 100 <= 10) ? 2 \
            : n % 100 >= 11 && n % 100 <= 19 ? 3 : 4",
    },
    Rule {
        languages: "br",
        forms: &["one", "two", "few", "many", "other"],
        plural: "n % 10 == 1 && n % 100 != 11 && n % 100 != 71 && n % 100 != 91 ? 0 \
            : n % 10 == 2 && n % 100 != 12 && n % 100 != 72 && n % 100 != 92 ? 1 \
            : (n % 10 == 3 || n % 10 == 4 || n % 10 == 9) && (n % 100 < 10 || n % 100 > 19) \
            && (n % 100 < 70 || n % 100 > 79) && n % 100 < 90 ? 2 \
            : n != 0 && n % 1000000 == 0 ? 3 : 4",
    },
    Rule {
        languages: "gv",
        forms: &["one", "two", "few", "other"],
        plural: "n % 10 == 1 ? 0 : n % 10 == 2 ? 1 : n % 20 == 0 ? 2 : 3",
    },
    Rule {
        languages: "kw",
        forms: &["zero", "one", "two", "few", "many", "other"],
        plural: "n == 0 ? 0 : n == 1 ? 1 : n % 20 == 2 || (n % 1000 == 0 \
            && ((n % 100000 >= 1000 && n % 100000 <= 20000) || n % 100000 == 40000 \
            || n % 100000 == 60000 || n % 100000 == 80000)) || n % 1000000 == 100000 ? 2 \
            : n % 20 == 3 ? 3 : n % 20 == 1 ? 4 : 5",
    },
    Rule {
        languages: "sgs",
        forms: &["one", "two", "few", "other"],
        plural: "n % 10 == 1 && n % 100 != 11 ? 0 : n == 2 ? 1 \
            : n % 10 >= 2 && (n % 100 < 11 || n % 100 > 19) ? 2 : 3",
    },
    Rule {
        languages: "shi",
        forms: &["one", "few", "other"],
        plural: "n < 2 ? 0 : n <= 10 ? 1 : 2",
    },
    Rule {
        languages: "tzm",
        forms: ONE_OTHER,
        plural: "n > 1 && (n < 11 || n > 99)",
    },
];

/// Forms that CLDR added to a language later: one for 1,000,000, 2,000,000 and so
/// on, and a singular in Vietnamese. Hebrew had one for 20, 30 and so on until
/// CLDR 42. Many files do not have them, so they are only used for texts that do.
const EXTENDED: &[Rule] = &[
    Rule {
        languages: "ca es gl it lld pt-pt scn vec",
        forms: &["one", "many", "other"],
        plural: "n == 1 ? 0 : n != 0 && n % 1000000 == 0 ? 1 : 2",
    },
    Rule {
        languages: "fr pt",
        forms: &["one", "many", "other"],
        plural: "n <= 1 ? 0 : n % 1000000 == 0 ? 1 : 2",
    },
    Rule {
        languages: "vi",
        forms: ONE_OTHER,
        plural: "n > 1",
    },
    Rule {
        languages: "he",
        forms: &["one", "two", "many", "other"],
        plural: "n == 1 ? 0 : n == 2 ? 1 : n > 10 && n % 10 == 0 ? 2 : 3",
    },
];

/// The rules built into Qt, from `numerus.cpp` in Qt Linguist. A `.ts` file has
/// to follow them, also where they differ from CLDR.
const QT_RULES: &[(&str, &str)] = &[
    (
        "bi my zh dz fj gn hu id ja jv ko ms na om fa su tt th bo tr vi yo za",
        "0",
    ),
    (
        "ab aa af sq am as ay az ba eu bn bg ca kw co da nl en eo et fo fi fur fy gl lg ka de el \
         kl gu ha he hi ia ie it kn ks kk km rw ky ku lo la ln lb mg ml mr mn ne nso nb nn no oc \
         or ps pt pa qu rm rn sn sd si so st es sw ss sv tg ta te to ts tn tk ug ur uz vo wo xh \
         yi zu",
        "n != 1",
    ),
    ("hy br fr pt-br fil tl ti wa", "n > 1"),
    ("lv", "n % 10 == 1 && n % 100 != 11 ? 0 : n != 0 ? 1 : 2"),
    ("is", "n % 10 != 1 || n % 100 == 11"),
    ("dv iu ik ga gv mi se sm sa", "n == 1 ? 0 : n == 2 ? 1 : 2"),
    (
        "gd",
        "n == 1 || n == 11 ? 0 : n == 2 || n == 12 ? 1 : n >= 3 && n <= 19 ? 2 : 3",
    ),
    ("sk cs", "n == 1 ? 0 : n >= 2 && n <= 4 ? 1 : 2"),
    ("mk", "n % 10 == 1 ? 0 : n % 10 == 2 ? 1 : 2"),
    (
        "lt",
        "n % 10 == 1 && n % 100 != 11 ? 0 : n % 10 != 0 && (n % 100 < 10 || n % 100 > 19) ? 1 : 2",
    ),
    ("bs be hr ru sr uk", SLAVIC),
    (
        "pl",
        "n == 1 ? 0 : n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 10 || n % 100 > 19) ? 1 : 2",
    ),
    (
        "ro",
        "n == 1 ? 0 : n == 0 || (n % 100 >= 1 && n % 100 <= 19) ? 1 : 2",
    ),
    (
        "sl",
        "n % 100 == 1 ? 0 : n % 100 == 2 ? 1 : n % 100 == 3 || n % 100 == 4 ? 2 : 3",
    ),
    (
        "mt",
        "n == 1 ? 0 : n == 0 || (n % 100 >= 1 && n % 100 <= 10) ? 1 \
         : n % 100 >= 11 && n % 100 <= 19 ? 2 : 3",
    ),
    (
        "cy",
        "n == 0 ? 0 : n == 1 ? 1 : n >= 2 && n <= 5 ? 2 : n == 6 ? 3 : 4",
    ),
    (
        "ar",
        "n == 0 ? 0 : n == 1 ? 1 : n == 2 ? 2 : n % 100 >= 3 && n % 100 <= 10 ? 3 \
         : n % 100 >= 11 ? 4 : 5",
    ),
];

// ---------------------------------------------------------------------------
// Plural expressions
// ---------------------------------------------------------------------------

/// Evaluates the C expression of a `Plural-Forms` header while reading it.
struct Evaluator<'a> {
    rest: &'a str,
    n: u64,
    depth: usize,
}

impl Evaluator<'_> {
    fn eat(&mut self, token: &str) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(token) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn conditional(&mut self) -> Option<u64> {
        let condition = self.binary(0)?;
        if !self.eat("?") {
            return Some(condition);
        }
        let yes = self.conditional()?;
        if !self.eat(":") {
            return None;
        }
        let no = self.conditional()?;
        Some(if condition != 0 { yes } else { no })
    }

    fn binary(&mut self, level: usize) -> Option<u64> {
        const LEVELS: [&[&str]; 6] = [
            &["||"],
            &["&&"],
            &["==", "!="],
            &["<=", ">=", "<", ">"],
            &["+", "-"],
            &["*", "/", "%"],
        ];
        let Some(operators) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut left = self.binary(level + 1)?;
        while let Some(operator) = operators.iter().find(|op| self.eat(op)) {
            let right = self.binary(level + 1)?;
            left = match *operator {
                "||" => u64::from(left != 0 || right != 0),
                "&&" => u64::from(left != 0 && right != 0),
                "==" => u64::from(left == right),
                "!=" => u64::from(left != right),
                "<=" => u64::from(left <= right),
                ">=" => u64::from(left >= right),
                "<" => u64::from(left < right),
                ">" => u64::from(left > right),
                "+" => left.checked_add(right)?,
                "-" => left.wrapping_sub(right),
                "*" => left.checked_mul(right)?,
                "/" => left.checked_div(right)?,
                _ => left.checked_rem(right)?,
            };
        }
        Some(left)
    }

    fn unary(&mut self) -> Option<u64> {
        if self.eat("!") {
            return Some(u64::from(self.unary()? == 0));
        }
        if self.eat("(") {
            // Real rules have a few levels, not thousands.
            self.depth += 1;
            let value = (self.depth < 100).then(|| self.conditional())??;
            self.depth -= 1;
            return self.eat(")").then_some(value);
        }
        if self.eat("n") {
            return Some(self.n);
        }
        let digits = self.rest.len()
            - self
                .rest
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .len();
        let value = self.rest[..digits].parse().ok()?;
        self.rest = &self.rest[digits..];
        Some(value)
    }
}

/// The form an expression picks for `n`, or none if it is not valid.
fn evaluate(plural: &str, n: u64) -> Option<usize> {
    let mut evaluator = Evaluator {
        rest: plural,
        n,
        depth: 0,
    };
    let value = evaluator.conditional()?;
    let finished = evaluator.rest.trim().is_empty();
    finished.then_some(value as usize)
}

/// Numbers that tell all plural rules apart.
fn samples() -> impl Iterator<Item = u64> {
    (0..=1000).chain((1..=10).map(|m| m * 1_000_000))
}

// ---------------------------------------------------------------------------
// Numbered forms
// ---------------------------------------------------------------------------

/// The numbered forms of one file, with what each of them is for.
pub(crate) struct NumberedForms {
    forms: Vec<Form>,
    plural: String,
    /// Names the language has but the file does not tell apart, with the form
    /// that is used for them.
    shared: Vec<(&'static str, usize)>,
}

struct Form {
    /// Its CLDR name. None for a form that is only for single numbers.
    name: Option<&'static str>,
    /// The numbers of a form without a name.
    exact: Vec<u64>,
    /// The name CLDR has for most of its numbers. Its text is the one to take
    /// where a language file has none for this form.
    like: Option<&'static str>,
}

impl Form {
    fn named(name: &'static str) -> Self {
        Self {
            name: Some(name),
            exact: Vec::new(),
            like: None,
        }
    }
}

fn matches_language(languages: &str, locale: &str) -> bool {
    languages.split_whitespace().any(|l| l == locale)
}

/// `pt_BR` is looked up as `pt-br`, then as `pt`.
fn lookup<T>(rules: &'static [T], languages: fn(&T) -> &str, locale: &str) -> Option<&'static T> {
    let locale = locale
        .split(['@', '.'])
        .next()?
        .replace('_', "-")
        .to_ascii_lowercase();
    let language = match locale.split('-').next()? {
        "iw" => "he",
        "in" => "id",
        "ji" => "yi",
        "mo" => "ro",
        "sh" => "sr",
        language => language,
    };
    [locale.as_str(), language]
        .iter()
        .find_map(|l| rules.iter().find(|r| matches_language(languages(r), l)))
}

fn rule_for(locale: Option<&str>) -> Option<&'static Rule> {
    lookup(RULES, |r| r.languages, locale?)
}

fn extended_rule_for(locale: Option<&str>) -> Option<&'static Rule> {
    lookup(EXTENDED, |r| r.languages, locale?)
}

impl NumberedForms {
    /// The forms of a rule from the table, in its own order.
    fn from_rule(rule: &Rule) -> Self {
        Self {
            forms: rule.forms.iter().map(|name| Form::named(name)).collect(),
            plural: rule.plural.to_string(),
            shared: Vec::new(),
        }
    }

    /// Two forms, one for 1 and one for the rest. What gettext uses for a language
    /// it does not know.
    fn unknown_language() -> Self {
        Self::from_rule(&RULES[0])
    }

    /// Name `count` forms by the numbers that `plural` picks them for. `rule` has
    /// the names of the language.
    fn from_expression(count: usize, plural: &str, rule: &Rule) -> Option<Self> {
        let numbers: Vec<(u64, usize, &'static str)> = samples()
            .map(|n| {
                let name = rule.forms[evaluate(rule.plural, n)?];
                Some((n, evaluate(plural, n)?, name))
            })
            .collect::<Option<_>>()?;
        if numbers.iter().any(|(_, form, _)| *form >= count) {
            return None;
        }
        let uses = |form: usize, name: &str| {
            let shared = numbers.iter().filter(|(_, f, n)| *f == form && *n == name);
            shared.count()
        };
        // A name goes to the form that has most of its numbers: "no files" is not
        // the text for 10, although both are `zero` in Latvian.
        let most_used = |name: &str| {
            let forms = 0..count;
            forms
                .max_by_key(|form| uses(*form, name))
                .unwrap_or_default()
        };
        // But the text for "one" is the one for 1, also where a file uses it for
        // less or more numbers than CLDR. Unless 1 has a text of its own, and there
        // is another for 21 and 31.
        let form_of = |name: &str| {
            let form = match name {
                "one" => numbers[1].1,
                "two" => numbers[2].1,
                _ => return most_used(name),
            };
            let is_single = numbers.iter().filter(|(_, f, _)| *f == form).count() == 1;
            let most = most_used(name);
            let is_taken = |other: &&str| *other != name && most_used(other) == most;
            if is_single && !rule.forms.iter().any(is_taken) {
                most
            } else {
                form
            }
        };
        let mut forms: Vec<Form> = (0..count)
            .map(|form| Form {
                name: rule
                    .forms
                    .iter()
                    .filter(|name| form_of(name) == form)
                    .max_by_key(|name| uses(form, name))
                    .copied(),
                exact: Vec::new(),
                like: rule
                    .forms
                    .iter()
                    .filter(|name| uses(form, name) > 0)
                    .max_by_key(|name| uses(form, name))
                    .copied(),
            })
            .collect();
        // Forms the language has no name for
        for form in 0..count {
            if forms[form].name.is_some() {
                continue;
            }
            let own: Vec<u64> = numbers
                .iter()
                .filter(|(_, f, _)| *f == form)
                .map(|(n, _, _)| *n)
                .collect();
            let single = match own[..] {
                [0] => Some("zero"),
                [1] | [0, 1] => Some("one"),
                [2] => Some("two"),
                _ => None,
            };
            let is_free = |name: &&str| {
                !rule.forms.contains(name) && !forms.iter().any(|f| f.name == Some(*name))
            };
            if let Some(name) = single.filter(|name| is_free(name)) {
                forms[form].name = Some(name);
            } else if (1..=3).contains(&own.len()) {
                forms[form].exact = own;
            } else {
                let mut names = ["other", "few", "many", "two", "zero", "one"].into_iter();
                forms[form].name = Some(names.find(is_free)?);
            }
        }
        let shared = rule
            .forms
            .iter()
            .filter(|name| !forms.iter().any(|f| f.name == Some(**name)))
            .map(|name| (*name, form_of(name)))
            .collect();
        Some(Self {
            forms,
            plural: plural.to_string(),
            shared,
        })
    }

    /// Without a rule or a header, the number of forms is all there is to go by.
    fn by_count(count: usize) -> Option<Self> {
        let names: &[&'static str] = match count {
            0 | 1 => &["other"],
            2 => ONE_OTHER,
            3 => &["one", "few", "other"],
            4 => &["one", "few", "many", "other"],
            5 => &["one", "two", "few", "many", "other"],
            6 => &["zero", "one", "two", "few", "many", "other"],
            _ => return None,
        };
        Some(Self {
            forms: names.iter().map(|name| Form::named(name)).collect(),
            plural: String::new(),
            shared: Vec::new(),
        })
    }

    /// The forms of a PO file, from its `Plural-Forms` header and language.
    /// `count` is how many forms its entries have.
    pub fn read_gettext(locale: Option<&str>, header: Option<&str>, count: usize) -> Option<Self> {
        let rule = rule_for(locale);
        let Some((nplurals, plural)) = header.and_then(parse_header) else {
            return match rule {
                Some(rule) if rule.forms.len() == count => Some(Self::from_rule(rule)),
                _ => Self::by_count(count),
            };
        };
        let has_these_numbers =
            |rule: &&Rule| samples().all(|n| evaluate(rule.plural, n) == evaluate(plural, n));
        // Without a language, the numbers often tell which one it is.
        let rule = extended_rule_for(locale)
            .filter(has_these_numbers)
            .or(rule)
            .or_else(|| RULES.iter().find(has_these_numbers))
            .unwrap_or(&RULES[0]);
        // Entries can have more forms than the header announces.
        let count = nplurals.max(count);
        Self::from_expression(count, plural, rule).or_else(|| Self::by_count(count))
    }

    /// The forms to write for these texts in a new PO file.
    pub fn write_gettext<'a>(
        locale: Option<&str>,
        texts: impl IntoIterator<Item = &'a PluralSet>,
    ) -> Self {
        let forms = rule_for(locale).map_or_else(Self::unknown_language, Self::from_rule);
        let Some(extended) = extended_rule_for(locale).map(Self::from_rule) else {
            return forms;
        };
        let needs_more = texts
            .into_iter()
            .any(|set| forms.lost(set).len() > extended.lost(set).len());
        if needs_more {
            extended
        } else {
            forms
        }
    }

    /// The forms Qt has for a language. For one it does not know, lrelease keeps a
    /// single form for all numbers.
    pub fn qt(locale: Option<&str>) -> Self {
        let plural = locale.and_then(|l| lookup(QT_RULES, |r| r.0, l));
        let forms = plural.and_then(|(_, plural)| {
            let count = samples().filter_map(|n| evaluate(plural, n)).max()? + 1;
            Self::from_expression(count, plural, rule_for(locale).unwrap_or(&RULES[0]))
        });
        forms.unwrap_or_else(|| Self {
            forms: vec![Form::named("other")],
            plural: "0".to_string(),
            shared: Vec::new(),
        })
    }

    /// The forms of a Qt message. A file can have another number of forms than
    /// Qt wants when its language was never set.
    pub fn read_qt(locale: Option<&str>, count: usize) -> Option<Self> {
        let forms = Self::qt(locale);
        if forms.forms.len() == count {
            Some(forms)
        } else {
            Self::by_count(count)
        }
    }

    pub fn header(&self) -> String {
        format!("nplurals={}; plural=({});", self.forms.len(), self.plural)
    }

    /// The CLDR names among the forms.
    fn names(&self) -> Vec<&'static str> {
        self.forms.iter().filter_map(|form| form.name).collect()
    }

    /// Give the numbered texts their names.
    pub fn read(&self, texts: &[String]) -> PluralSet {
        let mut set = PluralSet::default();
        for (form, text) in self.forms.iter().zip(texts) {
            if let Some(name) = form.name {
                set_form(&mut set, name, text.clone());
            }
            for number in &form.exact {
                set.exact_matches.insert(*number, text.clone());
            }
        }
        for (name, form) in &self.shared {
            if let Some(text) = texts.get(*form) {
                set_form(&mut set, name, text.clone());
            }
        }
        // Some languages only use `other` for fractions, which numbered forms
        // do not cover. Other formats require it.
        let has_other =
            self.names().contains(&"other") || self.shared.iter().any(|s| s.0 == "other");
        if !has_other {
            set.other = texts.last().cloned().unwrap_or_default();
        }
        set
    }

    /// The texts in the order of the numbers.
    pub fn write<'a>(&self, set: &'a PluralSet) -> Vec<&'a str> {
        let text = |form: &Form| {
            let exact = form.exact.first().and_then(|n| set.exact_matches.get(n));
            exact
                .map(String::as_str)
                .or_else(|| form_text(set, form.name?))
                .or_else(|| form_text(set, form.like?))
        };
        self.forms
            .iter()
            .map(|form| text(form).unwrap_or(&set.other))
            .collect()
    }

    /// The names of the texts that no number holds.
    pub fn lost(&self, set: &PluralSet) -> Vec<String> {
        let written = self.write(set);
        let is_lost = |text: &str| !written.contains(&text);
        let named = NAMES
            .into_iter()
            .filter(|name| form_text(set, name).is_some_and(is_lost))
            .map(String::from);
        let exact = set
            .exact_matches
            .iter()
            .filter(|(_, text)| is_lost(text))
            .map(|(number, _)| format!("={number}"));
        named.chain(exact).collect()
    }
}

const NAMES: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

/// The names of the plural forms a file of this format has for a language. None
/// for a language without a rule, and for formats that name their forms.
pub fn numbered_plural_forms(format: FormatId, locale: &str) -> Option<Vec<&'static str>> {
    let rule = rule_for(Some(locale))?;
    match format {
        FormatId::Po => Some(rule.forms.to_vec()),
        FormatId::QtLinguist => {
            lookup(QT_RULES, |r| r.0, locale)?;
            Some(NumberedForms::qt(Some(locale)).names())
        }
        _ => None,
    }
}

/// The name of the plural form that a language uses for a whole number.
pub fn plural_form(locale: &str, number: u64) -> Option<&'static str> {
    let rule = rule_for(Some(locale))?;
    rule.forms.get(evaluate(rule.plural, number)?).copied()
}

/// The plural texts of a resource.
pub(crate) fn plural_sets(resource: &I18nResource) -> impl Iterator<Item = &PluralSet> {
    resource
        .entries
        .values()
        .filter_map(|entry| match &entry.value {
            EntryValue::Plural(set) => Some(set),
            _ => None,
        })
}

/// Name the forms that `forms` has no number for.
pub(crate) fn lost_forms(
    resource: &I18nResource,
    forms: &NumberedForms,
    target: &str,
) -> Vec<DataLossWarning> {
    let mut keys = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for (key, entry) in &resource.entries {
        if let EntryValue::Plural(set) = &entry.value {
            let lost = forms.lost(set);
            if !lost.is_empty() {
                keys.push(key.clone());
                names.extend(
                    lost.into_iter()
                        .filter(|name| !names.contains(name))
                        .collect::<Vec<_>>(),
                );
            }
        }
    }
    if keys.is_empty() {
        return Vec::new();
    }
    let order = |name: &String| NAMES.iter().position(|n| n == name).unwrap_or(NAMES.len());
    names.sort_by_key(order);
    let count = keys.len();
    let locale = resource.metadata.locale.as_deref();
    let rule = rule_for(locale);
    // Russian only uses `other` for fractions, which have no number here.
    let is_for_fractions =
        names == ["other"] && rule.is_some_and(|rule| !rule.forms.contains(&"other"));
    let (severity, reason) = match locale {
        _ if is_for_fractions => (
            WarningSeverity::Info,
            format!("{target} has no form for fractions"),
        ),
        None => (
            WarningSeverity::Error,
            format!("{target} needs to know the language, name it with --locale"),
        ),
        Some(locale) if rule.is_none() => (
            WarningSeverity::Error,
            format!("there is no plural rule for {locale}"),
        ),
        Some(_) => (
            WarningSeverity::Error,
            format!("{target} has no place for them in this language"),
        ),
    };
    vec![DataLossWarning {
        severity,
        message: format!(
            "{count} entries have plural forms ({}) that will be lost: {reason}",
            names.join(", ")
        ),
        affected_keys: keys,
        lost_attribute: "plural forms".to_string(),
        count,
    }]
}

fn form_text<'a>(set: &'a PluralSet, name: &str) -> Option<&'a str> {
    match name {
        "zero" => set.zero.as_deref(),
        "one" => set.one.as_deref(),
        "two" => set.two.as_deref(),
        "few" => set.few.as_deref(),
        "many" => set.many.as_deref(),
        _ => Some(&set.other),
    }
}

fn set_form(set: &mut PluralSet, name: &str, text: String) {
    match name {
        "zero" => set.zero = Some(text),
        "one" => set.one = Some(text),
        "two" => set.two = Some(text),
        "few" => set.few = Some(text),
        "many" => set.many = Some(text),
        _ => set.other = text,
    }
}

/// No language has more than six forms, and no file needs more than twice that.
pub(crate) const MAX_FORMS: usize = 12;

/// Read the count and the expression out of a header like
/// `nplurals=3; plural=(n == 1 ? 0 : 2);`, in any order and with anything behind
/// them, as gettext does.
fn parse_header(header: &str) -> Option<(usize, &str)> {
    let value = |name: &str| {
        header.match_indices(name).find_map(|(at, _)| {
            let after = header[at + name.len()..].trim_start();
            Some(after.strip_prefix('=')?.trim_start())
        })
    };
    let count = value("nplurals")?;
    let digits = count.len() - count.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let count = count[..digits].parse().ok()?;
    let plural = value("plural")?;
    let end = plural.find(|c: char| !(c.is_ascii_digit() || " \tn()!=<>&|%*/+-?:".contains(c)));
    let plural = plural[..end.unwrap_or(plural.len())].trim();
    let is_valid = (1..=MAX_FORMS).contains(&count) && evaluate(plural, 1).is_some();
    is_valid.then_some((count, plural))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The name of a form and the numbers CLDR lists for it.
    type Samples = Vec<(String, Vec<u64>)>;

    fn cldr() -> Vec<(String, Samples)> {
        let groups: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/cldr/plurals.json")).unwrap();
        let mut languages = Vec::new();
        for group in groups.as_array().unwrap() {
            let samples: Samples = group["samples"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(name, numbers)| {
                    let numbers = numbers.as_array().unwrap();
                    (
                        name.clone(),
                        numbers.iter().map(|n| n.as_u64().unwrap()).collect(),
                    )
                })
                .collect();
            for language in group["languages"].as_str().unwrap().split(' ') {
                languages.push((language.to_string(), samples.clone()));
            }
        }
        languages
    }

    #[test]
    fn every_language_follows_cldr() {
        let mut checked = 0;
        for (language, samples) in cldr() {
            if language == "und" {
                continue;
            }
            let rule = rule_for(Some(&language)).unwrap_or_else(|| panic!("no {language}"));
            // The fourth form of Hebrew is gone.
            let extended = extended_rule_for(Some(&language)).filter(|_| language != "he");
            for (name, numbers) in &samples {
                for n in numbers {
                    let named = |rule: &Rule| rule.forms[evaluate(rule.plural, *n).unwrap()];
                    assert_eq!(named(extended.unwrap_or(rule)), name, "{language} {n}");
                    if rule.forms.contains(&name.as_str()) {
                        assert_eq!(named(rule), name, "{language} {n}");
                    }
                    checked += 1;
                }
            }
        }
        assert!(checked > 5_000, "only {checked} numbers checked");
    }

    #[test]
    fn a_later_form_is_only_used_for_texts_that_have_it() {
        let set = |many: Option<&str>| PluralSet {
            one: Some("fichier".into()),
            many: many.map(String::from),
            other: "fichiers".into(),
            ..Default::default()
        };
        let names = |set: &PluralSet| NumberedForms::write_gettext(Some("fr_CA"), [set]).names();
        assert_eq!(names(&set(None)), ["one", "other"]);
        assert_eq!(names(&set(Some("fichiers"))), ["one", "other"]);
        assert_eq!(names(&set(Some("de fichiers"))), ["one", "many", "other"]);

        let header =
            "nplurals=3; plural=(n == 0 || n == 1) ? 0 : n != 0 && n % 1000000 == 0 ? 1 : 2;";
        let read = NumberedForms::read_gettext(Some("fr"), Some(header), 3).unwrap();
        assert_eq!(read.names(), ["one", "many", "other"]);
    }

    #[test]
    fn every_language_of_qt_has_its_forms_named() {
        for (languages, plural) in QT_RULES {
            for language in languages.split_whitespace() {
                let forms = NumberedForms::qt(Some(language));
                let count = samples()
                    .map(|n| evaluate(plural, n).unwrap())
                    .max()
                    .unwrap()
                    + 1;
                assert_eq!(forms.forms.len(), count, "{language}");
                assert_eq!(forms.plural, *plural, "{language}");
                let mut names = forms.names();
                names.sort_unstable();
                names.dedup();
                assert_eq!(
                    names.len(),
                    forms.names().len(),
                    "{language} repeats a name"
                );
            }
        }
        let names = |language| NumberedForms::qt(Some(language)).names();
        assert_eq!(names("ar"), ["zero", "one", "two", "few", "many", "other"]);
        assert_eq!(names("ru"), ["one", "few", "many"]);
        assert_eq!(names("lv"), ["one", "other"]);
        assert_eq!(names("ja"), ["other"]);
        assert_eq!(names("pt_BR"), ["one", "other"]);
        // CLDR has "one" for most Filipino numbers, Qt only for 0 and 1.
        assert_eq!(names("fil"), ["one", "other"]);
        // Without a language it knows, Qt has one form for all numbers.
        assert_eq!(names("shi"), ["other"]);
        assert_eq!(NumberedForms::qt(None).names(), ["other"]);
    }

    #[test]
    fn names_the_forms_of_headers_other_tools_write() {
        let names = |locale: Option<&str>, header: &str, count| {
            NumberedForms::read_gettext(locale, Some(header), count)
                .unwrap()
                .names()
        };
        // Django's Polish and Russian headers have a fourth form no whole
        // number uses.
        let polish = "nplurals=4; plural=(n==1 ? 0 : (n%10>=2 && n%10<=4) && (n%100<12 || n%100>14) ? 1 : n!=1 && (n%10>=0 && n%10<=1) || (n%10>=5 && n%10<=9) || (n%100>=12 && n%100<=14) ? 2 : 3);";
        assert_eq!(
            names(Some("pl"), polish, 4),
            ["one", "few", "many", "other"]
        );
        // The older Slovenian order starts with "other".
        let slovenian =
            "nplurals=4; plural=(n%100==1 ? 1 : n%100==2 ? 2 : n%100==3 || n%100==4 ? 3 : 0);";
        assert_eq!(
            names(Some("sl"), slovenian, 4),
            ["other", "one", "two", "few"]
        );
        // Latvian puts the text for 0 last, which has no name of its own.
        let latvian = "nplurals=3; plural=(n%10==1 && n%100!=11 ? 0 : n != 0 ? 1 : 2);";
        assert_eq!(names(Some("lv"), latvian, 3), ["one", "other"]);
        // A form for 0, which English does not have.
        let zero = "nplurals=3; plural=(n==0 ? 0 : n==1 ? 1 : 2);";
        assert_eq!(names(Some("en"), zero, 3), ["zero", "one", "other"]);
        // No language: the numbers are those of Polish.
        let header = "nplurals=3; plural=(n==1 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2);";
        assert_eq!(names(None, header, 3), ["one", "few", "many"]);
        // The placeholder of a .pot file.
        let template = "nplurals=INTEGER; plural=EXPRESSION;";
        assert_eq!(names(None, template, 2), ["one", "other"]);
        assert_eq!(names(Some("ru"), template, 3), ["one", "few", "many"]);
    }

    #[test]
    fn test_parse_nplurals() {
        assert_eq!(parse_header("nplurals=2; plural=(n != 1);").unwrap().0, 2);
        assert_eq!(parse_header("nplurals=3; plural=(n%10==1 && n%100!=11 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2);").unwrap().0, 3);
        assert_eq!(parse_header("nplurals=1; plural=0;").unwrap().0, 1);
    }

    #[test]
    fn evaluates_c_expressions() {
        assert_eq!(evaluate("(n != 1)", 1), Some(0));
        assert_eq!(evaluate("!(n == 1) && n < 5 || n == 9", 9), Some(1));
        assert_eq!(
            evaluate("n%10==1 ? 0 : n/10*2+1-1 == 4 ? 1 : 2", 22),
            Some(1)
        );
        assert_eq!(evaluate("n % 0", 1), None);
        assert_eq!(evaluate("n ==", 1), None);
        assert_eq!(evaluate("EXPRESSION", 1), None);
    }

    #[test]
    fn a_form_the_file_does_not_tell_apart_gets_the_text_it_uses() {
        // This Maltese header uses the second form for 2 as well.
        let header = "nplurals=4; plural=(n==1 ? 0 : n==0 || (n%100>1 && n%100<11) ? 1 : (n%100>10 && n%100<20) ? 2 : 3);";
        let forms = NumberedForms::read_gettext(Some("mt"), Some(header), 4).unwrap();
        let texts: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        let set = forms.read(&texts);
        assert_eq!(set.two.as_deref(), Some("b"));
        assert_eq!(set.few.as_deref(), Some("b"));
        assert_eq!(forms.write(&set), ["a", "b", "c", "d"]);
        assert!(forms.lost(&set).is_empty());
    }
}
