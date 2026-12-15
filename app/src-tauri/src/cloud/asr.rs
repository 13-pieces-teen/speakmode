//! Qwen wire adapter: final order is based on capture metadata/previous-item chain,
//! never on completion arrival. Partial revisions are for display only.
use super::{CloudError, asr_endpoint};
use crate::core::{DictionarySnapshot, ProviderConfig, SourceItem};
use base64::{display::Base64Display, engine::general_purpose::STANDARD};
#[cfg(test)]
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap, VecDeque}, sync::Arc, time::{Duration, Instant}};
use tokio::sync::mpsc;
use tokio_tungstenite::{connect_async_with_config, tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig}};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
// Audio frames and session.finish are latency-sensitive small writes. Keep the
// ordered frame/finish protocol while avoiding TCP's small-packet coalescing.
pub(super) const DISABLE_NAGLE:bool=true;
const MAX_FRAME_SAMPLES: usize = 1_600;

#[derive(Debug)]
pub enum AsrInput {
    Frame { sequence:u64, pcm16:Vec<i16>, padding_samples:usize },
    /// Number of frames emitted by capture after its cutoff/drain boundary.
    /// Counting the receiver's own frames alone cannot detect a dropped tail.
    Finish { next_sequence:u64 },
}

#[derive(Default)]
pub(super) struct AudioSequence { next:u64, padded_tail:bool, pub(super) real_samples:u64 }
impl AudioSequence {
    pub(super) fn frame(&mut self,sequence:u64,pcm:&[i16],padding:usize)->Result<(),CloudError> {
        if pcm.is_empty() || pcm.len()>MAX_FRAME_SAMPLES {
            return Err(CloudError::new("audio_frame_limit","asr","音频帧为空或超过100毫秒限制"));
        }
        if self.padded_tail || sequence!=self.next || padding>=pcm.len()
            || (padding>0 && (pcm.len()!=MAX_FRAME_SAMPLES || pcm[pcm.len()-padding..].iter().any(|sample|*sample!=0))) {
            return Err(CloudError::new("audio_incomplete","audio","音频帧顺序或尾帧无效，不能确认完整录音"));
        }
        let real_samples=self.real_samples+(pcm.len()-padding) as u64;
        if real_samples>16_000*600 {
            return Err(CloudError::new("audio_frame_limit","audio","本次录音超过10分钟限制"));
        }
        self.next=self.next.checked_add(1).ok_or_else(||CloudError::new("audio_incomplete","audio","音频帧计数无效"))?;
        self.real_samples=real_samples;
        self.padded_tail=padding>0;
        Ok(())
    }
    pub(super) fn finish(&self,next_sequence:u64)->Result<(),CloudError> {
        if next_sequence!=self.next {
            return Err(CloudError::new("audio_incomplete","audio","音频尾帧尚未收齐，不能结束识别"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all="camelCase")]
pub struct CaptionItem { pub id:String, pub text:String, pub revision:u64, #[serde(rename="final")] pub is_final:bool, pub capture_order:u64 }
#[derive(Debug,Clone)]
pub enum AsrProgress { Configured, Caption(Vec<CaptionItem>), SpeechStart, Diagnostics(AsrTelemetry) }

/// A synchronous, in-process shortcut for the engine that already owns the last
/// snapshot. A missing base or changed order falls back to a complete snapshot.
/// External observers (including voice_lab) continue to receive full captions.
pub(crate) struct CaptionPatch {
    pub(crate) total: usize,
    pub(crate) row: CaptionItem,
}
pub(crate) type PatchSink<'a> = Option<&'a (dyn Fn(CaptionPatch) -> bool + Sync)>;

impl CaptionPatch {
    pub(crate) fn apply(self, rows: &mut Vec<CaptionItem>) -> Option<usize> {
        if self.total == rows.len() + 1 && self.row.revision == 1
            && rows.last().is_none_or(|last| last.capture_order < self.row.capture_order)
        {
            rows.push(self.row);
            return Some(rows.len() - 1);
        }
        if self.total != rows.len() { return None; }
        // Task-streaming sentence IDs may have gaps while results are pending.
        let index = rows.binary_search_by_key(&self.row.capture_order, |row| row.capture_order).ok()?;
        let old = &rows[index];
        if old.id != self.row.id || old.is_final || old.revision.checked_add(1) != Some(self.row.revision) {
            return None;
        }
        rows[index] = self.row;
        Some(index)
    }
}

/// Counts describe client-side boundaries, never provider acknowledgement.
#[derive(Debug,Clone,Copy,Default,PartialEq,Eq,Serialize)]
#[serde(rename_all="camelCase")]
pub struct AudioCounts { pub frames:u64, pub real_samples:u64, pub padding_samples:u64 }
impl AudioCounts {
    pub fn add_frame(&mut self,real_samples:usize,padding_samples:usize) {
        self.frames=self.frames.saturating_add(1);
        self.real_samples=self.real_samples.saturating_add(real_samples as u64);
        self.padding_samples=self.padding_samples.saturating_add(padding_samples as u64);
    }
}
impl AsrInput {
    pub fn frame_counts(&self)->Option<(usize,usize)> {
        match self { Self::Frame{pcm16,padding_samples,..}=>{
            let padding=(*padding_samples).min(pcm16.len());Some((pcm16.len()-padding,padding))
        },Self::Finish{..}=>None }
    }
}

pub const ASR_EVENT_TAIL:usize=32;
pub const ASR_EVENT_KINDS:usize=14;
/// Provider strings and item IDs are deliberately not retained in diagnostics.
#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize)]
#[serde(rename_all="camelCase")]
pub enum AsrEventKind { SessionCreated,SessionUpdated,SpeechStarted,SpeechStopped,Committed,
    ItemCreated,Partial,Final,SessionFinished,ServiceError,TranscriptionFailed,Unknown,MissingType,InvalidJson }
impl AsrEventKind {
    pub const ALL:[Self;ASR_EVENT_KINDS]=[Self::SessionCreated,Self::SessionUpdated,Self::SpeechStarted,
        Self::SpeechStopped,Self::Committed,Self::ItemCreated,Self::Partial,Self::Final,Self::SessionFinished,
        Self::ServiceError,Self::TranscriptionFailed,Self::Unknown,Self::MissingType,Self::InvalidJson];
    fn classify(value:&Value)->Self {
        match value["type"].as_str() {
            Some("session.created")=>Self::SessionCreated,Some("session.updated")=>Self::SessionUpdated,
            Some("input_audio_buffer.speech_started")=>Self::SpeechStarted,Some("input_audio_buffer.speech_stopped")=>Self::SpeechStopped,
            Some("input_audio_buffer.committed")=>Self::Committed,Some("conversation.item.created")=>Self::ItemCreated,
            Some("conversation.item.input_audio_transcription.text")=>Self::Partial,
            Some("conversation.item.input_audio_transcription.completed")=>Self::Final,
            Some("session.finished")=>Self::SessionFinished,Some("error")=>Self::ServiceError,
            Some("conversation.item.input_audio_transcription.failed")=>Self::TranscriptionFailed,
            Some(_)=>Self::Unknown,None=>Self::MissingType,
        }
    }
}
#[derive(Debug,Clone)]
pub struct AsrWireEvent {
    pub sequence:u64,pub kind:AsrEventKind,pub received_at:Instant,
    pub item_ordinal:Option<u64>,pub previous_item_ordinal:Option<u64>,
    pub pending_items:usize,pub final_items:usize,
}
#[derive(Debug,Clone,Default)]
pub struct AsrTelemetry {
    pub dictionary: Option<DictionaryTelemetry>,
    pub dequeued:AudioCounts,pub socket_written:AudioCounts,
    pub last_frame_written_at:Option<Instant>,pub finish_dequeued_at:Option<Instant>,
    pub finish_expected_frames:Option<u64>,pub finish_written_at:Option<Instant>,
    pub session_finished_received_at:Option<Instant>,pub pending_items:usize,pub final_items:usize,
    pub observed_events:u64,pub event_counts:[u64;ASR_EVENT_KINDS],pub event_tail:VecDeque<AsrWireEvent>,
    pub terminated:bool,
}
#[derive(Debug,Clone,Serialize)]
#[serde(rename_all="camelCase")]
pub struct AsrEventCount { pub kind:AsrEventKind,pub count:u64 }
#[derive(Debug,Clone,Serialize)]
#[serde(rename_all="camelCase")]
pub struct AsrEventView {
    pub sequence:u64,pub kind:AsrEventKind,pub offset_ms:Option<f64>,
    pub item_ordinal:Option<u64>,pub previous_item_ordinal:Option<u64>,pub pending_items:usize,pub final_items:usize,
}
#[derive(Debug,Clone,Default,Serialize)]
#[serde(rename_all="camelCase")]
pub struct AsrTelemetryView {
    pub dictionary: Option<DictionaryTelemetry>,
    pub dequeued:AudioCounts,pub socket_written:AudioCounts,pub last_frame_written_ms:Option<f64>,
    pub finish_dequeued_ms:Option<f64>,pub finish_expected_frames:Option<u64>,pub finish_written_ms:Option<f64>,
    pub session_finished_received_ms:Option<f64>,pub pending_items:usize,pub final_items:usize,
    pub observed_events:u64,pub event_counts:Vec<AsrEventCount>,pub event_tail:Vec<AsrEventView>,pub terminated:bool,
}
impl AsrTelemetry {
    pub fn relative_to(&self,origin:Instant)->AsrTelemetryView {
        let offset=|at:Instant|at.checked_duration_since(origin).map(|time|time.as_secs_f64()*1000.0);
        AsrTelemetryView{dictionary:self.dictionary.clone(),dequeued:self.dequeued,socket_written:self.socket_written,
            last_frame_written_ms:self.last_frame_written_at.and_then(offset),finish_dequeued_ms:self.finish_dequeued_at.and_then(offset),
            finish_expected_frames:self.finish_expected_frames,finish_written_ms:self.finish_written_at.and_then(offset),
            session_finished_received_ms:self.session_finished_received_at.and_then(offset),pending_items:self.pending_items,final_items:self.final_items,
            observed_events:self.observed_events,event_counts:AsrEventKind::ALL.into_iter().enumerate()
                .filter_map(|(index,kind)|(self.event_counts[index]>0).then_some(AsrEventCount{kind,count:self.event_counts[index]})).collect(),
            event_tail:self.event_tail.iter().rev().take(ASR_EVENT_TAIL).collect::<Vec<_>>().into_iter().rev()
                .map(|event|AsrEventView{sequence:event.sequence,kind:event.kind,offset_ms:offset(event.received_at),
                    item_ordinal:event.item_ordinal,previous_item_ordinal:event.previous_item_ordinal,
                    pending_items:event.pending_items,final_items:event.final_items}).collect(),terminated:self.terminated}
    }
}
pub(super) struct WireDiagnostics { pub(super) metadata:AsrTelemetry, callback:Arc<dyn Fn(AsrProgress)+Send+Sync> }
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all="camelCase")]
pub struct DictionaryTelemetry {
    pub version: u64, pub entry_count: usize, pub vocabulary_count: usize, pub context_chunks: usize,
    pub support: super::models::DictionarySupport, pub socket_written: bool, pub effectiveness_verified: bool,
}
impl WireDiagnostics {
    pub(super) fn dictionary(&mut self, config:&ProviderConfig, dictionary:&DictionarySnapshot, vocabulary_count:usize, context_chunks:usize) -> Result<(),CloudError> {
        self.metadata.dictionary = Some(DictionaryTelemetry { version:dictionary.version, entry_count:dictionary.entries.len(),
            vocabulary_count, context_chunks, support:super::models::validate_asr_adapter(config)?.dictionary_support,
            socket_written:false, effectiveness_verified:false });
        self.publish(); Ok(())
    }
    pub(super) fn dictionary_written(&mut self) {
        if let Some(value) = &mut self.metadata.dictionary { value.socket_written = true; }
        self.publish();
    }
    pub(super) fn new(callback:Arc<dyn Fn(AsrProgress)+Send+Sync>)->Self { Self{metadata:AsrTelemetry::default(),callback} }
    pub(super) fn publish(&self) { (self.callback)(AsrProgress::Diagnostics(self.metadata.clone())); }
    fn event(&mut self,kind:AsrEventKind,value:Option<&Value>,assembler:&Assembler) {
        let final_items=assembler.stats.finalized;
        let item=value.and_then(|value|value["item_id"].as_str().or_else(||value.pointer("/item/id").and_then(Value::as_str)))
            .and_then(|id|assembler.items.get(id));
        let previous=item.and_then(|item|item.previous.as_deref()).and_then(|id|assembler.items.get(id));
        self.event_summary(kind,assembler.items.len()-final_items,final_items,item.map(|item|item.seen),previous.map(|item|item.seen));
    }
    /// Both protocols publish the same bounded, content-free event vocabulary.
    pub(super) fn event_summary(&mut self,kind:AsrEventKind,pending_items:usize,final_items:usize,item_ordinal:Option<u64>,previous_item_ordinal:Option<u64>) {
        let at=Instant::now();self.metadata.observed_events=self.metadata.observed_events.saturating_add(1);
        self.metadata.event_counts[kind as usize]=self.metadata.event_counts[kind as usize].saturating_add(1);
        if kind==AsrEventKind::SessionFinished {self.metadata.session_finished_received_at.get_or_insert(at);}
        self.metadata.final_items=final_items;
        self.metadata.pending_items=pending_items;
        if self.metadata.event_tail.len()==ASR_EVENT_TAIL {self.metadata.event_tail.pop_front();}
        self.metadata.event_tail.push_back(AsrWireEvent{sequence:self.metadata.observed_events,kind,received_at:at,
            item_ordinal,previous_item_ordinal,
            pending_items:self.metadata.pending_items,final_items:self.metadata.final_items});self.publish();
    }
}
impl Drop for WireDiagnostics {
    fn drop(&mut self) { self.metadata.terminated=true;self.publish(); }
}

/// Both streaming protocols revise only unfinished rows. Check the replacement
/// before committing it, without rescanning every previous sentence on each event.
#[derive(Default)]
pub(super) struct CaptionStats {
    chars: usize,
    pub(super) finalized: usize,
}
impl CaptionStats {
    pub(super) fn revise(&mut self, current: &mut String, text: &str, stash: &str, finalize: bool) -> Result<bool, CloudError> {
        if text.len() + stash.len() > 240_000 {
            return Err(CloudError::new("asr_limit","asr","识别段落超过容量限制"));
        }
        let changed = current.strip_prefix(text) != Some(stash);
        if changed {
            let chars = self.chars - current.chars().count() + text.chars().count() + stash.chars().count();
            if chars > 80_000 {
                return Err(CloudError::new("asr_limit","asr","识别字幕超过容量限制"));
            }
            *current = format!("{text}{stash}");
            self.chars = chars;
        }
        if finalize { self.finalized += 1; }
        Ok(changed || finalize)
    }
}

#[derive(Default,Debug)]
struct Item {
    text:String, finalized:bool, revision:u64,
    previous:Option<String>, predecessor_known:bool,
    start_ms:Option<u64>, end_ms:Option<u64>, seen:u64,
}
impl Item {
    fn caption(&self, attempt: &str, id: &str, capture_order: u64) -> CaptionItem {
        CaptionItem {
            id: format!("{attempt}:{id}"), text: self.text.clone(),
            revision: self.revision, is_final: self.finalized, capture_order,
        }
    }
}
#[derive(Default)]
pub struct Assembler {
    items: BTreeMap<String, Item>,
    stats: CaptionStats,
    finished: bool,
    // Indexed by immutable first-seen ordinal. Never consulted by finish().
    display_positions: Vec<u64>,
    // Only a completely verified predecessor chain can be extended in place.
    // The last provisional row (timestamp order) is not a chain certificate.
    display_chain_tail: Option<String>,
}

impl Assembler {
    pub fn ingest(&mut self,event:&Value)->Result<bool,CloudError> {
        let kind=event["type"].as_str().ok_or_else(||CloudError::new("invalid_asr_event","asr","语音识别事件缺少类型"))?;
        if self.finished {
            if kind=="session.finished" {return Ok(false);}
            return Err(CloudError::new("late_asr_event","asr","识别已经结束，忽略迟到事件"));
        }
        let mut changed=false;
        match kind {
            "session.finished" => { self.finished=true; return Ok(false); }
            "error" | "conversation.item.input_audio_transcription.failed" => return Err(CloudError::new("asr_service_error","asr","语音服务返回错误，请检查 Key、地域、模型权限或额度")),
            "input_audio_buffer.speech_started" | "input_audio_buffer.speech_stopped" | "input_audio_buffer.committed" | "conversation.item.created" | "conversation.item.input_audio_transcription.text" | "conversation.item.input_audio_transcription.completed" => {
                let id=event["item_id"].as_str().or_else(||event.pointer("/item/id").and_then(Value::as_str)).ok_or_else(||CloudError::new("missing_item_id","asr","语音事件缺少句子身份，保留已有字幕"))?;
                if id.is_empty() || id.len()>128 || id.chars().any(char::is_control) {return Err(CloudError::new("invalid_item_id","asr","语音事件句子身份无效"));}
                let seen = self.items.len() as u64;
                if seen>=500 && !self.items.contains_key(id) {return Err(CloudError::new("asr_limit","asr","单次识别分段过多，请结束后重新口述"));}
                let item=self.items.entry(id.to_owned()).or_insert_with(||Item {seen,..Default::default()});
                // Order metadata can arrive after the last text revision.
                // Re-evaluate the displayed sequence without revising the text.
                let old_order = (item.predecessor_known, item.start_ms);
                if event.get("previous_item_id").is_some() {
                    let previous=match &event["previous_item_id"] {
                        Value::Null=>None,
                        Value::String(value) if value.is_empty()=>None,
                        Value::String(value) if value.len()<=128 && !value.chars().any(char::is_control)=>Some(value.clone()),
                        _=>return Err(CloudError::new("invalid_order","asr","识别段落前序身份无效")),
                    };
                    if item.predecessor_known && item.previous!=previous { return Err(CloudError::new("conflicting_order","asr","识别段落顺序冲突")); }
                    item.previous=previous; item.predecessor_known=true;
                }
                match kind {
                    "input_audio_buffer.speech_started" => set_time(&mut item.start_ms,event.get("audio_start_ms"))?,
                    "input_audio_buffer.speech_stopped" => set_time(&mut item.end_ms,event.get("audio_end_ms"))?,
                    "conversation.item.input_audio_transcription.text" => {
                        if !item.finalized {
                            let text=event["text"].as_str().ok_or_else(||CloudError::new("invalid_asr_event","asr","字幕事件内容无效"))?;
                            let stash=match event.get("stash") {None=>"",Some(Value::String(stash))=>stash.as_str(),_=>return Err(CloudError::new("invalid_asr_event","asr","字幕修订内容无效"))};
                            changed = self.stats.revise(&mut item.text, text, stash, false)?;
                            if changed { item.revision += 1; }
                        }
                    }
                    "conversation.item.input_audio_transcription.completed" => {
                        let text=event["transcript"].as_str().ok_or_else(||CloudError::new("invalid_final","asr","最终识别结果格式无效"))?;
                        if item.finalized {
                            if item.text!=text { return Err(CloudError::new("conflicting_final","asr","重复最终结果不一致，不能自动交付")); }
                        } else {
                            changed = self.stats.revise(&mut item.text, text, "", true)?;
                            item.finalized = true;
                            item.revision += 1;
                        }
                    }
                    _=>{}
                }
                let reordered = old_order != (item.predecessor_known, item.start_ms);
                if item.seen == seen && item.predecessor_known && self.display_chain_tail.is_some()
                    && item.previous == self.display_chain_tail && self.display_positions.len() == seen as usize
                {
                    // A fresh unique ID whose predecessor is the verified last
                    // item can neither branch nor change the previous order.
                    self.display_positions.push(seen);
                    self.display_chain_tail = Some(id.to_owned());
                } else if item.seen == seen || reordered {
                    self.display_positions.clear();
                    self.display_chain_tail = None;
                }
                changed |= item.revision > 0 && reordered;
            }
            _=>{}
        }
        Ok(changed)
    }
    // Index successors once. An ambiguous successor is reported only if
    // reachable from the root, preserving the distinction from a broken chain.
    fn chain(&self) -> Result<Vec<(&String, &Item)>, CloudError> {
        let mut successors = HashMap::with_capacity(self.items.len());
        for (id, item) in &self.items {
            successors.entry(item.previous.as_deref())
                .and_modify(|row| *row = None)
                .or_insert(Some((id, item)));
        }
        let mut ordered = Vec::with_capacity(self.items.len());
        let mut predecessor = None;
        while let Some(next) = successors.remove(&predecessor) {
            let Some((id, item)) = next else {
                return Err(CloudError::new("ambiguous_order","asr","识别段落顺序不唯一"));
            };
            ordered.push((id, item));
            predecessor = Some(id.as_str());
        }
        if ordered.len() != self.items.len() {
            return Err(CloudError::new("missing_predecessor","asr","识别缺段或顺序循环，保留已有字幕"));
        }
        Ok(ordered)
    }

    fn display_order(&self) -> (Vec<(&String, &Item)>, Option<&String>) {
        if self.items.values().all(|item| item.predecessor_known) {
            if let Ok(rows) = self.chain() {
                let tail = rows.last().map(|(id, _)| *id);
                return (rows, tail);
            }
        }
        let mut rows = self.items.iter().collect::<Vec<_>>();
        rows.sort_by_key(|(_,i)| (i.start_ms.unwrap_or(u64::MAX), i.seen));
        (rows, None)
    }
    pub fn captions(&self,attempt:&str)->Vec<CaptionItem> {
        self.display_order().0.into_iter().enumerate()
            .map(|(n, (id, row))| row.caption(attempt, id, n as u64)).collect()
    }
    fn publish_captions(&mut self, attempt: &str, event: &Value, patches: PatchSink<'_>, callback: &dyn Fn(AsrProgress)) {
        let Some(patch) = patches else {
            return callback(AsrProgress::Caption(self.captions(attempt)));
        };
        // The index survives text revisions and proven tail appends. Late
        // order changes invalidate it even if the event has no text.
        if self.display_positions.len() == self.items.len() {
            let id = event["item_id"].as_str().or_else(|| event.pointer("/item/id").and_then(Value::as_str));
            if let Some((id, item)) = id.and_then(|id| self.items.get_key_value(id)) {
                let row = item.caption(attempt, id, self.display_positions[item.seen as usize]);
                if patch(CaptionPatch { total: self.items.len(), row }) { return; }
            }
        }
        let mut positions = std::mem::take(&mut self.display_positions);
        positions.resize(self.items.len(), 0);
        let (order, tail) = self.display_order();
        let tail = tail.cloned();
        let rows = order.into_iter().enumerate().map(|(index, (id, item))| {
            positions[item.seen as usize] = index as u64;
            item.caption(attempt, id, index as u64)
        }).collect();
        self.display_positions = positions;
        self.display_chain_tail = tail;
        callback(AsrProgress::Caption(rows));
    }
    pub fn finish(&self,attempt:&str)->Result<Vec<SourceItem>,CloudError> {
        if !self.finished || self.items.values().any(|i|!i.finalized) {
            return Err(CloudError::new("asr_incomplete","asr","尚未收齐所有最终识别段落，可复制已有字幕"));
        }
        if self.items.is_empty() { return Ok(Vec::new()); }
        // Timestamps must not hide an explicitly reported missing/cyclic predecessor.
        for (item_id,item) in &self.items {
            if let Some(previous)=&item.previous {
                if previous==item_id || !self.items.contains_key(previous) {return Err(CloudError::new("missing_predecessor","asr","识别缺段或顺序循环，保留已有字幕"));}
            }
            if item.start_ms.zip(item.end_ms).is_some_and(|(start,end)|start>end) {return Err(CloudError::new("invalid_order","asr","识别段落时间范围无效"));}
        }
        let mut ordered: Vec<_>;
        if self.items.values().all(|i|i.start_ms.is_some()) {
            ordered=self.items.iter().collect();
            ordered.sort_by_key(|(_,i)|i.start_ms.unwrap());
            if ordered.windows(2).any(|w|w[0].1.start_ms==w[1].1.start_ms) {
                return Err(CloudError::new("ambiguous_order","asr","识别段落时间冲突"));
            }
            for (index,(_,item)) in ordered.iter().enumerate() {
                if item.predecessor_known {
                    let previous=index.checked_sub(1).map(|previous|ordered[previous].0.as_str());
                    if item.previous.as_deref()!=previous {return Err(CloudError::new("conflicting_order","asr","识别时间与前序链不一致"));}
                }
            }
        } else if self.items.len()==1 && !self.items.values().next().unwrap().predecessor_known {
            ordered=self.items.iter().collect();
        } else {
            if self.items.values().any(|i|!i.predecessor_known) { return Err(CloudError::new("unknown_order","asr","缺少识别段落顺序，不能自动整理")); }
            ordered = self.chain()?;
            // Some providers omit speech_started for individual items. A
            // missing timestamp must not hide a contradiction between the
            // remaining known starts and the explicit predecessor chain.
            let mut previous_start = None;
            for start in ordered.iter().filter_map(|(_, row)| row.start_ms) {
                if previous_start == Some(start) {
                    return Err(CloudError::new("ambiguous_order","asr","识别段落时间冲突"));
                }
                if previous_start.is_some_and(|previous| previous > start) {
                    return Err(CloudError::new("conflicting_order","asr","识别时间与前序链不一致"));
                }
                previous_start = Some(start);
            }
        }
        let rows=ordered.into_iter().enumerate().filter_map(|(n,(id,i))| {
            let text=&i.text;
            (!text.trim().is_empty()).then(||SourceItem{id:format!("{attempt}:{id}"),provider_item_id:id.clone(),capture_order:n as u64,text:text.clone(),is_final:true,start_ms:i.start_ms,end_ms:i.end_ms})
        }).collect::<Vec<_>>();
        if rows.iter().map(|i|i.text.chars().count()).sum::<usize>()>80_000 { return Err(CloudError::new("asr_limit","asr","识别结果超过容量限制")); }
        Ok(rows)
    }
}

fn event(kind:&str)->Value { json!({"type":kind,"event_id":Uuid::new_v4().to_string()}) }

/// Write the encoded chunks directly into serde_json's output instead of
/// materializing the complete base64 string and copying it into a JSON value.
pub(super) fn serialize_audio<S: serde::Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(&Base64Display::new(bytes, &STANDARD))
}

fn append_audio(pcm: &[i16]) -> Result<String, CloudError> {
    #[derive(Serialize)]
    struct Append<'a> {
        #[serde(rename = "type")]
        kind: &'static str,
        event_id: Uuid,
        #[serde(serialize_with = "serialize_audio")]
        audio: &'a [u8],
    }
    // AudioSequence has already bounded each message to 100 ms at 16 kHz.
    let mut bytes = [0; MAX_FRAME_SAMPLES * 2];
    let audio = &mut bytes[..pcm.len() * 2];
    for (sample, pair) in pcm.iter().zip(audio.chunks_exact_mut(2)) {
        pair.copy_from_slice(&sample.to_le_bytes());
    }
    serde_json::to_string(&Append {
        kind: "input_audio_buffer.append", event_id: Uuid::new_v4(), audio,
    }).map_err(|_| CloudError::new("asr_send_failed", "asr", "语音数据编码失败"))
}

