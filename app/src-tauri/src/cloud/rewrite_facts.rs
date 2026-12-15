//! Finite scalar facts for the rewrite guard, not a quantity or semantic parser.
//!
//! Values retain their unit and local label. Corrections are resolved by the
//! caller before extraction. Unsupported notation remains outside this guard.

#[path = "rewrite_english_numbers.rs"] mod english_numbers;

#[path = "rewrite_facts_measures.rs"] pub(super) mod measures;

#[derive(Debug)]
pub(super) struct Fact {
    pub(super) key: String,
    pub(super) start: usize,
    pub(super) end: usize,
}

fn chinese_digit(c: char) -> bool {
    matches!(c, '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百' | '千' | '万' | '亿')
}

const DEGREE_ADJECTIVES: &[&str] = &["自然", "清楚", "清晰", "流畅", "平滑", "稳定", "方便", "简单", "明显", "满意", "重要", "困难", "复杂"];

fn prose_number_len(text: &str, before: &str) -> usize {
    if text.starts_with("万一") || text.starts_with("十足") { return "万一".len(); }
    // 十分 can be an intensifier, but also a score, duration or clock minute.
    // Recognize only a bounded adjective use; do not erase 十分/十分钟/十分之一
    // or a number following an explicit measurement label.
    if let Some(rest) = text.strip_prefix("十分") {
        let measured = ["耗时", "时长", "时间", "计时", "评分", "得分", "满分", "分数", "计分"]
            .iter().any(|label| before.contains(label));
        if !measured && DEGREE_ADJECTIVES
            .iter().any(|adjective| rest.starts_with(adjective)) { return "十分".len(); }
    }
    if let Some(rest) = text.strip_prefix("千万") {
        if ["不要", "别", "不能", "不可", "请勿", "要", "记得", "记住"].iter().any(|word| rest.starts_with(word)) { return "千万".len(); }
    }
    0
}

// Keep decimal/version dots and unambiguous ASCII thousands separators inside
// a clause. In particular, version 0.1.7 must never become three source spans.
pub(super) fn clauses(text: &str) -> Vec<&str> {
    let mut result = Vec::new(); let mut start = 0;
    let mut dates=super::super::dates::mentions(text).into_iter().peekable();
    for (index, c) in text.char_indices() {
        let previous = text[..index].chars().next_back();
        let following = text[index + c.len_utf8()..].chars().next();
        let decimal_dot = c == '.' && previous.is_some_and(|c| c.is_ascii_digit()) && following.is_some_and(|c| c.is_ascii_digit());
        let grouping = c == ',' && previous.is_some_and(|c| c.is_ascii_digit()) && grouped_suffix(&text[index + 1..]);
        while dates.peek().is_some_and(|d|d.end<=index){dates.next();}
        let inside_date=dates.peek().is_some_and(|d|d.start<index&&index<d.end);
        if super::is_separator(c) && !decimal_dot && !grouping && !inside_date {
            let clause = text[start..index].trim();
            if !clause.is_empty() { result.push(clause); }
            start = index + c.len_utf8();
        }
    }
    let clause = text[start..].trim();
    if !clause.is_empty() { result.push(clause); }
    result
}

fn grouped_suffix(text: &str) -> bool {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    digits == 3 && text[digits..].chars().next().is_none_or(|c| !c.is_ascii_alphanumeric())
}

