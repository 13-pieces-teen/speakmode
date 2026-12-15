//! Real localhost TCP/WebSocket traffic, scripted provider events. Not real cloud acceptance.
use super::*;
use std::{future::Future,sync::{Mutex,atomic::{AtomicUsize,Ordering}}};
use tokio::{net::{TcpListener,TcpStream},task::JoinHandle};
use tokio_tungstenite::{WebSocketStream,accept_async};

async fn server<F,Fut>(script:F)->(String,JoinHandle<()>)
where F:FnOnce(WebSocketStream<TcpStream>)->Fut+Send+'static,Fut:Future<Output=()>+Send+'static {
    let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();
    let task=tokio::spawn(async move{let (socket,_)=listener.accept().await.unwrap();let socket=accept_async(socket).await.unwrap();script(socket).await;});
    (format!("ws://{address}/test-only"),task)
}
async fn receive(socket:&mut WebSocketStream<TcpStream>)->Value {
    loop {let message=tokio::time::timeout(Duration::from_secs(3),socket.next()).await.unwrap().unwrap().unwrap();if let Message::Text(text)=message{return serde_json::from_str(&text).unwrap();}}
}
async fn emit(socket:&mut WebSocketStream<TcpStream>,value:Value){socket.send(Message::Text(value.to_string())).await.unwrap();}
fn short_timeouts()->Timeouts {Timeouts{establishment:Duration::from_secs(2),send:Duration::from_secs(1),finish:Duration::from_secs(1)}}
async fn run_local(url:String,audio:mpsc::Receiver<AsrInput>,cancel:CancellationToken,callback:Arc<dyn Fn(AsrProgress)+Send+Sync>,timeouts:Timeouts)->Result<Vec<SourceItem>,CloudError> {
    run_at(ProviderConfig::default(),"test-only-not-a-real-key".into(),"auto".into(),DictionarySnapshot::default(),"test-attempt".into(),audio,cancel,callback,url,timeouts,None).await
}
fn ignored()->Arc<dyn Fn(AsrProgress)+Send+Sync>{Arc::new(|_|{})}

#[test]
fn incremental_display_matches_full_snapshots_through_late_metadata_and_missing_bases() {
    let mut a = Assembler::default();
    let rows = Mutex::new(Vec::new());
    let snapshots = AtomicUsize::new(0);
    let snapshot = |event| if let AsrProgress::Caption(items) = event {
        snapshots.fetch_add(1, Ordering::Relaxed);
        *rows.lock().unwrap() = items;
    };
    let patch = |delta: CaptionPatch| delta.apply(&mut rows.lock().unwrap()).is_some();
    for (i, event) in [
        json!({"type":"conversation.item.input_audio_transcription.text","item_id":"b","text":"后"}),
        json!({"type":"conversation.item.input_audio_transcription.text","item_id":"a","text":"先"}),
        json!({"type":"conversation.item.input_audio_transcription.text","item":{"id":"a"},"text":"先做"}),
        json!({"type":"input_audio_buffer.speech_started","item_id":"a","audio_start_ms":0}),
        json!({"type":"input_audio_buffer.committed","item_id":"a","previous_item_id":null}),
        json!({"type":"input_audio_buffer.committed","item_id":"b","previous_item_id":"a"}),
        json!({"type":"conversation.item.input_audio_transcription.text","item_id":"b","text":"后做"}),
        json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"a","transcript":"先做。"}),
        json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"b","transcript":"后做。"}),
    ].into_iter().enumerate() {
        if i == 7 { rows.lock().unwrap().clear(); }
        assert!(a.ingest(&event).unwrap());
        a.publish_captions("attempt", &event, Some(&patch), &snapshot);
        assert_eq!(*rows.lock().unwrap(), a.captions("attempt"));
    }
    assert_eq!(snapshots.load(Ordering::Relaxed), 6);
    a.ingest(&json!({"type":"session.finished"})).unwrap();
    assert_eq!(a.finish("attempt").unwrap()[0].text, "先做。");
}

#[test]
fn long_realtime_revisions_copy_only_the_changed_row_while_order_is_stable() {
    let mut a = Assembler::default();
    let rows = Mutex::new(Vec::new());
    let emitted = AtomicUsize::new(0);
    let snapshot = |event| if let AsrProgress::Caption(items) = event {
        emitted.fetch_add(items.len(), Ordering::Relaxed);
        *rows.lock().unwrap() = items;
    };
    let patch = |delta: CaptionPatch| {
        emitted.fetch_add(1, Ordering::Relaxed);
        delta.apply(&mut rows.lock().unwrap()).is_some()
    };
    let mut full_rows = 0;
    for n in 0..500usize {
        let id = n.to_string();
        a.ingest(&json!({"type":"input_audio_buffer.committed","item_id":id,
            "previous_item_id":n.checked_sub(1).map(|prev| prev.to_string())})).unwrap();
        for revision in 1..=10 {
            let event = if revision == 10 {
                json!({"type":"conversation.item.input_audio_transcription.completed",
                    "item_id":id,"transcript":format!("第{n}句，确认。")})
            } else {
                json!({"type":"conversation.item.input_audio_transcription.text",
                    "item_id":id,"text":format!("第{n}句"),"stash":revision.to_string()})
            };
            assert!(a.ingest(&event).unwrap());
            a.publish_captions("attempt", &event, Some(&patch), &snapshot);
            full_rows += n + 1;
        }
    }
    assert_eq!(*rows.lock().unwrap(), a.captions("attempt"));
    assert_eq!(full_rows, 1_252_500);
    let observed = emitted.load(Ordering::Relaxed);
    println!("realtime_fixture rows=500 events=5000 full_rows={full_rows} observed_rows={observed}");
    assert_eq!(observed, 5_000);
    a.ingest(&json!({"type":"session.finished"})).unwrap();
    assert_eq!(a.finish("attempt").unwrap().len(), 500);
}