fn session_update(language:&str,dictionary:&DictionarySnapshot)->Result<Value,CloudError> {
    // Validate again at the adapter boundary, before opening a provider socket.
    crate::core::store::validate_dictionary(dictionary).map_err(|_|CloudError::new("dictionary_invalid","configuration","个人词典无效或超过识别上下文容量，请在词典页检查"))?;
    let mut update=event("session.update");
    update["session"]=json!({"input_audio_format":"pcm","sample_rate":16000,"turn_detection":{"type":"server_vad","threshold":0.0,"silence_duration_ms":400},"input_audio_transcription":{}});
    if language=="zh" || language=="en" {update["session"]["input_audio_transcription"]["language"]=json!(language);}
    if let Some(context)=dictionary.asr_context() {update["session"]["input_audio_transcription"]["corpus"]=json!({"text":context});}
    Ok(update)
}

pub async fn run(config:ProviderConfig, secret:String, language:String, dictionary:DictionarySnapshot, attempt:String, audio:mpsc::Receiver<AsrInput>, cancel:CancellationToken, callback:Arc<dyn Fn(AsrProgress)+Send+Sync>)->Result<Vec<SourceItem>,CloudError> {
    run_with_updates(config, secret, language, dictionary, attempt, audio, cancel, callback, None).await
}