// A small explicit label makes an otherwise unitless number an asserted amount.
// This does not infer a currency, scan a profession, or promote arbitrary counts.
// English labels require whole-word boundaries; identifiers such as budget3000
// are already excluded by the numeric scanner's adjacent-letter rule.
fn explicit_amount_label(text: &str, start: usize, end: usize) -> bool {
    if text[end..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') { return false; }
    // Inspect a fixed local suffix before trimming/case folding. A numeric-dense
    // long dictation must not copy its entire growing prefix for each scalar.
    const WINDOW_CHARS: usize = 48;
    let window_start = text[..start].char_indices().rev().nth(WINDOW_CHARS)
        .map_or(0, |(index, c)| index + c.len_utf8());
    let before = text[window_start..start].trim_end();
    let before = before.strip_suffix('负').or_else(|| before.strip_suffix('-')).unwrap_or(before).trim_end();
    let before = before.strip_suffix('：').or_else(|| before.strip_suffix(':')).unwrap_or(before).trim_end();
    let chinese = ["是", "为", "先"].iter().find_map(|word| before.strip_suffix(word)).unwrap_or(before).trim_end();
    if ["预算", "金额", "费用", "价格"].iter().any(|label| chinese.ends_with(label)) { return true; }
    let lower = before.to_ascii_lowercase();
    let english = lower.strip_suffix(" is").unwrap_or(&lower).trim_end();
    ["budget", "amount", "price", "cost"].iter().any(|label| english.strip_suffix(label)
        .is_some_and(|prefix| prefix.chars().next_back()
            .or_else(|| text[..window_start].chars().next_back())
            .is_none_or(|c| !c.is_alphanumeric() && c != '_')))
}

// Bare 度 can also mean an occurrence (一度认为 / 二度创作) or electricity.
// Only an adjacent finite measurement cue promotes it to an unspecified degree;
// even a temperature cue does not supply an absent Celsius/Fahrenheit scale.
fn unspecified_degree_context(text: &str, start: usize, end: usize) -> bool {
    let after = text[end..].trim_start();
    if ["电", "认为", "以为", "提出", "创作", "获得", "获奖"].iter().any(|word| after.starts_with(word)) { return false; }
    const WINDOW_CHARS: usize = 48;
    let window_start = text[..start].char_indices().rev().nth(WINDOW_CHARS)
        .map_or(0, |(index, c)| index + c.len_utf8());
    let before = text[window_start..start].trim_end();
    let before = before.strip_suffix('负').or_else(|| before.strip_suffix('-')).unwrap_or(before).trim_end();
    if ["最高", "最低", "转到", "转至", "转过", "停在", "倾斜", "旋转", "升到", "升至", "降到", "降至"]
        .iter().any(|cue| before.ends_with(cue)) { return true; }
    let before = ["保持在", "约为", "达到", "显示", "为", "是", "约"].iter()
        .filter_map(|link| before.strip_suffix(link).map(|prefix| (link.len(), prefix.trim_end())))
        .max_by_key(|(length, _)| *length).map_or(before, |(_, prefix)| prefix);
    ["温度", "角度", "读数", "示数", "度数", "夹角", "倾角", "转角", "仰角", "俯角"]
        .iter().any(|label| before.ends_with(label))
}

// Unit conversions here are deliberately small and exact. Percentage points
// and percentages differ; versions preserve component spelling, including zeros.
// A bare degree never selects a temperature scale. Explicit temperature scales
// stay separate even when their values could be physically converted.
const UNITS: &[(&str, &str, u128)] = &[
    ("个百分点", "percentage-point", 1), ("％", "percent", 1), ("%", "percent", 1),
    ("人民币", "cny", 1), ("块钱", "cny", 1), ("元", "cny", 1), ("块", "cny", 1), ("cny", "cny", 1), ("rmb", "cny", 1),
    ("美元", "usd", 1), ("dollars", "usd", 1), ("dollar", "usd", 1), ("usd", "usd", 1),
    ("毫秒", "millisecond", 1), ("ms", "millisecond", 1),
    ("seconds", "millisecond", 1000), ("second", "millisecond", 1000), ("秒", "millisecond", 1000),
    ("minutes", "millisecond", 60_000), ("minute", "millisecond", 60_000), ("分钟", "millisecond", 60_000),
    ("hours", "millisecond", 3_600_000), ("hour", "millisecond", 3_600_000), ("小时", "millisecond", 3_600_000),
    ("days", "day", 1), ("day", "day", 1), ("天", "day", 1), ("个月", "month", 1), ("月", "month", 1),
    ("months", "month", 1), ("month", "month", 1), ("years", "year", 1), ("year", "year", 1), ("年", "year", 1), ("日", "date-day", 1),
    ("gib", "gib", 1), ("mib", "mib", 1), ("kib", "kib", 1), ("gb", "gb", 1), ("mb", "mb", 1), ("kb", "kb", 1),
    ("公斤", "kilogram", 1), ("千克", "kilogram", 1), ("kg", "kilogram", 1),
    ("公里", "metre", 1000), ("km", "metre", 1000), ("米", "metre", 1),
    ("摄氏度", "temperature-c", 1), ("℃", "temperature-c", 1), ("°C", "temperature-c", 1),
    ("华氏度", "temperature-f", 1), ("℉", "temperature-f", 1), ("°F", "temperature-f", 1),
    ("开尔文", "temperature-k", 1), ("kelvin", "temperature-k", 1),
    ("°", "degree", 1),
    ("个人", "person", 1), ("人", "person", 1), ("次", "times", 1), ("条", "item", 1), ("项", "item", 1), ("个", "count", 1), ("倍", "multiple", 1),
];

// These exact constructions use 一个 as an indefinite article, not an asserted
// count. Keep the default numeric treatment everywhere else, including a plain
// "新增一个功能", emphasized counts and all Arabic digits. This is deliberately
// not a general determiner detector or permission to drop a substantive noun.
fn indefinite_article(before: &str, raw: &str, unit: &str, after: &str) -> bool {
    if raw != "一" || unit != "count" { return false; }
    let before = before.rsplit(super::is_separator).next().unwrap_or(before).trim_end();
    if ["仅", "只", "每", "至少", "至多", "最多", "最少", "不超过", "不多于", "不少于", "超过", "少于", "多于",
        "总共", "一共", "共有", "总数", "数量", "数目", "合计", "实际", "恰好", "正好", "刚好", "唯一"]
        .iter().any(|qualifier| before.contains(qualifier)) { return false; }
    let after = after.trim_start();
    let phrase_end = |tail: &str| tail.trim_start().chars().next().is_none_or(super::is_separator);
    let complete_phrase = |phrase: &str| after.strip_prefix(phrase).is_some_and(phrase_end);
    let experiential_modifier = ["", "更", "很", "非常", "比较"].iter().any(|degree|
        after.strip_prefix(degree).is_some_and(|rest|
            ["好", "自然", "流畅", "平滑", "稳定", "顺畅", "便捷", "舒适", "不错", "全新"].iter().any(|adjective|
                rest.strip_prefix(adjective).and_then(|rest| rest.strip_prefix("的体验")).is_some_and(phrase_end))));
    (before.ends_with('是') && complete_phrase("这样的功能"))
        || (["希望有", "期待有", "提供", "带来", "获得", "拥有", "是"].iter().any(|verb| before.ends_with(verb))
            && experiential_modifier)
}

fn begins(text: &str, phrase: &str) -> bool {
    let Some(prefix) = text.get(..phrase.len()) else { return false; };
    // New symbol aliases must not match a prefix of an ASCII identifier. Keep
    // the existing boundary rules for the other established unit spellings.
    if !prefix.eq_ignore_ascii_case(phrase) { return false; }
    if matches!(phrase, "°" | "°C" | "°F" | "℃" | "℉" | "kelvin") {
        return text[phrase.len()..].chars().next().is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
    }
    // These explicit noun continuations are 个 + a compound beginning with 人,
    // not the person classifier. This is finite protection, not Chinese parsing.
    if phrase == "个人" && ["人工", "人机", "人脸", "人声", "人口", "人群", "人行"]
        .iter().any(|noun| text['个'.len_utf8()..].starts_with(noun)) { return false; }
    !phrase.is_ascii() || text[phrase.len()..].chars().next().is_none_or(|c| !c.is_ascii_alphabetic())
}

fn decimal(raw: &str, multiplier: u128) -> Option<String> {
    let raw = raw.replace(',', "");
    let normalized = if raw.chars().any(chinese_digit) {
        let mut pieces = raw.split('点');
        let integer = super::chinese_number(pieces.next()?)?.to_string();
        match pieces.next() {
            None => integer,
            Some(fraction) => {
                if pieces.next().is_some() || fraction.is_empty() { return None; }
                let mut digits = String::new();
                for c in fraction.chars() {
                    let digit = super::chinese_number(&c.to_string())?;
                    if digit > 9 { return None; }
                    digits.push(char::from(b'0' + digit as u8));
                }
                format!("{integer}.{digits}")
            }
        }
    } else { raw };
    let mut parts = normalized.split('.');
    let integer = parts.next()?;
    let fraction = parts.next().unwrap_or("");
    if parts.next().is_some() || fraction.len() > 18 { return None; }
    let divisor = 10u128.checked_pow(fraction.len() as u32)?;
    let value = format!("{integer}{fraction}").parse::<u128>().ok()?.checked_mul(multiplier)?;
    let whole = value / divisor; let remainder = value % divisor;
    if remainder == 0 { Some(whole.to_string()) }
    else { Some(format!("{whole}.{remainder:0width$}", width = fraction.len()).trim_end_matches('0').to_owned()) }
}

const DAY_PERIODS: &[&str] = &["上午", "下午", "凌晨", "中午", "晚上", "早上", "早晨", "傍晚"];
const CLOCK_EVENTS: &[&str] = &["开始", "结束", "送到", "到达", "开会", "截止", "出发", "签到", "见面", "交付", "集合", "起飞"];
const HORIZONTAL_SPACE: [char; 3] = [' ', '\t', '\u{3000}'];
const APPROXIMATE_CLOCK_PREFIXES: &[&str] = &["大约在", "大概在", "约在", "大约", "大概", "约"];
const APPROXIMATE_CLOCK_SUFFIXES: &[&str] = &["左右", "前后"];

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum ClockRelation {
    At,
    Before,
    After,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct ClockScope {
    period: Option<&'static str>,
    approximate: bool,
    relation: ClockRelation,
}

fn approximate_clock_start(text: &str) -> Option<usize> {
    APPROXIMATE_CLOCK_PREFIXES.iter().find_map(|cue| {
        let prefix = text.strip_suffix(cue)?;
        // 预约在下午五点 is an appointment at a definite time.
        (!cue.starts_with('约') || !prefix.ends_with(['预', '邀', '签', '合', '赴', '续', '相']))
            .then_some(prefix.len())
    })
}

fn clock_prefix(text: &str, start: usize) -> (usize, Option<&'static str>, bool) {
    let before_hour = text[..start].trim_end_matches(HORIZONTAL_SPACE);
    let after_period_approximation = approximate_clock_start(before_hour);
    let period_text = before_hour[..after_period_approximation.unwrap_or(before_hour.len())]
        .trim_end_matches(HORIZONTAL_SPACE);
    let period = DAY_PERIODS.iter().copied().find(|word| period_text.ends_with(word));
    let period_start = period.map(|word| period_text.len() - word.len());
    let before_period_approximation = period_start
        .and_then(|left| approximate_clock_start(period_text[..left].trim_end_matches(HORIZONTAL_SPACE)));
    let left = before_period_approximation.or(period_start).or(after_period_approximation).unwrap_or(start);
    let approximate = before_period_approximation.is_some() || after_period_approximation.is_some();
    (left, period.map(|word| if word == "早晨" { "早上" } else { word }), approximate)
}

fn clock_suffix(text: &str) -> (ClockRelation, bool, &str) {
    let tail = text.trim_start_matches(HORIZONTAL_SPACE);
    let approx = APPROXIMATE_CLOCK_SUFFIXES.iter().find_map(|cue| tail.strip_prefix(cue));
    let tail = approx.unwrap_or(tail).trim_start_matches(HORIZONTAL_SPACE);
    for (markers, relation) in [
        (["之前", "以前", "前"], ClockRelation::Before),
        (["之后", "以后", "后"], ClockRelation::After),
    ] {
        if let Some(rest) = markers.iter().find_map(|marker| {
            if *marker == "前" && ["前来", "前往"].iter().any(|cue| tail.starts_with(cue)) {
                return None;
            }
            tail.strip_prefix(marker)
        }) {
            return (relation, approx.is_some(), rest);
        }
    }
    (ClockRelation::At, approx.is_some(), tail)
}

fn clock_event(text: &str) -> Option<&'static str> {
    CLOCK_EVENTS.iter().copied().find(|cue| text.starts_with(cue)).or_else(|| {
        let at_end = |suffix: &str| suffix.trim_start().chars().next().is_none_or(super::is_separator);
        text.strip_prefix('见').is_some_and(|tail| at_end(tail.strip_prefix('吧').unwrap_or(tail))).then_some("见")
    })
}

pub(super) fn clock_scope(text: &str, fact: &Fact) -> Option<ClockScope> {
    if !fact.key.starts_with("clock:") { return None; }
    let (_, period, prefix_approximate) = clock_prefix(text, fact.start);
    let (relation, suffix_approximate, _) = clock_suffix(&text[fact.end..]);
    Some(ClockScope { period, approximate: prefix_approximate || suffix_approximate, relation })
}

fn clock_minute_shorthand(raw: &str) -> bool {
    let digit = |c: char| matches!(c, '0'..='9' | '零' | '〇' | '一' | '二' | '三' | '四' | '五' | '六' | '七' | '八' | '九');
    let mut chars = raw.chars();
    if matches!((chars.next(), chars.next(), chars.next()), (Some(a), Some(b), None) if digit(a) && digit(b)) {
        return true;
    }
    raw.split_once('十').is_some_and(|(tens, ones)| {
        matches!(tens, "" | "一" | "二" | "三" | "四" | "五")
            && (ones.is_empty() || "一二三四五六七八九".contains(ones) && ones.chars().count() == 1)
    })
}

fn shorthand_clock_context(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].trim_end();
    if before.ends_with(['负', '-']) || explicit_amount_label(text, start, end)
        || text[..start].chars().next_back().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
    {
        return false;
    }
    let has_period = clock_prefix(text, start).1.is_some();
    let (_, _, after) = clock_suffix(&text[end..]);
    let event = after.trim_start_matches(HORIZONTAL_SPACE);
    let terminal = |suffix: &str| suffix.trim_start().chars().next().is_none_or(super::is_separator);
    clock_event(event).is_some()
        || has_period && (terminal(event) || event.strip_prefix('到').is_some_and(terminal))
}

