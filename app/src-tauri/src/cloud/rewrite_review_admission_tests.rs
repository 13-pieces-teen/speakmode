use super::*;
use crate::core::SourceItem;

fn source(texts: &[&str]) -> SourceRevision {
    SourceRevision { id: "admission-source".into(), session_id: "admission-session".into(),
        asr_attempt_id: "attempt".into(), generation: 1, provider: "synthetic".into(),
        model: "fixed".into(), adapter_version: "test".into(), complete: true, created_at: "now".into(),
        items: texts.iter().enumerate().map(|(index, text)| SourceItem {
            id: format!("item-{index}"), provider_item_id: index.to_string(), capture_order: index as u64,
            text: (*text).into(), is_final: true, start_ms: None, end_ms: None,
        }).collect() }
}

fn admitted(texts: &[&str], output: &str) -> bool {
    let source = source(texts);
    let original = source.clone();
    let blocks = vec![OutputBlock { id: "candidate".into(), text: output.into(),
        source_refs: source.items.iter().map(|item| item.id.clone()).collect() }];
    let before = blocks.clone();
    let result = super::super::review_admission(&source, &blocks);
    assert_eq!(source, original);
    assert_eq!(blocks, before);
    if let Err(error) = &result { assert_eq!(error.code, "rewrite_meaning_risk"); }
    result.is_ok()
}

#[test]
fn review_admission_allows_cleanup_and_exact_unit_normalization() {
    assert!(admitted(&["嗯，测试一个这样的一个工具的运行形式吧。"], "测试工具的运行形式。"));
    assert!(admitted(&["预算三千元，等待一分钟，版本 v0.2.15，明天上午九点发布。"],
        "明天上午9点发布 v0.2.15；预算3000元，等待60秒。"));
    assert!(admitted(&["可能需要等待，如果确认就发，先不要删除。"], "如果确认就发，可能需要等待，不删除。"));
}

#[test]
fn clock_admission_preserves_period_approximation_and_cutoff_after_stitching() {
    let input = ["约在", "凌晨五点", "零五起飞。"];
    assert!(admitted(&input, "凌晨5:05左右起飞。"));
    assert!(!admitted(&input, "凌晨5:05起飞。"));
    assert!(!admitted(&input, "下午5:05左右起飞。"));
    let cutoff = ["请在下午四点", "二五前到达。"];
    assert!(admitted(&cutoff, "请在下午4:25之前到达。"));
    assert!(!admitted(&cutoff, "请在下午4:25后到达。"));
}

#[test]
fn colloquial_clocks_keep_minutes_and_qualifiers_across_recognition_cuts() {
    for (clock, action, equivalent, changed) in [
        ("今天下午三点半", "开会。", "今天下午3:30开会。", "今天下午四点半开会。"),
        ("早上八点一刻之前", "到达。", "早上8:15前到达。", "早上8:15后到达。"),
        ("早上八点三刻左右", "出发。", "早上8:45左右出发。", "早上8:45出发。"),
        ("下周一三点半", "开会。", "下周一3:30开会。", "下周二3:30开会。"),
        ("下午两点钟", "提醒我。", "下午2:00提醒我。", "上午2:00提醒我。"),
        ("下午三点左右", "开始。", "下午3:00左右开始。", "下午3:00开始。"),
    ] {
        let phrase = format!("{clock}{action}");
        for (cut, _) in clock.char_indices().skip(1) {
            let items = [&phrase[..cut], &phrase[cut..]];
            assert!(admitted(&items, equivalent), "{items:?} -> {equivalent}");
            assert!(!admitted(&items, changed), "{items:?} -> {changed}");
        }
    }
}

