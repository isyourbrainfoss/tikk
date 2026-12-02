// SPDX-License-Identifier: GPL-3.0-or-later
//! Turn item titles into aisle ids.
//!
//! [`Categorizer`] is synchronous. [`categorize_async`] is the hook a future
//! bot would await. [`UnconfiguredBot`] returns no categories and makes no
//! network call. The app chains a learned map in front of the keyword list.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

use super::dict::KEYWORDS;
use super::layout::{CategoryId, StoreLayout};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemText {
    pub text: String,
}

pub trait Categorizer {
    fn categorize(&self, items: &[ItemText], layout: &StoreLayout) -> Vec<Option<CategoryId>>;
}

/// Runs a categoriser without blocking a caller that wants a future.
pub fn categorize_async<'a, C: Categorizer + Send + Sync + ?Sized>(
    categorizer: &'a C,
    items: &'a [ItemText],
    layout: &'a StoreLayout,
) -> Pin<Box<dyn Future<Output = Vec<Option<CategoryId>>> + Send + 'a>> {
    let result = categorizer.categorize(items, layout);
    Box::pin(async move { result })
}

/// Documented stand-in for an LLM or store-bot categoriser.
///
/// A later version can replace this type with one that reads a local model or
/// a command the user configured. It must not embed an API key. Until then it
/// returns `None` for every item so the keyword chain still decides.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnconfiguredBot;

impl Categorizer for UnconfiguredBot {
    fn categorize(&self, items: &[ItemText], _layout: &StoreLayout) -> Vec<Option<CategoryId>> {
        vec![None; items.len()]
    }
}

#[derive(Debug, Default, Clone)]
pub struct KeywordCategorizer;

impl KeywordCategorizer {
    pub fn one(&self, text: &str, layout: &StoreLayout) -> Option<CategoryId> {
        let key = match_key(text);
        if key.is_empty() {
            return None;
        }
        let mut best: Option<(usize, &str)> = None;
        for (keyword, slug) in KEYWORDS {
            let folded = match_key(keyword);
            if folded.is_empty() || !keyword_matches(&key, &folded) {
                continue;
            }
            let len = folded.chars().count();
            if best.is_none_or(|(best_len, _)| len > best_len) {
                best = Some((len, slug));
            }
        }
        best.and_then(|(_, slug)| layout.position_of_slug(slug))
    }
}

impl Categorizer for KeywordCategorizer {
    fn categorize(&self, items: &[ItemText], layout: &StoreLayout) -> Vec<Option<CategoryId>> {
        items
            .iter()
            .map(|item| self.one(&item.text, layout))
            .collect()
    }
}

/// Learned names win. A slug the layout does not have falls through.
#[derive(Debug, Clone)]
pub struct ChainCategorizer {
    pub learned: HashMap<String, String>,
    pub keywords: KeywordCategorizer,
}

impl Categorizer for ChainCategorizer {
    fn categorize(&self, items: &[ItemText], layout: &StoreLayout) -> Vec<Option<CategoryId>> {
        items
            .iter()
            .map(|item| {
                let key = match_key(&item.text);
                if let Some(slug) = self.learned.get(&key)
                    && let Some(id) = layout.position_of_slug(slug)
                {
                    return Some(id);
                }
                self.keywords.one(&item.text, layout)
            })
            .collect()
    }
}

/// Quantity, case, and diacritics removed. This is the learned-map key.
pub fn match_key(input: &str) -> String {
    fold_letters(&strip_quantity(input).to_lowercase())
}

pub fn strip_quantity(input: &str) -> String {
    let mut text = input.trim().to_string();
    for _ in 0..4 {
        let next = strip_one(&text);
        if next == text {
            break;
        }
        text = next;
    }
    text.trim()
        .trim_matches(|ch: char| ch == '-' || ch == ',')
        .trim()
        .to_string()
}

fn strip_one(input: &str) -> String {
    let text = input.trim();
    let lower = text.to_lowercase();
    for prefix in ["ca. ", "ca ", "cirka ", "omtrent "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let cut = text.len() - rest.len();
            return text[cut..].trim().to_string();
        }
    }
    let mut index = 0;
    let bytes = text.as_bytes();
    if index >= bytes.len() || !bytes[index].is_ascii_digit() {
        return text.to_string();
    }
    while index < bytes.len()
        && (bytes[index].is_ascii_digit() || bytes[index] == b',' || bytes[index] == b'.')
    {
        index += 1;
    }
    if index >= bytes.len() {
        return String::new();
    }
    let rest = text[index..].trim_start();
    if rest.is_empty() {
        return String::new();
    }
    let rest_lower = rest.to_lowercase();
    const UNITS: &[&str] = &[
        "pakker", "pakke", "gram", "stk", "pkg", "pk", "ml", "dl", "cl", "kg", "hg", "gr", "liter",
        "l", "g", "x", "st",
    ];
    for unit in UNITS {
        let Some(after) = rest_lower.strip_prefix(unit) else {
            continue;
        };
        let boundary = after.is_empty()
            || after.starts_with(|ch: char| ch.is_whitespace() || ch == '.' || ch == ',');
        if !boundary {
            continue;
        }
        return rest[unit.len()..]
            .trim()
            .trim_start_matches(['.', ','])
            .trim()
            .to_string();
    }
    if bytes
        .get(index)
        .is_some_and(|byte| byte.is_ascii_whitespace())
    {
        return rest.to_string();
    }
    text.to_string()
}