#[test]
fn a_branch_after_a_valid_append_restores_provisional_order_and_never_finishes() {
    let mut assembler = Assembler::default();
    let displayed = Mutex::new(Vec::new());
    let snapshots = AtomicUsize::new(0);
    let snapshot = |event| if let AsrProgress::Caption(rows) = event {
        snapshots.fetch_add(1, Ordering::Relaxed);
        *displayed.lock().unwrap() = rows;
    };
    let apply = |patch: CaptionPatch| patch.apply(&mut displayed.lock().unwrap()).is_some();
    // c also follows a, invalidating the chain a -> b. The next item cannot
    // use the last row of this fallback as proof of an unambiguous prefix.
    for (id, previous) in [("a", None), ("b", Some("a")), ("c", Some("a")), ("d", Some("c"))] {
        let event = json!({"type":"conversation.item.input_audio_transcription.completed",
            "item_id":id, "previous_item_id":previous, "transcript":id});
        assert!(assembler.ingest(&event).unwrap());
        assembler.publish_captions("attempt",&event,Some(&apply),&snapshot);
        assert_eq!(*displayed.lock().unwrap(),assembler.captions("attempt"));
    }
    assert_eq!(snapshots.load(Ordering::Relaxed),3);
    assembler.ingest(&json!({"type":"session.finished"})).unwrap();
    assert_eq!(assembler.finish("attempt").unwrap_err().code,"ambiguous_order");
}

#[tokio::test]
async fn cancelling_a_realtime_revision_prevents_queued_completion() {
    let (url, peer) = server(|mut socket| async move {
        receive(&mut socket).await;
        emit(&mut socket, json!({"type":"session.updated"})).await;
        receive(&mut socket).await;
        emit(&mut socket, json!({"type":"conversation.item.input_audio_transcription.text","item_id":"a","text":"临时"})).await;
        emit(&mut socket, json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"a","transcript":"临时文本"})).await;
        emit(&mut socket, json!({"type":"session.finished"})).await;
    }).await;
    let (tx, rx) = mpsc::channel(1);
    tx.send(AsrInput::Finish {next_sequence:0}).await.unwrap();
    let cancel = CancellationToken::new();
    let patch = |delta: CaptionPatch| {
        assert_eq!(delta.row.revision, 2);
        cancel.cancel();
        true
    };
    let error = run_at(ProviderConfig::default(), "dummy".into(), "auto".into(), DictionarySnapshot::default(),
        "attempt".into(), rx, cancel.clone(), ignored(), url, short_timeouts(), Some(&patch)).await.unwrap_err();
    assert_eq!(error.code, "cancelled");
    peer.await.unwrap();
}

#[test]
fn append_audio_encodes_independent_pcm_frames_across_base64_chunks() {
    let mut previous_id = None;
    for count in [MAX_FRAME_SAMPLES, 1, 2, 3, MAX_FRAME_SAMPLES - 1] {
        let pcm = (0..count).map(|i| i as i16 - 700).collect::<Vec<_>>();
        let encoded: Value = serde_json::from_str(&append_audio(&pcm).unwrap()).unwrap();
        assert_eq!(encoded["type"], "input_audio_buffer.append");
        let id = Uuid::parse_str(encoded["event_id"].as_str().unwrap()).unwrap();
        assert_ne!(Some(id), previous_id);
        previous_id = Some(id);
        let bytes = pcm.into_iter().flat_map(i16::to_le_bytes).collect::<Vec<_>>();
        assert_eq!(encoded["audio"], STANDARD.encode(bytes));
    }
}

#[test]
fn late_order_metadata_refreshes_display_without_revising_final_text() {
    let mut assembler = Assembler::default();
    for id in ["b", "a"] {
        assembler.ingest(&json!({"type":"conversation.item.input_audio_transcription.completed",
            "item_id":id, "transcript":id})).unwrap();
    }
    assert_eq!(assembler.captions("test")[0].text, "b");
    let commit = |id: &str, previous: Option<&str>| json!({
        "type":"input_audio_buffer.committed", "item_id":id, "previous_item_id":previous
    });
    assembler.ingest(&commit("a", None)).unwrap();
    let last = commit("b", Some("a"));
    assert!(assembler.ingest(&last).unwrap());
    assert!(!assembler.ingest(&last).unwrap());
    let captions = assembler.captions("test");
    assert_eq!(captions[0].text, "a");
    assert!(captions.iter().all(|row| row.is_final && row.revision == 1));
}