// 周三三点半 and 周三3:30 contain two adjacent numeric fields. Retain
// the weekday as its own time anchor instead of consuming it as an hour digit.
fn weekday_start(before: &str) -> Option<usize> {
    let before = before.strip_suffix(['一', '二', '三', '四', '五', '六', '日', '天'])?;
    let prefix = ["星期", "礼拜", "周"].iter().find_map(|word| before.strip_suffix(word))?;
    Some(prefix.strip_suffix('个').unwrap_or(prefix)
        .strip_suffix(['下', '上', '这', '本']).unwrap_or(prefix).len())
}

// Explicit hour/minute notation must precede the decimal scanner: 十点十分
// otherwise becomes the invalid decimal 十点十 and both time fields disappear.
// Support H点M分 / H:MM and context-bound H点M, retaining both fields as one fact.
// Whole H点 additionally requires an explicit day-period prefix or 点整 with
// a clock boundary. This does not infer AM/PM or parse general Chinese prose.
fn clock_fact(text: &str, start: usize) -> Option<Fact> {
    if text[..start].chars().next_back().is_some_and(|c| matches!(c, '第' | '这' | '那' | '每')) { return None; }
    let start = match text[start..].chars().next()? {
        c @ ('一' | '二' | '三' | '四' | '五' | '六') if weekday_start(&text[..start + c.len_utf8()]).is_some() => start + c.len_utf8(),
        _ => start,
    };
    let rest = &text[start..];
    let integer_len = |value: &str| value.chars().take_while(|c| c.is_ascii_digit() || chinese_digit(*c)).map(char::len_utf8).sum::<usize>();
    let hour_len = integer_len(rest);
    if hour_len == 0 { return None; }
    let tail = &rest[hour_len..];
    let colon = tail.starts_with(':');
    let minute_text = if colon { &tail[1..] } else { tail.strip_prefix('点')? };
    let minute_len = integer_len(minute_text);
    let value = |raw: &str| if raw.bytes().all(|c| c.is_ascii_digit()) { raw.parse::<u64>().ok() } else { super::chinese_number(raw) };
    let hour = value(&rest[..hour_len])?;
    if hour > 23 { return None; }
    if let Some((suffix, minute)) = [
        ("点半", 30), ("点一刻", 15), ("点三刻", 45), ("点1刻", 15), ("点3刻", 45), ("点钟", 0),
    ].into_iter().find(|(suffix, _)| tail.starts_with(suffix)) {
        let end = start + hour_len + suffix.len();
        let (_, _, after) = clock_suffix(&text[end..]);
        // A day period allows open-ended events (下午三点半提醒我). Without
        // that cue, require a boundary or known event to exclude e.g. 一点半点.
        let terminal = |s: &str| s.chars().next().is_none_or(super::is_separator);
        if text[..start].chars().next_back().is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '_' | '-' | '负'))
            || explicit_amount_label(text, start, end)
            || after.starts_with(['点', '分', '个'])
            || !(clock_prefix(text, start).1.is_some() || terminal(after) || after.strip_prefix('到').is_some_and(terminal)
                || clock_event(after).is_some())
        {
            return None;
        }
        return Some(Fact { key: format!("clock:{hour}:{minute:02}"), start, end });
    }
    if minute_len == 0 {
        if colon { return None; }
        let period = clock_prefix(text, start).1.is_some();
        let (after, exact) = minute_text.strip_prefix('整').map_or((minute_text, false), |after| (after, true));
        let boundary = after.is_empty() || after.chars().next().is_some_and(|c| c.is_whitespace() || super::is_separator(c))
            || after.starts_with(['前', '后']) || after.starts_with("左右")
            || CLOCK_EVENTS.iter().any(|suffix| after.starts_with(suffix));
        if (!period && !exact) || !boundary { return None; }
        return Some(Fact { key: format!("clock:{hour}:00"), start,
            end: start + hour_len + '点'.len_utf8() + if exact { '整'.len_utf8() } else { 0 } });
    }
    let minute_suffix = &minute_text[minute_len..];
    let suffix_len = if colon {
        if hour_len > 2 || minute_len != 2 || !rest[..hour_len].bytes().all(|c| c.is_ascii_digit())
            || !minute_text[..minute_len].bytes().all(|c| c.is_ascii_digit()) { return None; }
        0
    } else if let Some(after) = minute_suffix.strip_prefix('分') {
        // 十点五分钟 is 10.5 minutes, not 10:05. 这一点十分自然 is
        // prose, not a clock reading; keep that bounded intensifier use neutral.
        if after.starts_with('钟') || after.starts_with('之') || DEGREE_ADJECTIVES.iter().any(|word| after.starts_with(word)) { return None; }
        '分'.len_utf8()
    } else {
        let end = start + hour_len + '点'.len_utf8() + minute_len;
        if !clock_minute_shorthand(&minute_text[..minute_len]) || !shorthand_clock_context(text, start, end) {
            return None;
        }
        0
    };
    let minute = value(&minute_text[..minute_len])?;
    if minute > 59 { return None; }
    Some(Fact { key: format!("clock:{hour}:{minute:02}"), start,
        end: start + hour_len + (if colon { 1 } else { '点'.len_utf8() }) + minute_len + suffix_len })
}