pub(crate) async fn run_with_updates(config:ProviderConfig, secret:String, language:String, dictionary:DictionarySnapshot, attempt:String, audio:mpsc::Receiver<AsrInput>, cancel:CancellationToken, callback:Arc<dyn Fn(AsrProgress)+Send+Sync>, patches:PatchSink<'_>)->Result<Vec<SourceItem>,CloudError> {
    let url=asr_endpoint(&config)?;
    if super::models::validate_recognition(&config,&language)?.protocol==super::models::AsrProtocol::GoogleTranscription {
        return super::asr_google::run_at(config,secret,language,dictionary,attempt,audio,cancel,callback,url,Duration::from_secs(45)).await;
    }
    if super::models::validate_recognition(&config,&language)?.protocol==super::models::AsrProtocol::TaskStreaming {
        return super::asr_task::run_at(config,secret,language,dictionary,attempt,audio,cancel,callback,url,Timeouts::default(),patches).await;
    }
    run_at(config,secret,language,dictionary,attempt,audio,cancel,callback,url,Timeouts::default(),patches).await
}

#[derive(Clone,Copy)]
pub(super) struct Timeouts { pub(super) establishment:Duration,pub(super) send:Duration,pub(super) finish:Duration }
impl Default for Timeouts {fn default()->Self {Self{establishment:Duration::from_secs(10),send:Duration::from_secs(5),finish:Duration::from_secs(15)}}}