fn fold_letters(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            'æ' => out.push_str("ae"),
            'ø' => out.push('o'),
            'å' => out.push('a'),
            'é' | 'è' | 'ê' | 'ë' => out.push('e'),
            'á' | 'à' | 'ä' | 'â' | 'ã' => out.push('a'),
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => out.push('o'),
            'ú' | 'ù' | 'û' | 'ü' => out.push('u'),
            'í' | 'ì' | 'î' | 'ï' => out.push('i'),
            'ý' | 'ÿ' => out.push('y'),
            'ñ' => out.push('n'),
            'ç' => out.push('c'),
            'œ' => out.push_str("oe"),
            other => out.push(other),
        }
    }
    out
}

fn keyword_matches(text: &str, keyword: &str) -> bool {
    if text == keyword {
        return true;
    }
    for token in text.split(|ch: char| {
        ch.is_whitespace() || matches!(ch, ',' | '/' | ';' | '.' | '(' | ')' | '+')
    }) {
        if token.is_empty() {
            continue;
        }
        if token == keyword {
            return true;
        }
        if keyword.chars().count() >= 4 && (token.starts_with(keyword) || token.ends_with(keyword))
        {
            return true;
        }
    }
    keyword.chars().count() >= 5 && text.contains(keyword)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::layout::coop_mega;

    fn slug(layout: &StoreLayout, id: Option<CategoryId>) -> Option<&str> {
        id.and_then(|id| layout.categories.get(id.0).map(|aisle| aisle.slug.as_str()))
    }

    #[test]
    fn strips_quantities_and_ignores_case_and_diacritics() {
        assert_eq!(strip_quantity("2 l melk"), "melk");
        assert_eq!(strip_quantity("3x yoghurt"), "yoghurt");
        assert_eq!(strip_quantity("500 g kjøttdeig"), "kjøttdeig");
        assert_eq!(strip_quantity("1,5 l lettmelk"), "lettmelk");
        assert_eq!(strip_quantity("ca. 2 kg poteter"), "poteter");
        assert_eq!(strip_quantity("2pk brød"), "brød");
        assert_eq!(match_key("BRØD"), match_key("brod"));
        assert_eq!(match_key("Crème Fraîche"), match_key("creme fraiche"));
    }

    #[test]
    fn categorises_a_realistic_norwegian_list() {
        let layout = coop_mega();
        let words = KeywordCategorizer;
        let samples = [
            ("2 l melk", Some("dairy")),
            ("3x yoghurt", Some("dairy")),
            ("500 g kjøttdeig", Some("meat")),
            ("Grovbrød", Some("bakery")),
            ("Banan", Some("produce")),
            ("Epler", Some("produce")),
            ("Agurk", Some("produce")),
            ("Tomat", Some("produce")),
            ("Laks", Some("meat")),
            ("Pasta", Some("dry")),
            ("Ris", Some("dry")),
            ("Havregryn", Some("breakfast")),
            ("Kaffe", Some("drinks")),
            ("Toalettpapir", Some("hygiene")),
            ("Oppvaskmiddel", Some("household")),
            ("Bleier", Some("baby")),
            ("Norvegia", Some("dairy")),
            ("Bremykt", Some("dairy")),
            ("Smør", Some("dairy")),
            ("Egg", Some("eggs")),
            ("Kulturmelk", Some("dairy")),
            ("Lettmelk", Some("dairy")),
            ("Fiskepinner", Some("frozen")),
            ("Noe helt ukjent", None),
        ];
        for (text, expect) in samples {
            let got = slug(&layout, words.one(text, &layout));
            assert_eq!(got, expect, "{text}");
        }
        assert!(KEYWORDS.len() >= 200, "dictionary has {}", KEYWORDS.len());
    }

    #[test]
    fn longest_keyword_beats_a_shorter_one() {
        let layout = coop_mega();
        let words = KeywordCategorizer;
        assert_eq!(slug(&layout, words.one("lettmelk", &layout)), Some("dairy"));
        assert_eq!(slug(&layout, words.one("kjøttdeig", &layout)), Some("meat"));
        assert_eq!(
            slug(&layout, words.one("havregryn", &layout)),
            Some("breakfast")
        );
    }

    #[test]
    fn learned_mapping_wins_over_the_dictionary() {
        let layout = coop_mega();
        let mut learned = HashMap::new();
        learned.insert(match_key("melk"), "drinks".into());
        let chain = ChainCategorizer {
            learned,
            keywords: KeywordCategorizer,
        };
        let items = [
            ItemText {
                text: "2 l melk".into(),
            },
            ItemText {
                text: "Brød".into(),
            },
        ];
        let got = chain.categorize(&items, &layout);
        assert_eq!(slug(&layout, got[0]), Some("drinks"));
        assert_eq!(slug(&layout, got[1]), Some("bakery"));
    }

    #[test]
    fn the_bot_stub_makes_no_choice() {
        let layout = coop_mega();
        let items = [ItemText {
            text: "Melk".into(),
        }];
        assert_eq!(UnconfiguredBot.categorize(&items, &layout), vec![None]);
    }
}
