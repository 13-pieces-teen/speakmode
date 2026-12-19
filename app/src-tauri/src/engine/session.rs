use super::*;
use crate::cloud::asr::{self,AsrInput,AsrProgress,CaptionItem};
use crate::platform::audio::{AudioEvent,AudioFrame,CaptureHandle,CaptureSummary,CaptureFailureReason,classify_capture_error};
use serde::Serialize;
use std::{sync::atomic::{AtomicBool,Ordering},time::{Duration,Instant}};
use tokio::sync::{mpsc,oneshot,Notify};
use super::diagnostics::{Stage,Origin,TraceHandle,BridgeTelemetry,DiagnosticsRecorder,RewriteOutcome};
#[path="capture_bridge.rs"]
mod capture_bridge;
use capture_bridge::{CaptureOutcome,CaptureSource,FrameLimit};
#[path="retry_audio.rs"]
mod retry_audio;
#[path="recovery.rs"]
mod recovery;
#[path="rewrite_fallback.rs"]
mod rewrite_fallback;
use rewrite_fallback::RewriteWaitPolicy;
#[path="session_delivery.rs"]
mod session_delivery;
#[path="recorder_copy.rs"]
mod recorder_copy;
#[path="app_writing.rs"]
mod app_writing;
use crate::core::writing_context::{InputContext,WritingContext};
use crate::platform::hotkeys::CommandBinding;

#[derive(Debug,Clone,Copy,Serialize,PartialEq,Eq)]
#[serde(rename_all="camelCase")]
pub enum InputContextStatus { Disabled, Pending, Available, Unavailable }

fn stop_capture_failure_reason(error: &platform::PlatformError) -> &'static str {
    match error {
        platform::PlatformError::TargetHigherIntegrity => "targetHigherIntegrity",
        platform::PlatformError::TargetCapture(reason) => reason.delivery_reason(),
        platform::PlatformError::Timeout(_) => platform::TargetCaptureFailure::TargetInspectionTimeout.delivery_reason(),
        _ => "targetUnavailableAtStop",
    }
}

/// The desktop callback is an API boundary. Classify only agreed error codes,
/// never provider strings or the callback's arbitrary message.
fn stop_control_failure(error: ApiError) -> platform::PlatformError {
    use platform::{PlatformError, TargetCaptureFailure};
    let reason = match error.code.as_str() {
        "target_higher_integrity" => return PlatformError::TargetHigherIntegrity,
        "stop_target_changed" | "stop_focus_changed" => TargetCaptureFailure::StopFocusChanged,
        "stop_target_unavailable" | "stop_anchor_unavailable" => TargetCaptureFailure::StopAnchorUnavailable,
        "target_not_editable" => TargetCaptureFailure::TargetNotEditable,
        "target_capability_unsupported" => TargetCaptureFailure::TargetCapabilityUnsupported,
        "window_timeout" | "target_inspection_timeout" => TargetCaptureFailure::TargetInspectionTimeout,
        _ => return PlatformError::Unavailable("stop target coordination unavailable".into()),
    };
    PlatformError::TargetCapture(reason)
}

#[cfg(test)]
#[path="tests.rs"]
mod tests;

#[cfg(test)]
#[path="audio_diagnostics_tests.rs"]
mod audio_diagnostics_tests;

#[cfg(test)]
#[path="dictionary_rewrite_tests.rs"]
mod dictionary_rewrite_tests;

#[cfg(test)]
#[path="retry_asr_experiment_tests.rs"]
mod retry_asr_experiment_tests;

#[cfg(test)]
#[path="quality_foundation_tests.rs"]
mod quality_foundation_tests;

#[cfg(test)]
#[path="provider_engine_tests.rs"]
mod provider_engine_tests;

#[cfg(test)]
#[path="recovery_retention_tests.rs"]
mod recovery_retention_tests;

#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize)]
#[serde(rename_all="camelCase")]
pub enum SessionPhase {Starting,Recording,FinalizingAsr,Rewriting,Ready,Failed,Incomplete,Cancelled}
const RECORDING_LIMIT_MS:u64=600_000;
const RECORDING_WARNING_MS:u64=30_000;
const AUDIO_CACHE_RETENTION:Duration=Duration::from_secs(1800);
fn recording_limit_remaining(duration_ms:u64,limit_ms:u64)->Option<u64>{
    let remaining=limit_ms.saturating_sub(duration_ms);
    (remaining<=RECORDING_WARNING_MS).then_some(remaining)
}
#[derive(Clone,Serialize)]
#[serde(rename_all="camelCase")]
pub struct LiveSession {
    #[serde(skip_serializing_if="Option::is_none")]
    pub onboarding_lesson:Option<OnboardingLesson>,
    pub id:String,pub session_id:String,pub generation:u64,pub state:SessionPhase,
    pub mode_snapshot:ModeSnapshot,pub level:f32,pub partial:String,pub error:Option<String>,
    pub delivery_state:Option<DeliveryState>,pub delivery_failure_reason:Option<String>,pub recoverable_content_id:Option<String>,
    pub pending_commit_id:Option<String>,pub commit_stage:Option<String>,pub worker_released:bool,
    pub asr_attempt_id:Option<String>,pub can_retry_asr:bool,pub can_retry_rewrite:bool,pub can_use_source:bool,pub can_copy_recovery:bool,
    pub source_revision_id:Option<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub recovery_candidate_id:Option<String>,
    pub can_retry_save:bool,pub retry_kind:Option<String>,pub error_code:Option<String>,
    pub recording_limit_remaining_ms:Option<u64>,pub cancel_pending:bool,
    // Only ordered live events may omit an unchanged prefix. Snapshots,
    // commands and retained recoveries always contain the complete transcript.
    #[serde(skip_serializing_if="Option::is_none")]
    pub caption_start:Option<usize>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub retry_audio_progress:Option<retry_audio::ReplayProgress>,
    pub captions:Vec<CaptionItem>,pub capture_ready:bool,pub provider_ready:bool,
    pub caption_render_token:Option<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub rewrite_fallback:Option<RewriteFallbackReason>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub rewrite_recovery:Option<RewriteRecovery>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub writing_scene:Option<AppWritingScene>,
    pub input_context_status:InputContextStatus,
    pub writing_language:DraftLanguage,
    pub processing_stage:Option<&'static str>,
}
#[derive(Clone)]
enum PendingCommit {Source(SessionSeed,SourceRevision),Ready(OutputRevision)}
const ACCIDENTAL_HOTKEY_WINDOW:Duration=Duration::from_millis(500);
#[derive(Debug,PartialEq)]
enum HotkeyAction { Start, Stop(String,u64), Cancel(String,u64), Busy(String,u64), Ignore }
pub(crate) struct ActiveSession {
    command_slot: Option<&'static str>,
    personalization:crate::core::personalization::PersonalizationConfig,
    personalization_commit:Option<Arc<CommitGuard>>,
    onboarding_lesson:Option<OnboardingLesson>,
    diagnostic_trace:Option<TraceHandle>,caption_render_token:Option<String>,
    pub id:String,pub generation:u64,phase:SessionPhase,prefs:Preferences,pub(crate) original_config:ProviderConfig,config:ProviderConfig,processing_stage:Option<&'static str>,mode:ModeSnapshot,dictionary:DictionarySnapshot,
    started_at:String,started_intent:Instant,finished_intent:Option<Instant>,ended_at:Option<String>,capture_duration_ms:u64,
    recording_limit_ms:u64,recording_limit_remaining_ms:Option<u64>,
    caption_dirty_from:usize,retry_sent_samples:u64,
    first_samples:bool,provider_ready:bool,level:f32,captions:Vec<CaptionItem>,error:Option<ApiError>,
    stop:Arc<AtomicBool>,cancel:CancellationToken,worker_released:bool,
    source:Option<SourceRevision>,output:Option<OutputRevision>,
    recovery_candidate:Option<HistoryCandidate>,
    pending:Option<(String,PendingCommit)>,cache:Option<Arc<Vec<i16>>>,cache_complete:bool,cache_created:Option<Instant>,
    target:Option<platform::delivery::TargetSnapshot>,target_capture_pending:bool,input_context_capture_pending:bool,
    target_application:Option<String>,writing_scene:Option<AppWritingScene>,
    input_context:Option<app_writing::CapturedInput>,input_context_status:InputContextStatus,input_context_frozen:bool,
    target_capture_failure_reason:Option<String>,
    delivery_failure_reason:Option<String>,delivery:Option<DeliveryAttempt>,reason:CreationReason,
    asr_attempt_id:Option<String>,
    delivery_permit:Option<Arc<platform::delivery::DeliveryPermit>>,delivery_worker_released:bool,
    original_delivery_revoked:bool,manual_copy_preserves_context:bool,revision_intent_sequence:u64,revision_receipt_sequence:u64,
    processing_worker_released:bool,db_pending:usize,cancel_pending:bool,
}
impl ActiveSession {
    fn accepts_asr(&self, id: &str, generation: u64, attempt: &str) -> bool {
        self.id == id && self.generation == generation
            && matches!(self.phase,SessionPhase::Starting|SessionPhase::Recording|SessionPhase::FinalizingAsr)
            && self.asr_attempt_id.as_deref() == Some(attempt) && !self.cancel.is_cancelled()
    }
    pub(super) fn revoke_personalization(&mut self,disabled:bool,deleted:&[String]) {
        if let Some(profile)=self.output.as_mut().and_then(|o|o.writing_receipt.as_mut()).and_then(|r|r.personalization.as_mut()) {
            if profile.profile_id.as_ref().is_some_and(|id|deleted.contains(id)){profile.clear_reference();}
        }
        let referenced=self.personalization.enabled&&(disabled||self.personalization.active_profile_id.as_ref().is_some_and(|id|deleted.contains(id)));
        if !referenced{return;}
        self.personalization=Default::default();
        self.recovery_candidate=None;
        if !self.busy()&&self.pending.is_none(){return;}
        self.stop.store(true,Ordering::SeqCst);self.cancel.cancel();self.discard_input_context();
        self.original_delivery_revoked=true;
        if let Some(permit)=&self.delivery_permit{permit.cancel_before_injection();}
        if let Some(guard)=self.personalization_commit.take(){guard.cancel();}
        // Retain the immutable ASR/checkpoint; only discard an uncommitted draft.
        if self.pending.as_ref().is_some_and(|(_,p)|matches!(p,PendingCommit::Ready(_))){self.pending=None;}
        self.phase=SessionPhase::Incomplete;
        self.error=Some(ApiError::new("personalization_revoked","personalization","画像已停用或删除，当前个性化整理已停止；已有识别稿仍可复制或重新整理").for_session(&self.id,self.generation));
    }
    fn discard_input_context(&mut self) {
        self.manual_copy_preserves_context=false;
        self.input_context=None;self.input_context_frozen=true;
        self.input_context_status=if self.prefs.app_writing.input_context_enabled {InputContextStatus::Unavailable}else{InputContextStatus::Disabled};
    }
    fn apply_recording_cutoff(&mut self) {
        if matches!(self.phase,SessionPhase::Starting|SessionPhase::Recording){self.phase=SessionPhase::FinalizingAsr;}
        self.stop.store(true,Ordering::SeqCst);self.recording_limit_remaining_ms=Some(0);
        self.capture_duration_ms=self.capture_duration_ms.min(self.recording_limit_ms);
        self.prefs.delivery_mode=DeliveryMode::Preview;self.original_delivery_revoked=true;
        if let Some(permit)=&self.delivery_permit{permit.cancel_before_injection();}
        self.target=None;self.target_application=None;self.discard_input_context();self.level=0.0;
        self.ended_at.get_or_insert_with(||chrono::Local::now().to_rfc3339());
    }
    pub(crate) fn expire_audio_cache(&mut self)->bool {
        if self.cache.is_none()||self.cache_created.is_none_or(|created|created.elapsed()<AUDIO_CACHE_RETENTION){return false;}
        self.cache=None;self.cache_complete=false;self.cache_created=None;self.discard_input_context();
        if self.source.is_none()&&self.reason==CreationReason::Retry&&self.phase==SessionPhase::FinalizingAsr {
            self.cancel.cancel();
            self.phase=SessionPhase::Incomplete;
            self.error=Some(ApiError::new("asr_retry_expired","recovery","音频恢复期限已到，重试已停止。已有字幕可复制，请重新口述。").for_session(&self.id,self.generation));
        }
        true
    }
    pub(crate) fn reserve_revision_intent(&mut self)->u64{
        self.original_delivery_revoked=true;
        if let Some(permit)=&self.delivery_permit{permit.cancel_before_injection();}
        self.revision_intent_sequence=self.revision_intent_sequence.saturating_add(1);self.revision_intent_sequence
    }
    pub(crate) fn sync_revision_receipt(&mut self,detail:&HistoryDetail,sequence:u64){
        if self.id==detail.session.seed.id&&self.generation==detail.session.seed.generation&&self.source.as_ref().is_some_and(|source|source.id==detail.source.id)&&sequence>self.revision_receipt_sequence{
            if let Some(output)=detail.output.clone(){self.output=Some(output);self.revision_receipt_sequence=sequence;}
        }
    }
    pub(crate) fn revoke_for_deletion(&mut self){
        self.recovery_candidate=None;
        self.stop.store(true,Ordering::SeqCst);self.cancel.cancel();self.discard_input_context();if let Some(permit)=&self.delivery_permit{permit.cancel_before_injection();}
    }
    pub(crate) fn discard_deleted_content(&mut self){
        self.recovery_candidate=None;
        self.phase=SessionPhase::Cancelled;self.finished_intent=Some(Instant::now());self.error=None;self.discard_input_context();self.pending=None;self.cache=None;self.cache_complete=false;self.cache_created=None;self.source=None;self.output=None;self.captions.clear();self.caption_dirty_from=0;
        if let Some(delivery)=self.delivery.as_mut(){if matches!(delivery.state,DeliveryState::Prepared|DeliveryState::Dispatched){delivery.state=DeliveryState::Unconfirmed;delivery.reason=Some("deletedBeforeReceipt".into());}}
    }
    pub(crate) fn view(&self)->LiveSession {
        self.view_from(0)
    }
    // Advance only under the publication lock. A concurrent state.snapshot
    // may see a newer edit but must never acknowledge it for the other window.
    pub(super) fn event_view(&mut self)->LiveSession {
        let live=matches!(self.phase,SessionPhase::Starting|SessionPhase::Recording
            |SessionPhase::FinalizingAsr|SessionPhase::Rewriting);
        let start=if live&&self.onboarding_lesson.is_none()&&self.asr_attempt_id.is_some() {
            self.caption_dirty_from.min(self.captions.len())
        }else{0};
        self.caption_dirty_from=self.captions.len();
        self.view_from(start)
    }
    fn can_recover(&self)->bool {
        self.resources_released()&&matches!(self.phase,SessionPhase::Failed|SessionPhase::Incomplete)
            &&!self.error.as_ref().is_some_and(|e|e.code=="cancel_cleanup_failed")
    }
    fn can_retry_asr(&self)->bool {
        self.can_recover()&&self.pending.is_none()&&self.source.is_none()&&self.cache_complete
            &&self.cache.as_ref().is_some_and(|pcm|!pcm.is_empty())
            &&self.cache_created.is_some_and(|t|t.elapsed()<AUDIO_CACHE_RETENTION)
    }
    fn can_retry_rewrite(&self)->bool {
        self.can_recover()&&self.source.is_some()&&self.pending.is_none()
    }
    fn view_from(&self,start:usize)->LiveSession {
        let released=self.resources_released();
        let can_retry_save=self.can_recover()&&self.pending.is_some();
        let can_retry_asr=self.can_retry_asr();
        let can_retry_rewrite=self.can_retry_rewrite();
        let recovery_candidate_id=if can_retry_rewrite&&!self.cancel.is_cancelled() {
            self.recovery_candidate.as_ref().map(|candidate|candidate.revision.id.clone())
        }else{None};
        let partial=if start==0 {
            self.captions.iter().map(|i|i.text.as_str()).collect::<Vec<_>>().join(" ")
        }else{String::new()};
        LiveSession{caption_start:(start>0).then_some(start),retry_audio_progress:self.replay_progress(),
            recovery_candidate_id,processing_stage:self.processing_stage,onboarding_lesson:self.onboarding_lesson,writing_language:self.prefs.app_writing.output_language,input_context_status:self.input_context_status,writing_scene:self.writing_scene,rewrite_fallback:self.output.as_ref().and_then(|output|output.rewrite_fallback),rewrite_recovery:self.output.as_ref().and_then(|output|output.rewrite_recovery),captions:self.captions[start..].to_vec(),capture_ready:self.first_samples,provider_ready:self.provider_ready,caption_render_token:self.caption_render_token.clone(),id:self.id.clone(),session_id:self.id.clone(),generation:self.generation,state:self.phase,mode_snapshot:self.mode.clone(),level:self.level,partial,error:self.error.as_ref().map(|e|e.message.clone()),delivery_state:self.delivery.as_ref().map(|d|d.state).or_else(||self.delivery_failure_reason.as_ref().map(|_|DeliveryState::Failed)),delivery_failure_reason:self.delivery.as_ref().and_then(|d|d.reason.clone()).or_else(||self.delivery_failure_reason.clone()),recoverable_content_id:(!self.captions.is_empty()||self.source.is_some()).then(||self.id.clone()),pending_commit_id:self.pending.as_ref().map(|(id,_)|id.clone()),commit_stage:self.pending.as_ref().map(|(_,p)|match p{PendingCommit::Source(_,_)=>"sourceCheckpoint",PendingCommit::Ready(_)=>"ready"}.into()),worker_released:released,asr_attempt_id:self.asr_attempt_id.clone(),can_retry_asr,can_retry_rewrite,can_use_source:can_retry_rewrite,can_copy_recovery:!self.captions.is_empty()||self.source.is_some(),source_revision_id:self.source.as_ref().map(|s|s.id.clone()),can_retry_save,retry_kind:if can_retry_save{Some("save".into())}else if can_retry_asr{Some("asr".into())}else if can_retry_rewrite{Some("rewrite".into())}else{None},error_code:self.error.as_ref().map(|e|e.code.clone()),recording_limit_remaining_ms:self.recording_limit_remaining_ms,cancel_pending:self.cancel_pending}
    }
    pub(crate) fn adopt_first_history_result(&mut self,detail:&HistoryDetail) {
        if self.id!=detail.session.seed.id||self.generation!=detail.session.seed.generation||self.source.as_ref().is_none_or(|s|s.id!=detail.source.id){return;}
        let Some(output)=detail.output.clone()else{return;};
        // A late failed initial/retry pipeline cannot replace this explicit
        // adoption. Actual resource leases remain closed until their owners exit.
        self.stop.store(true,Ordering::SeqCst);self.cancel.cancel();self.discard_input_context();
        if let Some(permit)=&self.delivery_permit{permit.cancel_before_injection();}
        self.phase=SessionPhase::Ready;self.finished_intent=Some(Instant::now());self.source=Some(detail.source.clone());self.output=Some(output);
        self.pending=None;self.error=None;self.recovery_candidate=None;self.cache=None;self.cache_complete=false;self.cache_created=None;
        self.delivery=None;self.delivery_failure_reason=None;self.delivery_permit=None;self.reason=CreationReason::History;self.original_delivery_revoked=true;
    }
    pub(crate) fn busy(&self)->bool {
        !self.resources_released() || self.error.as_ref().is_some_and(|e|e.code=="cancel_cleanup_failed") || matches!(self.phase,SessionPhase::Starting|SessionPhase::Recording|SessionPhase::FinalizingAsr|SessionPhase::Rewriting) || self.delivery.as_ref().is_some_and(|d|matches!(d.state,DeliveryState::Prepared|DeliveryState::Dispatched))
    }
    pub(super) fn blocks_update_shutdown(&self)->bool {
        self.busy()||self.pending.is_some()||self.recovery_candidate.is_some()
            || (matches!(self.phase,SessionPhase::Failed|SessionPhase::Incomplete)
                && (self.source.is_some()||!self.captions.is_empty()||self.cache.as_ref().is_some_and(|pcm|!pcm.is_empty())))
    }
    fn resources_released(&self)->bool {
        self.worker_released&&self.delivery_worker_released&&self.processing_worker_released
            &&!self.target_capture_pending&&!self.input_context_capture_pending&&self.db_pending==0&&!self.cancel_pending
    }
    pub(super) fn cancellation_dismissible(&self)->bool {self.cancel_pending&&self.cancel.is_cancelled()}
}