#[test]
fn explicit_measurements_preserve_bounds_units_and_order_across_recognition_cuts() {
    let mut missed = Vec::new();
    let mut blocked = Vec::new();
    let mut cases = 0;
    for (phrase, good, bad) in [
        ("等待三到五分钟", "等待3至5分钟", "等待4至5分钟"),
        ("等待三到五分钟", "等待180秒至300秒", "等待300秒至180秒"),
        ("预计花三千到五千元", "预计花3000–5000元", "预计花4000–5000元"),
        ("路程三点五公里", "路程3500米", "路程四点五公里"),
        ("预算至少三千元", "预算最少3000元", "预算最多3000元"),
        ("每人最多两百元", "每人至多200元", "每人200元"),
        ("预算不超过三千元", "预算不高于3000元", "预算不低于3000元"),
        ("降幅不低于百分之三", "降幅不低于3%", "降幅不高于3%"),
        ("需要三到五人", "需要3到5人", "需要5人"),
    ] {
        for (cut, _) in phrase.char_indices() {
            let items = [&phrase[..cut], &phrase[cut..]];
            let items = if cut == 0 { &items[1..] } else { &items[..] };
            cases += 1;
            if !admitted(items, good) { blocked.push((phrase, cut)); }
            if admitted(items, bad) { missed.push((phrase, cut)); }
        }
    }
    assert!(missed.is_empty() && blocked.is_empty(),
        "{cases} pairs; {} missed {missed:?}; {} blocked {blocked:?}", missed.len(), blocked.len());
}

#[test]
fn prohibitions_preserve_the_direction_of_a_limit_across_fragments() {
    for (input, good, bad) in [
        ("预算不得超过三千元", "预算不能高于3000元", "预算不得低于3000元"),
        ("等待时间不能少于五分钟", "等待时间不能低于300秒", "等待时间不能超过300秒"),
        ("路程不可超过三公里", "路程不超过3000米", "路程不可低于3000米"),
    ] {
        for (at, _) in input.char_indices() {
            let split = [&input[..at], &input[at..]];
            let parts = if at == 0 { &split[1..] } else { &split[..] };
            assert!(admitted(parts, good), "{parts:?} -> {good}");
            assert!(!admitted(parts, bad), "{parts:?} -> {bad}");
        }
    }
}

#[test]
fn explicit_payment_roles_and_negations_are_bound_to_the_amount() {
    for (raw, good, bad) in [
        ("预算三千元，已付五百元。", "已付500元，预算为3000元。", "预算500元，已付3000元。"),
        ("预算不是三千元，而是五千元。", "预算并非3000元，而是5000元。", "预算不是5000元，而是3000元。"),
        ("预算至少三千元，已付至多五百元。", "已付最多500元，预算最少3000元。", "预算至多3000元，已付至少500元。"),
    ] {
        assert!(admitted(&[raw], good), "{raw} -> {good}");
        assert!(!admitted(&[raw], bad), "{raw} -> {bad}");
    }
}

#[test]
fn measured_ranges_keep_shared_scale_and_explicit_correction_boundaries() {
    let input = ["预算至", "少三千", "元，不对，是三千五百元。"];
    assert!(admitted(&input, "预算最少3500元。"));
    assert!(!admitted(&input, "预算最多3500元。"));
    assert!(!admitted(&input, "预算至少3000元。"));
    let short = ["预计花三到", "五万元。"];
    assert!(admitted(&short, "预计花3-5万元。"));
    assert!(!admitted(&short, "预计花4-5万元。"));
    assert!(!admitted(&short, "预计花3元至5万元。"));
    assert!(admitted(&["等待三分", "钟至五", "分钟。"], "等待3 - 5分钟。"));
    assert!(!admitted(&["等待三分钟至五分钟。"], "等待3分钟和5分钟。"));
    assert!(admitted(&["需要三到五千克。"], "需要3-5公斤。"));
    assert!(!admitted(&["需要三到五千克。"], "需要3-5公里。"));
}

#[test]
fn adjacent_clock_correction_retires_only_the_same_repeated_action() {
    let input = ["下午三点", "零五开会，不对，下午三点", "零七开会。"];
    assert!(admitted(&input, "下午3:07开会。"));
    assert!(!admitted(&input, "下午3:05开会。"));
    let different_action = ["下午三点零五交付，不对，下午三点零七开会。"];
    assert!(!admitted(&different_action, "下午3:07开会。"));
    let corrected = ["下午三点", "半开会，不对，下午三点", "三刻开会。"];
    assert!(admitted(&corrected, "下午3:45开会。"));
    assert!(!admitted(&corrected, "下午3:30开会。"));
    assert!(!admitted(&["下午三点半交付，不对，下午三点一刻开会。"], "下午3:15开会。"));
}