// Private transport seam: only run() can select a production URL; localhost injection lives in tests.
async fn run_at(config:ProviderConfig, secret:String, language:String, dictionary:DictionarySnapshot, attempt:String, mut audio:mpsc::Receiver<AsrInput>, cancel:CancellationToken, callback:Arc<dyn Fn(AsrProgress)+Send+Sync>, url:String, timeouts:Timeouts, patches:PatchSink<'_>)->Result<Vec<SourceItem>,CloudError> {
    super::models::validate_recognition(&config,&language)?;
    let mut diagnostics=WireDiagnostics::new(Arc::clone(&callback));
    let update=session_update(&language,&dictionary)?;
    diagnostics.dictionary(&config, &dictionary, 0, usize::from(!dictionary.entries.is_empty()))?;
    let connect_deadline=tokio::time::Instant::now()+timeouts.establishment;
    let request=authorized_request(&url,&secret,config.workspace.as_deref())?;
    let mut ws_config=WebSocketConfig::default();
    ws_config.max_message_size=Some(1024*1024); ws_config.max_frame_size=Some(1024*1024);
    let connect=connect_async_with_config(request,Some(ws_config),DISABLE_NAGLE);
    let (mut socket,_)=tokio::select! {biased;
        _=cancel.cancelled()=>return Err(CloudError::new("cancelled","asr","已取消识别")),
        r=tokio::time::timeout_at(connect_deadline,connect)=>r.map_err(|_|CloudError::new("asr_connect_timeout","asr","语音服务连接超时"))?.map_err(|_|CloudError::new("asr_connect_failed","asr","语音服务连接失败，请检查地域与 Key"))?,
    };
    send_message(&mut socket,Message::Text(update.to_string()),&cancel,connect_deadline.min(tokio::time::Instant::now()+timeouts.send)).await?;
    diagnostics.dictionary_written();
    let mut assembler=Assembler::default();
    let mut audio_sequence=AudioSequence::default();
    let mut configured=false;
    let mut finishing=false;
    let mut finish_deadline=None;
    loop {
        let deadline=finish_deadline.unwrap_or(connect_deadline);
        if cancel.is_cancelled(){return Err(cancelled());}
        if (!configured||finishing)&&tokio::time::Instant::now()>=deadline {return Err(if finishing {CloudError::new("asr_finish_timeout","asr","语音服务未完成最终确认，保留已有字幕")} else {CloudError::new("asr_config_timeout","asr","语音服务未确认配置，已停止录音")});}
        tokio::select! {
            _=cancel.cancelled()=>return Err(cancelled()),
            _=tokio::time::sleep_until(deadline), if !configured || finishing=>return Err(if finishing {CloudError::new("asr_finish_timeout","asr","语音服务未完成最终确认，保留已有字幕")} else {CloudError::new("asr_config_timeout","asr","语音服务未确认配置，已停止录音")}),
            incoming=socket.next()=>{
                let message=incoming.ok_or_else(||CloudError::new("asr_disconnected","asr","语音服务提前断开，结果不完整"))?.map_err(|_|CloudError::new("asr_disconnected","asr","语音连接中断"))?;
                match message {
                    Message::Text(text)=>{
                        let value:Value=match serde_json::from_str(&text) {
                            Ok(value)=>value,Err(_)=>{diagnostics.event(AsrEventKind::InvalidJson,None,&assembler);
                                return Err(CloudError::new("invalid_asr_event","asr","语音事件无法解析"));}
                        };
                        if cancel.is_cancelled(){return Err(cancelled());}
                        let kind=AsrEventKind::classify(&value);
                        match value["type"].as_str() {
                            Some("session.updated") if !configured=>{configured=true;callback(AsrProgress::Configured);},
                            Some("input_audio_buffer.speech_started")=>callback(AsrProgress::SpeechStart),
                            Some("session.finished") if !finishing=>{diagnostics.event(kind,Some(&value),&assembler);
                                return Err(CloudError::new("unexpected_finish","asr","语音服务提前结束，请重新口述"));},
                            _=>{}
                        }
                        let changed=assembler.ingest(&value);
                        diagnostics.event(kind,Some(&value),&assembler);
                        if cancel.is_cancelled() { return Err(cancelled()); }
                        if changed? { assembler.publish_captions(&attempt, &value, patches, callback.as_ref()); }
                        if assembler.finished {if cancel.is_cancelled(){return Err(cancelled());}return assembler.finish(&attempt);}
                    }
                    Message::Ping(data)=>{let send_deadline=if !configured||finishing {deadline.min(tokio::time::Instant::now()+timeouts.send)} else {tokio::time::Instant::now()+timeouts.send};send_message(&mut socket,Message::Pong(data),&cancel,send_deadline).await?;},
                    Message::Close(_)=>return Err(CloudError::new("asr_disconnected","asr","语音服务未完成最终回执")),
                    _=>{}
                }
            },
            frame=audio.recv(), if configured && !finishing=>{
                let mut frame_counts=None;
                let mut finish=false;
                let value=match frame {
                    Some(AsrInput::Frame{sequence,pcm16:pcm,padding_samples})=>{
                        let padding=padding_samples.min(pcm.len());
                        frame_counts=Some((pcm.len()-padding,padding));
                        diagnostics.metadata.dequeued.add_frame(pcm.len()-padding,padding);diagnostics.publish();
                        audio_sequence.frame(sequence,&pcm,padding_samples)?;
                        append_audio(&pcm)?
                    }
                    Some(AsrInput::Finish{next_sequence})=>{
                        diagnostics.metadata.finish_dequeued_at=Some(Instant::now());diagnostics.metadata.finish_expected_frames=Some(next_sequence);diagnostics.publish();
                        audio_sequence.finish(next_sequence)?;finishing=true;finish=true;
                        finish_deadline=Some(tokio::time::Instant::now()+timeouts.finish);event("session.finish").to_string()},
                    None=>return Err(CloudError::new("audio_disconnected","asr","采音队列未正常收尾")),
                };
                send_message(&mut socket,Message::Text(value),&cancel,finish_deadline.unwrap_or(tokio::time::Instant::now()+timeouts.send).min(tokio::time::Instant::now()+timeouts.send)).await?;
                if let Some((real,padding))=frame_counts {diagnostics.metadata.socket_written.add_frame(real,padding);diagnostics.metadata.last_frame_written_at=Some(Instant::now());}
                if finish {diagnostics.metadata.finish_written_at=Some(Instant::now());}
                diagnostics.publish();
            }
        }
    }
}