pub(super) fn fragment_clock_range(text: &str, start: usize) -> Option<(usize, usize)> {
    if text[..start].chars().next_back().is_some_and(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '点') || chinese_digit(c)
    }) {
        return None;
    }
    let fact = clock_fact(text, start)?;
    let (left, _, _) = clock_prefix(text, fact.start);
    let before = text[..left].trim_end_matches(HORIZONTAL_SPACE);
    let left = ["今天", "明天", "后天", "昨天", "前天"].iter()
        .find_map(|day| before.strip_suffix(day).map(str::len))
        .or_else(|| weekday_start(before))
        .unwrap_or(left);
    let (relation, approximate, after) = clock_suffix(&text[fact.end..]);
    let mut right = fact.end;
    if relation != ClockRelation::At || approximate {
        right = text.len() - after.len();
    }
    // Shorthand H点MM uses a nearby event to establish its meaning. Permit
    // that cue itself to cross a soft seam, even though it's outside the time.
    let wording = &text[start..fact.end];
    if wording.contains('点') && !wording.ends_with(['点', '分', '整']) {
        let event_text = after.trim_start_matches(HORIZONTAL_SPACE);
        if let Some(event) = clock_event(event_text) {
            right = text.len() - event_text.len() + event.len();
        }
    }
    Some((left, right))
}

