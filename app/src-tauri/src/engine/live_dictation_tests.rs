//! Isolated live event, replay and retention checks. The only event sinks
//! here are in memory and the clipboard is a test closure.
use super::*;

fn line(n:usize)->CaptionItem {
    CaptionItem{id:format!("attempt-s:{n}"),text:format!("第{n}句，预算和时间不变。"),
        revision:1,is_final:false,capture_order:n as u64}
}

#[test]
fn live_events_send_the_changed_suffix_and_snapshots_remain_complete() {
    let h=hub();
    install(&h,"s",SessionPhase::Recording,true);
    let main=events(&h);
    let mut rows:Vec<_>=(0..500).map(line).collect();
    h.accept_asr_progress("s",7,"attempt-s",AsrProgress::Caption(rows.clone()));
    let recorder=Arc::new(Mutex::new(Vec::new()));
    let sink=recorder.clone();
    let first=h.subscribe("recording",Arc::new(move |event|sink.lock().unwrap().push(event))).unwrap();
    assert_eq!(first["session"]["captions"].as_array().unwrap().len(),500);
    rows[499].text="尾句变更。".into();
    rows[499].revision+=1;
    h.accept_asr_progress("s",7,"attempt-s",AsrProgress::Caption(rows.clone()));
    let full=h.snapshot("main").unwrap()["session"].clone();
    assert!(full.get("captionStart").is_none());
    assert_eq!(full["captions"],json!(rows));
    assert!(full["partial"].as_str().unwrap().ends_with("尾句变更。"));
    let delta=recorder.lock().unwrap()[0].payload.clone();
    assert_eq!(main.lock().unwrap()[1].payload,delta);
    assert_eq!(delta["captionStart"],499);
    assert_eq!(delta["partial"],"");
    assert_eq!(delta["captions"],json!(&rows[499..]));
    let (full_bytes,delta_bytes)=(serde_json::to_vec(&full).unwrap().len(),serde_json::to_vec(&delta).unwrap().len());
    println!("live_caption_fixture rows=500 full_bytes={full_bytes} delta_bytes={delta_bytes}");
    assert!(delta_bytes*50<full_bytes);
    rows[17].revision+=1;
    rows[17].text="中间一处修正".into();
    h.accept_asr_progress("s",7,"attempt-s",AsrProgress::Caption(rows.clone()));
    let mid=recorder.lock().unwrap()[1].payload.clone();
    assert_eq!(mid["captionStart"],17);
    assert_eq!(mid["captions"],json!(&rows[17..]));
    h.publish_session();
    assert_eq!(recorder.lock().unwrap()[2].payload["captionStart"],500);
    h.fail("s",7,ApiError::new("asr_disconnected","asr","中断"),true);
    let terminal=recorder.lock().unwrap()[3].payload.clone();
    assert!(terminal.get("captionStart").is_none());
    assert_eq!(terminal["captions"],json!(rows));
    assert!(terminal["partial"].as_str().unwrap().contains("中间一处修正"));
    assert!(terminal["canCopyRecovery"].as_bool().unwrap());
    h.accept_asr_progress("s",7,"attempt-s",AsrProgress::Caption(vec![line(123)]));
    assert_eq!(view(&h).captions,rows,"late captions cannot replace recovery text");
}

fn replaying()->Arc<AppHub>{
    let h=hub();
    install(&h,"s",SessionPhase::FinalizingAsr,true);
    {
        let mut i=h.inner.lock().unwrap();
        let s=i.active.as_mut().unwrap();
        s.cache=Some(Arc::new(vec![7;32_001]));
        s.cache_complete=true;s.cache_created=Some(Instant::now());
        s.reason=CreationReason::Retry;s.original_delivery_revoked=true;
    }
    h
}

#[test]
fn retry_progress_counts_only_matching_writes_and_the_final_unpadded_sample(){
    let h=replaying();
    let seen=events(&h);
    let write=|samples|h.accept_replay_write("s",7,"attempt-s",samples,32_001);
    h.accept_replay_write("s",6,"attempt-s",16_000,32_001);
    h.accept_replay_write("s",7,"old",16_000,32_001);
    h.accept_replay_write("s",7,"attempt-s",16_000,32_000);
    write(0);write(1600);write(33_600);
    assert!(seen.lock().unwrap().is_empty());
    for n in [16_000,16_000,32_000,16_000,32_001,32_001]{write(n);}
    let published=seen.lock().unwrap();
    assert_eq!(published.len(),3);
    for (event,sent) in published.iter().zip([1000,2000,2001]){
        assert_eq!(event.payload["retryAudioProgress"],json!({"sentMs":sent,"totalMs":2001}));
    }
    drop(published);
    h.inner.lock().unwrap().active.as_mut().unwrap().cancel.cancel();
    assert!(view(&h).retry_audio_progress.is_none());
}

#[test]
fn reattempt_without_new_words_keeps_only_recoverable_text_and_no_delivery_rights(){
    for (new_words,cancelled,stale) in [(false,false,false),(true,false,false),(false,true,false),(false,false,true)]{
        let h=replaying();
        if new_words{h.accept_asr_progress("s",7,"attempt-s",AsrProgress::Caption(vec![line(2)]));}
        if cancelled{h.inner.lock().unwrap().active.as_mut().unwrap().cancel.cancel();}
        h.fail_replay("s",7,if stale{"old"}else{"attempt-s"},ApiError::new("asr_disconnected","asr","连接中断"),vec![line(1)]);
        let s=view(&h);
        if cancelled||stale{assert!(!s.can_copy_recovery);continue;}
        assert_eq!(s.state,SessionPhase::Incomplete);
        assert!(s.retry_audio_progress.is_none()&&s.can_retry_asr&&!s.can_use_source);
        assert_eq!(s.error.unwrap().contains("上次"),!new_words);
        let expected=if new_words{line(2)}else{line(1)};
        h.copy_current_recorder_with("recoverable.copy",&identity("s"),|text|{
            assert_eq!(text,expected.text);Ok(())
        }).unwrap();
        let i=h.inner.lock().unwrap();let active=i.active.as_ref().unwrap();
        assert!(active.source.is_none()&&active.delivery_permit.is_none()&&active.original_delivery_revoked);
    }
}

#[test]
fn complete_source_releases_shared_pcm_even_when_checkpoint_needs_a_retry(){
    let h=replaying();
    let audio={
        let i=h.inner.lock().unwrap();let s=i.active.as_ref().unwrap();
        let sender=s.cache.clone().unwrap();
        assert!(Arc::ptr_eq(s.cache.as_ref().unwrap(),&sender));
        Arc::downgrade(&sender)
    };
    let (_,pending,_)=h.prepare_checkpoint("s",7,source("s")).unwrap();
    assert!(audio.upgrade().is_none());
    let error=h.checkpoint_receipt("s",7,pending,Err(ApiError::new("disk","storage","保存失败"))).unwrap_err();
    h.fail("s",7,error,true);
    let s=view(&h);assert!(s.can_retry_save&&!s.can_retry_asr&&s.can_copy_recovery);
}