/// Dropping an async task also releases its ownership. Cancelling its token
/// alone must never announce that an ASR/LLM worker has already stopped.
struct ProcessingLease {hub:Arc<AppHub>,id:String,generation:u64,trace:Option<TraceHandle>}
struct PreparedStart {
    id:String,generation:u64,config:ProviderConfig,prefs:Preferences,mode:ModeSnapshot,
    dictionary:DictionarySnapshot,preflight:ProcessingLease,
}
impl Drop for ProcessingLease {
    fn drop(&mut self){
        {let mut i=self.hub.inner.lock().unwrap();if let Some(s)=i.active.as_mut().filter(|s|s.id==self.id&&s.generation==self.generation){s.processing_worker_released=true;}}
        self.hub.diagnostics.mark(self.trace.as_ref(),Stage::ProcessingWorkerReleased);
        self.hub.publish_session();
    }
}

/// Native inspection owns its resources until both target and optional context
/// finish. Delivery waits only for the target; shutdown still waits for both.
struct StopTargetLease<'a> {hub:&'a AppHub,id:&'a str,generation:u64,armed:bool}
impl Drop for StopTargetLease<'_> {
    fn drop(&mut self){
        if !self.armed{return;}
        {let mut i=self.hub.inner.lock().unwrap();if let Some(s)=i.active.as_mut().filter(|s|s.id==self.id&&s.generation==self.generation){
            s.target_capture_pending=false;s.input_context_capture_pending=false;
            if s.input_context_status==InputContextStatus::Pending {s.input_context_status=InputContextStatus::Unavailable;}
        }}
        self.hub.stop_context_changed.notify_waiters();
        self.hub.publish_session();
    }
}

fn matching<'a>(inner:&'a mut Inner,p:&Value)->Result<&'a mut ActiveSession> {
    let s=inner.active.as_mut().ok_or_else(||ApiError::new("no_session","session","没有正在进行的口述"))?;
    if p.get("sessionId").or_else(||p.get("resultId")).and_then(Value::as_str).is_some_and(|id|id!=s.id)||p.get("expectedGeneration").or_else(||p.get("generation")).and_then(Value::as_u64).is_some_and(|g|g!=s.generation){return Err(ApiError::new("stale_session","session","这次口述已变化"));}
    Ok(s)
}