// Both the scalar and shared-unit range scanners need the same numeric grammar.
fn numeric_end(text: &str, mut offset: usize, c: char) -> usize {
    let arabic = c.is_ascii_digit();
    let mut seen_decimal_point = false;
    offset += c.len_utf8();
    while offset < text.len() {
        let next = text[offset..].chars().next().unwrap();
        let dot = arabic && next == '.' && text[offset + 1..].chars().next().is_some_and(|c| c.is_ascii_digit());
        let group = arabic && next == ',' && grouped_suffix(&text[offset + 1..]);
        let kilogram = !arabic && next == '千' && text[offset..].starts_with("千克");
        let fractional_scale = seen_decimal_point && matches!(next, '千' | '万' | '亿');
        if (arabic && next.is_ascii_digit()) || (!arabic && (chinese_digit(next) || next == '点') && !kilogram && !fractional_scale) || dot || group {
            seen_decimal_point |= next == '点';
            offset += next.len_utf8();
        } else { break; }
    }
    offset
}

pub(super) fn extract(text: &str) -> Vec<Fact> {
    let mut result = Vec::new(); let mut offset = 0;
    // Literal contents keep their existing exact-match protection. A label in
    // code/quoted examples must not create a new prose-amount dimension.
    let mut literals=super::super::literals::spans(text).into_iter().peekable();
    let mut date_components=super::super::dates::mentions(text).iter().flat_map(|d|super::super::dates::components(text,d)).collect::<Vec<_>>().into_iter().peekable();
    while offset < text.len() {
        while literals.peek().is_some_and(|literal|literal.end<=offset){literals.next();}
        while date_components.peek().is_some_and(|(_,end,_)|*end<=offset){date_components.next();}
        if date_components.peek().is_some_and(|(start,_,_)|*start==offset) {
            let (start,end,key)=date_components.next().unwrap();result.push(Fact{key,start,end});offset=end;continue;
        }
        if let Some(fact) = english_numbers::extract_at(text, offset) { offset = fact.end; result.push(fact); continue; }
        // These three spellings express the same per-occurrence frequency;
        // the 一/1 is not a standalone assertion that something happens once.
        // Keep it as an explicit fact so deleting 每次 is still detectable.
        // Do not absorb 每两次, 一次, 仅一次 or other measured frequencies.
        if let Some(phrase) = ["每一次", "每1次", "每次"].iter().find(|phrase| text[offset..].starts_with(**phrase)) {
            let end = offset + phrase.len();
            result.push(Fact { key: "frequency:eachTime".into(), start: offset, end });
            offset = end; continue;
        }
        let prose = prose_number_len(&text[offset..], &text[..offset]);
        if prose != 0 { offset += prose; continue; }
        let percentage_start = text[offset..].starts_with("百分之").then_some(offset);
        if percentage_start.is_some() { offset += "百分之".len(); if offset == text.len() { break; } }
        let c = text[offset..].chars().next().unwrap();
        if !c.is_ascii_digit() && !chinese_digit(c) { offset += c.len_utf8(); continue; }
        if percentage_start.is_none() {
            if let Some(clock) = clock_fact(text, offset) { offset = clock.end; result.push(clock); continue; }
        }
        let start = percentage_start.unwrap_or(offset); let numeric_start = offset;
        let arabic = c.is_ascii_digit();
        offset = numeric_end(text, offset, c);
        let raw = &text[numeric_start..offset];
        let before = text[..start].trim_end();
        let previous = before.chars().next_back();
        let adjacent = text[..start].chars().next_back();
        // Source list ordinals are structure, not asserted quantities. Keep
        // real following amounts (第1条预算3500元) available for extraction.
        if previous == Some('第') { continue; }
        // Compare only the fixed ASCII suffix. Copying and lowercasing the
        // entire prefix for each value is quadratic on long, dense transcripts.
        let version = raw.matches('.').nth(1).is_some() || before.ends_with("版本")
            || before.get(before.len().saturating_sub("version".len())..).is_some_and(|s| s.eq_ignore_ascii_case("version"))
            || (previous.is_some_and(|c| c == 'v' || c == 'V') && before[..before.len() - 1].chars().next_back().is_none_or(|c| !c.is_ascii_alphanumeric()));
        // Digits inside product identifiers such as Qwen3.8 are not quantities.
        // Only an adjacent letter joins an identifier. Trimming the preceding
        // space made ordinary English such as "budget is 30 dollars" invisible.
        if adjacent.is_some_and(|c| c.is_ascii_alphabetic()) && !version { continue; }
        if version {
            result.push(Fact { key: format!("version:{raw}"), start, end: offset });
            continue;
        }
        let mut end = offset; let mut scale = 1u128;
        let suffix = text[end..].trim_start();
        for (word, multiplier) in [("万亿", 1_000_000_000_000u128), ("亿", 100_000_000), ("万", 10_000), ("千", 1000)] {
            if (arabic || raw.contains('点')) && suffix.starts_with(word) && !suffix.starts_with("千克") { scale = multiplier; end = text.len() - suffix.len() + word.len(); break; }
        }
        let suffix = text[end..].trim_start();
        let mut unit = if percentage_start.is_some() { "percent" } else { "scalar" };
        let explicit_unit = UNITS.iter().filter(|(word, _, _)| begins(suffix, word)).max_by_key(|(word, _, _)| word.len()).copied();
        let measured_degree = suffix.starts_with('度') && unspecified_degree_context(text, start,
            text.len() - suffix.len() + '度'.len_utf8());
        if let Some((word, label, multiplier)) = explicit_unit.or_else(|| measured_degree.then_some(("度", "degree", 1))) {
            unit = label;
            // 个功能 and 项功能 denote the same count. Do not conflate other
            // classifier dimensions (e.g. 条/人/次) or drop the numeric value.
            if word == "项" && suffix[word.len()..].trim_start().starts_with("功能") { unit = "count"; }
            let Some(multiplier) = scale.checked_mul(multiplier) else { continue; };
            scale = multiplier; end = text.len() - suffix.len() + word.len();
        } else if previous.is_some_and(|c| matches!(c, '¥' | '￥' | '$')) {
            unit = if previous == Some('$') { "usd" } else { "cny" };
        }
        if unit == "scalar" {
            if let Some((label, multiplier)) = measures::shared_unit(text, start, end) {
                unit = label;
                let Some(multiplier) = scale.checked_mul(multiplier) else { continue; };
                scale = multiplier;
            }
        }
        if unit == "scalar" && !literals.peek().is_some_and(|literal|literal.start<=numeric_start&&numeric_start<literal.end)
            && explicit_amount_label(text,numeric_start,end) { unit = "amount"; }
        // A bare 一 in 一下/一般/唯一 is prose, not an asserted numeric fact.
        if !arabic && unit == "scalar" && !raw.chars().any(|c| matches!(c, '十' | '百' | '千' | '万' | '亿')) { continue; }
        if indefinite_article(before, raw, unit, &text[end..]) { offset = end; continue; }
        if let Some(value) = decimal(raw, scale) {
            let negative = previous == Some('负') || (previous == Some('-')
                && before[..before.len() - 1].chars().next_back().is_none_or(|c| !c.is_ascii_alphanumeric())
                && !result.last().is_some_and(|prior| measures::hyphen_after(text, prior, start, unit)));
            result.push(Fact { key: format!("{unit}:{}{value}", if negative { "-" } else { "" }), start, end });
            offset = end;
        }
    }
    result
}