#[test]
fn full_reversed_chain_preserves_caption_and_source_order() {
    let mut assembler = Assembler::default();
    for n in (0..500usize).rev() {
        assembler.ingest(&json!({
            "type": "conversation.item.input_audio_transcription.completed",
            "item_id": n.to_string(), "transcript": format!("句{n}"),
            "previous_item_id": n.checked_sub(1).map(|id|id.to_string()),
        })).unwrap();
    }
    assembler.ingest(&json!({"type":"session.finished"})).unwrap();
    let captions = assembler.captions("reverse");
    let source = assembler.finish("reverse").unwrap();
    assert_eq!(captions.len(), 500);
    assert_eq!(source.len(), captions.len());
    for (n, (caption, row)) in captions.iter().zip(&source).enumerate() {
        assert_eq!(caption.id, format!("reverse:{n}"));
        assert_eq!(caption.id, row.id);
        assert_eq!(caption.text, row.text);
        assert_eq!(caption.capture_order, n as u64);
        assert_eq!(caption.capture_order, row.capture_order);
    }
}

#[test]
fn a_missing_middle_timestamp_does_not_mask_a_conflicting_chain() {
    for (last_start, error) in [(30, None), (10, Some("conflicting_order")), (20, Some("ambiguous_order"))] {
        let mut assembler = Assembler::default();
        for (id, previous) in [("c", Some("b")), ("a", None), ("b", Some("a"))] {
            assembler.ingest(&json!({
                "type":"conversation.item.input_audio_transcription.completed",
                "item_id":id, "previous_item_id":previous, "transcript":id,
            })).unwrap();
        }
        for (id, start) in [("c", last_start), ("a", 20)] {
            assembler.ingest(&json!({
                "type":"input_audio_buffer.speech_started", "item_id":id, "audio_start_ms":start,
            })).unwrap();
        }
        assembler.ingest(&json!({"type":"session.finished"})).unwrap();
        let result = assembler.finish("attempt");
        if let Some(code) = error {
            assert_eq!(result.unwrap_err().code, code);
            assert_eq!(assembler.captions("attempt").len(), 3);
        } else {
            let rows = result.unwrap();
            assert_eq!(rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
            assert_eq!(rows[1].start_ms, None);
        }
    }
}

#[test]
fn broken_chains_allow_provisional_captions_but_never_a_final_source() {
    for (links, code) in [
        (["a", "a"], "ambiguous_order"),
        (["c", "b"], "missing_predecessor"),
        (["a", "missing"], "missing_predecessor"),
    ] {
        let mut assembler = Assembler::default();
        for (id, previous) in [("c", Some(links[1])), ("a", None), ("b", Some(links[0]))] {
            assembler.ingest(&json!({
                "type":"conversation.item.input_audio_transcription.completed",
                "item_id":id, "previous_item_id":previous, "transcript":id,
            })).unwrap();
        }
        let rows = assembler.captions("attempt");
        assert_eq!(rows.iter().map(|r|r.text.as_str()).collect::<Vec<_>>(), ["c", "a", "b"]);
        assembler.ingest(&json!({"type":"session.finished"})).unwrap();
        assert_eq!(assembler.finish("attempt").unwrap_err().code, code);
    }
}

#[test]
fn revisions_count_only_current_unicode_text_and_keep_finals_immutable_at_the_limit() {
    let mut a = Assembler::default();
    let prefix = "汉".repeat(79_998);
    let partial = |id: &str, text: &str, stash: &str| json!({
        "type":"conversation.item.input_audio_transcription.text","item_id":id,"text":text,"stash":stash,
    });
    assert!(a.ingest(&partial("a", &prefix, "🙂")).unwrap());
    assert!(a.ingest(&partial("b", "A", "")).unwrap());
    assert_eq!(a.ingest(&partial("b", "A", "B")).unwrap_err().code, "asr_limit");
    assert!(!a.ingest(&partial("b", "", "A")).unwrap());
    assert!(a.ingest(&partial("a", &prefix, "")).unwrap());
    let completed = json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"b","transcript":"AB"});
    assert!(a.ingest(&completed).unwrap());
    assert!(!a.ingest(&completed).unwrap());
    assert!(!a.ingest(&partial("b", "late", "")).unwrap());
    assert_eq!(a.stats.chars, 80_000);
    assert_eq!(a.stats.finalized, 1);
    assert_eq!(a.captions("test")[1].text, "AB");
}

#[test]
fn native_resampled_frames_satisfy_asr_tail_and_source_duration_contract() {
    for hz in [8_000, 16_000, 32_000, 44_100, 48_000] {
        for n in [0, 1, 2, 10, 100, 1023, 1024, 1025, 1599, 1600, 1601, 4096, 4396, 50_333] {
            let frames = crate::platform::audio::synthetic_capture_for_test(hz, &vec![0.2; n]);
            let mut sequence = AudioSequence::default();
            let count = frames.len() as u64;
            for frame in frames {
                sequence.frame(frame.sequence, &frame.pcm16, frame.padding_samples)
                    .unwrap_or_else(|error| panic!("hz={hz}, n={n}: {error:?}"));
            }
            sequence.finish(count).unwrap();
            assert_eq!(sequence.real_samples, (n * 16_000 / hz) as u64, "hz={hz}, n={n}");
        }
    }
}

#[test]
fn final_resampled_frame_at_limit_counts_source_audio_without_filter_delay() {
    for hz in [8_000, 16_000, 32_000, 44_100, 48_000] {
        // Seed the already validated prefix; exercise real resampling and native
        // framing for the final 100 ms without synthesizing ten minutes of PCM.
        let mut sequence = AudioSequence { real_samples: 16_000 * 600 - 1600, ..Default::default() };
        let frames = crate::platform::audio::synthetic_capture_for_test(hz, &vec![0.2; hz / 10]);
        assert_eq!(frames.len(), 1, "hz={hz}");
        let frame = &frames[0];
        sequence.frame(frame.sequence, &frame.pcm16, frame.padding_samples).unwrap();
        assert_eq!(sequence.real_samples, 16_000 * 600, "hz={hz}");
        sequence.finish(1).unwrap();
        assert_eq!(sequence.frame(1, &[1], 0).unwrap_err().code, "audio_frame_limit");
    }
}