impl AppHub {
    // Desktop control decisions need neither dictation contents nor settings.
    // Keep this internal projection consistent with LiveSession serialization.
    pub(crate) fn recorder_control_snapshot(&self) -> Result<Value> {
        let mut inner = self.inner.lock().map_err(|_| ApiError::new("session_unavailable", "session", "无法读取当前口述状态"))?;
        inner.expire_audio_caches(&self.db);
        let session = inner.active.as_ref().map(|s| json!({
            "sessionId": s.id, "generation": s.generation, "state": s.phase,
            "cancelPending": s.cancel_pending, "errorCode": s.error.as_ref().map(|e| &e.code),
        }));
        Ok(json!({"session": session}))
    }
    fn accept_capture_cache(&self,id:&str,generation:u64,summary:&CaptureSummary,cache:Vec<i16>,cache_created:Instant) {
        let mut inner=self.inner.lock().unwrap();
        if let Some(session)=inner.active.as_mut().filter(|s|s.id==id&&s.generation==generation){
            session.worker_released=true;session.capture_duration_ms=summary.duration_ms().min(session.recording_limit_ms);
            if session.phase!=SessionPhase::Cancelled&&!session.cancel.is_cancelled(){
                session.cache_complete=summary.complete&&!summary.cancelled&&!cache.is_empty();
                session.cache=session.cache_complete.then(||Arc::new(cache));
                session.cache_created=Some(cache_created);
            }
            if session.ended_at.is_none(){session.ended_at=Some(chrono::Local::now().to_rfc3339());}
        }
    }
    fn schedule_audio_cache_expiry(self:&Arc<Self>,id:String,created:Instant) {
        // This owner retains no PCM or strong AppHub reference. Moving a failed
        // session must never reset its original monotonic retention deadline.
        let weak=Arc::downgrade(self);
        let Ok(runtime)=tokio::runtime::Handle::try_current()else{return;};
        runtime.spawn(async move {
            tokio::time::sleep(AUDIO_CACHE_RETENTION.saturating_sub(created.elapsed())).await;
            let Some(hub)=weak.upgrade()else{return;};
            let expired={let mut inner=hub.inner.lock().unwrap();
                let active=inner.active.as_mut().filter(|s|s.id==id&&s.cache_created==Some(created)).is_some_and(ActiveSession::expire_audio_cache);
                let before=inner.recoveries.len();
                let Inner{recoveries,guards,..}=&mut *inner;
                recoveries.retain_mut(|s|{
                    let keep=!(s.id==id&&s.cache_created==Some(created));
                    if !keep{s.release_recovery_content(guards,&hub.db);}
                    keep
                });
                active||before!=inner.recoveries.len()};
            if expired{hub.publish_session();}
            // A concurrent snapshot may already have released this lease. The
            // main panel must still learn that its retained entry has expired.
            hub.publish("recovery.changed",Value::Null);
        });
    }
    fn trace(&self,id:&str,generation:u64)->Option<TraceHandle>{
        self.inner.lock().unwrap().active.as_ref().filter(|s|s.id==id&&s.generation==generation).and_then(|s|s.diagnostic_trace.clone())
    }
    fn accept_audio_level(&self,id:&str,generation:u64,level:f32)->bool{
        if !level.is_finite(){return false;}
        let level=level.clamp(0.0,1.0);
        {let mut i=self.inner.lock().unwrap();let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation&&!s.cancel.is_cancelled()&&matches!(s.phase,SessionPhase::Starting|SessionPhase::Recording))else{return false;};s.level=level;}
        self.publish("level",json!({"sessionId":id,"generation":generation,"level":level}));true
    }
    fn processing_lease(self:&Arc<Self>,id:&str,generation:u64)->ProcessingLease{
        ProcessingLease{hub:Arc::clone(self),id:id.into(),generation,trace:self.trace(id,generation)}
    }
    fn mark_caption_change(&self, s: &mut ActiveSession, from: usize, received_at: Instant) {
        s.caption_dirty_from = s.caption_dirty_from.min(from);
        if s.caption_render_token.is_none() && s.captions[from..].iter().any(|item| !item.text.trim().is_empty()) {
            self.diagnostics.mark_at(s.diagnostic_trace.as_ref(), Stage::FirstCaptionReceived, received_at);
            s.caption_render_token = Some(Uuid::new_v4().to_string());
        }
    }
    fn accept_caption_patch(&self, id: &str, generation: u64, attempt: &str, patch: asr::CaptionPatch) -> bool {
        let received_at = Instant::now();
        {
            let mut inner = self.inner.lock().unwrap();
            // Drop stale callbacks. Only a live session with a missing base
            // needs the assembler to replay the full snapshot synchronously.
            let Some(s) = inner.active.as_mut().filter(|s| s.accepts_asr(id, generation, attempt)) else { return true; };
            let Some(index) = patch.apply(&mut s.captions) else { return false; };
            self.mark_caption_change(s, index, received_at);
        }
        self.publish_session();
        true
    }
    fn accept_asr_progress(&self,id:&str,generation:u64,attempt:&str,progress:AsrProgress){
        let received_at=Instant::now();
        {
            let mut inner = self.inner.lock().unwrap();
            let Some(s) = inner.active.as_mut().filter(|s| s.accepts_asr(id, generation, attempt)) else { return };
            let trace = s.diagnostic_trace.as_ref();
            match progress {
                AsrProgress::Configured => {
                    self.diagnostics.mark_at(trace, Stage::ProviderReadyReceived, received_at);
                    let entering_recording = s.first_samples && s.phase == SessionPhase::Starting;
                    if s.provider_ready && !entering_recording { return; }
                    s.provider_ready = true;
                    if entering_recording { s.phase = SessionPhase::Recording; }
                }
                AsrProgress::Caption(items) => {
                    let from = items.iter().zip(&s.captions).take_while(|(a, b)| a == b).count();
                    if from == items.len() && from == s.captions.len() { return; }
                    s.captions = items;
                    self.mark_caption_change(s, from, received_at);
                }
                // Telemetry updates the diagnostics recorder only. Re-sending the
                // entire transcript to both webviews would publish no new state.
                AsrProgress::SpeechStart => return self.diagnostics.mark_at(trace, Stage::ProviderSpeechStartedReceived, received_at),
                AsrProgress::Diagnostics(metadata) => return self.diagnostics.asr(trace, &metadata),
            }
        }
        self.publish_session();
    }
    pub(super) fn caption_rendered(&self,p:&Value)->Result<Value>{
        let received_at=Instant::now();
        let id=text(p,"sessionId")?;let generation=number(p,"expectedGeneration")?;
        let attempt=text(p,"asrAttemptId")?;let token=text(p,"token")?;
        let i=self.inner.lock().unwrap();
        let valid=i.active.as_ref().filter(|s|s.id==id&&s.generation==generation&&!s.cancel.is_cancelled()&&s.asr_attempt_id.as_deref()==Some(attempt)&&s.caption_render_token.as_deref()==Some(token)&&s.captions.iter().any(|item|!item.text.trim().is_empty()));
        if let Some(s)=valid{self.diagnostics.mark_at(s.diagnostic_trace.as_ref(),Stage::CaptionRenderReceiptProxy,received_at);}
        Ok(json!({"accepted":valid.is_some()}))
    }
    pub async fn start_session(self:&Arc<Self>)->Result<Value> {
        self.start_session_at(Instant::now(),Origin::UiCommand).await
    }
    #[cfg(test)]
    fn prepare_start_state(&self,intent:Instant,origin:Origin)->Result<(String,u64,ProviderConfig,Preferences,ModeSnapshot,DictionarySnapshot)> {
        self.prepare_start_state_with_command(intent, origin, None)
    }
    fn prepare_start_state_with_command(&self,intent:Instant,origin:Origin,command:Option<CommandBinding>)->Result<(String,u64,ProviderConfig,Preferences,ModeSnapshot,DictionarySnapshot)> {
            let _native=self.native_io.try_lock().map_err(|_|ApiError::new("native_busy","session","上一条复制或输入操作尚未结束"))?;
            let mut i=self.inner.lock().unwrap();
            if self.quitting.load(Ordering::SeqCst)||self.db.owner_released()||!self.capture_available.load(Ordering::SeqCst){return Err(ApiError::new("system_unavailable","session","系统录音权限或快捷键尚未恢复，请稍候"));}
            if self.db.outstanding()>0||self.db_command_workers.load(Ordering::SeqCst)>0{return Err(ApiError::new("storage_busy","session","上一条本机处理尚未确认，请稍候"));}
            if i.settings_pending.is_some(){return Err(ApiError::new("settings_busy","session","设置正在保存，请稍候"));}
            if i.shortcut_capture.is_some(){return Err(ApiError::new("capture_busy","session","请先结束快捷键录制"));}
            if !i.auxiliary_workers.is_empty(){return Err(ApiError::new("processing_busy","session","文字处理任务尚未释放，请稍候"));}
            if !platform::audio::capture_resources_released(){return Err(ApiError::new("capture_busy","session","上一条采音尚未释放，请稍候"));}
            if i.active.as_ref().is_some_and(ActiveSession::busy){return Err(ApiError::new("session_busy","session","正在处理或释放上一条口述，请稍候"));}
            let lesson=self.onboarding_start_lesson(&i)?;
            let cache=self.db.shared_snapshot();let mut prefs=cache.preferences.clone();
            if let Some(lesson)=lesson { prefs.delivery_mode=DeliveryMode::Preview;prefs.default_mode_id=lesson.mode_id().into();prefs.app_writing.enabled=false;prefs.app_writing.input_context_enabled=false; }let config=cache.provider_config.clone();let dictionary=cache.dictionary.clone();cloud::endpoints(&config)?;
            if !i.key_configured{return Err(ApiError::new("key_required","configuration","请先在设置中配置云服务 Key"));}
            let recording_limit_ms=cloud::models::validate_asr_adapter(&config)?.product_audio_limit_seconds.saturating_mul(1000).min(RECORDING_LIMIT_MS);
            // Bind against the same snapshot as the session without changing
            // either the stored default or the recording's frozen preferences.
            let mode_id = if let Some(binding) = command {
                binding.resolve(&prefs).filter(|_| lesson.is_none())
                    .ok_or_else(||ApiError::new("shortcut_expired","shortcut","指令快捷键已变化，请重新按下"))?
            } else { &prefs.default_mode_id };
            let mode:ModeSnapshot=cache.modes.iter().find(|m|m.id==mode_id).cloned().ok_or_else(||ApiError::new("notFound","mode","所选指令已删除"))?.into();
            let generation=i.active.as_ref().map(|s|s.generation+1).unwrap_or(1);
            let id=Uuid::new_v4().to_string();
            i.park_retryable_failure(&self.db);
            i.guards.insert(id.clone(),Arc::new(CommitGuard::new(id.clone(),generation)));
            i.active=Some(ActiveSession{command_slot:command.map(|binding|binding.slot),personalization:cache.personalization.clone(),personalization_commit:None,onboarding_lesson:lesson,diagnostic_trace:self.diagnostics.begin(&id,generation,origin,intent,&config,&mode),caption_render_token:None,id:id.clone(),generation,phase:SessionPhase::Starting,prefs:prefs.clone(),original_config:config.clone(),config:config.clone(),processing_stage:None,mode:mode.clone(),dictionary:dictionary.clone(),started_at:now(),started_intent:intent,finished_intent:None,ended_at:None,capture_duration_ms:0,recording_limit_ms,recording_limit_remaining_ms:None,first_samples:false,provider_ready:false,level:0.0,caption_dirty_from:0,retry_sent_samples:0,captions:Vec::new(),error:None,stop:Arc::new(AtomicBool::new(false)),cancel:CancellationToken::new(),worker_released:true,source:None,output:None,recovery_candidate:None,pending:None,cache:None,cache_complete:false,cache_created:None,target:None,target_application:None,writing_scene:None,input_context_frozen:false,input_context:None,input_context_status:if prefs.app_writing.input_context_enabled {InputContextStatus::Pending}else{InputContextStatus::Disabled},target_capture_pending:false,input_context_capture_pending:false,target_capture_failure_reason:None,delivery_failure_reason:None,delivery:None,reason:CreationReason::NormalInitial,asr_attempt_id:None,delivery_permit:None,delivery_worker_released:true,original_delivery_revoked:false,manual_copy_preserves_context:false,revision_intent_sequence:0,revision_receipt_sequence:0,processing_worker_released:false,db_pending:0,cancel_pending:false});
            Ok((id,generation,config,prefs,mode,dictionary))
    }
    fn prepare_start_operation(self:&Arc<Self>,intent:Instant,origin:Origin,command:Option<CommandBinding>)->Result<PreparedStart> {
        let (id,generation,config,prefs,mode,dictionary)=self.prepare_start_state_with_command(intent,origin,command)?;
        self.schedule_retained_expiry();
        self.publish("recovery.changed",Value::Null);
        let preflight=self.processing_lease(&id,generation);
        Ok(PreparedStart{id,generation,config,prefs,mode,dictionary,preflight})
    }
    async fn start_session_at(self:&Arc<Self>,intent:Instant,origin:Origin)->Result<Value> {
        let prepared=self.prepare_start_operation(intent,origin,None)?;let id=prepared.id.clone();let generation=prepared.generation;
        // UI callers await the full result, but losing their reply must not
        // drop ownership while a native credential/window operation still runs.
        let hub=Arc::clone(self);
        match tokio::spawn(async move{hub.complete_prepared_start(prepared).await}).await {
            Ok(result)=>result,
            Err(_)=>{let error=ApiError::new("startup_interrupted","session","录音启动未完成，请重试").for_session(&id,generation);
                self.fail(&id,generation,error.clone(),true);Err(error)}
        }
    }
    async fn complete_prepared_start(self:&Arc<Self>,prepared:PreparedStart)->Result<Value> {
        let hub=Arc::clone(self);let id=prepared.id.clone();let generation=prepared.generation;
        let config=prepared.config.clone();let prefs=prepared.prefs.clone();let mode=prepared.mode.clone();let dictionary=prepared.dictionary.clone();
        self.complete_prepared_start_with(prepared,|config|credentials::read_session(&config),move|preflight,secrets| {
            tokio::spawn(async move {let _processing=preflight;hub.record_pipeline(id,generation,config,prefs,mode,dictionary,secrets).await;});
        }).await
    }
    /// Only native credentials and final pipeline launch are substitutable in
    /// tests. Admission, cancellation, window ACK and ownership stay production.
    async fn complete_prepared_start_with(self:&Arc<Self>,prepared:PreparedStart,
        read:impl FnOnce(ProviderConfig)->std::result::Result<credentials::SessionCredentials,CloudError>+Send+'static,
        launch:impl FnOnce(ProcessingLease,credentials::SessionCredentials)+Send+'static)->Result<Value> {
        let PreparedStart{id,generation,config,preflight,..}=prepared;
        let current=||!self.quitting.load(Ordering::SeqCst)&&self.capture_available.load(Ordering::SeqCst)&&self.valid_active(&id,generation);
        let cancelled=||ApiError::new("cancelled","session","录音启动已取消").for_session(&id,generation);
        if !current(){let error=cancelled();self.fail(&id,generation,error.clone(),true);return Err(error);}
        let keys=tokio::task::spawn_blocking(move||read(config)).await
            .unwrap_or_else(|_|Err(CloudError::new("credential_unavailable","credentials","无法读取录音所需凭据，请重试")));
        // A rapid second key-down may cancel while credential I/O is pending.
        // Keep its real owner, but never proceed to the window or microphone.
        if !current(){let error=cancelled();self.fail(&id,generation,error.clone(),true);return Err(error);}
        let secrets=match keys {Ok(keys)=>keys,Err(error)=>{let error=ApiError::from(error).for_session(&id,generation);
            self.fail(&id,generation,error.clone(),true);return Err(error);}};
        self.start_prepared_recording(&id,generation,preflight,move|preflight|launch(preflight,secrets)).await?;
        Ok(json!({"sessionId":id,"generation":generation,"state":"starting"}))
    }
    /// Keep startup ownership until the recorder is visible. A failed window
    /// must never leave an invisible microphone/cloud task running. The native
    /// UI acknowledgement may wait, so keep it off the Tokio executor while
    /// the ordered hotkey consumer still awaits this operation.
    async fn start_prepared_recording(self:&Arc<Self>,id:&str,generation:u64,preflight:ProcessingLease,
        launch:impl FnOnce(ProcessingLease)+Send+'static)->Result<()> {
        let hub=Arc::clone(self);let job_id=id.to_owned();
        // The UI operation owns startup even if its caller/reply disappears.
        // Cancellation alone cannot impersonate a finished native callback.
        match tokio::spawn(async move {hub.complete_prepared_recording(&job_id,generation,preflight,launch).await}).await {
            Ok(result)=>result,
            Err(_)=>{let error=ApiError::new("window_unavailable","window","录音窗口未能启动，请重试").for_session(id,generation);
                self.fail(id,generation,error.clone(),true);Err(error)}
        }
    }
    async fn complete_prepared_recording(self:&Arc<Self>,id:&str,generation:u64,preflight:ProcessingLease,
        launch:impl FnOnce(ProcessingLease)+Send)->Result<()> {
        self.publish_session();
        let practice=self.inner.lock().unwrap().active.as_ref().is_some_and(|s|s.id==id&&s.generation==generation&&s.onboarding_lesson.is_some());
        let current=||!self.quitting.load(Ordering::SeqCst)&&self.capture_available.load(Ordering::SeqCst)&&self.valid_active(id,generation);
        let cancelled=||ApiError::new("cancelled","session","录音启动已取消").for_session(id,generation);
        if !current(){let error=cancelled();self.fail(id,generation,error.clone(),true);return Err(error);}
        if !practice {
            let hub=Arc::clone(self);let show_id=id.to_owned();
            let shown=tokio::task::spawn_blocking(move|| {
                if hub.quitting.load(Ordering::SeqCst)||!hub.capture_available.load(Ordering::SeqCst)||!hub.valid_active(&show_id,generation) {
                    return Err(ApiError::new("cancelled","session","录音启动已取消"));
                }
                hub.native_action("recording",true)
            }).await.unwrap_or_else(|_|Err(ApiError::new("window_unavailable","window","录音窗口未能启动，请重试")));
            if let Err(error)=shown {
                let error=error.for_session(id,generation);self.fail(id,generation,error.clone(),true);return Err(error);
            }
        }
        let admitted={let mut i=self.inner.lock().unwrap();
            if self.quitting.load(Ordering::SeqCst)||!self.capture_available.load(Ordering::SeqCst){false}
            else if let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation&&!s.cancel.is_cancelled()){s.worker_released=false;true}
            else{false}};
        if !admitted {
            // Cancellation/exit may have won while ShowWindow was queued.
            // The preflight lease still blocks a new recording, so hiding this
            // late surface cannot close a newer session's recorder.
            if !practice {let hub=Arc::clone(self);let _=tokio::task::spawn_blocking(move||hub.native_action("recording",false)).await;}
            let error=cancelled();self.fail(id,generation,error.clone(),true);return Err(error);
        }
        launch(preflight);
        Ok(())
    }
    fn begin_stop_target(&self,p:&Value,intent:Instant)->Result<Option<(String,u64)>> {
        let target={let mut i=self.inner.lock().unwrap();let s=matching(&mut i,p)?;
            self.diagnostics.mark_at(s.diagnostic_trace.as_ref(),Stage::StopIntentReceived,intent);
            if !matches!(s.phase,SessionPhase::Starting|SessionPhase::Recording){None}
            else{
                // Cut recording before any native/UIA wait. Never keep sampling
                // merely because an editor's accessibility provider is slow.
                s.stop.store(true,Ordering::SeqCst);s.ended_at=Some(chrono::Local::now().to_rfc3339());s.phase=SessionPhase::FinalizingAsr;s.level=0.0;
                s.target=None;s.target_application=None;s.writing_scene=None;s.input_context_frozen=false;s.input_context=None;s.input_context_status=if s.prefs.app_writing.input_context_enabled {InputContextStatus::Pending}else{InputContextStatus::Disabled};s.target_capture_failure_reason=None;s.delivery_failure_reason=None;
                s.target_capture_pending=s.prefs.delivery_mode==DeliveryMode::Direct
                    || s.prefs.app_writing.input_context_enabled
                    || (s.prefs.app_writing.enabled && s.mode.mode_id=="auto" && s.mode.rules.trim().is_empty());
                s.target_capture_pending.then(||(s.id.clone(),s.generation))
            }
        };Ok(target)
    }
    fn resolve_stop_target_result(&self,id:&str,generation:u64,capture:impl FnOnce()->platform::Result<Option<platform::delivery::TargetSnapshot>>) {
        self.resolve_stop_target_with_application(id,generation,capture,platform::application::name_for_target);
    }
    fn resolve_stop_target_with_application(&self,id:&str,generation:u64,
        capture:impl FnOnce()->platform::Result<Option<platform::delivery::TargetSnapshot>>,
        application:impl FnOnce(&platform::delivery::TargetSnapshot)->Option<String>) {
        self.resolve_stop_target_with_context(id,generation,capture,application,platform::delivery::capture_input_context);
    }
    fn resolve_stop_target_with_context(&self,id:&str,generation:u64,
        capture:impl FnOnce()->platform::Result<Option<platform::delivery::TargetSnapshot>>,
        application:impl FnOnce(&platform::delivery::TargetSnapshot)->Option<String>,
        read_context:impl FnOnce(&platform::delivery::TargetSnapshot)->platform::Result<InputContext>) {
        let _lease=StopTargetLease{hub:self,id,generation,armed:true};
        let target=capture();
        let application=target.as_ref().ok().and_then(Option::as_ref).and_then(application);
        // Publish the target before optional host text. These capabilities have
        // separate completion conditions: a slow reader must not block a paste.
        let context_target={let mut i=self.inner.lock().unwrap();
            let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation
                &&app_writing::accepts_stop_context(s)&&s.target_capture_pending) else{return;};
            match target {
                Ok(target)=>{s.target=target;s.target_application=application;s.target_capture_failure_reason=None;}
                Err(error)=>{s.target=None;s.target_application=None;s.target_capture_failure_reason=Some(stop_capture_failure_reason(&error).into());}
            }
            s.target_capture_pending=false;
            let context_target=(!s.input_context_frozen&&s.target_application.as_deref().is_some_and(|app|s.prefs.app_writing.permits_input_context(app)))
                .then(||s.target.clone()).flatten();
            s.input_context_capture_pending=context_target.is_some();
            if !s.input_context_frozen {s.input_context_status=if !s.prefs.app_writing.input_context_enabled {InputContextStatus::Disabled}
                else if context_target.is_some(){InputContextStatus::Pending}else{InputContextStatus::Unavailable};}
            context_target
        };
        self.stop_context_changed.notify_waiters();
        self.publish_session();
        let Some(context_target)=context_target else{return;};
        let context=read_context(&context_target).ok().filter(|c|!c.is_empty())
            .map(|context|app_writing::CapturedInput{target:context_target.clone(),context,captured_at:Instant::now()});
        let mut i=self.inner.lock().unwrap();
        if let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation&&app_writing::accepts_stop_context(s)&&s.target.as_ref()==Some(&context_target)){
            if !s.input_context_frozen {
                s.input_context_status=if context.is_some(){InputContextStatus::Available}else{InputContextStatus::Unavailable};
                s.input_context=context;
            }
        }
    }

    async fn stop_session_at(self:&Arc<Self>,p:&Value,intent:Instant)->Result<Value> {
        // Synchronous stop metadata precedes worker scheduling and any Mode
        // return. It is used by automatic keyboard routing when a provider
        // cannot expose the caret. Mere pointer motion does not change it.
        let activity=platform::delivery::capture_compatibility_activity();
        self.stop_session_at_with_target_result(p,intent,||platform::delivery::capture_foreground_anchor().map(Some),move|anchor|
            platform::delivery::capture_target_for_anchor_with_activity(&anchor,activity).map(Some)).await
    }
    async fn stop_session_at_with_target_result(self:&Arc<Self>,p:&Value,intent:Instant,
        anchor:impl FnOnce()->platform::Result<Option<platform::delivery::ForegroundAnchor>>,
        capture:impl FnOnce(platform::delivery::ForegroundAnchor)->platform::Result<Option<platform::delivery::TargetSnapshot>>+Send+'static)->Result<Value> {
        if let Some((id,generation))=self.begin_stop_target(p,intent)? {
            // Freeze cheap OS identity on this stop operation, before yielding
            // to a worker. Otherwise a window switched during scheduling could
            // become a different, apparently valid automatic paste target.
            let mut stop_lease=StopTargetLease{hub:self,id:&id,generation,armed:true};
            let control=self.stop_target_control.lock().unwrap().clone();
            let anchor=anchor().and_then(|anchor|match (anchor,control){
                (Some(anchor),Some(control))=>control(anchor).map(Some).map_err(stop_control_failure),
                (None,_)=>Err(platform::PlatformError::TargetCapture(platform::TargetCaptureFailure::StopAnchorUnavailable)),
                (anchor,_)=>Ok(anchor),
            });
            // Freeze/close Mode before announcing a phase change that asks
            // the renderer to close it too. UI control is bounded to 3s;
            // expensive accessibility work stays on its separate worker.
            self.publish_session();
            let hub=Arc::clone(self);
            let job_id=id.clone();
            let inspection=tokio::task::spawn_blocking(move||hub.resolve_stop_target_result(&job_id,generation,||{
                // A Mode menu can temporarily own focus. Close it and restore
                // only its verified pre-menu foreground before freezing caret.
                // The normal no-activate bar does not change external focus.
                match anchor {Ok(Some(anchor))=>capture(anchor),Ok(None)=>Ok(None),Err(error)=>Err(error)}
            }));
            // The queued/running blocking worker now owns release. Dropping an
            // IPC observer must not announce that this native work has ended.
            stop_lease.armed=false;
            inspection.await.map_err(|_|ApiError::new("target_capture_failed","native","录音已结束，输入位置未能确认；成稿将保留供复制"))?;
        }else{self.publish_session();}
        let mut i=self.inner.lock().unwrap();wire(matching(&mut i,p)?.view())
    }
    pub async fn stop_session(self:&Arc<Self>,p:&Value)->Result<Value> {
        self.stop_session_at(p,Instant::now()).await
    }
    #[cfg(test)]
    async fn stop_session_at_with_target(self:&Arc<Self>,p:&Value,intent:Instant,
        anchor:impl FnOnce()->Option<platform::delivery::ForegroundAnchor>,
        capture:impl FnOnce(platform::delivery::ForegroundAnchor)->Option<platform::delivery::TargetSnapshot>+Send+'static)->Result<Value> {
        self.stop_session_at_with_target_result(p,intent,||Ok(anchor()),move|anchor|Ok(capture(anchor))).await
    }
    #[cfg(test)]
    fn resolve_stop_target(&self,id:&str,generation:u64,capture:impl FnOnce()->Option<platform::delivery::TargetSnapshot>) {
        self.resolve_stop_target_result(id,generation,||Ok(capture()));
    }
    #[cfg(test)]
    fn stop_with_capture(&self,p:&Value,capture:impl FnOnce()->Option<platform::delivery::TargetSnapshot>)->Result<Value> {
        if let Some((id,generation))=self.begin_stop_target(p,Instant::now())?{self.resolve_stop_target(&id,generation,capture);}
        let mut i=self.inner.lock().unwrap();wire(matching(&mut i,p)?.view())
    }
    fn begin_cancel(&self,p:&Value)->Result<(String,u64,Arc<CommitGuard>,bool,Option<String>)> {
        let mut i=self.inner.lock().unwrap();let s=matching(&mut i,p)?;
        self.diagnostics.mark(s.diagnostic_trace.as_ref(),Stage::CancelIntent);
        s.stop.store(true,Ordering::SeqCst);s.cancel.cancel();s.discard_input_context();
        s.level=0.0;
        let revoke=s.delivery_permit.as_ref().is_some_and(|permit|permit.cancel_before_injection());
        if revoke{if let Some(d)=s.delivery.as_mut(){if d.state==DeliveryState::Prepared{d.state=DeliveryState::Skipped;}}}
        let id=s.id.clone();let generation=s.generation;let completed=s.phase==SessionPhase::Ready;
        let attempt=s.delivery.as_ref().filter(|d|d.state==DeliveryState::Skipped).map(|d|d.id.clone());
        let guard=i.guards.entry(id.clone()).or_insert_with(||Arc::new(CommitGuard::new(id.clone(),generation))).clone();
        let decision=guard.cancel();let completed=completed||decision==CancelDecision::AlreadyCompleted;
        let s=i.active.as_mut().unwrap();s.cancel_pending=!completed;
        if !completed{s.db_pending+=1;}
        // A successful Ready whose actor reply is still in flight is already
        // authoritative. Cancellation cannot erase it or its once-only Usage.
        if completed&&s.phase!=SessionPhase::Ready{if let Some((_,PendingCommit::Ready(output)))=&s.pending{s.output=Some(output.clone());s.phase=SessionPhase::Ready;s.finished_intent=Some(Instant::now());s.pending=None;s.error=None;}}
        Ok((id,generation,guard,completed,attempt))
    }
    fn finish_cancel(&self,id:&str,generation:u64,result:Result<DbValue>)->Result<Value> {
        let completed=matches!(&result,Err(error) if error.code=="alreadyCompleted");
        {let mut i=self.inner.lock().unwrap();if let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation){
            s.db_pending=s.db_pending.saturating_sub(1);s.cancel_pending=false;
            if completed{if let Some((_,PendingCommit::Ready(output)))=&s.pending{s.output=Some(output.clone());s.phase=SessionPhase::Ready;s.finished_intent=Some(Instant::now());s.pending=None;s.error=None;}}
            else if result.is_ok(){self.diagnostics.outcome(s.diagnostic_trace.as_ref(),"cancelled",None);s.discard_deleted_content();}
            else{let error=ApiError::new("cancel_cleanup_failed","storage","口述已停止，未能清理本机未完成内容；请再次放弃恢复").for_session(id,generation);s.phase=SessionPhase::Failed;s.error=Some(error);}
        }}self.publish_session();self.changed();
        if completed{return Ok(json!({"status":"alreadyCompleted"}));}
        result.map_err(|_|ApiError::new("cancel_cleanup_failed","storage","口述已停止，未能清理本机未完成内容；请再次放弃恢复").for_session(id,generation))?;
        Ok(json!({"status":"cancelled"}))
    }
    /// Non-UI compatibility entry. Immediate stop/cancel is decided before any
    /// worker wait. Desktop calls this only on its blocking cleanup worker.
    pub fn cancel_session(&self,p:&Value)->Result<Value> {
        let(id,generation,guard,completed,attempt)=self.begin_cancel(p)?;self.publish_session();
        if completed{if let Some(attempt)=attempt{let _=self.db_blocking(DbCommand::TransitionDelivery{attempt_id:attempt,expected:DeliveryState::Prepared,next:DeliveryState::Skipped,reason:Some("cancelledBeforeInjection".into())},Some(guard),DbPriority::Critical);}return Ok(json!({"status":"alreadyCompleted"}));}
        let result=self.db_blocking(DbCommand::CancelUnfinished{session_id:id.clone()},Some(guard),DbPriority::Critical);
        let refreshed=if result.is_ok(){self.refresh_hotkeys_after_cancel()}else{Ok(())};
        let value=self.finish_cancel(&id,generation,result)?;refreshed?;Ok(value)
    }
    pub async fn cancel_session_async(self:&Arc<Self>,p:&Value)->Result<Value> {
        let cancellation=self.begin_cancel(p)?;self.publish_session();self.complete_cancel_async(cancellation).await
    }
    async fn complete_cancel_async(self:&Arc<Self>,cancellation:(String,u64,Arc<CommitGuard>,bool,Option<String>))->Result<Value> {
        let(id,generation,guard,completed,attempt)=cancellation;
        if completed{if let Some(attempt)=attempt{let _=self.db_write(DbCommand::TransitionDelivery{attempt_id:attempt,expected:DeliveryState::Prepared,next:DeliveryState::Skipped,reason:Some("cancelledBeforeInjection".into())},guard,DbPriority::Critical).await;}return Ok(json!({"status":"alreadyCompleted"}));}
        let result=self.db_write(DbCommand::CancelUnfinished{session_id:id.clone()},guard,DbPriority::Critical).await;
        let refreshed=if result.is_ok(){let hub=Arc::clone(self);tokio::task::spawn_blocking(move||hub.refresh_hotkeys_after_cancel()).await
            .map_err(|_|ApiError::new("shortcut_unavailable","shortcut","录音已取消，但快捷键监听恢复未完成，请退出重开应用"))
            .and_then(|result|result)}else{Ok(())};
        let value=self.finish_cancel(&id,generation,result)?;refreshed?;Ok(value)
    }
    fn refresh_hotkeys_after_cancel(&self)->Result<()> {
        if self.quitting.load(Ordering::SeqCst)||!self.capture_available.load(Ordering::SeqCst){return Ok(());}
        let hooks=self.hooks.lock().unwrap();
        if let Some(hooks)=hooks.as_ref(){hooks.refresh().map_err(|_|ApiError::new("shortcut_unavailable","shortcut","录音已取消，但快捷键监听恢复未完成，请退出重开应用"))?;}
        Ok(())
    }
    fn apply_session_mode(&self,p:&Value,mode:ModeSnapshot)->Result<Value> {
        let value={let mut i=self.inner.lock().unwrap();let s=matching(&mut i,p)?;
            if s.onboarding_lesson.is_some_and(|lesson|mode.mode_id!=lesson.mode_id()){return Err(ApiError::new("practice_scene_frozen","onboarding","练习期间指令已固定，请返回引导切换练习"));}
            if s.cancel.is_cancelled()||!matches!(s.phase,SessionPhase::Starting|SessionPhase::Recording){return Err(ApiError::new("mode_frozen","session","本次整理方式已经固定"));}s.mode=mode;self.diagnostics.mode(s.diagnostic_trace.as_ref(),&s.mode);wire(s.view())?};self.publish_session();Ok(value)
    }
    pub fn select_session_mode(&self,p:&Value)->Result<Value> {
        let mode=db_mode(self.db_blocking(DbCommand::ModeSnapshot{id:text(p,"modeId")?.into(),revision:p.get("revision").and_then(Value::as_u64)},None,DbPriority::Normal)?)?;self.apply_session_mode(p,mode)
    }
    pub async fn select_session_mode_async(&self,p:&Value)->Result<Value> {
        let id=text(p,"modeId")?;
        let revision=p.get("revision").and_then(Value::as_u64);
        // The published catalog already contains complete immutable snapshots.
        // A current choice need not queue behind transcript/history SQLite work.
        // Older personal revisions retain the established storage lookup path.
        if !self.db.owner_released()&&!self.quitting.load(Ordering::SeqCst) {
            if let Some(mode)=self.db.shared_snapshot().modes.iter().find(|m|m.id==id&&revision.is_none_or(|r|r==m.revision)).cloned() {
                return self.apply_session_mode(p,mode.into());
            }
        }
        let mode=db_mode(self.db_read(DbCommand::ModeSnapshot{id:text(p,"modeId")?.into(),revision:p.get("revision").and_then(Value::as_u64)}).await?)?;self.apply_session_mode(p,mode)
    }
    pub fn shutdown(&self)->Result<()> {
        let mut first_error=None;
        let current={let mut i=self.inner.lock().unwrap();self.quitting.store(true,Ordering::SeqCst);self.capture_available.store(false,Ordering::SeqCst);self.lifecycle_epoch.fetch_add(1,Ordering::SeqCst);i.discard_retained_recovery(&self.db);if let Some(s)=i.active.as_mut(){s.cache=None;s.cache_complete=false;s.cache_created=None;}i.active.as_ref().map(|s|json!({"sessionId":s.id,"generation":s.generation}))};
        self.publish("recovery.changed",Value::Null);
        self.cancel_auxiliary();
        if self.db.owner_released(){let mut i=self.inner.lock().unwrap();if let Some(s)=i.active.as_mut(){s.revoke_for_deletion();}}
        else if let Some(p)=current{if let Err(error)=self.cancel_session(&p){first_error=Some(error);}}
        if let Err(error)=self.cancel_active_shortcut_capture(){first_error.get_or_insert(error);}
        let hooks_stopped={let mut hooks=self.hooks.lock().unwrap();match hooks.as_mut(){Some(h)=>match h.shutdown(Duration::from_secs(5)){Ok(())=>true,Err(error)=>{first_error.get_or_insert_with(||error.into());false}},None=>false}};
        // Native owner exit is stronger evidence than an OFF ACK. Do not clear
        // an unresolved capture if no listener exit has been established.
        if hooks_stopped{let mut i=self.inner.lock().unwrap();if let Some(guard)=i.capture_commit_guard.take(){guard.cancel();}i.shortcut_capture=None;}
        if !self.db.owner_released(){self.db_blocking(DbCommand::ClearTemporary,Some(self.operation_guard()),DbPriority::Critical)?;}match first_error{Some(error)=>Err(error),None=>Ok(())}
    }
    pub async fn toggle_from_hotkey(self:&Arc<Self>)->Result<()> {
        self.toggle_from_hotkey_at(Instant::now()).await
    }
    #[cfg(test)]
    pub(crate) async fn dispatch_hotkey_intent(self:&Arc<Self>,intent:platform::hotkeys::HotkeyIntent)->Result<()> {
        self.dispatch_hotkey_intent_with_start_error(intent, |_| {}).await
    }
    pub(crate) async fn dispatch_hotkey_intent_with_start_error(self:&Arc<Self>,intent:platform::hotkeys::HotkeyIntent,
        on_start_error:impl FnOnce(ApiError)+Send+'static)->Result<()> {
        self.dispatch_hotkey_intent_with_start_worker(intent,on_start_error,|hub,prepared|async move {
            hub.complete_prepared_start(prepared).await
        }).await
    }
    async fn dispatch_hotkey_intent_with_start_worker<F,Fut>(self:&Arc<Self>,intent:platform::hotkeys::HotkeyIntent,
        on_start_error:impl FnOnce(ApiError)+Send+'static,start:F)->Result<()>
        where F:FnOnce(Arc<AppHub>,PreparedStart)->Fut+Send+'static,Fut:Future<Output=Result<Value>>+Send+'static {
        if self.lifecycle_epoch.load(Ordering::SeqCst)!=intent.lifecycle_epoch {return Ok(());}
        // Classify once against the session installed by the preceding intent.
        // Start admission is synchronous; only credential/window I/O detaches.
        let action=self.hotkey_action_with_command(intent.at,intent.command)?;
        self.apply_hotkey_action(action,intent.at,||async move {
            let prepared=self.prepare_start_operation(intent.at,Origin::HotkeyHook,intent.command)?;
            let id=prepared.id.clone();let generation=prepared.generation;let hub=Arc::clone(self);
            tokio::spawn(async move {
                let worker=Arc::clone(&hub);
                let result=tokio::spawn(async move{start(worker,prepared).await}).await
                    .unwrap_or_else(|_|Err(ApiError::new("startup_interrupted","session","录音启动未完成，请重试")));
                if let Err(error)=result {
                    let error=error.for_session(&id,generation);hub.fail(&id,generation,error.clone(),true);on_start_error(error);
                }
            });
            Ok(())
        }).await
    }
    fn hotkey_action_at(&self,intent:Instant)->Result<HotkeyAction> {
        self.hotkey_action_with_command(intent, None)
    }
    fn hotkey_action_with_command(&self,intent:Instant,command:Option<CommandBinding>)->Result<HotkeyAction> {
        let i=self.inner.lock().unwrap();
        if i.onboarding.hotkey_since.is_some_and(|since| intent < since) { return Ok(HotkeyAction::Ignore); }
        if let Some(binding) = command {
            // Recheck queued presses before *both* sides of the toggle. Only
            // the original chord or the main shortcut may stop a recording.
            if i.onboarding.active || i.shortcut_capture.is_some() { return Ok(HotkeyAction::Ignore); }
            let cache = self.db.shared_snapshot();
            let Some(id) = binding.resolve(&cache.preferences) else { return Ok(HotkeyAction::Ignore); };
            if !cache.modes.iter().any(|m| m.id == id) { return Ok(HotkeyAction::Ignore); }
            if let Some(s) = i.active.as_ref() {
                let same = s.command_slot == Some(binding.slot)
                    && s.prefs.command_shortcuts.get(binding.slot).is_some_and(|original| original == id);
                if !same && (s.busy() || intent.checked_duration_since(s.started_intent)
                    .is_some_and(|elapsed| elapsed <= ACCIDENTAL_HOTKEY_WINDOW)) {
                    return Ok(HotkeyAction::Ignore);
                }
            }
        }
        if i.shortcut_capture.is_some(){return Err(ApiError::new("capture_busy","shortcut","请先结束快捷键录制"));}
        let Some(s)=i.active.as_ref()else{return Ok(HotkeyAction::Start);};
        let Some(elapsed)=intent.checked_duration_since(s.started_intent)else{return Ok(HotkeyAction::Ignore);};
        // A failed credential/window startup still belongs to the same rapid
        // double press. It must cancel, rather than silently retry/reopen it.
        // Explicit stop/cancel and sessions with content retain old-event gates.
        if elapsed<=ACCIDENTAL_HOTKEY_WINDOW&&!s.cancel.is_cancelled()&&!s.stop.load(Ordering::SeqCst)
            &&matches!(s.reason,CreationReason::NormalInitial)&&matches!(s.phase,SessionPhase::Failed|SessionPhase::Incomplete)
            &&s.source.is_none()&&s.output.is_none()&&s.pending.is_none() {
            return Ok(HotkeyAction::Cancel(s.id.clone(),s.generation));
        }
        if s.finished_intent.is_some_and(|finished|intent<finished){return Ok(HotkeyAction::Ignore);}
        if !s.cancel.is_cancelled()&&matches!(s.phase,SessionPhase::Starting|SessionPhase::Recording) {
            return Ok(if elapsed<=ACCIDENTAL_HOTKEY_WINDOW {HotkeyAction::Cancel(s.id.clone(),s.generation)}
                else{HotkeyAction::Stop(s.id.clone(),s.generation)});
        }
        Ok(if s.busy(){HotkeyAction::Busy(s.id.clone(),s.generation)}else{HotkeyAction::Start})
    }
    fn hotkey_operation_finished(&self,id:&str,generation:u64) {
        if let Some(s)=self.inner.lock().unwrap().active.as_mut().filter(|s|s.id==id&&s.generation==generation) {
            s.finished_intent=Some(Instant::now());
        }
    }
    pub async fn toggle_from_hotkey_at(self:&Arc<Self>,intent:Instant)->Result<()> {
        let action=self.hotkey_action_at(intent)?;
        self.apply_hotkey_action(action,intent,||async move{self.start_session_at(intent,Origin::HotkeyHook).await.map(|_|())}).await
    }
    async fn apply_hotkey_action<F,Fut>(self:&Arc<Self>,action:HotkeyAction,intent:Instant,start:F)->Result<()>
        where F:FnOnce()->Fut+Send,Fut:Future<Output=Result<()>>+Send {
        match action {
            HotkeyAction::Ignore=>return Ok(()),
            HotkeyAction::Busy(id,generation)=>return Err(ApiError::new("session_busy","session","正在处理或释放上一条口述，请稍候").for_session(&id,generation)),
            HotkeyAction::Stop(id,generation)=>{
                let result=self.stop_session_at(&json!({"sessionId":id,"expectedGeneration":generation}),intent).await;
                self.hotkey_operation_finished(&id,generation);result.map_err(|e|e.for_session(&id,generation))?;
                return Ok(());
            },
            HotkeyAction::Cancel(id,generation)=>{
                let cancellation=self.begin_cancel(&json!({"sessionId":id,"expectedGeneration":generation}));
                if cancellation.is_ok(){self.publish_session();}
                let cleanup=async {self.complete_cancel_async(cancellation?).await.map_err(|e|e.for_session(&id,generation))};
                let control=self.recorder_dismiss_control.lock().unwrap().clone();
                let dismiss=async {if let Some(control)=control {
                        let hidden_id=id.clone();
                        tokio::task::spawn_blocking(move||control(hidden_id,generation)).await
                            .unwrap_or_else(|_|Err(ApiError::new("window_unavailable","window","录音已取消，浮层未能收起")))
                    }else{Ok(())}};
                let(cancelled,hidden)=tokio::join!(cleanup,dismiss);
                self.hotkey_operation_finished(&id,generation);
                cancelled?;
                // A newer session may already own the surface. The native
                // callback rechecks identity before hiding it.
                if let Err(error)=hidden {if error.code!="stale_session"{return Err(error.for_session(&id,generation));}}
                return Ok(());
            },
            HotkeyAction::Start=>{},
        }
        if self.onboarding_shortcut_check()? { return Ok(()); }
        start().await
    }
    pub async fn interrupt_session(self:&Arc<Self>,reason:&str)->Result<()> {
        let epoch=self.reserve_lifecycle_epoch();self.interrupt_session_at_epoch(reason,epoch).await
    }
    /// Called synchronously at the native event boundary. Async scheduling must
    /// not turn an older Locked event into a newer lifecycle decision.
    pub fn reserve_lifecycle_epoch(&self)->u64 {
        self.capture_available.store(false,Ordering::SeqCst);self.lifecycle_epoch.fetch_add(1,Ordering::SeqCst)+1
    }
    pub async fn interrupt_session_at_epoch(self:&Arc<Self>,reason:&str,epoch:u64)->Result<()> {
        let (current,capture)={let mut i=self.inner.lock().unwrap();if self.lifecycle_epoch.load(Ordering::SeqCst)!=epoch{return Ok(());}self.capture_available.store(false,Ordering::SeqCst);i.discard_retained_recovery(&self.db);
            // Ready cancellation may return alreadyCompleted without cleanup.
            // Release audio at the lifecycle boundary while retaining its text.
            if let Some(s)=i.active.as_mut(){s.cache=None;s.cache_complete=false;s.cache_created=None;}
            (i.active.as_ref().map(|s|json!({"sessionId":s.id,"expectedGeneration":s.generation})),i.shortcut_capture.clone())};
        self.publish("recovery.changed",Value::Null);
        let mut first_error=None;
        if !self.cancel_auxiliary_at_epoch(epoch){return Ok(());}
        if let Some(p)=current{if let Err(error)=self.cancel_session_async(&p).await{first_error=Some(error);}}
        // Native OFF uses a bounded ACK; run it away from the async executor.
        let hub=Arc::clone(self);
        if let Some(capture)=capture{if let Err(error)=tokio::task::spawn_blocking(move||hub.cancel_shortcut_capture(&json!({"captureId":capture})).map(|_|())).await.map_err(|_|ApiError::new("system_cleanup_failed","native","快捷键录制未能释放"))?{first_error.get_or_insert(error);}}
        if self.lifecycle_epoch.load(Ordering::SeqCst)!=epoch{return Ok(());}
        self.publish("interrupted",json!({"reason":reason}));let _=self.native_action("recording",false);
        let deadline=Instant::now()+Duration::from_secs(5);
        loop {
                if self.lifecycle_epoch.load(Ordering::SeqCst)!=epoch{return Ok(());}
                let released={let i=self.inner.lock().unwrap();i.shortcut_capture.is_none()&&i.auxiliary_workers.is_empty()&&i.active.as_ref().is_none_or(|s|s.resources_released()&&!s.error.as_ref().is_some_and(|e|e.code=="cancel_cleanup_failed"))};
                if released&&self.db.outstanding()==0&&self.db_command_workers.load(Ordering::SeqCst)==0&&platform::audio::capture_resources_released()&&self.native_io.try_lock().is_ok(){break;}
                if Instant::now()>=deadline{return Err(ApiError::new("system_cleanup_busy","native","上一条录音尚未释放，恢复后请稍候"));}
                tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if let Some(error)=first_error{return Err(error);}
        if matches!(reason,"Unlocked"|"Resumed"|"Connected"|"HooksReinstalled")&&!self.quitting.load(Ordering::SeqCst) {
            let hub=Arc::clone(self);
            tokio::task::spawn_blocking(move|| {
                let _io=hub.shortcut_io.lock().unwrap();
                if hub.lifecycle_epoch.load(Ordering::SeqCst)!=epoch||hub.quitting.load(Ordering::SeqCst){return Ok(());}
                {let hooks=hub.hooks.lock().unwrap();if let Some(hooks)=hooks.as_ref(){hooks.resume()?;if hub.lifecycle_epoch.load(Ordering::SeqCst)!=epoch||hub.quitting.load(Ordering::SeqCst){hooks.suspend()?;return Ok(());}}}
                if hub.lifecycle_epoch.load(Ordering::SeqCst)==epoch&&!hub.quitting.load(Ordering::SeqCst){hub.capture_available.store(true,Ordering::SeqCst);}Ok::<_,ApiError>(())
            }).await.map_err(|_|ApiError::new("system_resume_failed","native","系统恢复失败"))??;
        }
        Ok(())
    }
    pub async fn shutdown_ready(self:&Arc<Self>)->Result<()> {
        let hub=Arc::clone(self);
        let cleanup=tokio::task::spawn_blocking(move||hub.shutdown()).await.map_err(|_|ApiError::new("shutdown_failed","native","退出清理未完成"))?;
        let deadline=Instant::now()+Duration::from_secs(5);
        loop {
            let released={let i=self.inner.lock().unwrap();i.shortcut_capture.is_none()&&i.auxiliary_workers.is_empty()&&i.active.as_ref().is_none_or(|s|s.resources_released())};
            if released&&self.db.outstanding()==0&&self.db_command_workers.load(Ordering::SeqCst)==0&&platform::audio::capture_resources_released()&&self.native_io.try_lock().is_ok(){break;}
            if Instant::now()>=deadline{return Err(ApiError::new("shutdown_busy","native","采音或输入尚未确认释放，请稍候再退出"));}
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        cleanup?;
        self.db.submit(DbCommand::Shutdown,None,DbPriority::Critical)?.wait().await?;
        while !self.db.owner_released(){if Instant::now()>=deadline{return Err(ApiError::new("shutdown_busy","storage","数据库所有者尚未释放"));}tokio::time::sleep(Duration::from_millis(10)).await;}
        Ok(())
    }
    fn fail(&self,id:&str,generation:u64,error:ApiError,resources_released:bool) {
        self.finish_failed(id,generation,resources_released,|_|Some(error));
    }
    fn fail_rewrite(&self,id:&str,generation:u64,error:CloudError,
        draft:Option<(rewrite::ManualCandidate,Option<&WritingContext>)>) {
        self.finish_failed(id,generation,true,|s|{
            if s.phase!=SessionPhase::Rewriting||s.cancel.is_cancelled(){return None;}
            s.recovery_candidate=draft.zip(s.source.as_ref()).filter(|_|s.onboarding_lesson.is_none()).map(|((draft,context),source)|{
                HistoryCandidate{
                    revision:OutputRevision{
                        writing_receipt:personalization::receipt(context),confirmed_context:None,
                        id:Uuid::new_v4().to_string(),session_id:id.into(),parent_revision_id:None,base_revision_id:None,
                        source_revision_id:source.id.clone(),mode_snapshot:s.mode.clone(),resolved_mode:draft.draft.resolved_mode,
                        rewrite_fallback:None,rewrite_recovery:None,blocks:draft.draft.blocks,kind:RevisionKind::Adopt,
                        creation_reason:CreationReason::History,created_at:now(),
                    },
                    review_issues:draft.review_issues,
                }
            });
            let message=rewrite_fallback::failure_message(&error,s.processing_stage,s.recovery_candidate.is_some());
            let mut failure:ApiError=error.into();
            failure.message=message;
            Some(failure)
        });
    }
    fn finish_failed(&self,id:&str,generation:u64,resources_released:bool,error:impl FnOnce(&mut ActiveSession)->Option<ApiError>) {
        {let mut i=self.inner.lock().unwrap();if let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation){
            let Some(error)=error(s).map(|error|error.for_session(id,generation))else{return;};
            s.worker_released=resources_released;
            if s.phase!=SessionPhase::Ready {s.discard_input_context();}
            if !matches!(s.phase,SessionPhase::Cancelled|SessionPhase::Ready)&&!s.error.as_ref().is_some_and(|e|matches!(e.code.as_str(),"cancel_cleanup_failed"|"asr_retry_expired")){s.phase=if matches!(error.code.as_str(),"asr_finish_timeout"|"asr_disconnected"|"audio_incomplete"|"audio_capture_stalled"|"audio_capture_device_error"|"audio_capture_queue_overflow"|"audio_capture_malformed"|"recording_limit"|"cache_overflow"|"capture_overflow"|"missing_order"|"invalid_order"|"conflicting_order"|"conflicting_final"|"incomplete_source"|"asr_closed"|"asr_send_timeout"|"asr_receive_failed"|"invalid_final"|"invalid_asr_event")||(error.stage=="asr"&&s.first_samples){SessionPhase::Incomplete}else{SessionPhase::Failed};s.finished_intent=Some(Instant::now());self.diagnostics.outcome(s.diagnostic_trace.as_ref(),"failed",Some(&error.code));s.error=Some(error);}
        }}self.publish_session();self.changed();
    }
    fn valid_active(&self,id:&str,generation:u64)->bool {self.inner.lock().unwrap().active.as_ref().is_some_and(|s|s.id==id&&s.generation==generation&&!s.cancel.is_cancelled())}
    fn accept_rewrite_stage(&self,id:&str,generation:u64,stage:rewrite::execution::RequestStage){
        use rewrite::execution::RequestStage;
        let changed={let mut i=self.inner.lock().unwrap();let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation&&!s.cancel.is_cancelled()&&s.phase==SessionPhase::Rewriting)else{return;};
            let recovering=s.processing_stage.is_some_and(|value|value.starts_with("recovery"));
            let next=match (recovering,stage){
                (false,RequestStage::Generation)=>"generation",(false,RequestStage::Review)=>"review",
                (false,RequestStage::Repair)=>"repair",(false,RequestStage::FinalReview)=>"finalReview",
                (true,RequestStage::Generation)=>"recoveryGeneration",(true,RequestStage::Review)=>"recoveryReview",
                (true,RequestStage::Repair)=>"recoveryRepair",(true,RequestStage::FinalReview)=>"recoveryFinalReview",
            };
            let changed=s.processing_stage!=Some(next);s.processing_stage=Some(next);changed};
        if changed{self.publish_session();}
    }
    fn recording_progress(&self,id:&str,generation:u64,duration_ms:u64)->bool {
        let (publish,reached)={let mut i=self.inner.lock().unwrap();
            let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation&&!s.cancel.is_cancelled()&&!s.stop.load(Ordering::SeqCst)&&matches!(s.phase,SessionPhase::Starting|SessionPhase::Recording))else{return false;};
            s.capture_duration_ms=duration_ms;
            let remaining=recording_limit_remaining(duration_ms,s.recording_limit_ms);
            let publish=remaining.map(|ms|ms.div_ceil(1000))!=s.recording_limit_remaining_ms.map(|ms|ms.div_ceil(1000));
            s.recording_limit_remaining_ms=remaining;
            let reached=remaining==Some(0);
            if reached {
                // A product cutoff completes this segment. It is not user
                // cancellation, and must let batch ASR receive its Finish.
                s.apply_recording_cutoff();
            }
            (publish||reached,reached)
        };
        if publish {self.publish_session();}
        reached
    }
    fn finalize_capture_limit(&self,id:&str,generation:u64,summary:&CaptureSummary,frame_limit_reached:bool) {
        // A manual Stop or a stale progress heartbeat can precede the final raw
        // tail. Settle the policy from actual samples before ASR sees Finish.
        // Cancellation and a newer session always take precedence.
        if summary.cancelled{return;}
        let publish={let mut inner=self.inner.lock().unwrap();let Some(s)=inner.active.as_mut().filter(|s|
            s.id==id&&s.generation==generation&&!s.cancel.is_cancelled()
                &&matches!(s.phase,SessionPhase::Starting|SessionPhase::Recording|SessionPhase::FinalizingAsr))else{return;};
            let raw_limit_reached=summary.input_sample_rate>0&&u128::from(summary.captured_samples)*1000
                >=u128::from(s.recording_limit_ms)*u128::from(summary.input_sample_rate);
            if !raw_limit_reached&&!frame_limit_reached{return;}
            s.apply_recording_cutoff();true};
        if publish{self.publish_session();}
    }

    async fn record_pipeline(self:Arc<Self>,id:String,generation:u64,config:ProviderConfig,prefs:Preferences,_mode:ModeSnapshot,dictionary:DictionarySnapshot,secrets:credentials::SessionCredentials) {
        let trace=self.trace(&id,generation);
        if !self.valid_active(&id,generation){self.fail(&id,generation,ApiError::new("cancelled","session","口述已取消"),platform::audio::capture_resources_released());return;}
        let attempt=Uuid::new_v4().to_string();
        let (cancel,stop)={let mut i=self.inner.lock().unwrap();let s=i.active.as_mut().unwrap();s.asr_attempt_id=Some(attempt.clone());(s.cancel.clone(),s.stop.clone())};
        self.diagnostics.attempt(trace.as_ref(),&attempt);
        let (audio_tx,audio_rx)=mpsc::channel(4);
        let (done_tx,done_rx)=oneshot::channel();
        let capture_hub=Arc::clone(&self);let capture_id=id.clone();let capture_cancel=cancel.clone();
        std::thread::spawn(move|| {
            let result=pump_audio(&capture_hub,&capture_id,generation,prefs.microphone_id.as_deref(),prefs.soft_voice_enabled,audio_tx,capture_cancel,stop);
            // A startup/drain timeout may return before the WASAPI owner drops.
            // Keep admission closed until the actual platform owner releases.
            while !platform::audio::capture_resources_released(){std::thread::sleep(Duration::from_millis(10));}
            {let mut i=capture_hub.inner.lock().unwrap();if let Some(s)=i.active.as_mut().filter(|s|s.id==capture_id&&s.generation==generation){s.worker_released=true;}}
            capture_hub.publish_session();
            let _=done_tx.send(result);
        });
        let event_hub=Arc::clone(&self);let event_id=id.clone();let event_attempt=attempt.clone();let callback_trace=trace.clone();
        // Diagnostic progress has no AppHub state lock, UI publish or business side effect.
        let callback=Arc::new(move|progress:AsrProgress|match progress {
            AsrProgress::Diagnostics(metadata)=>event_hub.diagnostics.asr(callback_trace.as_ref(),&metadata),
            progress=>event_hub.accept_asr_progress(&event_id,generation,&event_attempt,progress),
        });
        let patches = |patch| self.accept_caption_patch(&id, generation, &attempt, patch);
        let result=asr::run_with_updates(config.clone(),secrets.asr,prefs.language.clone(),dictionary,attempt.clone(),audio_rx,cancel.clone(),callback,Some(&patches)).await;
        if result.is_ok(){self.diagnostics.mark(trace.as_ref(),Stage::FinalAsrReceived);}
        // Any ASR early failure aborts capture; normal finish has already drained it.
        if result.is_err(){let i=self.inner.lock().unwrap();if let Some(s)=i.active.as_ref().filter(|s|s.id==id&&s.generation==generation){s.stop.store(true,Ordering::SeqCst);}}
        let capture=tokio::time::timeout(Duration::from_secs(5),done_rx).await;
        let CaptureOutcome{summary,cache,send_failure}=match capture {
            Ok(Ok(Ok(v)))=>v,
            Ok(Ok(Err(e)))=>{self.fail(&id,generation,e,platform::audio::capture_resources_released());return;}
            _=>{self.fail(&id,generation,ApiError::new("capture_cleanup_failed","audio","采音资源尚未确认释放，请退出重开"),platform::audio::capture_resources_released());return;}
        };
        self.diagnostics.lengths(trace.as_ref(),summary.duration_ms(),None);
        let cache_created=Instant::now();
        self.accept_capture_cache(&id,generation,&summary,cache,cache_created);
        self.schedule_audio_cache_expiry(id.clone(),cache_created);
        if let Some(error)=capture_failure(&summary){self.fail(&id,generation,error,true);return;}
        if let Some(error)=send_failure {
            // Preserve specific remote errors when a failing ASR closed the
            // queue first. A local drain timeout explains audio_disconnected.
            let failure=match result {
                Err(remote) if remote.code!="audio_disconnected"=>remote.into(),
                _=>error,
            };
            self.fail(&id,generation,failure,true);
            return;
        }
        let items=match result {Ok(v) if summary.complete&&!summary.cancelled=>v,Ok(_)=>{self.fail(&id,generation,ApiError::new("audio_incomplete","audio","采音未完整结束，可复制已有字幕"),true);return;},Err(e)=>{self.fail(&id,generation,e.into(),true);return;}};
        if items.is_empty(){self.fail(&id,generation,ApiError::new("empty_recording","asr","未识别到有效语音"),true);return;}
        let source=SourceRevision{id:Uuid::new_v4().to_string(),session_id:id.clone(),asr_attempt_id:attempt,generation,provider:config.provider.clone(),model:config.asr_model.clone(),adapter_version:config.adapter_version.clone(),complete:true,items,created_at:now()};
        self.diagnostics.lengths(trace.as_ref(),summary.duration_ms(),Some(source.text_char_count()));
        if !self.valid_active(&id,generation){return;}
        if let Err(error)=self.checkpoint_async(&id,generation,source).await{self.fail(&id,generation,error,true);return;}
        self.finish_rewrite(id,generation,secrets.rewrite).await;
    }

    fn prepare_checkpoint(&self,id:&str,generation:u64,source:SourceRevision)->Result<(SessionSeed,String,Arc<CommitGuard>)> {
        let guard=self.record_guard(id,generation);let mut i=self.inner.lock().unwrap();let s=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation&&!s.cancel.is_cancelled()).ok_or_else(||ApiError::new("cancelled","session","口述已取消").for_session(id,generation))?;
        let end=s.ended_at.clone().unwrap_or_else(||chrono::Local::now().to_rfc3339());let local=chrono::DateTime::parse_from_rfc3339(&end).map_err(|_|ApiError::new("invalid_clock","session","本机结束时间无效").for_session(id,generation))?;
        let seed=SessionSeed{id:id.into(),generation,started_at:s.started_at.clone(),ended_at:end.clone(),capture_duration_ms:s.capture_duration_ms,end_local_date:local.format("%Y-%m-%d").to_string(),time_zone:local.offset().to_string(),storage_policy:if s.prefs.keep_history{StoragePolicy::History}else{StoragePolicy::MemoryOnly},mode_snapshot:s.mode.clone()};
        // With an immutable complete source, only save/rewrite retries remain.
        // Release raw audio now, keeping the original text-retention deadline.
        s.cache=None;s.cache_complete=false;
        s.source=Some(source.clone());s.phase=SessionPhase::Rewriting;let pending_id=Uuid::new_v4().to_string();s.pending=Some((pending_id.clone(),PendingCommit::Source(seed.clone(),source)));s.db_pending+=1;
        Ok((seed,pending_id,guard))
    }
    fn checkpoint_receipt(&self,id:&str,generation:u64,pending_id:String,result:Result<DbValue>)->Result<()> {
        let mut i=self.inner.lock().unwrap();if let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation){s.db_pending=s.db_pending.saturating_sub(1);
            if result.is_ok()&&s.pending.as_ref().is_some_and(|(key,_)|key==&pending_id){s.pending=None;self.diagnostics.mark(s.diagnostic_trace.as_ref(),Stage::SourceCheckpointCommitted);}}
        result.map_err(|mut error|{error=error.for_session(id,generation);error.pending_commit_id=Some(pending_id);error.commit_stage=Some("sourceCheckpoint".into());error.can_retry_save=true;error.retry_kind=Some("save".into());error})?;Ok(())
    }
    #[cfg(test)]
    fn checkpoint(&self,id:&str,generation:u64,source:SourceRevision)->Result<()> {
        let(seed,pending,guard)=self.prepare_checkpoint(id,generation,source.clone())?;
        let result=self.db_blocking(DbCommand::Checkpoint{seed,source},Some(guard),DbPriority::Critical);self.checkpoint_receipt(id,generation,pending,result)
    }
    async fn checkpoint_async(self:&Arc<Self>,id:&str,generation:u64,source:SourceRevision)->Result<()> {
        let(seed,pending,guard)=self.prepare_checkpoint(id,generation,source.clone())?;let hub=Arc::clone(self);let id=id.to_owned();
        self.db_command_workers.fetch_add(1,Ordering::SeqCst);
        tokio::spawn(async move{let _lease=CommandLease(Arc::clone(&hub));let result=hub.db_write(DbCommand::Checkpoint{seed,source},guard,DbPriority::Critical).await;hub.checkpoint_receipt(&id,generation,pending,result)}).await.map_err(|_|ApiError::new("save_interrupted","storage","来源保存未确认，请核对本机记录"))?
    }
    fn recording_rewrite_dictionary(&self,id:&str,generation:u64)->Option<DictionarySnapshot> {
        let i=self.inner.lock().unwrap();
        i.active.as_ref().filter(|s|s.id==id&&s.generation==generation&&!s.cancel.is_cancelled()).map(|s|s.dictionary.clone())
    }
    async fn finish_rewrite(self:&Arc<Self>,id:String,generation:u64,secret:String) {
        // Reuse the vocabulary frozen when this recording began, not a live
        // dictionary that the user may have changed while speaking.
        let Some(dictionary)=self.recording_rewrite_dictionary(&id,generation)else{return;};
        let recovery_dictionary=dictionary.clone();let recovery_secret=secret.clone();
        self.finish_rewrite_with_recovery_policy(id,generation,move|config,mode,source,cancel,execution,context|async move{
            rewrite::rewrite_with_optional_context(&config,&secret,&mode,&source,&dictionary,cancel,execution,context.as_ref()).await
        },move|config,mode,source,cancel,execution,context|async move{
            rewrite::automatic_recovery(&config,&recovery_secret,&mode,&source,&recovery_dictionary,cancel,execution,context).await
        },None::<RewriteWaitPolicy>,|hub,id,generation| {
            let hub=Arc::clone(hub);let id=id.to_owned();
            tokio::task::spawn_blocking(move||hub.initial_delivery(&id,generation));
        }).await;
    }

    // Private completion seam: tests supply a parsed fixture future while using
    // the same checkpoint, cancellation, storage and delivery gates. Production
    // always uses the cloud wrapper, with its allowlisted endpoint and a source-bound wait budget.
    #[cfg(test)]
    async fn finish_rewrite_with<F>(self:&Arc<Self>,id:String,generation:u64,
        generate:impl FnOnce(ProviderConfig,ModeSnapshot,SourceRevision,CancellationToken,rewrite::execution::RewriteExecution)->F)
        where F:std::future::Future<Output=std::result::Result<rewrite::RewriteResult,CloudError>> {
        self.finish_rewrite_with_policy(id,generation,generate,None::<RewriteWaitPolicy>,|hub,id,generation| {
            let hub=Arc::clone(hub);let id=id.to_owned();
            tokio::task::spawn_blocking(move||hub.initial_delivery(&id,generation));
        }).await;
    }
    // The delivery seam permits real SQLite/coordinator tests without host input or clipboard IO.
    // None selects production policy from the same frozen snapshot sent to the provider;
    // tests can inject a fixed budget without changing the production selection path.
    #[cfg(test)]
    async fn finish_rewrite_with_policy<F>(self:&Arc<Self>,id:String,generation:u64,
        generate:impl FnOnce(ProviderConfig,ModeSnapshot,SourceRevision,CancellationToken,rewrite::execution::RewriteExecution)->F,
        policy:impl Into<Option<RewriteWaitPolicy>>,deliver:impl FnOnce(&Arc<Self>,&str,u64))
        where F:std::future::Future<Output=std::result::Result<rewrite::RewriteResult,CloudError>> {
        self.finish_rewrite_with_context_policy(id,generation,|config,mode,source,cancel,execution,_context|
            generate(config,mode,source,cancel,execution),policy,deliver).await;
    }
    #[cfg(test)]
    async fn finish_rewrite_with_context_policy<F>(self:&Arc<Self>,id:String,generation:u64,
        generate:impl FnOnce(ProviderConfig,ModeSnapshot,SourceRevision,CancellationToken,rewrite::execution::RewriteExecution,Option<WritingContext>)->F,
        policy:impl Into<Option<RewriteWaitPolicy>>,deliver:impl FnOnce(&Arc<Self>,&str,u64))
        where F:std::future::Future<Output=std::result::Result<rewrite::RewriteResult,CloudError>> {
        // Existing tests exercise failed finalization. Recovery-route
        // regressions use the same coordinator with a real loopback transport.
        self.finish_rewrite_with_recovery_policy(id,generation,generate,|_,_,_,_,_,_|async {
            Err(CloudError::new("rewrite_network","rewrite","synthetic recovery unavailable"))
        },policy,deliver).await;
    }
    // Subscribe before checking the flags. Either the signal or the observed
    // state covers completion between the native worker and our first poll.
    async fn wait_for_stop_context(&self, id:&str, generation:u64, deadline:tokio::time::Instant) {
        loop {
            let changed = self.stop_context_changed.notified();
            let cancel = {
                let inner = self.inner.lock().unwrap();
                let Some(s) = inner.active.as_ref().filter(|s| s.id==id && s.generation==generation)
                    else { return; };
                if !app_writing::accepts_stop_context(s) || s.input_context_frozen { return; }
                let app = &s.prefs.app_writing;
                let scene = app.enabled && s.mode.mode_id=="auto" && s.mode.rules.is_empty();
                if !((s.input_context_capture_pending && app.input_context_enabled)
                    || (s.target_capture_pending && (app.input_context_enabled || scene))) { return; }
                s.cancel.clone()
            };
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep_until(deadline) => return,
                _ = changed => {}
            }
        }
    }

    async fn finish_rewrite_with_recovery_policy<F,R>(self:&Arc<Self>,id:String,generation:u64,
        generate:impl FnOnce(ProviderConfig,ModeSnapshot,SourceRevision,CancellationToken,rewrite::execution::RewriteExecution,Option<WritingContext>)->F,
        recover:impl FnOnce(ProviderConfig,ModeSnapshot,SourceRevision,CancellationToken,rewrite::execution::RewriteExecution,rewrite::RecoveryInput)->R,
        policy:impl Into<Option<RewriteWaitPolicy>>,deliver:impl FnOnce(&Arc<Self>,&str,u64))
        where F:std::future::Future<Output=std::result::Result<rewrite::RewriteResult,CloudError>>,
              R:std::future::Future<Output=std::result::Result<rewrite::RewriteResult,CloudError>> {
        let trace=self.trace(&id,generation);
        let policy={let i=self.inner.lock().unwrap();let Some(s)=i.active.as_ref().filter(|s|s.id==id&&s.generation==generation&&!s.cancel.is_cancelled())else{return;};
            policy.into().unwrap_or_else(||RewriteWaitPolicy::for_source(s.source.as_ref().expect("checkpoint before rewrite")))};
        let rewrite_deadline=tokio::time::Instant::now()+policy.deadline;
        // ASR finalization overlaps stop-time capture. Give it a bounded grace
        // inside the existing total rewrite deadline, never an extra budget.
        let context_deadline=(tokio::time::Instant::now()+Duration::from_millis(600)).min(rewrite_deadline);
        self.wait_for_stop_context(&id,generation,context_deadline).await;
        // Freeze the scene before generation. A late target inspection may still
        // authorize delivery, but cannot change this draft's presentation policy.
        let (config,mode,source,cancel,reason,mut writing_context)={let mut i=self.inner.lock().unwrap();let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation&&!s.cancel.is_cancelled())else{return;};
            let source=s.source.clone().unwrap();let frozen=app_writing::freeze(s);
            s.writing_scene=frozen.as_ref().map(|context|context.scene);
            s.input_context_status=if !s.prefs.app_writing.input_context_enabled {InputContextStatus::Disabled}
                else if frozen.as_ref().is_some_and(|context|context.input.is_some()){InputContextStatus::Available}else{InputContextStatus::Unavailable};
            s.input_context=None;s.input_context_frozen=true;s.processing_stage=Some("generation");s.recovery_candidate=None;
            (s.config.clone(),s.mode.clone(),source,s.cancel.clone(),s.reason,frozen)};
        self.publish_session();
        self.diagnostics.rewrite_started(trace.as_ref(),rewrite::production_protocol_version_with_context(&config,&mode,writing_context.as_ref()),policy.deadline.as_millis().min(u64::MAX as u128) as u64);
        let profile_event_id=if reason==CreationReason::Retry{format!("{}:retry:{}",id,Uuid::new_v4())}else{id.clone()};
        let event_kind=if reason!=CreationReason::NormalInitial||self.inner.lock().unwrap().active.as_ref().is_some_and(|s|s.id==id&&s.onboarding_lesson.is_some()){personalization::PersonalizationEventKind::Preview}else{personalization::PersonalizationEventKind::Normal};
        let profile_started=Instant::now();
        let profile_event=personalization::task_event(&profile_event_id,event_kind,writing_context.as_ref(),personalization::PersonalizationEventStatus::Started,0);
        let profile_dispatch=personalization::DispatchTracker::default();
        self.enqueue_personalization_event(profile_event.clone());
        let rewrite_cancel=cancel.child_token();
        let observer_hub=Arc::downgrade(self);let observer_trace=trace.clone();let observer_id=id.clone();
        let execution=rewrite::execution::RewriteExecution::observed(rewrite_deadline,move|event|{
            if let Some(hub)=observer_hub.upgrade(){if event.finished_at.is_none(){hub.accept_rewrite_stage(&observer_id,generation,event.stage);}hub.diagnostics.rewrite_request(observer_trace.as_ref(),event);}
        });
        let execution=profile_dispatch.observe(execution,writing_context.as_ref());
        let recovery_execution=execution.clone();
        let primary_draft=Arc::new(Mutex::new(None));
        let primary_slot=primary_draft.clone();
        let execution=execution.with_reviewable_observer(move|draft|*primary_slot.lock().unwrap()=Some(draft));
        let generated=tokio::select! {
            biased;
            _=cancel.cancelled()=>Err(CloudError::new("cancelled","rewrite","已取消整理")),
            result=tokio::time::timeout_at(rewrite_deadline,generate(config.clone(),mode.clone(),source.clone(),rewrite_cancel.clone(),execution,writing_context.clone()))=>match result {
                Ok(result)=>result,
                Err(_)=>{rewrite_cancel.cancel();Err(CloudError::new("rewrite_timeout","rewrite","整理等待已结束，尝试兜底自动整理"))},
            },
        };
        // A completed parser/transport response cannot revive a cancelled or
        // replaced session, even if its future returned success after cutoff.
        if !self.valid_active(&id,generation){
            self.diagnostics.rewrite_finished(trace.as_ref(),RewriteOutcome::Cancelled,None,Some("cancelled"));
            self.enqueue_personalization_event(profile_dispatch.finished(&profile_event,personalization::PersonalizationEventStatus::Cancelled,profile_started.elapsed().as_millis() as u64));
            return;
        }
        // Synchronous decoding/validation can finish without yielding to the
        // timer. It must not turn an already expired request into a late paste.
        let generated=if tokio::time::Instant::now()>=rewrite_deadline && generated.is_ok() {
            rewrite_cancel.cancel();
            Err(CloudError::new("rewrite_timeout","rewrite","整理等待已结束，尝试兜底自动整理"))
        } else { generated };
        let (generated,rewrite_recovery)=match generated {
            Ok(value)=>{
                self.diagnostics.mark(trace.as_ref(),Stage::RewriteValidated);
                self.diagnostics.rewrite_finished(trace.as_ref(),RewriteOutcome::Validated,None,None);
                (value,None)
            },
            Err(error)=>{
                let fallback=rewrite_fallback::fallback_reason(&error);
                let eligible=matches!(reason,CreationReason::NormalInitial|CreationReason::Retry) && fallback.is_some() && rewrite::validate_source(&source).is_ok()
                    && source.session_id==id && source.generation==generation
                    && self.inner.lock().unwrap().active.as_ref().is_some_and(|s|s.id==id&&s.generation==generation
                        && s.phase==SessionPhase::Rewriting && s.pending.is_none() && s.db_pending==0
                        && (reason==CreationReason::Retry || !s.original_delivery_revoked || s.prefs.delivery_mode==DeliveryMode::Preview)
                        && s.source.as_ref().is_some_and(|saved|saved==&source));
                if !eligible {
                    self.diagnostics.rewrite_finished(trace.as_ref(),if error.code=="cancelled" {RewriteOutcome::Cancelled} else {RewriteOutcome::Failed},None,Some(&error.code));
                    let status=if error.code=="cancelled"{personalization::PersonalizationEventStatus::Cancelled}else{personalization::PersonalizationEventStatus::Failed};
                    self.enqueue_personalization_event(profile_dispatch.finished(&profile_event,status,profile_started.elapsed().as_millis() as u64));
                    let draft=primary_draft.lock().unwrap().take().map(|draft|(draft,writing_context.as_ref()));
                    self.fail_rewrite(&id,generation,error,draft);return;
                }
                self.diagnostics.mark(trace.as_ref(),Stage::RewriteFallbackSelected);
                // Do not publish/paste a basic result while recovery is in flight.
                // A new child and clock allow recovery after primary timeout.
                rewrite_cancel.cancel();
                let recovery_context=rewrite_fallback::automatic_context(writing_context.as_ref());
                // A context-free primary switches contracts at recovery, so its
                // output must never be used as the draft for a different context.
                let recovery_input = {
                    let candidate = primary_draft.lock().unwrap();
                    rewrite::RecoveryInput::for_attempt(recovery_context.clone(), &recovery_execution,
                        &error, writing_context.as_ref().and(candidate.as_ref()))
                };
                {
                    let mut inner=self.inner.lock().unwrap();
                    if let Some(s)=inner.active.as_mut().filter(|s|s.id==id&&s.generation==generation&&!s.cancel.is_cancelled()) {
                        s.processing_stage=Some(if recovery_input.resumes_review() {"recoveryReview"} else {"recoveryGeneration"});
                    }
                }
                self.publish_session();
                let wait=rewrite_fallback::automatic_wait(&source);
                let deadline=tokio::time::Instant::now()+wait;
                let recovery_draft=Arc::new(Mutex::new(None));
                let recovery_slot=recovery_draft.clone();
                let execution=recovery_execution.recovery(deadline)
                    .with_reviewable_observer(move|draft|*recovery_slot.lock().unwrap()=Some(draft));

                let recovery_cancel=cancel.child_token();
                self.diagnostics.automatic_recovery_started(trace.as_ref(),wait.as_millis() as u64);
                let recovered=tokio::select! {
                    biased;
                    _=cancel.cancelled()=>Err(CloudError::new("cancelled","rewrite","已取消整理")),
                    result=tokio::time::timeout_at(deadline,recover(config,mode.clone(),source.clone(),recovery_cancel.clone(),execution,recovery_input))=>
                        result.unwrap_or_else(|_|Err(CloudError::new("rewrite_timeout","rewrite","自动整理兜底等待已结束"))),
                };
                let recovered=if tokio::time::Instant::now()>=deadline && recovered.is_ok() {
                    Err(CloudError::new("rewrite_timeout","rewrite","自动整理兜底等待已结束"))
                }else{recovered};
                recovery_cancel.cancel();
                self.diagnostics.automatic_recovery_finished(trace.as_ref(),recovered.as_ref().err().map(|e|e.code.as_str()));
                if !self.valid_active(&id,generation) || recovered.as_ref().err().is_some_and(|e|e.code=="cancelled") {
                    self.diagnostics.rewrite_finished(trace.as_ref(),RewriteOutcome::Cancelled,None,Some("cancelled"));
                    self.enqueue_personalization_event(profile_dispatch.finished(&profile_event,personalization::PersonalizationEventStatus::Cancelled,profile_started.elapsed().as_millis() as u64));
                    return;
                }
                let (draft,kind)=match recovered {
                    Ok(draft)=>{
                        self.diagnostics.rewrite_finished(trace.as_ref(),RewriteOutcome::Fallback,fallback,Some(&error.code));
                        writing_context=Some(recovery_context);
                        self.diagnostics.mark(trace.as_ref(),Stage::RewriteValidated);
                        (draft,RewriteRecoveryKind::AutomaticRewrite)
                    },
                    Err(recovery_error)=>{
                        // Keep reviewable text in memory only until explicit adoption.
                        self.diagnostics.rewrite_finished(trace.as_ref(),RewriteOutcome::Failed,None,Some(&error.code));
                        self.enqueue_personalization_event(profile_dispatch.finished(&profile_event,personalization::PersonalizationEventStatus::Failed,profile_started.elapsed().as_millis() as u64));
                        let draft=recovery_draft.lock().unwrap().take().map(|draft|(draft,Some(&recovery_context)))
                            .or_else(||primary_draft.lock().unwrap().take().map(|draft|(draft,writing_context.as_ref())));
                        self.fail_rewrite(&id,generation,recovery_error,draft);return;
                    },
                };
                (draft,Some(RewriteRecovery{kind,cause:fallback.expect("eligible recovery reason")}))
            },
        };
        if let Some(context)=writing_context.as_ref() {let mut i=self.inner.lock().unwrap();if let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation){s.writing_scene=Some(context.scene);s.input_context_status=if context.input.is_some(){InputContextStatus::Available}else if s.prefs.app_writing.input_context_enabled{InputContextStatus::Unavailable}else{InputContextStatus::Disabled};}}
        let status=if rewrite_recovery.is_some(){personalization::PersonalizationEventStatus::Fallback}else{personalization::PersonalizationEventStatus::Success};
        self.enqueue_personalization_event(profile_dispatch.finished(&profile_event,status,profile_started.elapsed().as_millis() as u64));
        if !self.valid_active(&id,generation){return;}
        let receipt=writing_context.as_ref().map(|context|crate::core::writing_context::WritingReceipt{personalization:context.personalization.clone(),scene:context.scene,language:context.language,context_used:context.input.is_some(),contract_version:rewrite::writing_context::VERSION.into()});
        let output=OutputRevision{writing_receipt:receipt, confirmed_context:None, id:Uuid::new_v4().to_string(),session_id:id.clone(),parent_revision_id:None,base_revision_id:None,source_revision_id:source.id,mode_snapshot:mode,resolved_mode:generated.resolved_mode,rewrite_fallback:None,rewrite_recovery,blocks:generated.blocks,kind:RevisionKind::Initial,creation_reason:reason,created_at:now()};
        if let Err(e)=self.commit_output_async(&id,generation,output).await{self.fail(&id,generation,e,true);return;}
        self.publish_session();self.changed();deliver(self,&id,generation);
    }
    fn prepare_output(&self,id:&str,generation:u64,output:OutputRevision)->Result<(String,Arc<CommitGuard>)> {
        let record_guard=self.record_guard(id,generation);let mut i=self.inner.lock().unwrap();let s=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation&&(!s.cancel.is_cancelled()||s.phase==SessionPhase::Ready)).ok_or_else(||ApiError::new("cancelled","session","口述已取消").for_session(id,generation))?;
        if record_guard.is_cancelled(){return Err(ApiError::new("cancelled","session","口述已取消").for_session(id,generation));}
        let guard=if output.writing_receipt.as_ref().is_some_and(|r|r.personalization.is_some()){let g=record_guard.operation();s.personalization_commit=Some(g.clone());g}else{record_guard};
        let pending_id=Uuid::new_v4().to_string();s.pending=Some((pending_id.clone(),PendingCommit::Ready(output)));s.db_pending+=1;Ok((pending_id,guard))
    }
    fn output_receipt(&self,id:&str,generation:u64,pending_id:String,output:OutputRevision,guard:Arc<CommitGuard>,result:Result<DbValue>)->Result<()> {
        let mut i=self.inner.lock().unwrap();if let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation){s.db_pending=s.db_pending.saturating_sub(1);
            if result.is_ok()&&!guard.is_cancelled()&&!s.cancel.is_cancelled(){s.personalization_commit=None;s.pending=None;s.output=Some(output);s.phase=SessionPhase::Ready;s.finished_intent=Some(Instant::now());s.cache=None;s.cache_complete=false;s.error=None;
                self.diagnostics.mark(s.diagnostic_trace.as_ref(),Stage::ReadyCommitted);self.diagnostics.outcome(s.diagnostic_trace.as_ref(),"ready",None);
                s.delivery_worker_released=!(s.reason==CreationReason::NormalInitial&&s.prefs.delivery_mode==DeliveryMode::Direct&&!s.cancel.is_cancelled());}}
        result.map_err(|mut error|{error=error.for_session(id,generation);error.pending_commit_id=Some(pending_id);error.commit_stage=Some("ready".into());error.can_retry_save=true;error.retry_kind=Some("save".into());error})?;Ok(())
    }
    #[cfg(test)]
    fn commit_output(&self,id:&str,generation:u64,output:OutputRevision)->Result<()> {
        let(pending,guard)=self.prepare_output(id,generation,output.clone())?;let result=self.db_blocking(DbCommand::Ready{output:output.clone()},Some(Arc::clone(&guard)),DbPriority::Critical);self.output_receipt(id,generation,pending,output,guard,result)
    }
    async fn commit_output_async(self:&Arc<Self>,id:&str,generation:u64,output:OutputRevision)->Result<()> {
        let(pending,guard)=self.prepare_output(id,generation,output.clone())?;let hub=Arc::clone(self);let id=id.to_owned();self.db_command_workers.fetch_add(1,Ordering::SeqCst);
        tokio::spawn(async move{let _lease=CommandLease(Arc::clone(&hub));let result=hub.db_write(DbCommand::Ready{output:output.clone()},Arc::clone(&guard),DbPriority::Critical).await;hub.output_receipt(&id,generation,pending,output,guard,result)}).await.map_err(|_|ApiError::new("save_interrupted","storage","结果保存未确认，请核对本机记录"))?
    }

    fn prepare_use_source(&self,p:&Value,saved:&HistoryDetail)->Result<(String,u64,Arc<CommitGuard>)> {
        let id=saved.session.seed.id.clone();
        if p.get("sourceRevisionId").and_then(Value::as_str).is_some_and(|s|s!=saved.source.id){return Err(ApiError::new("revisionConflict","recovery","来源已经变化"));}
        let generation=match p.get("expectedGeneration"){Some(value)=>value.as_u64().ok_or_else(||ApiError::new("invalid_payload","recovery","来源版本无效"))?,None=>saved.session.seed.generation};
        if generation!=saved.session.seed.generation{return Err(ApiError::new("stale_session","recovery","识别稿版本已经变化"));}
        let guard=self.record_guard(&id,generation);
        {let mut i=self.inner.lock().unwrap();self.auxiliary_available()?;if let Some(s)=i.active.as_mut().filter(|s|s.id==id){
            if s.generation!=generation{return Err(ApiError::new("stale_session","recovery","当前口述版本已经变化"));}
            if s.busy()||s.pending.is_some(){return Err(ApiError::new("session_busy","recovery","请等待处理释放或先重试保存"));}s.db_pending+=1;}}
        Ok((id,generation,guard))
    }
    fn use_source_receipt(&self,id:&str,generation:u64,result:Result<DbValue>)->Result<Value> {
        {let mut i=self.inner.lock().unwrap();if let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation){s.db_pending=s.db_pending.saturating_sub(1);}}
        let detail=db_detail(result?)?;
        if self.sync_first_adoption(id,&detail){let mut i=self.inner.lock().unwrap();if let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation){s.reason=CreationReason::UseSource;}}
        self.publish_session();self.publish("recovery.changed",Value::Null);wire(detail)
    }
    pub fn use_source(&self,p:&Value)->Result<Value> {
        let _operation=self.reserve_content_operation()?;
        let id=p.get("sessionId").or_else(||p.get("resultId")).and_then(Value::as_str).ok_or_else(||ApiError::new("invalid_payload","recovery","缺少来源身份"))?;
        let saved=db_detail(self.db_blocking(DbCommand::GetResult{session_id:id.into()},None,DbPriority::Normal)?)?;let(id,generation,guard)=self.prepare_use_source(p,&saved)?;
        let result=self.db_blocking(DbCommand::UseSource{session_id:id.clone(),expected_generation:generation,created_at:now()},Some(guard),DbPriority::Critical);self.use_source_receipt(&id,generation,result)
    }
    pub async fn use_source_async(&self,p:&Value)->Result<Value> {
        let _operation=self.reserve_content_operation()?;
        let id=p.get("sessionId").or_else(||p.get("resultId")).and_then(Value::as_str).ok_or_else(||ApiError::new("invalid_payload","recovery","缺少来源身份"))?;
        let saved=db_detail(self.db_read(DbCommand::GetResult{session_id:id.into()}).await?)?;let(id,generation,guard)=self.prepare_use_source(p,&saved)?;
        let result=self.db_write(DbCommand::UseSource{session_id:id.clone(),expected_generation:generation,created_at:now()},guard,DbPriority::Critical).await;self.use_source_receipt(&id,generation,result)
    }
    pub async fn retry_save(self:&Arc<Self>,p:&Value)->Result<Value> {
        let retry_intent=Instant::now();
        let (id,generation,pending_id,pending)={let mut i=self.inner.lock().unwrap();let s=matching(&mut i,p)?;
            if s.busy(){return Err(ApiError::new("session_busy","recovery","正在释放上一条操作"));}
            let (pending_id,pending)=s.pending.clone().ok_or_else(||ApiError::new("save_expired","recovery","没有可重试的保存"))?;
            if text(p,"pendingCommitId")?!=pending_id{return Err(ApiError::new("save_expired","recovery","保存身份已过期"));}
            (s.id.clone(),s.generation,pending_id,pending)};
        match pending {
            PendingCommit::Source(_seed,source)=>{
                {let mut i=self.inner.lock().unwrap();let s=matching(&mut i,p)?;
                    if s.id!=id||s.generation!=generation||s.busy()||s.pending.as_ref().is_none_or(|(key,_)|key!=&pending_id){return Err(ApiError::new("save_expired","recovery","保存请求已过期"));}
                    s.cancel=CancellationToken::new();s.reason=CreationReason::Retry;s.original_delivery_revoked=true;s.processing_worker_released=false;s.error=None;s.caption_render_token=None;
                    s.diagnostic_trace=self.diagnostics.begin(&s.id,s.generation,Origin::SaveRetry,retry_intent,&s.config,&s.mode);self.diagnostics.attempt(s.diagnostic_trace.as_ref(),s.asr_attempt_id.as_deref().unwrap_or(""));
                }
                let processing=self.processing_lease(&id,generation);
                if let Err(error)=self.checkpoint_async(&id,generation,source).await{self.fail(&id,generation,error.clone(),true);return Err(error);}
                // Saving the complete local source never depends on a cloud
                // endpoint or Key. Cloud preflight is a separate later phase.
                let preflight=(||{
                    let config={let mut inner=self.inner.lock().unwrap();let s=matching(&mut inner,p)?;self.retry_configuration(p,s)?};
                    cloud::rewrite_endpoint(&config)?;
                    let secret=credentials::read_for(&config,CredentialStage::Rewrite)?;
                    Ok::<_,ApiError>((config,secret))
                })();
                let (config,secret)=match preflight{Ok(value)=>value,Err(mut error)=>{
                    error.message=format!("识别稿已保存；{}",error.message);self.fail(&id,generation,error.clone(),true);drop(processing);return Err(error);
                }};
                {let mut inner=self.inner.lock().unwrap();let s=matching(&mut inner,p)?;if s.cancel.is_cancelled(){return Err(ApiError::new("cancelled","recovery","整理已取消"));}s.config=config;}
                self.finish_rewrite(id.clone(),generation,secret).await;
                drop(processing);
            }
            PendingCommit::Ready(mut output)=>{
                {let mut i=self.inner.lock().unwrap();let s=matching(&mut i,p)?;
                    if s.id!=id||s.generation!=generation||s.busy()||s.pending.as_ref().is_none_or(|(key,_)|key!=&pending_id){return Err(ApiError::new("save_expired","recovery","保存请求已过期"));}
                    s.cancel=CancellationToken::new();s.reason=CreationReason::Retry;s.original_delivery_revoked=true;s.processing_worker_released=false;s.caption_render_token=None;
                    s.diagnostic_trace=self.diagnostics.begin(&s.id,s.generation,Origin::SaveRetry,retry_intent,&s.config,&s.mode);self.diagnostics.attempt(s.diagnostic_trace.as_ref(),s.asr_attempt_id.as_deref().unwrap_or(""));
                }
                let processing=self.processing_lease(&id,generation);
                output.creation_reason=CreationReason::Retry;
                if let Err(error)=self.commit_output_async(&id,generation,output).await{self.fail(&id,generation,error.clone(),true);return Err(error);}
                drop(processing);
                self.publish_session();
            }
        }
        self.scoped_view(&id,generation)
    }
    pub async fn retry_rewrite(self:&Arc<Self>,p:&Value)->Result<Value> {
        let retry_intent=Instant::now();
        let id=text(p,"sessionId")?.to_owned();
        let (config,generation)={let mut i=self.inner.lock().unwrap();let s=matching(&mut i,p)?;
            if s.id!=id||!s.can_retry_rewrite(){return Err(ApiError::new("rewrite_unavailable","recovery","这条口述不能直接重试整理，请到记录中操作"));}
            (self.retry_configuration(p,s)?,s.generation)};
        cloud::rewrite_endpoint(&config)?;
        let secret=credentials::read_for(&config,CredentialStage::Rewrite)?;
        {let mut i=self.inner.lock().unwrap();let s=matching(&mut i,p)?;
            if s.id!=id||s.generation!=generation||!s.can_retry_rewrite(){return Err(ApiError::new("stale_session","recovery","整理请求已过期"));}
            s.cancel.cancel();
            s.config=config;s.personalization=self.db.shared_snapshot().personalization.clone();s.cancel=CancellationToken::new();s.phase=SessionPhase::Rewriting;s.reason=CreationReason::Retry;s.original_delivery_revoked=true;s.error=None;s.processing_worker_released=false;s.caption_render_token=None;s.recovery_candidate=None;
            s.diagnostic_trace=self.diagnostics.begin(&s.id,s.generation,Origin::RewriteRetry,retry_intent,&s.config,&s.mode);self.diagnostics.attempt(s.diagnostic_trace.as_ref(),s.asr_attempt_id.as_deref().unwrap_or(""));
        }
        let processing=self.processing_lease(&id,generation);
        self.finish_rewrite(id.clone(),generation,secret).await;drop(processing);
        self.scoped_view(&id,generation)
    }
    pub async fn retry_asr(self:&Arc<Self>,p:&Value)->Result<Value> {
        let retry_intent=Instant::now();
        let (id,old_generation,config)={let mut i=self.inner.lock().unwrap();let s=matching(&mut i,p)?;
            if !s.can_retry_asr(){return Err(ApiError::new("asr_retry_unavailable","recovery","完整音频缓存不可用，请重新口述"));}
            if p.get("failedAttemptId").and_then(Value::as_str)!=s.asr_attempt_id.as_deref(){return Err(ApiError::new("stale_attempt","recovery","这次识别尝试已经变化"));}
            (s.id.clone(),s.generation,self.retry_configuration(p,s)?)};
        cloud::endpoints(&config)?;
        let secrets=credentials::read_session(&config)?;
        let (generation,language,dictionary,cache,cancel,attempt,prior)={let mut i=self.inner.lock().unwrap();let s=matching(&mut i,p)?;
            if s.id!=id||s.generation!=old_generation||!s.can_retry_asr()||p.get("failedAttemptId").and_then(Value::as_str)!=s.asr_attempt_id.as_deref(){return Err(ApiError::new("stale_attempt","recovery","识别请求已过期"));}
            s.config=config.clone();s.personalization=self.db.shared_snapshot().personalization.clone();s.generation+=1;s.cancel=CancellationToken::new();s.phase=SessionPhase::FinalizingAsr;s.reason=CreationReason::Retry;s.original_delivery_revoked=true;s.error=None;s.processing_worker_released=false;
            let prior=std::mem::take(&mut s.captions);
            s.caption_dirty_from=0;s.retry_sent_samples=0;
            let attempt=Uuid::new_v4().to_string();s.asr_attempt_id=Some(attempt.clone());
            s.caption_render_token=None;s.provider_ready=false;
            s.diagnostic_trace=self.diagnostics.begin(&s.id,s.generation,Origin::AsrRetry,retry_intent,&s.config,&s.mode);self.diagnostics.attempt(s.diagnostic_trace.as_ref(),&attempt);
            let values=(s.generation,s.prefs.language.clone(),s.dictionary.clone(),s.cache.clone().unwrap(),s.cancel.clone(),attempt,prior);
            i.guards.insert(id.clone(),Arc::new(CommitGuard::new(id.clone(),values.0)));values};
        let processing=self.processing_lease(&id,generation);
        // Make cancellation available during the connection handshake too.
        self.publish_session();
        let total_samples=cache.len() as u64;
        let trace=self.trace(&id,generation);
        let (tx,rx)=mpsc::channel(5);let producer_cancel=cancel.child_token();let producer_stop=producer_cancel.clone();let producer_hub=Arc::clone(self);let producer_trace=trace.clone();
        let configured=Arc::new(AtomicBool::new(false));let configured_notify=Arc::new(Notify::new());
        let producer_ready=configured.clone();let producer_notify=configured_notify.clone();
        let producer=tokio::spawn(async move{
            retry_audio::replay(cache,tx,producer_cancel,producer_ready,producer_notify,
                &producer_hub.diagnostics,producer_trace.as_ref()).await;
        });
        let hub=Arc::clone(self);let event_id=id.clone();let event_attempt=attempt.clone();let callback_trace=trace.clone();
        let callback=Arc::new(move|progress:AsrProgress|match progress {
            AsrProgress::Configured=>{configured.store(true,Ordering::Release);configured_notify.notify_waiters();hub.accept_asr_progress(&event_id,generation,&event_attempt,AsrProgress::Configured);},
            AsrProgress::Diagnostics(metadata)=>{
                hub.diagnostics.asr(callback_trace.as_ref(),&metadata);
                hub.accept_replay_write(&event_id,generation,&event_attempt,metadata.socket_written.real_samples,total_samples);
            },
            progress=>hub.accept_asr_progress(&event_id,generation,&event_attempt,progress),
        });
        let patches = |patch| self.accept_caption_patch(&id, generation, &attempt, patch);
        let result=asr::run_with_updates(config.clone(),secrets.asr,language,dictionary,attempt.clone(),rx,cancel,callback,Some(&patches)).await;
        if result.is_ok(){self.diagnostics.mark(trace.as_ref(),Stage::FinalAsrReceived);}producer_stop.cancel();let _=producer.await;
        let rows=match result{
            Ok(v) if !v.is_empty()=>v,
            failed=>{
                let error=failed.err().map(ApiError::from).unwrap_or_else(||ApiError::new("empty_recording","asr","未识别到有效语音"));
                self.fail_replay(&id,generation,&attempt,error,prior);
                drop(processing);return self.scoped_view(&id,generation);
            }
        };
        drop(prior);
        let source=SourceRevision{id:Uuid::new_v4().to_string(),session_id:id.clone(),asr_attempt_id:attempt,generation,provider:config.provider.clone(),model:config.asr_model.clone(),adapter_version:config.adapter_version.clone(),complete:true,items:rows,created_at:now()};
        let duration=self.inner.lock().unwrap().active.as_ref().filter(|s|s.id==id&&s.generation==generation).map(|s|s.capture_duration_ms).unwrap_or(0);
        self.diagnostics.lengths(trace.as_ref(),duration,Some(source.text_char_count()));
        if let Err(error)=self.checkpoint_async(&id,generation,source).await{self.fail(&id,generation,error.clone(),true);return Err(error);}
        self.finish_rewrite(id.clone(),generation,secrets.rewrite).await;drop(processing);
        self.scoped_view(&id,generation)
    }
    fn scoped_view(&self,id:&str,generation:u64)->Result<Value> {
        let i=self.inner.lock().unwrap();wire(i.active.as_ref().filter(|s|s.id==id&&s.generation==generation).ok_or_else(||ApiError::new("stale_session","session","这次口述已变化"))?.view())
    }
}