/// Match the label immediately before a quantity. Two amounts in one sentence
/// cannot satisfy each other merely because the unordered number set matches.
pub(super) fn local_label<'a>(text: &'a str, facts: &[Fact], index: usize) -> &'a str {
    let fact = &facts[index];
    let start = if index == 0 { 0 } else { facts[index - 1].end };
    let prefix = &text[start..fact.start];
    let mut label = prefix;
    for separator in ["以及", "和", "及", "、", " and "] {
        if let Some((_, trailing)) = label.rsplit_once(separator) { label = trailing; }
    }
    label
}

pub(super) fn local_scope(text: &str, facts: &[Fact], index: usize) -> String {
    let fact = &facts[index];
    // A leading qualifier such as 不是5000元 has no independent subject label;
    // the caller's qualifier guard binds its negation to the actual value.
    let mut label = super::without_anchors(local_label(text, facts, index));
    if fact.key.starts_with("version:") {
        label = label.replace("版本", " ");
        if let Some(prefix) = label.trim_end().strip_suffix("version").or_else(|| label.trim_end().strip_suffix("Version")) { label = prefix.to_owned(); }
        else if let Some(prefix) = label.trim_end().strip_suffix('v').or_else(|| label.trim_end().strip_suffix('V')) { label = prefix.to_owned(); }
    }
    label
}