#[tokio::test]
async fn frozen_dictionary_is_sent_once_as_corpus_context_without_replacing_provider_words() {
    let mut store=crate::core::Store::in_memory().unwrap();
    let frozen=store.import_dictionary(vec!["SpeakMode".into(),"百炼".into()],1).unwrap();
    let expected_context=frozen.asr_context().unwrap();
    store.import_dictionary(vec!["ChangedAfterCapture".into()],frozen.version).unwrap();
    let (url,server)=server(move|mut socket|async move{
        let update=receive(&mut socket).await;
        assert_eq!(update["session"]["input_audio_transcription"]["language"],"en");
        assert_eq!(update["session"]["input_audio_transcription"]["corpus"]["text"],expected_context);
        assert!(!update.to_string().contains("ChangedAfterCapture"));
        emit(&mut socket,json!({"type":"session.updated"})).await;
        assert_eq!(receive(&mut socket).await["type"],"session.finish");
        emit(&mut socket,json!({"type":"input_audio_buffer.committed","item_id":"a","previous_item_id":null})).await;
        emit(&mut socket,json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"a","transcript":"provider spelling remains untouched"})).await;
        emit(&mut socket,json!({"type":"session.finished"})).await;
    }).await;
    let (tx,rx)=mpsc::channel(1);tx.send(AsrInput::Finish{next_sequence:0}).await.unwrap();
    let rows=run_at(ProviderConfig::default(),"test-only-not-a-real-key".into(),"en".into(),frozen,"dictionary-attempt".into(),rx,CancellationToken::new(),ignored(),url,short_timeouts(),None).await.unwrap();
    assert_eq!(rows[0].text,"provider spelling remains untouched");server.await.unwrap();
}

#[test]
fn empty_dictionary_omits_corpus_and_does_not_change_audio_or_vad_settings() {
    let update=session_update("auto",&DictionarySnapshot::default()).unwrap();
    assert!(update["session"]["input_audio_transcription"].get("corpus").is_none());
    assert!(update["session"]["input_audio_transcription"].get("language").is_none());
    assert_eq!(update["session"]["input_audio_format"],"pcm");assert_eq!(update["session"]["sample_rate"],16000);
    assert_eq!(update["session"]["turn_detection"]["silence_duration_ms"],400);
}

#[tokio::test]
async fn invalid_dictionary_is_rejected_before_opening_a_provider_connection() {
    let entries=(0..20).map(|index|crate::core::DictionaryEntry{id:format!("entry-{index}"),term:format!("{}-{index}","术".repeat(70)),created_at:"test".into(),updated_at:"test".into()}).collect();
    let oversized=DictionarySnapshot{version:1,entries};assert!(oversized.asr_context().unwrap().len()>4000);
    let (_tx,rx)=mpsc::channel(1);
    let error=run_at(ProviderConfig::default(),"test-only-not-a-real-key".into(),"auto".into(),oversized,"invalid-context".into(),rx,CancellationToken::new(),ignored(),"not-a-websocket-url".into(),short_timeouts(),None).await.unwrap_err();
    assert_eq!(error.code,"dictionary_invalid");assert_eq!(error.stage,"configuration");
}