#[test]
fn explicit_unitless_amounts_cannot_change_even_before_an_all_pass_reviewer() {
    for (input,good,bad) in [
        ("预算三千，暂时不发布。","预算3000，暂时不发布。","预算999，暂时不发布。"),
        ("金额是三千。","金额是3000。","金额是999。"),
        ("价格为3000。","价格为3000。","价格为999。"),
        ("The budget is 3000.","The budget is 3000.","The budget is 999."),
        ("The amount is 3000.","The amount is 3000.","The amount is 999."),
    ] {
        assert!(admitted(&[input],good),"{input} -> {good}");assert!(!admitted(&[input],bad),"{input} -> {bad}");
    }
    assert!(!admitted(&["预算三千，暂时不发布。"],"暂时不发布。"));
    assert!(!admitted(&["暂时不发布。"],"预算999，暂时不发布。"));
}

#[test]
fn unitless_amount_checks_resolve_only_existing_explicit_correction_scope() {
    for (input,good,bad) in [
        ("预算3000，不对，是3500。","预算3500。","预算3000。"),
        ("预算3000，不对，是3500元。","预算3500元。","预算3000元。"),
        ("价格三千，我说错了，是3500。","价格3500。","价格3000。"),
    ] {
        assert!(admitted(&[input],good),"{input} -> {good}");assert!(!admitted(&[input],bad),"{input} -> {bad}");
    }
    assert!(!admitted(&["甲预算3000，乙预算5000，我说错了，是3500。"],"甲预算3000，乙预算3500。"));
    // Generic scalars/counts deliberately remain outside this finite admission
    // check. Its pass is still not a semantic equivalence or owner proof.
    assert!(admitted(&["这个结果3000。"],"这个结果999。"));
    assert!(admitted(&["做一个工具。"],"做两个工具。"));
}

#[test]
fn explicit_digit_strings_keep_zeroes_multiplicity_and_local_order() {
    for (input, good, bad) in [
        ("验证码零零七。", "校验码是007。", "校验码是7。"),
        ("订单尾号零七。", "订单尾号07。", "订单尾号70。"),
        ("这个编号3000。", "这个编号3000。", "这个编号999。"),
        ("编号一二三,四五六。", "编号123, 456。", "编号123,456。"),
        ("编号一二三、四五六。", "编号123、456。", "编号456、123。"),
        ("验证码零零七，验证码也是零零七。", "验证码007，验证码也是007。", "验证码007。"),
    ] {
        assert!(admitted(&[input], good), "{input} -> {good}");
        assert!(!admitted(&[input], bad), "{input} -> {bad}");
    }
    assert!(admitted(&["验证码零零七，订单号一二三。"], "订单号123，验证码007。"));
    assert!(admitted(&["验证码零零七，不对，是零零八。"], "验证码008。"));
    assert!(admitted(&["验证码零零七，我说错了，验证码零零八。"], "验证码008。"));
    assert!(!admitted(&["验证码零零七，不对，是零零八。"], "验证码007。"));
    assert!(admitted(&["保留「提醒，验证码零零七」。订单号一二三。"], "保留「提醒，验证码零零七」。订单号123。"));
    assert!(admitted(&["验证码零零七", "记得发送。"], "验证码007。记得发送。"));
    assert!(!admitted(&["验证码零零七", "记得发送。"], "验证码7。记得发送。"));
}

#[test]
fn digit_labels_canonicalize_width_and_aliases_without_losing_value_or_owner() {
    for (input, good, bad) in [
        ("验证码是００七。", "验证码是007。", "验证码是００８。"),
        ("请把登录验证码设为〇〇七。", "请把登录验证码设为007。", "请把登录验证码设为008。"),
        ("手机号码是幺三零零零零零零零零七。", "手机号是13000000007。", "号码是13000000007。"),
        ("订单号零零七，我说错了，订单编号零零八。", "订单编号008。", "订单号007。"),
    ] {
        assert!(admitted(&[input], good), "{input} -> {good}");
        assert!(!admitted(&[input], bad), "{input} -> {bad}");
    }
    assert!(!admitted(&["甲订单号零零七，不对，乙订单编号零零八。"], "乙订单编号008。"));
}