pub(super) fn canonical_text(text: &str) -> String {
    let mut result = String::new(); let mut start = 0;
    for fact in extract(text) {
        result.push_str(&text[start..fact.start]); result.push(' '); result.push_str(&fact.key); result.push(' '); start = fact.end;
    }
    result.push_str(&text[start..]); result
}

#[cfg(test)]
mod clock_tests {
    use super::*;

    #[test]
    fn clock_scope_preserves_period_uncertainty_and_relative_cutoff() {
        fn signature(text: &str) -> (String, ClockScope) {
            let fact = extract(text).into_iter().find(|f| f.key.starts_with("clock:")).unwrap();
            let scope = clock_scope(text, &fact).unwrap();
            (fact.key, scope)
        }
        let afternoon = signature("下午三点零五开会。");
        assert_eq!(afternoon, signature("下午3:05开会。"));
        assert_ne!(afternoon, signature("上午3:05开会。"));
        assert_ne!(afternoon, signature("3:05开会。"));
        assert_eq!(afternoon, signature("预约在下午3:05开会。"));
        let approximate = signature("约在凌晨零点〇五起飞。");
        assert_eq!(approximate, signature("凌晨0:05左右起飞。"));
        assert_ne!(approximate, signature("凌晨0:05起飞。"));
        let after_period = signature("下午约五点开会。");
        assert_eq!(after_period, signature("约在下午5:00开会。"));
        assert_eq!(after_period, signature("下午5:00左右开会。"));
        assert_ne!(after_period, signature("约在5:00开会。"));
        let deadline = signature("请在下午四点二五前到达。");
        assert_eq!(deadline, signature("请在下午4:25之前到达。"));
        assert_ne!(deadline, signature("请在下午4:25后到达。"));
    }

    #[test]
    fn clock_seam_range_covers_the_relevant_cue_but_stops_before_following_prose() {
        let text = "会议在约下午五点零三开始检查。";
        let start = text.find('五').unwrap();
        let (left, right) = fragment_clock_range(text, start).unwrap();
        assert_eq!(&text[left..right], "约下午五点零三开始");
        assert_eq!(fragment_clock_range("用时三点零五分钟。", "用时".len()), None);
    }

    #[test]
    fn colloquial_minutes_in_explicit_clock_context_match_written_time() {
        for (spoken, written, key) in [
            ("我们下午三点零五见。", "我们下午3:05见。", "clock:3:05"),
            ("会议三点二十开始。", "会议3:20开始。", "clock:3:20"),
            ("约在凌晨零点〇五。", "约在凌晨0:05。", "clock:0:05"),
            ("三点05左右开会。", "3:05左右开会。", "clock:3:05"),
            ("下午三点五十九前到。", "下午3:59前到。", "clock:3:59"),
        ] {
            let source = extract(spoken);
            let draft = extract(written);
            assert_eq!(source[0].key, key, "{spoken}");
            assert_eq!(draft[0].key, key, "{written}");
            assert!(!spoken[source[0].end..].starts_with('分'), "{spoken}");
        }
        for changed in ["我们下午3.05见。", "我们下午3:50见。", "我们下午见。"] {
            assert!(extract(changed).iter().all(|fact| fact.key != "clock:3:05"), "{changed}");
        }
    }