#[tokio::test]
async fn frames_wait_for_config_ack_then_finish_follows_every_audio_byte() {
    let (url,server)=server(|mut socket|async move{
        let update=receive(&mut socket).await;assert_eq!(update["type"],"session.update");assert_eq!(update["session"]["sample_rate"],16000);assert!(update["session"]["input_audio_transcription"].get("language").is_none());
        assert!(tokio::time::timeout(Duration::from_millis(30),socket.next()).await.is_err(),"audio sent before provider accepted configuration");
        emit(&mut socket,json!({"type":"session.updated"})).await;
        let first=receive(&mut socket).await;let second=receive(&mut socket).await;let finish=receive(&mut socket).await;
        assert_eq!(first["type"],"input_audio_buffer.append");assert_eq!(STANDARD.decode(first["audio"].as_str().unwrap()).unwrap(),vec![1,0,2,0,3,0]);assert_eq!(STANDARD.decode(second["audio"].as_str().unwrap()).unwrap(),vec![255,127,0,128]);assert_eq!(finish["type"],"session.finish");
        emit(&mut socket,json!({"type":"input_audio_buffer.committed","item_id":"a","previous_item_id":null})).await;
        emit(&mut socket,json!({"type":"conversation.item.input_audio_transcription.text","item_id":"a","text":"如果","stash":"通过"})).await;
        emit(&mut socket,json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"a","transcript":"如果通过再发布。"})).await;
        emit(&mut socket,json!({"type":"session.finished"})).await;
    }).await;
    let (tx,rx)=mpsc::channel(3);tx.send(AsrInput::Frame{sequence:0,pcm16:vec![1,2,3],padding_samples:0}).await.unwrap();tx.send(AsrInput::Frame{sequence:1,pcm16:vec![i16::MAX,i16::MIN],padding_samples:0}).await.unwrap();tx.send(AsrInput::Finish{next_sequence:2}).await.unwrap();
    let result=run_local(url,rx,CancellationToken::new(),ignored(),short_timeouts()).await.unwrap();assert_eq!(result[0].text,"如果通过再发布。");server.await.unwrap();
}
#[tokio::test]
async fn config_ack_timeout_is_not_finish_timeout_and_does_not_send_audio() {
    let (url,server)=server(|mut socket|async move{assert_eq!(receive(&mut socket).await["type"],"session.update");assert!(tokio::time::timeout(Duration::from_millis(150),socket.next()).await.is_ok());}).await;
    let (tx,rx)=mpsc::channel(1);tx.send(AsrInput::Frame{sequence:0,pcm16:vec![1],padding_samples:0}).await.unwrap();let mut budgets=short_timeouts();budgets.establishment=Duration::from_millis(80);
    let error=run_local(url,rx,CancellationToken::new(),ignored(),budgets).await.unwrap_err();assert_eq!(error.code,"asr_config_timeout");server.await.unwrap();
}
#[tokio::test]
async fn duplicate_config_ack_only_notifies_once_and_final_ack_needs_finish() {
    let configured=Arc::new(AtomicUsize::new(0));let count=configured.clone();
    let (url,server)=server(|mut socket|async move{receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;emit(&mut socket,json!({"type":"session.updated"})).await;assert_eq!(receive(&mut socket).await["type"],"session.finish");emit(&mut socket,json!({"type":"session.finished"})).await;}).await;
    let (tx,rx)=mpsc::channel(1);tx.send(AsrInput::Finish{next_sequence:0}).await.unwrap();assert!(run_local(url,rx,CancellationToken::new(),Arc::new(move|progress|{if matches!(progress,AsrProgress::Configured){count.fetch_add(1,Ordering::SeqCst);}}),short_timeouts()).await.unwrap().is_empty());assert_eq!(configured.load(Ordering::SeqCst),1);server.await.unwrap();
}
#[tokio::test]
async fn premature_finished_is_rejected_before_local_finish() {
    let (url,server)=server(|mut socket|async move{receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;emit(&mut socket,json!({"type":"session.finished"})).await;}).await;
    let (_tx,rx)=mpsc::channel(1);let error=run_local(url,rx,CancellationToken::new(),ignored(),short_timeouts()).await.unwrap_err();assert_eq!(error.code,"unexpected_finish");server.await.unwrap();
}
#[tokio::test]
async fn finish_ack_deadline_preserves_incomplete_status() {
    let (url,server)=server(|mut socket|async move{receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;assert_eq!(receive(&mut socket).await["type"],"session.finish");std::future::pending::<()>().await;}).await;
    let (tx,rx)=mpsc::channel(1);tx.send(AsrInput::Finish{next_sequence:0}).await.unwrap();let mut budgets=short_timeouts();budgets.finish=Duration::from_millis(80);
    let error=run_local(url,rx,CancellationToken::new(),ignored(),budgets).await.unwrap_err();assert_eq!(error.code,"asr_finish_timeout");server.abort();
}
#[tokio::test]
async fn reordered_partial_replacement_and_duplicate_final_use_one_ordered_source() {
    let captions=Arc::new(Mutex::new(Vec::<Vec<CaptionItem>>::new()));let observed=captions.clone();
    let (url,server)=server(|mut socket|async move{receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;receive(&mut socket).await;
        for event in [json!({"type":"input_audio_buffer.committed","item_id":"b","previous_item_id":"a"}),json!({"type":"input_audio_buffer.committed","item_id":"a","previous_item_id":null}),json!({"type":"conversation.item.input_audio_transcription.text","item_id":"a","text":"今天","stash":"可以"}),json!({"type":"conversation.item.input_audio_transcription.text","item_id":"a","text":"今天","stash":"不可以"}),json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"b","transcript":"明天再看。"}),json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"b","transcript":"明天再看。"}),json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"a","transcript":"今天不可以。"}),json!({"type":"session.finished"})] {emit(&mut socket,event).await;}
    }).await;
    let (tx,rx)=mpsc::channel(1);tx.send(AsrInput::Finish{next_sequence:0}).await.unwrap();let rows=run_local(url,rx,CancellationToken::new(),Arc::new(move|progress|{if let AsrProgress::Caption(items)=progress{observed.lock().unwrap().push(items);}}),short_timeouts()).await.unwrap();assert_eq!(rows.iter().map(|row|row.text.as_str()).collect::<Vec<_>>(),["今天不可以。","明天再看。"]);let observations=captions.lock().unwrap();assert_eq!(observations.len(),4);assert_eq!(observations[1][0].text,"今天不可以");assert_eq!(observations.last().unwrap()[0].id,"test-attempt:a");server.await.unwrap();
}
#[tokio::test]
async fn missing_predecessor_cannot_be_hidden_by_complete_timestamps() {
    let (url,server)=server(|mut socket|async move{receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;receive(&mut socket).await;for event in [json!({"type":"input_audio_buffer.speech_started","item_id":"b","audio_start_ms":1000}),json!({"type":"input_audio_buffer.committed","item_id":"b","previous_item_id":"missing"}),json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"b","transcript":"第二句"}),json!({"type":"session.finished"})]{emit(&mut socket,event).await;}}).await;
    let (tx,rx)=mpsc::channel(1);tx.send(AsrInput::Finish{next_sequence:0}).await.unwrap();assert_eq!(run_local(url,rx,CancellationToken::new(),ignored(),short_timeouts()).await.unwrap_err().code,"missing_predecessor");server.await.unwrap();
}
#[tokio::test]
async fn cancellation_from_caption_callback_cannot_yield_a_complete_source() {
    let cancel=CancellationToken::new();let callback_cancel=cancel.clone();
    let (url,server)=server(|mut socket|async move{receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;receive(&mut socket).await;emit(&mut socket,json!({"type":"conversation.item.input_audio_transcription.text","item_id":"a","text":"尚未","stash":"完成"})).await;std::future::pending::<()>().await;}).await;
    let (tx,rx)=mpsc::channel(1);tx.send(AsrInput::Finish{next_sequence:0}).await.unwrap();let error=run_local(url,rx,cancel,Arc::new(move|progress|{if matches!(progress,AsrProgress::Caption(_)){callback_cancel.cancel();}}),short_timeouts()).await.unwrap_err();assert_eq!(error.code,"cancelled");server.abort();
}
#[tokio::test]
async fn cancelled_connection_does_not_wait_for_peer_close_or_blocked_send() {
    let (url,server)=server(|mut socket|async move{receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;std::future::pending::<()>().await;}).await;
    let cancel=CancellationToken::new();let later=cancel.clone();let (tx,rx)=mpsc::channel(32);let producer=tokio::spawn(async move{for sequence in 0..4000{if tx.send(AsrInput::Frame{sequence,pcm16:vec![1;1600],padding_samples:0}).await.is_err(){break;}}});
    tokio::spawn(async move{tokio::time::sleep(Duration::from_millis(80)).await;later.cancel();});let mut budgets=short_timeouts();budgets.send=Duration::from_secs(5);
    let error=tokio::time::timeout(Duration::from_secs(1),run_local(url,rx,cancel,ignored(),budgets)).await.unwrap().unwrap_err();assert_eq!(error.code,"cancelled");producer.await.unwrap();server.abort();
}
#[tokio::test]
async fn oversized_frame_never_becomes_a_final_source() {
    let (url,server)=server(|mut socket|async move{receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;std::future::pending::<()>().await;}).await;
    let (tx,rx)=mpsc::channel(1);tx.send(AsrInput::Frame{sequence:0,pcm16:vec![0;1601],padding_samples:0}).await.unwrap();assert_eq!(run_local(url,rx,CancellationToken::new(),ignored(),short_timeouts()).await.unwrap_err().code,"audio_frame_limit");server.abort();
}
#[test]
fn terminal_late_events_and_conflicting_timestamp_or_invalid_predecessor_are_rejected() {
    let mut a=Assembler::default();a.ingest(&json!({"type":"session.finished"})).unwrap();assert!(a.ingest(&json!({"type":"conversation.item.input_audio_transcription.text","item_id":"a","text":"late"})).is_err());
    let mut a=Assembler::default();a.ingest(&json!({"type":"input_audio_buffer.speech_started","item_id":"a","audio_start_ms":0})).unwrap();assert!(a.ingest(&json!({"type":"input_audio_buffer.speech_started","item_id":"a","audio_start_ms":1})).is_err());assert!(a.ingest(&json!({"type":"input_audio_buffer.committed","item_id":"b","previous_item_id":42})).is_err());
}

