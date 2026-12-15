//! Adjacent measurements only. A bound is compared with its own value, and
//! ranges retain the two ordered endpoints. No owner or currency is inferred.
use super::{Fact, HORIZONTAL_SPACE, UNITS, begins, chinese_digit, extract, numeric_end};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const LINKS: [char; 7] = ['至', '到', '-', '–', '—', '~', '～'];

fn supported(unit: &str) -> bool {
    matches!(unit, "cny" | "usd" | "percent" | "percentage-point" | "millisecond" |
        "metre" | "kilogram" | "person" | "times" | "day" | "multiple")
}

fn dimension(fact: &Fact) -> &str {
    fact.key.split_once(':').map_or("", |(unit, _)| unit)
}

fn range_start(before: &str) -> bool {
    let before = before.trim_end_matches(HORIZONTAL_SPACE);
    !before.ends_with(['第', '周', '负', '-', '_', '.', ':', '点'])
        && !before.ends_with("星期") && !before.ends_with("礼拜")
}

fn range_pair(text: &str, first: &Fact, last: &Fact) -> bool {
    matching_units(first, dimension(last))
        && text[first.end..last.start].trim_matches(HORIZONTAL_SPACE).strip_prefix(LINKS) == Some("")
        && range_start(&text[..first.start])
}

fn matching_units(first: &Fact, unit: &str) -> bool {
    let key = dimension(first);
    supported(unit) && (key == unit || key == "range-prefix")
}

pub(super) fn hyphen_after(text: &str, prior: &Fact, start: usize, unit: &str) -> bool {
    matching_units(prior, unit)
        && text[prior.end..start].trim_matches(HORIZONTAL_SPACE) == "-"
}