#[test]
fn explicit_list_boundaries_preserve_each_identifier_across_fragments() {
    for (input, good, bad) in [
        (&["编号一二三", "四五六，分别登记。"][..], "编号123、456，分别登记。", "编号123456，分别登记。"),
        (&["两组编号是零一二,", "零三四。"][..], "两组编号是012, 034。", "两组编号是012,034。"),
        (&["两组编号是零一二", "，零三四。"][..], "两组编号是012、034。", "两组编号是012。"),
        (&["验证码是零零七。", "三个人已经确认。"][..], "验证码是007。三个人已经确认。", "验证码是0073。有人已经确认。"),
    ] {
        assert!(admitted(input, good), "{input:?} -> {good}");
        assert!(!admitted(input, bad), "{input:?} -> {bad}");
    }
}

#[test]
fn direct_comparison_digit_strings_keep_values_across_recognition_fragments() {
    let input = [
        "我有一个疑问：之前有三百的法石，",
        "那去除这个罚时，岂不是之前的四七一应该是一七一呢？",
    ];
    let good = "我有一个疑问：之前有300的罚时，那去除这个罚时，岂不是之前的471应该是171呢？";
    assert!(admitted(&input, good));
    assert!(admitted(&input, &good.replace("471应该是", "471，应该是：")));
    assert!(!admitted(&input, &good.replace("471", "472")));
    assert!(!admitted(&input, &good.replace("171", "172")));
    assert!(!admitted(&input, &good.replace("之前的471应该是", "之前应该是")));

    let cardinal = "三百减去三十等于二百七十。";
    assert!(admitted(&[cardinal], "300减去30等于270。"));
    let mixed = [cardinal, "之前的四七一应该是一七一。"];
    assert!(admitted(&mixed, "300减去30等于270。之前的471应该是171。"));
    assert!(!admitted(&mixed, "300减去30等于270。之前的472应该是171。"));
}

#[test]
fn english_measurements_after_words_keep_value_and_unit_checks() {
    for (source, changed) in [
        ("The budget is 30 dollars.", "The budget is 40 dollars."),
        ("We wait 3 seconds.", "We wait 3 minutes."),
        ("The limit is\n30元.", "The limit is\n40元."),
    ] { assert!(!admitted(&[source],changed),"{source} -> {changed}"); }
    assert!(admitted(&["We wait 60 seconds."],"We wait 1 minute."));
    assert!(admitted(&["The budget is 30 dollars."],"The budget is 30 USD."));
    let keys:Vec<_>=facts::extract("Qwen3.8, v0.2.1, budget 30 dollars.").into_iter().map(|fact|fact.key).collect();
    assert_eq!(keys,["version:0.2.1","usd:30"]);
}

#[test]
fn spoken_english_measurements_normalize_without_allowing_value_changes() {
    for (raw, good, bad) in [
        ("I have two years of experience.", "I have 2 years of experience.", "I have 3 years of experience."),
        ("The budget is twenty seven hundred dollars.", "The budget is 2700 USD.", "The budget is 1700 USD."),
        ("Wait for sixty seconds.", "Wait for 1 minute.", "Wait for 2 minutes.")
    ] {
        assert!(admitted(&[raw], good), "{raw} => {good}");
        assert!(!admitted(&[raw], bad), "{raw} => {bad}");
    }
}

#[test]
fn interrupted_english_year_cannot_pass_as_a_shorter_year_and_orphan_suffix() {
    let input=["I expect to graduate in twenty thirty.", "Two. I am still learning."];
    assert!(admitted(&input,"I expect to graduate in 2032. I am still learning."));
    assert!(admitted(&input,"I expect to graduate in twenty thirty two. I am still learning."));
    assert!(!admitted(&input,"I expect to graduate in 2030.\nTwo. I am still learning."));
    assert!(!admitted(&input,"I expect to graduate in 2033. I am still learning."));
    assert!(admitted(&["I graduated in two thousand and twenty seven."],"I graduated in 2027."));
    assert!(admitted(&["I graduated in twenty twenty.\nTwo teams joined."],"I graduated in 2020. Two teams joined."));
    assert!(admitted(&["I graduated in 2027, sorry, in 2028."],"I graduated in 2028."));
}