#[tokio::test]
async fn sequence_gap_is_rejected_before_missing_frame_is_sent() {
    let (url,server)=server(|mut socket|async move{
        receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;
        // Dropping the rejected client connection is bounded and never sends append/finish.
        if let Some(Ok(Message::Text(text)))=socket.next().await {panic!("unexpected protocol data: {text}");}
    }).await;
    let (tx,rx)=mpsc::channel(1);tx.send(AsrInput::Frame{sequence:1,pcm16:vec![1;1600],padding_samples:0}).await.unwrap();
    assert_eq!(run_local(url,rx,CancellationToken::new(),ignored(),short_timeouts()).await.unwrap_err().code,"audio_incomplete");server.await.unwrap();
}

#[tokio::test]
async fn duplicate_audio_sequence_does_not_append_twice_or_finish() {
    let (url,server)=server(|mut socket|async move{
        receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;
        assert_eq!(receive(&mut socket).await["type"],"input_audio_buffer.append");
        if let Some(Ok(Message::Text(text)))=socket.next().await {panic!("unexpected protocol data: {text}");}
    }).await;
    let (tx,rx)=mpsc::channel(2);
    for _ in 0..2 {tx.send(AsrInput::Frame{sequence:0,pcm16:vec![1;1600],padding_samples:0}).await.unwrap();}
    assert_eq!(run_local(url,rx,CancellationToken::new(),ignored(),short_timeouts()).await.unwrap_err().code,"audio_incomplete");server.await.unwrap();
}