pub(super) fn cancelled()->CloudError {CloudError::new("cancelled","asr","已取消识别")}
fn set_time(slot:&mut Option<u64>,value:Option<&Value>)->Result<(),CloudError> {
    if let Some(value)=value {
        let time=value.as_u64().ok_or_else(||CloudError::new("invalid_order","asr","识别时间无效"))?;
        if slot.is_some_and(|old|old!=time) {return Err(CloudError::new("conflicting_order","asr","重复识别时间不一致"));}
        *slot=Some(time);
    }
    Ok(())
}
pub(super) async fn send_message(socket:&mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,message:Message,cancel:&CancellationToken,deadline:tokio::time::Instant)->Result<(),CloudError> {
    tokio::select! {biased;
        _=cancel.cancelled()=>Err(cancelled()),
        result=tokio::time::timeout_at(deadline,socket.send(message))=>result.map_err(|_|CloudError::new("asr_send_timeout","asr","语音发送积压，已停止"))?.map_err(|_|CloudError::new("asr_send_failed","asr","语音数据发送失败")),
    }
}

pub(super) fn authorized_request(url:&str,secret:&str,workspace:Option<&str>)->Result<tokio_tungstenite::tungstenite::http::Request<()>,CloudError> {
    let mut request=url.into_client_request().map_err(|_|CloudError::new("invalid_endpoint","configuration","服务地址无效"))?;
    request.headers_mut().insert("Authorization",format!("Bearer {secret}").parse().map_err(|_|CloudError::new("invalid_key","credentials","Key 格式无效"))?);
    if let Some(workspace)=workspace.filter(|s|!s.is_empty()) {
        request.headers_mut().insert("X-DashScope-WorkSpace",workspace.parse().map_err(|_|CloudError::new("invalid_workspace","configuration","业务空间 ID 无效"))?);
    }
    Ok(request)
}