fn pump_audio(hub:&Arc<AppHub>,id:&str,generation:u64,device:Option<&str>,soft_voice_enabled:bool,tx:mpsc::Sender<AsrInput>,cancel:CancellationToken,stop:Arc<AtomicBool>)->Result<CaptureOutcome> {
    if cancel.is_cancelled(){return Err(ApiError::new("cancelled","audio","采音开始前已取消"));}
    use platform::audio_conditioner::ConditioningMode;
    let profile=if soft_voice_enabled {ConditioningMode::SoftVoice} else {ConditioningMode::Bypass};
    let capture=CaptureHandle::start_with_conditioning(device,profile)?;
    pump_capture(hub,id,generation,tx,cancel,stop,capture)
}
fn pump_capture(hub:&Arc<AppHub>,id:&str,generation:u64,tx:mpsc::Sender<AsrInput>,cancel:CancellationToken,stop:Arc<AtomicBool>,mut capture:impl CaptureSource)->Result<CaptureOutcome> {
    let trace=hub.trace(id,generation);let mut bridge_peak=0;let mut bridge=BridgeTelemetry::default();
    let limit_ms=hub.inner.lock().unwrap().active.as_ref().filter(|s|s.id==id&&s.generation==generation).map_or(RECORDING_LIMIT_MS,|s|s.recording_limit_ms);
    let mut frames=FrameLimit::new(limit_ms);
    let mut cache=Vec::new();let mut stop_started=None;let mut send_failure=None;let mut pending_frame=None;
    loop {
        if cancel.is_cancelled(){capture.cancel();hub.diagnostics.mark(trace.as_ref(),Stage::CaptureCutoff);stop_started.get_or_insert(Instant::now());}
        else if stop.load(Ordering::SeqCst){capture.request_stop();hub.diagnostics.mark(trace.as_ref(),Stage::CaptureCutoff);stop_started.get_or_insert(Instant::now());}
        else if stop_started.is_none()&&hub.recording_progress(id,generation,capture.duration_ms()) {capture.request_stop();hub.diagnostics.mark(trace.as_ref(),Stage::CaptureCutoff);stop_started=Some(Instant::now());}
        while let Ok(event)=capture.events().try_recv(){match event{
            AudioEvent::FirstSamples{at}=>{hub.diagnostics.mark_at(trace.as_ref(),Stage::CaptureFirstAccepted,at);{let mut i=hub.inner.lock().unwrap();if let Some(s)=i.active.as_mut().filter(|s|s.id==id&&s.generation==generation&&!s.cancel.is_cancelled()){s.first_samples=true;if s.provider_ready&&s.phase==SessionPhase::Starting{s.phase=SessionPhase::Recording;}}}hub.publish_session();}
            AudioEvent::Level(level)=>{hub.accept_audio_level(id,generation,level);}
            AudioEvent::Error(_)=>{capture.request_stop();hub.diagnostics.mark(trace.as_ref(),Stage::CaptureCutoff);stop_started.get_or_insert(Instant::now());}
        }}
        loop {
            // A blocked frame was already counted and cached on first read.
            // Retry it first and never enqueue it after cancellation.
            let input=if let Some(input)=pending_frame.take(){input}else{
                let frame=match capture.frames().try_recv(){
                    Ok(frame)=>frame,
                    Err(crossbeam_channel::TryRecvError::Empty)=>break,
                    // A full best-effort event queue can lose the terminal
                    // notification. The frame owner still supplies a summary.
                    Err(crossbeam_channel::TryRecvError::Disconnected)=>{
                        stop_started.get_or_insert(Instant::now());break;
                    }
                };
                let Some(frame)=frames.take(frame)? else{continue;};
                observe_capture_frame(&frame,&mut cache,&capture,&cancel,&hub.diagnostics,trace.as_ref(),&mut bridge)?;
                cloud_frame(frame)
            };
            if send_failure.is_some()||cancel.is_cancelled(){continue;}
            match enqueue_observed(&tx,input,&hub.diagnostics,trace.as_ref(),&mut bridge){
                Ok(())=>{},
                Err(mpsc::error::TrySendError::Closed(_))=>{
                    send_failure=Some(asr_queue_closed());
                    capture.request_stop();stop_started.get_or_insert(Instant::now());
                },
                Err(mpsc::error::TrySendError::Full(frame))=>{pending_frame=Some(frame);break;},
            }
        }
        let peak=tx.max_capacity()-tx.capacity()+usize::from(pending_frame.is_some());
        if peak>bridge_peak{bridge_peak=peak;hub.diagnostics.bridge_peak(trace.as_ref(),peak);}
        if let Some(at)=stop_started {
            match capture.wait_drained(Duration::from_millis(5)){
                Ok(summary)=>{
                    hub.diagnostics.mark(trace.as_ref(),Stage::CaptureDrained);
                    hub.diagnostics.capture(trace.as_ref(),summary.captured_samples,summary.input_sample_rate,summary.emitted_frames,summary.complete,summary.cancelled);
                    if let Some(metadata)=summary.conditioning.as_ref(){hub.diagnostics.conditioning(trace.as_ref(),metadata);}
                    let deadline=at+Duration::from_secs(5);
                    // Stop sending on the first transport fault, but always
                    // drain, verify and collect the remaining native samples.
                    let mut forward=|input,bridge:&mut BridgeTelemetry|{
                        if send_failure.is_none()&&!cancel.is_cancelled(){
                            send_failure=send_bounded(&tx,input,&cancel,deadline,&hub.diagnostics,trace.as_ref(),bridge).err();
                        }
                    };
                    if let Some(frame)=pending_frame.take(){
                        // Already validated and cached before the first try_send.
                        forward(frame,&mut bridge);
                    }
                    while let Ok(frame)=capture.frames().try_recv(){
                        let Some(frame)=frames.take(frame)? else{continue;};
                        observe_capture_frame(&frame,&mut cache,&capture,&cancel,&hub.diagnostics,trace.as_ref(),&mut bridge)?;
                        forward(cloud_frame(frame),&mut bridge);
                    }
                    hub.finalize_capture_limit(id,generation,&summary,frames.limit_reached());
                    if summary.complete&&!summary.cancelled&&!cancel.is_cancelled(){
                        frames.finish(summary.emitted_frames)?;
                        forward(AsrInput::Finish{next_sequence:frames.next},&mut bridge);
                    }
                    return Ok(CaptureOutcome{summary,cache,send_failure});
                }
                Err(platform::PlatformError::Timeout(_)) if at.elapsed()<Duration::from_secs(5)=>{},
                Err(_)=>return Err(ApiError::new("capture_cleanup_failed","audio","采音资源未确认释放")),
            }
        }else if pending_frame.is_some()||capture.frames().is_empty(){std::thread::sleep(Duration::from_millis(5));}
    }
}