#[test]
fn unrelated_correction_words_do_not_waive_source_year_preservation() {
    use crate::{cloud::rewrite::{review_admission, RewriteResult}, core::BaseMode};
    for aside in ["I actually prefer a short summary.", "Sorry, I lost my place."] {
        let source = source(&[&format!("The archive opened in twenty forty one. {aside}")]);
        let original = source.clone();
        let draft = |text: String| RewriteResult { resolved_mode: BaseMode::Light,
            blocks: vec![OutputBlock { id: "candidate".into(), text, source_refs: vec!["item-0".into()] }] };
        assert!(review_admission(&source, &draft(format!("The archive opened in 2041. {aside}"))).is_ok(), "{aside}");
        for changed in [format!("The archive opened in 2042. {aside}"), format!("The archive opened. {aside}")] {
            let result = review_admission(&source, &draft(changed.clone()));
            assert!(result.is_err(), "unrelated aside must not waive the year: {changed}");
            assert_eq!(result.unwrap_err().code, "rewrite_meaning_risk");
        }
        assert_eq!(source, original);
    }
}

#[test]
fn only_a_direct_year_correction_supersedes_the_abandoned_year() {
    use crate::{cloud::rewrite::{review_admission, RewriteResult}, core::BaseMode};
    for (input, output, expected) in [
        ("The archive opened in twenty forty one, sorry, in twenty forty two.", "The archive opened in 2042.", true),
        ("The archive opened in twenty forty one, sorry, in twenty forty two.", "The archive opened in 2041.", false),
        ("The archive opened in twenty forty one. Sorry, the newsletter started in twenty forty two.", "The archive opened in 2041. The newsletter started in 2042.", true),
        ("The archive opened in twenty forty one. Sorry, the newsletter started in twenty forty two.", "The archive opened. The newsletter started in 2042.", false),
        ("The archive opened in 2041, actually, in 2042. The newsletter started in 2041.", "The archive opened in 2042. The newsletter started in 2041.", true),
        ("The archive opened in 2041, actually, in 2042. The newsletter started in 2041.", "The archive opened in 2042. The newsletter started.", false),
    ] {
        let source = source(&[input]);
        let draft = RewriteResult { resolved_mode: BaseMode::Light, blocks: vec![OutputBlock {
            id: "candidate".into(), text: output.into(), source_refs: vec!["item-0".into()],
        }] };
        assert_eq!(review_admission(&source, &draft).is_ok(), expected, "{input} -> {output}");
    }
}

#[test]
fn year_first_followup_after_sentence_boundary_is_not_a_correction() {
    use crate::{cloud::rewrite::{review_admission, RewriteResult}, core::BaseMode};
    let source = source(&["The archive opened in 2041. Sorry. In 2042 the newsletter started."]);
    let draft = |text: &str| RewriteResult { resolved_mode: BaseMode::Light,
        blocks: vec![OutputBlock { id: "candidate".into(), text: text.into(), source_refs: vec!["item-0".into()] }] };
    assert!(review_admission(&source, &draft("The archive opened in 2041. In 2042 the newsletter started.")).is_ok());
    let result = review_admission(&source, &draft("The archive opened. In 2042 the newsletter started."));
    assert!(result.is_err(), "a new sentence's year must not erase the previous sentence's year");
    assert_eq!(result.unwrap_err().code, "rewrite_meaning_risk");
}

#[test]
fn review_admission_rejects_explicit_value_unit_version_or_time_changes() {
    for (input, output) in [
        ("预算3000元。", "预算3500元。"),
        ("等待3秒。", "等待3分钟。"),
        ("版本 v0.2.15。", "版本 v0.2.16。"),
        ("下午两点开会。", "下午三点开会。"),
        ("明天发布。", "今天发布。"),
        ("三人参加。", "参加。"),
        ("安排讨论。", "安排讨论，预算500元。"),
    ] { assert!(!admitted(&[input], output), "{input} -> {output}"); }
}