    #[test]
    fn decimal_units_and_ambiguous_fragments_do_not_create_clocks() {
        for (input, key) in [("用时三点零五分钟。", "millisecond:183000"), ("预算三点零五元。", "cny:3.05")] {
            assert_eq!(extract(input)[0].key, key, "{input}");
        }
        for input in [
            "下午三点零五元。",
            "这里还有三点一是成本。",
            "三点零五。",
            "下午三点五。",
            "下午三点六十见。",
            "预算三点零五开始执行。",
            "没有一点半点变化。",
            "请记三点半个小时内回复。",
            "这里只写第一点半。",
            "预算三点半。",
            "设备A3点半。",
            "下午三点五刻。",
            "二十四点半开会。",
        ] {
            assert!(extract(input).iter().all(|fact| !fact.key.starts_with("clock:")), "{input}");
        }
    }

    #[test]
    fn weekday_and_named_minutes_keep_distinct_source_ranges() {
        for (input, field, expected) in [
            ("下周一三点半开会。", "三点半", "clock:3:30"),
            ("星期二十二点一刻见。", "十二点一刻", "clock:12:15"),
            ("周三3:30开会。", "3:30", "clock:3:30"),
            ("早上8点3刻提醒我。", "8点3刻", "clock:8:45"),
            ("下午两点钟到达。", "两点钟", "clock:2:00"),
        ] {
            let facts = extract(input);
            assert_eq!(facts.len(), 1, "{input}");
            assert_eq!(facts[0].key, expected, "{input}");
            assert_eq!(&input[facts[0].start..facts[0].end], field, "{input}");
        }
    }
}

#[cfg(test)]
mod amount_tests {
    use super::*;
    fn amounts(text:&str)->Vec<String>{extract(text).into_iter().map(|fact|fact.key).filter(|key|key.starts_with("amount:")).collect()}
    #[test]
    fn dense_mixed_transcripts_keep_versions_and_decimal_scales() {
        let text = "记录🙂 VeRsIoN 1.2，预算三点五万元，重量两千克。".repeat(128);
        let keys = extract(&text).into_iter().map(|fact| fact.key).collect::<Vec<_>>();
        assert_eq!(keys, ["version:1.2", "cny:35000", "kilogram:2"].repeat(128));
    }
    #[test]
    fn explicit_unitless_amount_labels_keep_exact_values_and_original_ranges() {
        for text in ["预算三千", "预算是3000", "预算为 3,000", "金额：3000", "价格三千", "费用先3000", "The budget is 3000", "Budget: 3000", "The amount is 3000", "price 3000", "cost is 3000"] {
            let facts=extract(text);assert_eq!(amounts(text),["amount:3000"],"{text}");let fact=facts.iter().find(|fact|fact.key=="amount:3000").unwrap();
            assert_eq!(decimal(text[fact.start..fact.end].trim(),1).as_deref(),Some("3000"),"{text}");
        }
        assert_eq!(amounts("金额三"),["amount:3"]);assert_eq!(amounts("预算负三千"),["amount:-3000"]);assert_eq!(amounts("budget -3000"),["amount:-3000"]);
    }
    #[test]
    fn labels_do_not_promote_arbitrary_digits_lists_identifiers_or_literal_examples() {
        for text in ["3000", "预计3000", "第1条", "1. 测试", "A、D、H、D", "rebudget 3000", "_amount 3000", "budget3000", "budget_3000", "预算_3000", "预算3000A", "预算版本3000", "`budget: 3000`", "`预算三千`", "代码 ```text\n预算3000\n```", "引用‘金额3000’", "const budget = 3000"] {
            assert!(amounts(text).is_empty(),"{text}");
        }
        assert_eq!(amounts("第1条预算三千"),["amount:3000"]);
    }
    #[test]
    fn explicit_units_keep_the_existing_currency_and_measurement_dimensions() {
        for (text,key) in [("预算三千元","cny:3000"),("金额3000美元","usd:3000"),("The budget is 30 dollars","usd:30"),("费用3000元","cny:3000"),("预算3个月","month:3")] {
            let facts=extract(text);assert!(facts.iter().any(|fact|fact.key==key),"{text}");assert!(amounts(text).is_empty(),"{text}");
        }
    }
    #[test]
    fn amount_label_window_is_local_utf8_safe_and_handles_dense_long_inputs() {
        let text=format!("{}预算三千", "记录🙂1234，".repeat(12_000));
        assert!(text.chars().count()>80_000);
        for (start,_) in text.match_indices("1234") {assert!(!explicit_amount_label(&text,start,start+4));}
        let start=text.find("三千").unwrap();assert!(explicit_amount_label(&text,start,text.len()));
        // A distant label does not acquire a number across an unbounded gap.
        let distant=format!("budget{}3000", " ".repeat(49));let start=distant.find("3000").unwrap();
        assert!(!explicit_amount_label(&distant,start,distant.len()));
        // Clipping the preceding identifier must not invent a word boundary.
        for prefix in [format!("rebudget{}", " ".repeat(42)),format!("_amount{}", " ".repeat(42))] {
            let text=format!("{prefix}3000");assert!(!explicit_amount_label(&text,prefix.len(),text.len()));
        }
        let text=format!("{} Budget is 3000", "中🙂".repeat(30));let start=text.find("3000").unwrap();
        assert!(explicit_amount_label(&text,start,text.len()));
    }
}