fn observe_capture_frame(frame:&AudioFrame,cache:&mut Vec<i16>,capture:&impl CaptureSource,
    cancel:&CancellationToken,diagnostics:&DiagnosticsRecorder,trace:Option<&TraceHandle>,bridge:&mut BridgeTelemetry)->Result<()> {
    // FrameLimit already checked the padding and sequence.
    let real=frame.pcm16.len()-frame.padding_samples;
    bridge.observed.add_frame(real,frame.padding_samples);
    diagnostics.bridge(trace,bridge);
    if !cancel.is_cancelled(){
        if cache.len()+real>50*1024*1024{
            capture.cancel();
            return Err(ApiError::new("cache_overflow","audio","音频缓存已达到上限"));
        }
        cache.extend_from_slice(&frame.pcm16[..real]);
    }
    Ok(())
}
fn asr_queue_closed()->ApiError {
    ApiError::new("asr_closed","audio","语音连接已结束")
}
fn cloud_frame(frame:AudioFrame)->AsrInput {
    AsrInput::Frame{sequence:frame.sequence,pcm16:frame.pcm16,padding_samples:frame.padding_samples}
}
fn enqueue_observed(tx:&mpsc::Sender<AsrInput>,input:AsrInput,diagnostics:&DiagnosticsRecorder,trace:Option<&TraceHandle>,bridge:&mut BridgeTelemetry)->std::result::Result<(),mpsc::error::TrySendError<AsrInput>> {
    let counts=input.frame_counts();let result=tx.try_send(input);
    if result.is_ok(){bridge.accepted(counts);diagnostics.bridge(trace,bridge);}result
}