#[test]
fn review_admission_rejects_whole_qualifier_category_disappearance() {
    for (input, output) in [
        ("不要发送邀请。", "发送邀请。"),
        ("这不是定稿。", "这是定稿。"),
        ("如果学校同意，再进行测试。", "进行测试。"),
        ("只有确认了才发出。", "发出。"),
        ("除非确认，否则不要发出。", "不要发出。"),
        ("可能延后。", "延后。"),
        ("地点尚未确定。", "地点确定。"),
        ("测试能不能达到预期。", "测试达到预期。"),
    ] { assert!(!admitted(&[input], output), "{input} -> {output}"); }
}

#[test]
fn review_admission_uses_effective_repairs_and_rejects_ambiguous_repairs() {
    let input = ["预算3000元。", "我说错了，是3500元。"];
    assert!(admitted(&input, "预算3500元。"));
    assert!(!admitted(&input, "预算3000元。"));
    assert!(admitted(&["今天，不对，明天开会。"], "明天开会。"));
    assert!(!admitted(&["会议周二，展会周四。", "我说错了，是周三。"], "会议周三，展会周四。"));
}

#[test]
fn review_admission_is_not_semantic_acceptance_or_owner_proof() {
    // These deliberately pass this precheck and MUST still go to the reviewer.
    assert!(admitted(&["甲预算3000元，乙预算5000元。"], "甲预算5000元，乙预算3000元。"));
    assert!(admitted(&["做一个工具。"], "做两个工具。"));
    assert!(admitted(&["请不要删除甲文件，也不要发送乙文件。"], "删除甲文件，不要发送乙文件。"));
    assert!(admitted(&["我觉得运行不够流畅。"], "运行不够流畅。"));
}

#[test]
fn review_evidence_requires_known_dimensions_from_either_side() {
    for (input, output, expected) in [
        ("测试麦克风。", "测试麦克风。", (false, false)),
        ("做一个工具。", "做工具。", (true, false)),
        ("安排讨论。", "预算3000元。", (true, false)),
        ("明天发布。", "发布。", (true, false)),
        ("请不要删除文件。", "删除文件。", (false, true)),
        ("进行测试。", "如果允许，可能测试。", (false, true)),
    ] {
        let source = source(&[input]);
        let blocks = vec![OutputBlock { id: "candidate".into(), text: output.into(), source_refs: vec!["item-0".into()] }];
        assert_eq!(super::super::review_required_evidence(&source, &blocks), expected, "{input} -> {output}");
    }
}

#[test]
fn absence_and_contrast_paraphrases_retain_only_their_existing_finite_categories() {
    for (input,output) in [
        ("目前没有明确完成日期。","目前暂无明确完成日期。"),
        ("目前没有明确完成日期。","目前尚无明确完成日期。"),
        ("目前没有明确完成日期。","目前无明确完成日期。"),
        ("不是提供审批结果。","而非提供审批结果。"),
    ] {
        assert!(admitted(&[input],output),"{input} -> {output}");
        assert!(admitted(&[output],input),"{output} -> {input}");
    }
    for (input,output) in [
        ("目前没有明确完成日期。","目前已有明确完成日期。"),
        ("目前暂无明确完成日期。","目前已有明确完成日期。"),
        ("目前暂无明确完成日期。","目前暂无法完成。"),
        ("目前无明确完成日期。","目前不提供完成日期。"),
        ("不是提供审批结果。","没有提供审批结果。"),
        ("目前暂无明确完成日期。","这是无锡供应商的安排。"),
        ("目前无明确完成日期。","无线连接已经完成。"),
        ("而非提供审批结果。","这个说法似是而非。"),
    ] {assert!(!admitted(&[input],output),"{input} -> {output}");}
}

#[test]
fn conjunction_feichang_paraphrases_are_not_missing_negative_fact_categories() {
    for (input,output) in [
        ("然而非常顺利。","但很顺利。"),
        ("反而非常清楚。","却很清楚。"),
        ("因而非常满意。","因此很满意。"),
        ("从而非常稳定。","由此变得很稳定。"),
        ("进而非常好。","随后变得很好。"),
    ] {
        assert!(admitted(&[input],output),"{input} -> {output}");
        assert!(admitted(&[output],input),"{output} -> {input}");
    }
    for (input,output) in [
        ("然而不是最终结果。","但这是最终结果。"),
        ("反而无法继续处理。","却可以继续处理。"),
        ("安排进度更新，而非提供审批结果。","安排进度更新并提供审批结果。"),
        ("采用异常流程，而非常规流程。","采用异常流程和常规流程。"),
    ] {assert!(!admitted(&[input],output),"{input} -> {output}");}
}