// In 三到五分钟, both endpoints use minutes. Only borrow an explicit unit
// directly after the second number, never a multiplier such as 万 in 3到5万.
// Neither the source bytes nor the first fact's end are extended.
pub(super) fn shared_unit(text: &str, start: usize, end: usize) -> Option<(&'static str, u128)> {
    let tail = text[end..].trim_start_matches(HORIZONTAL_SPACE).strip_prefix(LINKS)?
        .trim_start_matches(HORIZONTAL_SPACE);
    if !range_start(&text[..start]) { return None; }
    let first = tail.chars().next()?;
    if !first.is_ascii_digit() && !chinese_digit(first) { return None; }
    let at = numeric_end(tail, 0, first);
    let suffix = tail[at..].trim_start_matches(HORIZONTAL_SPACE);
    // A shortened 3–5万 names both digits but does not explicitly say
    // 3元 or 3万元. Keep its left side distinct from either expansion.
    let scaled = ["万亿", "亿", "万", "千"].into_iter()
        .find_map(|word| suffix.strip_prefix(word).filter(|_| !suffix.starts_with("千克")));
    let suffix = scaled.unwrap_or(suffix).trim_start_matches(HORIZONTAL_SPACE);
    let (_, unit, scale) = UNITS.iter().filter(|(word, _, _)| begins(suffix, word))
        .max_by_key(|(word, _, _)| word.len())?;
    if !supported(unit) { return None; }
    if (scaled.is_some() || tail[..at].ends_with(['千', '万', '亿']))
        && !text[start..end].contains(['十', '百', '千', '万', '亿'])
        && text[start..end].chars().count() <= 2 {
        return Some(("range-prefix", 1));
    }
    Some((*unit, *scale))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Bound { Minimum, Maximum, Above, Below, Excluded }

const BOUNDS: &[(&str, Bound)] = &[
    ("不得超过", Bound::Maximum), ("不能超过", Bound::Maximum), ("不可超过", Bound::Maximum),
    ("不得高于", Bound::Maximum), ("不能高于", Bound::Maximum), ("不可高于", Bound::Maximum),
    ("不得低于", Bound::Minimum), ("不能低于", Bound::Minimum), ("不可低于", Bound::Minimum),
    ("不得少于", Bound::Minimum), ("不能少于", Bound::Minimum), ("不可少于", Bound::Minimum),
    ("不超过", Bound::Maximum), ("不高于", Bound::Maximum), ("不多于", Bound::Maximum),
    ("不低于", Bound::Minimum), ("不少于", Bound::Minimum),
    ("至少", Bound::Minimum), ("最少", Bound::Minimum), ("至多", Bound::Maximum),
    ("最多", Bound::Maximum), ("超过", Bound::Above), ("高于", Bound::Above),
    ("低于", Bound::Below), ("少于", Bound::Below), ("多于", Bound::Above),
    ("并不是", Bound::Excluded), ("不是", Bound::Excluded), ("并非", Bound::Excluded),
    ("而非", Bound::Excluded), ("不等于", Bound::Excluded),
];

#[derive(Default)]
struct Context {
    start: usize,
    bound: Option<Bound>,
    role: Option<&'static str>,
}

fn context(text: &str, fact: &Fact) -> Context {
    let mut result = Context { start: fact.start, ..Context::default() };
    let unit = dimension(fact);
    if !supported(unit) { return result; }
    let before = text[..fact.start].trim_end_matches(HORIZONTAL_SPACE);
    if let Some((prefix, bound)) = BOUNDS.iter().find_map(|&(cue, bound)|
        before.strip_suffix(cue).map(|prefix| (prefix, bound)))
    {
        // Avoid binding a polar question (是不是) or a double negative
        // (不能不超过) as a direct assertion.
        if !prefix.ends_with(['不', '没', '未']) && !prefix.ends_with("不得")
            && !prefix.ends_with("不能") && !(bound == Bound::Excluded && prefix.ends_with('是'))
        {
            result.start = prefix.len();
            result.bound = Some(bound);
        }
    }
    if matches!(unit, "cny" | "usd") {
        let prefix = text[..result.start].trim_end_matches(HORIZONTAL_SPACE);
        let label = prefix.strip_suffix(['是', '为', ':', '：']).unwrap_or(prefix)
            .trim_end_matches(HORIZONTAL_SPACE);
        if let Some(role) = ["预算", "已付", "待付", "实付", "应付", "已收", "应收"].into_iter()
            .find(|role| label.ends_with(role)) {
            result.start = label.len() - role.len();
            result.role = Some(role);
        }
    }
    result
}

#[derive(Default)]
pub(in super::super) struct Evidence {
    bounds: HashMap<(Bound, String), usize>,
    ranges: HashMap<(String, String), usize>,
    payments: HashMap<&'static str, HashSet<String>>,
}

impl Evidence {
    pub(in super::super) fn observe(&mut self, text: &str, facts: &[Fact]) {
        for (index, fact) in facts.iter().enumerate() {
            let ctx = context(text, fact);
            if let Some(bound) = ctx.bound {
                *self.bounds.entry((bound, fact.key.clone())).or_default() += 1;
            }
            if let Some(role) = ctx.role {
                self.payments.entry(role).or_default().insert(fact.key.clone());
            }
            if let Some(last) = facts.get(index + 1).filter(|last| range_pair(text, fact, last)) {
                *self.ranges.entry((fact.key.clone(), last.key.clone())).or_default() += 1;
            }
        }
    }

    pub(in super::super) fn agrees(&self, other: &Self) -> bool {
        // A role paraphrase is left to independent review. Two identical
        // explicit labels cannot silently trade the amounts assigned to them.
        self.bounds == other.bounds && self.ranges == other.ranges
            && self.payments.iter().all(|(role, keys)| {
                other.payments.get(role).is_none_or(|actual| keys == actual)
            })
    }
}

// Reuse the same measurement grammar for the candidate seams and admission.
// The caller filters partial items, literals and explicit punctuation.
pub(in super::super) fn fragment_ranges(text: &str) -> Vec<Range<usize>> {
    // Skip ordinary non-measurement seams without invoking the full parser.
    if !text.contains(|c: char| c.is_ascii_digit() || chinese_digit(c))
        || !(text.contains(LINKS) || text.contains(['预', '付', '收', '米', '里', '最', '超', '高', '低', '于', '非', '不'])
            || text.contains(['m', 'M'])) {
        return Vec::new();
    }
    let facts = extract(text);
    let mut ranges = Vec::new();
    for (index, fact) in facts.iter().enumerate() {
        let ctx = context(text, fact);
        if let Some(last) = facts.get(index + 1).filter(|last| range_pair(text, fact, last)) {
            ranges.push(ctx.start..last.end);
        } else if ctx.start < fact.start || dimension(fact) == "metre" && range_start(&text[..fact.start]) {
            ranges.push(ctx.start..fact.end);
        }
    }
    ranges
}