#[tokio::test]
async fn padded_tail_keeps_every_pcm_byte_before_finish_receipt() {
    let (url,server)=server(|mut socket|async move{
        receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;
        let frame=receive(&mut socket).await;let bytes=STANDARD.decode(frame["audio"].as_str().unwrap()).unwrap();
        assert_eq!(bytes.len(),3200);assert_eq!(&bytes[..6],&[1,0,2,0,3,0]);assert!(bytes[6..].iter().all(|b|*b==0));
        assert_eq!(receive(&mut socket).await["type"],"session.finish");
        emit(&mut socket,json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"tail","transcript":"保留最后一个词。"})).await;
        emit(&mut socket,json!({"type":"session.finished"})).await;
    }).await;
    let mut pcm=vec![0;1600];pcm[..3].copy_from_slice(&[1,2,3]);let (tx,rx)=mpsc::channel(2);
    tx.send(AsrInput::Frame{sequence:0,pcm16:pcm,padding_samples:1597}).await.unwrap();
    tx.send(AsrInput::Finish{next_sequence:1}).await.unwrap();
    assert_eq!(run_local(url,rx,CancellationToken::new(),ignored(),short_timeouts()).await.unwrap()[0].text,"保留最后一个词。");server.await.unwrap();
}

#[tokio::test]
async fn audio_after_padded_tail_cannot_become_complete_source() {
    let (url,server)=server(|mut socket|async move{
        receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;
        assert_eq!(receive(&mut socket).await["type"],"input_audio_buffer.append");
        if let Some(Ok(Message::Text(text)))=socket.next().await {panic!("unexpected protocol data: {text}");}
    }).await;
    let (tx,rx)=mpsc::channel(2);tx.send(AsrInput::Frame{sequence:0,pcm16:vec![0;1600],padding_samples:1}).await.unwrap();
    tx.send(AsrInput::Frame{sequence:1,pcm16:vec![1;1600],padding_samples:0}).await.unwrap();
    assert_eq!(run_local(url,rx,CancellationToken::new(),ignored(),short_timeouts()).await.unwrap_err().code,"audio_incomplete");server.await.unwrap();
}

#[tokio::test]
async fn finish_declaring_a_missing_tail_never_sends_session_finish() {
    let (url,server)=server(|mut socket|async move{
        receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;
        assert_eq!(receive(&mut socket).await["type"],"input_audio_buffer.append");
        if let Some(Ok(Message::Text(text)))=socket.next().await {panic!("unexpected protocol data: {text}");}
    }).await;
    let (tx,rx)=mpsc::channel(2);tx.send(AsrInput::Frame{sequence:0,pcm16:vec![1;1600],padding_samples:0}).await.unwrap();
    tx.send(AsrInput::Finish{next_sequence:2}).await.unwrap();
    assert_eq!(run_local(url,rx,CancellationToken::new(),ignored(),short_timeouts()).await.unwrap_err().code,"audio_incomplete");server.await.unwrap();
}

#[test]
fn padding_metadata_and_ten_minute_limit_are_validated_without_transmission() {
    for (pcm,padding) in [(vec![0;1600],1600),(vec![0;3],1),(vec![1;1600],1)] {
        assert_eq!(AudioSequence::default().frame(0,&pcm,padding).unwrap_err().code,"audio_incomplete");
    }
    let mut audio=AudioSequence::default();audio.real_samples=16_000*600;
    assert_eq!(audio.frame(0,&[1],0).unwrap_err().code,"audio_frame_limit");assert_eq!(audio.next,0);
}