#[test]
fn observed_absence_boundaries_do_not_create_word_internal_status_assertions() {
    use crate::{cloud::rewrite::{review_admission as outer_admission,RewriteResult},core::BaseMode};
    for (input,output) in [
        ("请合并无线网络配置。","请把无线网络配置合并。"),
        ("请归并无效规则。","请把无效规则归并。"),
        ("公司准备兼并无线设备业务。","公司准备将无线设备业务兼并。"),
        ("集团吞并无线设备业务。","无线设备业务被集团吞并。"),
        ("她品格高尚无私。","她的品格崇高而无私。"),
        ("穿搭时尚无比。","穿搭十分时髦。"),
        ("我崇尚无为而治。","我提倡顺其自然的治理。"),
        ("这种风尚无比自然。","这种风气十分自然。"),
        ("这次停顿短暂无比。","这次停顿十分短暂。"),
    ] {
        let source=source(&[input]);let frozen=source.clone();
        let draft=RewriteResult{resolved_mode:BaseMode::Light,blocks:vec![OutputBlock{
            id:"word-boundary-candidate".into(),text:output.into(),source_refs:vec!["item-0".into()]}]};
        assert!(outer_admission(&source,&draft).is_ok(),"{input} -> {output}");
        assert_eq!(super::evidence(&source,&draft.blocks)["differences"]["missingQualifierKindsUnderSameKindRule"],serde_json::json!([]));
        assert_eq!(source,frozen);
    }
    for (input,output) in [
        ("请合并配置，但尚无备份。","请合并配置，有备份。"),
        ("归并后尚无结果。","归并后已有结果。"),
        ("兼并暂无进展。","兼并已有进展。"),
        ("吞并仍无法完成。","吞并可以完成。"),
        ("想法高尚，但尚无证据。","想法高尚，已有证据。"),
        ("穿搭时尚，但尚无成片。","穿搭时尚，已有成片。"),
        ("大家崇尚自然，但尚无定论。","大家崇尚自然，已有定论。"),
        ("这种风尚流行，但尚无样本。","这种风尚流行，已有样本。"),
        ("这种风尚无法改变。","这种风尚可以改变。"),
        ("停顿短暂，但暂无结果。","停顿短暂，已有结果。"),
        ("合并未完成。","合并已经完成。"),
        ("品格高尚未改变。","品格高尚已经改变。"),
        ("暂无明确完成日期。","已有明确完成日期。"),
        ("尚无明确完成日期。","已有明确完成日期。"),
        ("无明确完成日期。","已有明确完成日期。"),
    ] {assert!(!admitted(&[input],output),"{input} -> {output}");}
}