#[cfg(test)]
#[path="asr_protocol_tests.rs"]
mod protocol_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn realtime_transport_enables_nodelay_on_the_actual_socket() {
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url=format!("ws://{}",listener.local_addr().unwrap());
        let server=tokio::spawn(async move{
            for _ in 0..2 {
                let (stream,_)=listener.accept().await.unwrap();
                let mut socket=tokio_tungstenite::accept_async(stream).await.unwrap();
                while socket.next().await.is_some_and(|r|r.is_ok_and(|m|!m.is_close())){}
            }
        });
        for disable in [false,DISABLE_NAGLE] {
            let (mut socket,_)=connect_async_with_config(&url,None,disable).await.unwrap();
            let tokio_tungstenite::MaybeTlsStream::Plain(stream)=socket.get_ref() else{panic!("owned test is plaintext loopback")};
            assert_eq!(stream.nodelay().unwrap(),disable);
            socket.close(None).await.unwrap();
        }
        server.await.unwrap();
    }
    #[test]
    fn partial_revision_does_not_accumulate_and_final_is_immutable() {
        let mut a=Assembler::default();
        a.ingest(&json!({"type":"conversation.item.input_audio_transcription.text","item_id":"1","text":"今天","stash":"应该"})).unwrap();
        a.ingest(&json!({"type":"conversation.item.input_audio_transcription.text","item_id":"1","text":"今天","stash":"不应该发布"})).unwrap();
        assert_eq!(a.captions("attempt")[0].text,"今天不应该发布");
        a.ingest(&json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"1","transcript":"今天不应该发布。"})).unwrap();
        assert!(!a.ingest(&json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"1","transcript":"今天不应该发布。"})).unwrap());
        assert!(a.ingest(&json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"1","transcript":"今天发布。"})).is_err());
    }
    #[test]
    fn final_completion_arrival_does_not_determine_source_order() {
        let mut a=Assembler::default();
        for v in [json!({"type":"input_audio_buffer.committed","item_id":"b","previous_item_id":"a"}),json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"b","transcript":"第二句"}),json!({"type":"input_audio_buffer.committed","item_id":"a","previous_item_id":null}),json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"a","transcript":"第一句"}),json!({"type":"session.finished"})] {a.ingest(&v).unwrap();}
        let rows=a.finish("attempt").unwrap();
        assert_eq!(rows.iter().map(|i|i.text.as_str()).collect::<Vec<_>>(),["第一句","第二句"]);
        assert_eq!(rows[0].id,"attempt:a");
    }
    #[test]
    fn missing_predecessor_or_unfinished_partial_is_not_a_complete_source() {
        let mut a=Assembler::default();
        a.ingest(&json!({"type":"input_audio_buffer.committed","item_id":"b","previous_item_id":"missing"})).unwrap();
        a.ingest(&json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"b","transcript":"第二句"})).unwrap();
        a.ingest(&json!({"type":"session.finished"})).unwrap();
        assert!(a.finish("attempt").is_err());
        let mut a=Assembler::default();
        a.ingest(&json!({"type":"conversation.item.input_audio_transcription.text","item_id":"a","text":"尚未结束","stash":""})).unwrap();
        a.ingest(&json!({"type":"session.finished"})).unwrap();
        assert!(a.finish("attempt").is_err());
    }
}