/// Native supply failure is more specific than the ASR receiver closing as a
/// consequence. Cancellation remains authoritative, and no raw driver text is
/// put into product messages or diagnostics.
fn capture_failure(summary:&CaptureSummary)->Option<ApiError> {
    if summary.cancelled || summary.complete {return None;}
    let (code,message)=match classify_capture_error(summary.error.as_deref())? {
        CaptureFailureReason::PcmStalled=>("audio_capture_stalled","麦克风已连续 5 秒没有提供音频，本次录音已停止。已有字幕可复制，请检查设备后重新录音。"),
        CaptureFailureReason::FirstSampleTimeout=>("audio_first_sample_timeout","麦克风启动后没有提供音频，请检查设备连接和 Windows 麦克风权限。"),
        CaptureFailureReason::DeviceError=>("audio_capture_device_error","麦克风连接或音频流中断，本次录音未完整。已有字幕可复制，请重新连接设备。"),
        CaptureFailureReason::QueueOverflow=>("audio_capture_queue_overflow","音频处理队列未能及时接收，本次录音未完整。已有字幕可复制，请稍后重新录音。"),
        CaptureFailureReason::MalformedFrame=>("audio_capture_malformed","麦克风提供的音频格式异常，本次录音未完整。请更换设备后重新录音。"),
    };
    Some(ApiError::new(code,"audio",message))
}
fn send_bounded(tx:&mpsc::Sender<AsrInput>,mut input:AsrInput,cancel:&CancellationToken,deadline:Instant,diagnostics:&DiagnosticsRecorder,trace:Option<&TraceHandle>,bridge:&mut BridgeTelemetry)->Result<()> {
    loop {
        if cancel.is_cancelled(){return Err(ApiError::new("cancelled","audio","口述已取消"));}
        match enqueue_observed(tx,input,diagnostics,trace,bridge){
            Ok(())=>return Ok(()),
            Err(mpsc::error::TrySendError::Closed(_))=>return Err(asr_queue_closed()),
            Err(mpsc::error::TrySendError::Full(value))=>input=value,
        }
        if Instant::now()>=deadline{return Err(ApiError::new("asr_send_timeout","audio","语音尾段未能及时发送；内容未完整"));}
        std::thread::sleep(Duration::from_millis(5));
    }
}
include!("onboarding.rs");