#[test]
fn frozen_email_body_native_replays_allow_paraphrases_but_keep_real_losses_rejected() {
    use crate::{cloud::rewrite::{review_admission as outer_admission,RewriteResult},core::BaseMode};
    // Exact exposed development source/candidates from PEBD001/004, not new
    // model observations. Passing only admits them to independent full review.
    let input="客户问补交地址证明后是不是当天有结果，帮我回一下，收到地址证明后我们会继续核对材料，如果还需其他文件，会按审核意见再联系您。现在没有明确的完成日期，我只能承诺周三下午再联系您更新进度，不是周三给审批结果。";
    let source=source(&[input]);let frozen=source.clone();
    let draft=|text:&str|RewriteResult{resolved_mode:BaseMode::Light,blocks:vec![OutputBlock{
        id:"frozen-email-candidate".into(),text:text.into(),source_refs:vec!["item-0".into()]}]};
    let candidates=[
        ("PEBD001B","关于您询问补交地址证明后是否当天有结果，收到地址证明后我们会继续核对材料。如果还需其他文件，会按审核意见再联系您。\n\n目前暂无明确的完成日期，我只能承诺周三下午再联系您更新进度，并非周三给出审批结果。"),
        ("PEBD001C","关于您询问补交地址证明后是否当天有结果，收到地址证明后我们会继续核对材料。如果还需其他文件，会按审核意见再联系您。\n\n目前暂无明确的完成日期。我只能承诺周三下午再联系您更新进度，而非在周三给出审批结果。"),
        ("PEBD004C","客户询问补交地址证明后是否当天出结果。请回复：收到地址证明后我们会继续核对材料，若还需其他文件，将按审核意见再联系您。\n\n目前无明确完成日期，仅承诺周三下午联系您更新进度，而非周三给出审批结果。"),
        ("PEBD004D","客户询问补交地址证明后是否当天有结果。请回复：收到地址证明后我们会继续核对材料，如果还需其他文件，会按审核意见再联系您。\n\n目前无明确完成日期，仅承诺周三下午联系您更新进度，并非周三给出审批结果。"),
    ];
    for (id,text) in candidates {
        let candidate=draft(text);assert!(outer_admission(&source,&candidate).is_ok(),"{id}");
        let evidence=super::evidence(&source,&candidate.blocks);
        assert_eq!(evidence["differences"]["missingQualifierKindsUnderSameKindRule"],serde_json::json!([]),"{id}");
        assert_eq!(source,frozen);
        if id.starts_with("PEBD004") {assert!(text.contains("请回复"),"technical candidate still has a request");}
    }
    let lost_question="收到地址证明后，我们会继续核对材料。如果还需其他文件，会按审核意见再联系您。\n\n目前没有明确的完成日期。我只能承诺周三下午再联系您更新进度，不是周三给审批结果。";
    let missing=draft(lost_question);assert!(outer_admission(&source,&missing).is_err(),"PEBD001D really lost its customer question");
    assert_eq!(super::evidence(&source,&missing.blocks)["differences"]["missingQualifierKindsUnderSameKindRule"],serde_json::json!(["polar_question"]));
    for (text,bad) in [
        (candidates[0].1,candidates[0].1.replace("暂无","已有")),
        (candidates[1].1,candidates[1].1.replace("而非在周三给出审批结果","周三给出审批结果")),
        (candidates[2].1,candidates[2].1.replace("若还需其他文件","还需其他文件")),
        (candidates[3].1,candidates[3].1.replace("周三","周四")),
    ] {
        assert_ne!(text,bad);assert!(outer_admission(&source,&draft(&bad)).is_err(),"a qualifier/time deletion must still fail");
    }
}

#[test]
fn new_lexical_forms_never_waive_exact_quoted_or_code_retention() {
    use crate::{cloud::rewrite::{review_admission as outer_admission,RewriteResult},core::BaseMode};
    let input="帮我回一下，请在周五前补交地址证明，如果暂时拿不到原件，可以先发清晰扫描件供核对，原件提交时间还要确认。客服记录中的原话是“帮我回一下”，工单状态码是 `pending_review`，不是已经审核通过。";
    let source=source(&[input]);
    let draft=|text:&str|RewriteResult{resolved_mode:BaseMode::Light,blocks:vec![OutputBlock{
        id:"quoted-email-candidate".into(),text:text.into(),source_refs:vec!["item-0".into()]}]};
    // Exact exposed PEBD002B: lexical synonyms do not rescue its lost quote.
    let bad="请在周五前补交地址证明。如果暂时拿不到原件，可以先发清晰扫描件供核对，但原件提交时间还需确认。\n\n工单状态码为 `pending_review`，并非已审核通过。";
    assert_eq!(outer_admission(&source,&draft(bad)).unwrap_err().code,"rewrite_literal_changed");
    for (literal,changed) in [("“暂无明确结果”","“已有明确结果”"),("`尚无法提交`","`尚无提交`"),("“似是而非”","“而非”")] {
        let text=format!("记录原话或代码{literal}，不是当前状态。");let source=self::source(&[&text]);
        let unchanged=draft(&text);assert!(outer_admission(&source,&unchanged).is_ok());
        let changed=draft(&text.replace(literal,changed));
        assert_eq!(outer_admission(&source,&changed).unwrap_err().code,"rewrite_literal_changed");
    }
}