fn observe_wire(latest:Arc<Mutex<Option<AsrTelemetry>>>)->Arc<dyn Fn(AsrProgress)+Send+Sync> {
    Arc::new(move|progress|if let AsrProgress::Diagnostics(metadata)=progress{*latest.lock().unwrap()=Some(metadata);})
}
#[tokio::test]
async fn wire_diagnostics_distinguish_complete_client_write_from_pending_provider_final_without_text_or_ids() {
    let (url,server)=server(|mut socket|async move{
        receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;
        let append=receive(&mut socket).await;assert_eq!(STANDARD.decode(append["audio"].as_str().unwrap()).unwrap().len(),3200);
        assert_eq!(receive(&mut socket).await["type"],"session.finish");
        for event in [json!({"type":"conversation.item.input_audio_transcription.text","item_id":"private-provider-id-a","text":"private transcript","stash":"private words"}),
            json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"private-provider-id-b","transcript":"private transcript private words"}),
            json!({"type":"Bearer private secret","payload":"private prompt and key"}),json!({"type":"session.finished"})] {emit(&mut socket,event).await;}
    }).await;
    let (tx,rx)=mpsc::channel(2);let mut pcm=vec![0;1600];pcm[..3].copy_from_slice(&[1,2,3]);
    tx.send(AsrInput::Frame{sequence:0,pcm16:pcm,padding_samples:1597}).await.unwrap();tx.send(AsrInput::Finish{next_sequence:1}).await.unwrap();
    let origin=Instant::now();let latest=Arc::new(Mutex::new(None));
    let error=run_local(url,rx,CancellationToken::new(),observe_wire(latest.clone()),short_timeouts()).await.unwrap_err();
    assert_eq!(error.code,"asr_incomplete");let wire=latest.lock().unwrap().clone().unwrap();
    assert!(wire.terminated);assert_eq!(wire.dequeued,AudioCounts{frames:1,real_samples:3,padding_samples:1597});
    assert_eq!(wire.socket_written,wire.dequeued);assert_eq!(wire.finish_expected_frames,Some(1));
    assert!(wire.last_frame_written_at.is_some()&&wire.finish_written_at.is_some()&&wire.session_finished_received_at.is_some());
    assert!(wire.last_frame_written_at<=wire.finish_written_at);assert!(wire.finish_written_at<=wire.session_finished_received_at);
    assert_eq!((wire.pending_items,wire.final_items),(1,1));
    let partial=wire.event_tail.iter().find(|event|event.kind==AsrEventKind::Partial).unwrap();
    let final_event=wire.event_tail.iter().find(|event|event.kind==AsrEventKind::Final).unwrap();
    assert_ne!(partial.item_ordinal,final_event.item_ordinal);
    let json=serde_json::to_string(&wire.relative_to(origin)).unwrap();
    for excluded in ["private","Bearer","transcript","payload","pcm16","audio"] {assert!(!json.contains(excluded),"leaked {excluded}");}
    server.await.unwrap();
}
#[tokio::test]
async fn rejected_finish_records_queue_receipt_but_never_claims_a_socket_write() {
    let (url,server)=server(|mut socket|async move{
        receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;
        assert_eq!(receive(&mut socket).await["type"],"input_audio_buffer.append");
        if let Some(Ok(Message::Text(_)))=socket.next().await {panic!("invalid Finish was sent");}
    }).await;
    let (tx,rx)=mpsc::channel(2);tx.send(AsrInput::Frame{sequence:0,pcm16:vec![1;1600],padding_samples:0}).await.unwrap();
    tx.send(AsrInput::Finish{next_sequence:2}).await.unwrap();let latest=Arc::new(Mutex::new(None));
    assert_eq!(run_local(url,rx,CancellationToken::new(),observe_wire(latest.clone()),short_timeouts()).await.unwrap_err().code,"audio_incomplete");
    let wire=latest.lock().unwrap().clone().unwrap();assert!(wire.terminated);assert_eq!(wire.socket_written.frames,1);
    assert_eq!(wire.finish_expected_frames,Some(2));assert!(wire.finish_dequeued_at.is_some());assert!(wire.finish_written_at.is_none());
    assert!(wire.session_finished_received_at.is_none());server.await.unwrap();
}
#[tokio::test]
async fn cancellation_before_finish_send_preserves_unwritten_marker_and_terminal_metadata() {
    let (url,server)=server(|mut socket|async move{
        receive(&mut socket).await;emit(&mut socket,json!({"type":"session.updated"})).await;
        if let Some(Ok(Message::Text(_)))=socket.next().await {panic!("cancelled Finish was sent");}
    }).await;
    let cancel=CancellationToken::new();let callback_cancel=cancel.clone();let latest=Arc::new(Mutex::new(None));let observed=latest.clone();
    let callback=Arc::new(move|progress|if let AsrProgress::Diagnostics(metadata)=progress{
        if metadata.finish_dequeued_at.is_some(){callback_cancel.cancel();}*observed.lock().unwrap()=Some(metadata);
    });
    let (tx,rx)=mpsc::channel(1);tx.send(AsrInput::Finish{next_sequence:0}).await.unwrap();
    assert_eq!(run_local(url,rx,cancel,callback,short_timeouts()).await.unwrap_err().code,"cancelled");
    let wire=latest.lock().unwrap().clone().unwrap();assert!(wire.terminated);assert!(wire.finish_dequeued_at.is_some());
    assert!(wire.finish_written_at.is_none());assert_eq!(wire.socket_written.frames,0);server.await.unwrap();
}
#[test]
fn wire_event_history_is_bounded_and_unknown_wire_strings_are_not_retained() {
    let latest=Arc::new(Mutex::new(None));let mut diagnostics=WireDiagnostics::new(observe_wire(latest.clone()));
    let assembler=Assembler::default();let value=json!({"type":"private custom event","body":"secret"});
    for _ in 0..100 {diagnostics.event(AsrEventKind::classify(&value),Some(&value),&assembler);}
    assert_eq!(diagnostics.metadata.event_tail.len(),ASR_EVENT_TAIL);
    assert_eq!(diagnostics.metadata.event_tail.front().unwrap().sequence,69);
    for (index,kind) in AsrEventKind::ALL.into_iter().enumerate(){assert_eq!(kind as usize,index);}
    drop(diagnostics);let wire=latest.lock().unwrap().clone().unwrap();assert!(wire.terminated);
    assert_eq!(wire.observed_events,100);assert_eq!(wire.event_counts[AsrEventKind::Unknown as usize],100);
}

#[test]
fn dictionary_diagnostics_bind_frozen_version_without_words_or_effectiveness_claims() {
    let latest=Arc::new(Mutex::new(None)); let mut diagnostics=WireDiagnostics::new(observe_wire(latest.clone()));
    let dictionary=crate::core::DictionarySnapshot { version:7, entries:vec![crate::core::DictionaryEntry {
        id:"private-id".into(),term:"PRIVATE_PERSONAL_TERM".into(),created_at:String::new(),updated_at:String::new() }] };
    diagnostics.dictionary(&ProviderConfig::default(),&dictionary,0,1).unwrap();
    let planned=diagnostics.metadata.relative_to(Instant::now()).dictionary.unwrap();
    assert_eq!(planned.version,7); assert_eq!(planned.entry_count,1); assert!(!planned.socket_written);
    diagnostics.dictionary_written();
    let written=diagnostics.metadata.relative_to(Instant::now()).dictionary.unwrap();
    assert!(written.socket_written); assert!(!written.effectiveness_verified);
    let wire=serde_json::to_string(&written).unwrap();
    assert!(!wire.contains("PRIVATE_PERSONAL_TERM")); assert!(!wire.contains("private-id"));
}
