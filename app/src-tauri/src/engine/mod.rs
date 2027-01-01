mod session;
mod recorder_controls;
mod diagnostics;
mod typeless_import;
mod personalization;
mod update_shutdown;
pub use session::{LiveSession, SessionPhase};

use crate::{cloud::{self, CloudError, credentials, rewrite}, core::*, platform};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{collections::{HashMap,HashSet,VecDeque}, future::Future, pin::Pin, task::{Context,Poll}, path::{Path, PathBuf}, sync::{Arc, Mutex}};
use sha2::{Digest,Sha256};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use credentials::CredentialStage;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all="camelCase")]
pub struct ApiError { pub code:String, pub stage:String, pub message:String, pub recoverable_content_id:Option<String>, pub pending_commit_id:Option<String>, pub commit_stage:Option<String>, pub can_retry_save:bool, pub retry_kind:Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] pub scope:Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] pub session_id:Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] pub generation:Option<u64>,
    #[serde(skip_serializing_if="Option::is_none")] pub operation_id:Option<String>,
}
impl ApiError {
    pub fn new(code:&str,stage:&str,message:&str)->Self {Self{code:code.into(),stage:stage.into(),message:message.into(),recoverable_content_id:None,pending_commit_id:None,commit_stage:None,can_retry_save:false,retry_kind:None,scope:Some("application".into()),session_id:None,generation:None,operation_id:None}}
    pub fn for_session(mut self,id:&str,generation:u64)->Self{self.scope=Some("session".into());self.session_id=Some(id.into());self.generation=Some(generation);self}
    pub fn for_operation(mut self,scope:&str,id:&str)->Self{self.scope=Some(scope.into());self.operation_id=Some(id.into());self}
}
impl From<CloudError> for ApiError {fn from(e:CloudError)->Self {Self::new(&e.code,&e.stage,&e.message)}}
impl From<StoreError> for ApiError {
    fn from(e:StoreError)->Self {
        let message=match &e {StoreError::Conflict{..}=>"记录已变化，请核对后重试；当前草稿仍保留",StoreError::NotFound=>"记录不存在或已删除",StoreError::Invalid(_)=>"输入内容或版本无效",StoreError::AlreadyCompleted=>"该口述已经完成",StoreError::UndoUnavailable=>"没有可撤销的修改",_=>"本机保存失败，结果可暂留供复制"};
        Self::new(e.code(),"storage",message)
    }
}
impl From<platform::PlatformError> for ApiError {fn from(error:platform::PlatformError)->Self {match error {
    platform::PlatformError::TargetHigherIntegrity=>Self::new("target_higher_integrity","native","目标应用以管理员权限运行，请查看成稿后手动粘贴"),
    platform::PlatformError::TargetCapture(reason)=>Self::new(reason.api_code(),"native",reason.message()),
    _=>Self::new("native_unavailable","native","本机操作未完成，请检查设备、快捷键或目标位置"),
}}}
pub type Result<T> = std::result::Result<T,ApiError>;

#[derive(Clone, Serialize)]
#[serde(rename_all="camelCase")]
pub struct AppEvent {pub sequence:u64,pub kind:String,pub payload:Value,pub session_id:Option<String>,pub generation:Option<u64>}
pub type EventSink=Arc<dyn Fn(AppEvent)+Send+Sync>;

#[derive(Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct CommandRequest {pub name:String,#[serde(default)]pub payload:Value}
#[derive(Clone,Serialize)]
#[serde(rename_all="camelCase")]
pub struct ProviderStatus {pub config:ProviderConfig,pub configured:bool,pub credential_configured:bool,pub asr_credential_configured:bool,pub rewrite_credential_configured:bool,pub status:String,pub message:Option<String>}

#[derive(Clone, Copy, Default)]
struct CredentialAvailability { asr: bool, rewrite: bool }
impl CredentialAvailability {
    fn read(config: &ProviderConfig) -> Self {
        Self { asr: credentials::configured_for(config, CredentialStage::Asr).unwrap_or(false),
            rewrite: credentials::configured_for(config, CredentialStage::Rewrite).unwrap_or(false) }
    }
    fn apply(self, inner: &mut Inner) {
        inner.asr_key_configured = self.asr;
        inner.rewrite_key_configured = self.rewrite;
        inner.key_configured = self.asr && self.rewrite;
    }
}

fn credential_stage(payload: &Value, config: &ProviderConfig) -> Result<CredentialStage> {
    let stage = payload.get("stage").cloned().map(parse::<CredentialStage>).transpose()?.unwrap_or_default();
    if payload.get("providerAccountRef").is_some_and(|value| value.as_str() != Some(stage.provider(config))) {
        return Err(ApiError::new("credential_account_mismatch", "credentials", "Key 所属供应商与当前设置不一致，请重新核对"));
    }
    Ok(stage)
}

#[derive(Clone,Serialize)]
#[serde(rename_all="camelCase")]
struct HistoryCandidate {
    #[serde(flatten)] revision:OutputRevision,
    review_issues:Vec<rewrite::ManualReviewIssue>,
}
struct CandidateSlot {personalization:Option<personalization::EffectivePersonalization>,key:String,run:String,cancel:CancellationToken,base:String,result:Option<HistoryCandidate>,adopting:Option<Arc<CommitGuard>>}

fn reviewed_candidate(candidate:&OutputRevision,payload:&Value)->Result<OutputRevision> {
    let mut reviewed=candidate.clone();
    if let Some(value)=payload.get("reviewedText") {
        let text=value.as_str().ok_or_else(||ApiError::new("invalid_payload","revision","编辑文本格式无效"))?;
        if text.trim().is_empty() || text.len()>320_000 || text.chars().count()>80_000 || text.contains('\0') {
            return Err(ApiError::new("invalid_payload","revision","结果不能为空或超过八万字"));
        }
        if text!=candidate.blocks.iter().map(|b|b.text.as_str()).collect::<Vec<_>>().join("\n\n") {
            // The whole manually edited document is bound to the frozen source
            // set. Diff chunks are display/choice data, never inferred ASR ranges.
            let mut refs=Vec::new();
            for block in &candidate.blocks {for source in &block.source_refs {if !refs.contains(source){refs.push(source.clone());}}}
            reviewed.blocks=vec![OutputBlock{id:Uuid::new_v4().to_string(),text:text.into(),source_refs:refs}];
        }
    }
    Ok(reviewed)
}

fn candidate_for_adoption(candidate:&HistoryCandidate,payload:&Value)->Result<OutputRevision> {
    if !candidate.review_issues.is_empty() && !payload.get("reviewedText").is_some_and(Value::is_string) {
        return Err(ApiError::new("candidate_review_required","revision","请在对照中确认或编辑候选后保存"));
    }
    reviewed_candidate(&candidate.revision,payload)
}
#[derive(Clone)]
enum ReplayValue {Safe(Value),Session(String,u64),Mode(String,u64),Detail(String),Candidate(String,String),Capture(String),Dictionary(u64),Personalization(u64),Correction(String,String,Option<u64>,CorrectionDictionaryStatus),Acknowledged}
struct RequestRecord {fingerprint:String,outcome:Mutex<Option<Result<ReplayValue>>>,completed:tokio::sync::Notify}
struct RequestOwner(Arc<RequestRecord>);
impl Drop for RequestOwner {fn drop(&mut self){let mut outcome=self.0.outcome.lock().unwrap();if outcome.is_none(){*outcome=Some(Err(ApiError::new("request_interrupted","ipc","操作已中断，请刷新状态后核对")));}drop(outcome);self.0.completed.notify_waiters();}}
#[derive(Default)]
struct OnboardingRuntime {
    active: bool,
    focused: bool,
    shortcut_presses: u64,
    // A queued gesture belongs to the page and shortcut the user actually saw.
    hotkey_since: Option<std::time::Instant>,
}

pub(crate) struct Inner {
    onboarding:OnboardingRuntime,
    guards:HashMap<String,Arc<CommitGuard>>,
    sequence:u64,
    main_result_request:Option<Value>,
    pub(crate) active:Option<session::ActiveSession>,
    recoveries:Vec<session::ActiveSession>,
    candidate:Option<CandidateSlot>,
    preview:Option<(String,CancellationToken)>,
    // Source identity only; entries live as long as their actual request lease,
    // including cancelled requests whose UI slot has already been replaced.
    preview_sources:HashMap<String,String>,
    personalization_workers:HashMap<String,personalization::EffectivePersonalization>,
    personalization_revocations:HashMap<String,u64>,
    shortcut_capture:Option<String>,
    capture_commit_guard:Option<Arc<CommitGuard>>,
    used_operation_ids:HashSet<String>,
    cancelled_operation_ids:HashSet<String>,
    auxiliary_workers:HashMap<String,CancellationToken>,
    key_configured:bool,
    asr_key_configured:bool,
    rewrite_key_configured:bool,
    requests:HashMap<String,Arc<RequestRecord>>,
    request_order:VecDeque<String>,
    settings_pending:Option<String>,
    update_shutdown_started:bool,
    update_readers:usize,
}
pub struct AppHub {
    diagnostics:diagnostics::DiagnosticsRecorder,
    pub(crate) inner:Mutex<Inner>,
    pub(crate) db:DbClient,
    db_command_workers:std::sync::atomic::AtomicUsize,
    settings_io:Mutex<()>,
    subscribers:Mutex<HashMap<String,EventSink>>,
    publication:Mutex<()>,
    stop_context_changed: tokio::sync::Notify,
    pub(crate) native_io:Mutex<()>,
    pub(crate) lifecycle_epoch:std::sync::atomic::AtomicU64,
    pub(crate) capture_available:std::sync::atomic::AtomicBool,
    pub(crate) quitting:std::sync::atomic::AtomicBool,
    shortcut_capture_available:std::sync::atomic::AtomicBool,
    shortcut_focus_epoch:std::sync::atomic::AtomicU64,
    shortcut_io:Mutex<()>,
    pub data_dir:PathBuf,
    pub(crate) hooks:Mutex<Option<platform::hotkeys::HotkeyService>>,
    native_actions:Mutex<Option<Arc<dyn Fn(&str,bool)->Result<()>+Send+Sync>>>,
    recorder_dismiss_control:Mutex<Option<Arc<dyn Fn(String,u64)->Result<()>+Send+Sync>>>,
    recorder_control:Mutex<Option<Arc<dyn Fn(f64,f64,bool)->Result<()>+Send+Sync>>>,
    stop_target_control:Mutex<Option<Arc<dyn Fn(platform::delivery::ForegroundAnchor)->Result<platform::delivery::ForegroundAnchor>+Send+Sync>>>,
}

fn wire<T:Serialize>(v:T)->Result<Value>{serde_json::to_value(v).map_err(|_|ApiError::new("serialization_failed","ipc","状态无法读取"))}
fn parse<T:DeserializeOwned>(v:Value)->Result<T>{serde_json::from_value(v).map_err(|_|ApiError::new("invalid_payload","ipc","请求字段无效"))}
fn text<'a>(v:&'a Value,key:&str)->Result<&'a str>{v.get(key).and_then(Value::as_str).filter(|s|s.len()<=4000).ok_or_else(||ApiError::new("invalid_payload","ipc","请求缺少有效字段"))}
fn number(v:&Value,key:&str)->Result<u64>{v.get(key).and_then(Value::as_u64).ok_or_else(||ApiError::new("invalid_payload","ipc","请求缺少版本信息"))}
fn operation_id<'a>(v:&'a Value,field:&str)->Result<&'a str>{let id=text(v,field)?;if id.is_empty()||id.len()>128||!id.bytes().all(|b|b.is_ascii_alphanumeric()||b"-_".contains(&b)){return Err(ApiError::new("invalid_operation_id","ipc","操作身份无效"));}Ok(id)}
const MAX_OPERATION_IDS:usize=8192;
fn claim_operation(inner:&mut Inner,key:&str)->Result<()> {
    if inner.used_operation_ids.contains(key){return Err(ApiError::new("operation_expired","operation","该操作已开始、完成或取消，请使用新的身份"));}
    if inner.used_operation_ids.len()>=MAX_OPERATION_IDS{return Err(ApiError::new("operation_limit","operation","本次运行的操作较多，请结束任务后重开应用"));}
    inner.used_operation_ids.insert(key.into());Ok(())
}
fn cancel_operation(inner:&mut Inner,key:&str)->Result<()> {
    if !inner.used_operation_ids.contains(key)&&inner.used_operation_ids.len()>=MAX_OPERATION_IDS{return Err(ApiError::new("operation_limit","operation","操作身份记录已满，请结束任务后重开应用"));}
    inner.used_operation_ids.insert(key.into());inner.cancelled_operation_ids.insert(key.into());Ok(())
}
struct AuxiliaryLease {hub:Arc<AppHub>,key:String}
impl Drop for AuxiliaryLease {fn drop(&mut self){let mut i=self.hub.inner.lock().unwrap();i.auxiliary_workers.remove(&self.key);i.preview_sources.remove(&self.key);i.personalization_workers.remove(&self.key);}}
/// Drop the actual request future before releasing admission, including task abort.
struct AuxiliaryFuture<F:Future>{future:Option<Pin<Box<F>>>,lease:Option<AuxiliaryLease>}
impl<F:Future> Future for AuxiliaryFuture<F>{type Output=F::Output;fn poll(self:Pin<&mut Self>,cx:&mut Context<'_>)->Poll<Self::Output>{let this=self.get_mut();match this.future.as_mut().unwrap().as_mut().poll(cx){Poll::Pending=>Poll::Pending,Poll::Ready(value)=>{this.future.take();this.lease.take();Poll::Ready(value)}}}}
impl<F:Future> Drop for AuxiliaryFuture<F>{fn drop(&mut self){self.future.take();self.lease.take();}}
struct CommandLease(Arc<AppHub>);
impl Drop for CommandLease {fn drop(&mut self){self.0.db_command_workers.fetch_sub(1,std::sync::atomic::Ordering::SeqCst);}}
struct RevisionIntent {session_id:String,generation:u64,sequence:u64}
struct SettingsLease {hub:Arc<AppHub>,id:String}
impl Drop for SettingsLease {fn drop(&mut self){let mut i=self.hub.inner.lock().unwrap();if i.settings_pending.as_deref()==Some(&self.id){i.settings_pending=None;}}}
fn db_wire(value:DbValue)->Result<Value>{match value{
    DbValue::Personalization(v)=>wire(v),DbValue::PersonalizationEvents(v)=>wire(v),
    DbValue::Snapshot(v)=>Ok(json!({"personalization":v.personalization,"revision":v.revision,"preferences":v.preferences,"providerConfig":v.provider_config,"modes":v.modes,"dictionary":v.dictionary,"usage":v.usage,"temporaryResult":v.temporary_result})),DbValue::Onboarding(v)=>wire(v),DbValue::Preferences(v)=>wire(v),DbValue::ProviderConfig(v)=>wire(v),
    DbValue::Modes(v)=>wire(v),DbValue::Dictionary(v)=>wire(v),DbValue::Correction(v)=>wire(v),DbValue::Mode(v)=>wire(v),DbValue::ModeSnapshot(v)=>wire(v),
    DbValue::Detail(v)=>wire(v),DbValue::Source(v)=>wire(v),DbValue::Output(v)=>wire(v),
    DbValue::HistoryPage(v)=>wire(v),DbValue::Usage(v)=>wire(v),DbValue::UsageTotal(v)=>wire(v),DbValue::UsageActivity(v)=>wire(v),DbValue::UsageEvent(v)=>wire(v),
    DbValue::Delivery(v)=>wire(v),DbValue::Unit=>Ok(Value::Null),
    #[cfg(test)] DbValue::Count(v)=>wire(v),
}}
fn db_detail(value:DbValue)->Result<HistoryDetail>{if let DbValue::Detail(v)=value{Ok(v)}else{Err(ApiError::new("storage_protocol","storage","数据库返回类型无效"))}}
fn db_mode(value:DbValue)->Result<ModeSnapshot>{if let DbValue::ModeSnapshot(v)=value{Ok(v)}else{Err(ApiError::new("storage_protocol","storage","数据库返回类型无效"))}}
fn dictionary_error(error:StoreError)->ApiError {
    if let StoreError::Invalid(reason)=&error {
        let message=match reason.as_str() {
            "dictionary_empty"=>"词条不能为空",
            "dictionary_control"=>"词条不能包含换行、控制字符或隐藏的格式字符",
            "dictionary_term_limit"=>"每个词条最多 80 个字符",
            "dictionary_entry_limit"=>"个人词典最多保存 200 个词条",
            "dictionary_context_limit"=>"词库超过识别上下文容量，请缩短或删除部分词条",
            "dictionary_import_limit"=>"一次导入需要 1 至 200 个词条",
            "dictionary_duplicate"=>"这个词条已存在；大小写和全半角视为同一个词条",
            _=>"词典内容无效，请检查后重试",
        };
        let code=if reason.starts_with("dictionary_"){reason.as_str()}else{"dictionary_invalid"};
        return ApiError::new(code,"dictionary",message);
    }
    let mut error=ApiError::from(error);error.stage="dictionary".into();error
}
pub(crate) fn now()->String{chrono::Utc::now().to_rfc3339()}

include!("preview.rs");

fn correction_error(error:StoreError)->ApiError {
    if let StoreError::Invalid(reason)=&error {
        if reason.starts_with("dictionary_"){return dictionary_error(error);}
        return ApiError::new("correction_invalid","correction","所选词条或范围无效，请重新划选；文字与词典均未保存");
    }
    let mut result=ApiError::from(error);result.stage="correction".into();result
}

impl AppHub {
    fn reserve_settings(self:&Arc<Self>)->Result<SettingsLease>{let mut i=self.inner.lock().unwrap();self.auxiliary_available()?;if i.settings_pending.is_some(){return Err(ApiError::new("settings_busy","preferences","正在保存设置，请稍候"));}let id=Uuid::new_v4().to_string();i.settings_pending=Some(id.clone());Ok(SettingsLease{hub:Arc::clone(self),id})}
    async fn db_read(&self,command:DbCommand)->Result<DbValue>{Ok(self.db.submit(command,None,DbPriority::Normal)?.wait().await?)}
    async fn db_write(&self,command:DbCommand,guard:Arc<CommitGuard>,priority:DbPriority)->Result<DbValue>{Ok(self.db.submit(command,Some(guard),priority)?.wait().await?)}
    fn db_blocking(&self,command:DbCommand,guard:Option<Arc<CommitGuard>>,priority:DbPriority)->Result<DbValue>{Ok(self.db.submit(command,guard,priority)?.wait_blocking()?)}
    fn record_guard(&self,id:&str,generation:u64)->Arc<CommitGuard>{let mut i=self.inner.lock().unwrap();i.guards.entry(id.into()).or_insert_with(||Arc::new(CommitGuard::new(id.into(),generation))).clone()}
    async fn history_guard(&self,id:&str)->Result<Arc<CommitGuard>>{
        if let Some(guard)=self.inner.lock().unwrap().guards.get(id).cloned(){return Ok(guard);}
        let detail=db_detail(self.db_read(DbCommand::GetResult{session_id:id.into()}).await?)?;Ok(self.record_guard(id,detail.session.seed.generation))
    }
    fn operation_guard(&self)->Arc<CommitGuard>{Arc::new(CommitGuard::new(Uuid::new_v4().to_string(),0))}
    fn sync_first_adoption(&self,id:&str,detail:&HistoryDetail)->bool {
        let mut i=self.inner.lock().unwrap();
        // A COMMIT receipt can be scheduled after a newer delete command.
        // Preserve the successful ledger without resurrecting the live body.
        if i.guards.get(id).is_some_and(|guard|guard.is_cancelled()){return false;}
        if let Some(s)=i.active.as_mut(){s.adopt_first_history_result(detail);}
        if detail.output.is_some(){i.recoveries.retain(|s|s.id!=id);}true
    }
    fn reserve_revision_intent(&self,id:&str)->Option<RevisionIntent>{
        let mut i=self.inner.lock().unwrap();let s=i.active.as_mut().filter(|s|s.id==id)?;
        // This flag also covers a Prepared COMMIT whose permit has not yet
        // reached the engine. Never re-open automatic delivery after a failed
        // or cancelled user version action; manual copy remains available.
        let sequence=s.reserve_revision_intent();
        Some(RevisionIntent{session_id:id.into(),generation:s.generation,sequence})
    }
    fn sync_revision_receipt(&self,intent:Option<RevisionIntent>,detail:&HistoryDetail){
        let Some(intent)=intent else{return;};let mut i=self.inner.lock().unwrap();
        if i.guards.get(&intent.session_id).is_some_and(|g|g.is_cancelled()){return;}
        if let Some(s)=i.active.as_mut().filter(|s|s.id==intent.session_id&&s.generation==intent.generation){s.sync_revision_receipt(detail,intent.sequence);}
    }
    pub fn open(data_dir:impl AsRef<Path>)->Result<Arc<Self>> {
        let data_dir=data_dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&data_dir).map_err(|_|ApiError::new("storage_unavailable","storage","无法创建本机数据目录"))?;
        let db=DbClient::open(data_dir.join("speakmode.sqlite"))?;
        let config=db.snapshot().provider_config;
        let keys=CredentialAvailability::read(&config);let key_configured=keys.asr&&keys.rewrite;
        Ok(Arc::new(Self{diagnostics:diagnostics::DiagnosticsRecorder::default(),inner:Mutex::new(Inner{onboarding:OnboardingRuntime::default(),guards:HashMap::new(),sequence:0,main_result_request:None,active:None,recoveries:Vec::new(),candidate:None,preview:None,preview_sources:HashMap::new(),personalization_workers:HashMap::new(),personalization_revocations:HashMap::new(),shortcut_capture:None,capture_commit_guard:None,used_operation_ids:HashSet::new(),cancelled_operation_ids:HashSet::new(),auxiliary_workers:HashMap::new(),key_configured,asr_key_configured:keys.asr,rewrite_key_configured:keys.rewrite,requests:HashMap::new(),request_order:VecDeque::new(),settings_pending:None,update_shutdown_started:false,update_readers:0}),db,db_command_workers:std::sync::atomic::AtomicUsize::new(0),settings_io:Mutex::new(()),subscribers:Mutex::new(HashMap::new()),publication:Mutex::new(()),stop_context_changed:tokio::sync::Notify::new(),native_io:Mutex::new(()),lifecycle_epoch:std::sync::atomic::AtomicU64::new(0),capture_available:std::sync::atomic::AtomicBool::new(true),quitting:std::sync::atomic::AtomicBool::new(false),shortcut_capture_available:std::sync::atomic::AtomicBool::new(true),shortcut_focus_epoch:std::sync::atomic::AtomicU64::new(0),shortcut_io:Mutex::new(()),data_dir,hooks:Mutex::new(None),native_actions:Mutex::new(None),recorder_dismiss_control:Mutex::new(None),recorder_control:Mutex::new(None),stop_target_control:Mutex::new(None)}))
    }
    pub fn set_native_actions(&self,actions:Arc<dyn Fn(&str,bool)->Result<()>+Send+Sync>){*self.native_actions.lock().unwrap()=Some(actions);}
    pub fn set_recorder_dismiss_control(&self,control:Arc<dyn Fn(String,u64)->Result<()>+Send+Sync>){*self.recorder_dismiss_control.lock().unwrap()=Some(control);}
    pub fn set_recorder_control(&self,control:Arc<dyn Fn(f64,f64,bool)->Result<()>+Send+Sync>){*self.recorder_control.lock().unwrap()=Some(control);}
    pub fn set_stop_target_control(&self,control:Arc<dyn Fn(platform::delivery::ForegroundAnchor)->Result<platform::delivery::ForegroundAnchor>+Send+Sync>){*self.stop_target_control.lock().unwrap()=Some(control);}
    fn native_action(&self,name:&str,value:bool)->Result<()> {
        let handler=self.native_actions.lock().unwrap().clone().ok_or_else(||ApiError::new("desktop_required","native","此设置需要桌面应用运行"))?;
        handler(name,value)
    }
    pub fn subscribe(&self,window:&str,sink:EventSink)->Result<Value> {
        if !matches!(window,"main"|"recording"){return Err(ApiError::new("forbidden","ipc","窗口无访问权限"));}
        let _ordered=self.publication.lock().unwrap();
        self.subscribers.lock().unwrap().insert(window.into(),sink);
        self.snapshot(window)
    }
    pub fn unsubscribe(&self,window:&str){self.subscribers.lock().unwrap().remove(window);}
    pub(crate) fn publish(&self,kind:&str,payload:Value) {
        let _ordered=self.publication.lock().unwrap();
        let (sequence,session_id,generation)={let mut i=self.inner.lock().unwrap();if kind!="level" {i.sequence+=1;}(i.sequence,i.active.as_ref().map(|s|s.id.clone()),i.active.as_ref().map(|s|s.generation))};
        let event=AppEvent{sequence:if kind=="level"{0}else{sequence},kind:kind.into(),payload,session_id,generation};
        self.dispatch_event(event);
    }
    // The publication lock preserves order. Do not hold the subscriber or session
    // lock while calling IPC. Move the payload to the last listener.
    fn dispatch_event(&self, event: AppEvent) {
        let (main, recorder) = {
            let sinks = self.subscribers.lock().unwrap();
            (sinks.get("main").cloned(), sinks.get("recording").cloned())
        };
        match (main, recorder) {
            (Some(main), Some(recorder)) => { recorder(event.clone()); main(event); }
            (Some(sink), None) | (None, Some(sink)) => sink(event),
            (None, None) => {}
        }
    }
    pub(crate) fn changed(&self){self.publish("changed",Value::Null);}
    pub(crate) fn publish_session(&self) {
        let _ordered = self.publication.lock().unwrap();
        let (sequence, session) = {
            let mut i = self.inner.lock().unwrap();
            i.sequence += 1;
            (i.sequence, i.active.as_mut().map(|s| s.event_view()))
        };
        let event = AppEvent {
            sequence, kind: "session".into(),
            payload: serde_json::to_value(&session).unwrap(),
            session_id: session.as_ref().map(|s| s.id.clone()),
            generation: session.as_ref().map(|s| s.generation),
        };
        self.dispatch_event(event);
    }
    fn provider_status(config: &ProviderConfig, keys: CredentialAvailability) -> Result<Value> {
        let configuration = cloud::endpoints(config);
        let configured = configuration.is_ok() && keys.asr && keys.rewrite;
        let mut provider = wire(ProviderStatus {
            config: config.clone(), configured, credential_configured: keys.asr && keys.rewrite,
            asr_credential_configured: keys.asr, rewrite_credential_configured: keys.rewrite,
            status: if configured { "configuredUnverified" } else { "unconfigured" }.into(),
            message: configuration.err().map(|error| error.message),
        })?;
        provider["modelCatalog"] = wire(cloud::models::catalog_for(config))?;
        provider["providerCatalog"] = wire(cloud::models::providers())?;
        Ok(provider)
    }
    pub fn snapshot(&self,window:&str)->Result<Value> {
        if !matches!(window,"recording"|"main"){return Err(ApiError::new("forbidden","ipc","窗口无访问权限"));}
        let mut i = self.inner.lock().unwrap();
        i.expire_audio_caches(&self.db);
        let cache = self.db.shared_snapshot();
        let sequence = i.sequence;
        let session = i.active.as_ref().map(|s| s.view());
        if window == "recording" {
            drop(i);
            let mut modes = cache.modes.clone();
            for m in &mut modes { m.rules.clear(); }
            return Ok(json!({"sequence":sequence, "session":session, "modes":modes,
                "recorderCaptionsEnabled":cache.preferences.recorder_captions_enabled}));
        }
        let main_result = i.main_result_request.clone();
        let keys = CredentialAvailability { asr: i.asr_key_configured, rewrite: i.rewrite_key_configured };
        let onboarding = (i.onboarding.active, i.onboarding.shortcut_presses);
        let recoveries = i.recoveries.iter().filter_map(|s|s.recovery_view()).collect::<Vec<_>>();
        drop(i);
        let mut result = json!({
            "sequence":sequence, "mainResultRequest":main_result, "dbRevision":cache.revision,
            "storage":{"pending":self.db.outstanding(),"ownerReleased":self.db.owner_released(),
                "cacheError":self.db.cache_error().map(|e|e.code())},
            "onboarding":{"progress":cache.onboarding,"active":onboarding.0,"shortcutPresses":onboarding.1},
            "preferences":cache.preferences,"modes":cache.modes,"dictionary":cache.dictionary,"usage":cache.usage,
            "session":session,"recovery":recoveries.first(),"temporaryResult":cache.temporary_result,
            "capabilities":{"recording":true,"streamingAsr":true,"customModes":true,"dictionary":true,
                "history":true,"nativeDelivery":true}
        });
        result["recoveries"] = Value::Array(recoveries);
        result["provider"] = Self::provider_status(&cache.provider_config, keys)?;
        Ok(result)
    }

    pub async fn command(self:&Arc<Self>,window:&str,request:CommandRequest)->Result<Value> {
        if window=="recording" && !matches!(request.name.as_str(),"state.snapshot"|"session.stop"|"session.cancel"|"session.selectMode"|"app.showMain"|"window.dismissRecorder"|"window.resizeRecorder"|"session.captionRendered"|"result.copy"|"recoverable.copy") {return Err(ApiError::new("forbidden","ipc","录音窗口只允许操作当前会话"));}
        if !matches!(window,"main"|"recording"){return Err(ApiError::new("forbidden","ipc","窗口无访问权限"));}
        let mutation=!matches!(request.name.as_str(),"state.snapshot"|"preferences.get"|"mode.list"|"dictionary.list"|"provider.status"|"credential.status"|"audio.listDevices"|"history.list"|"history.get"|"usage.today"|"usage.total"|"usage.activity"|"personalization.get"|"personalization.stats"|"diagnostics.get"|"session.captionRendered");
        if !mutation{
            // Track reads for update teardown without making device enumeration
            // or a statistics display unnecessarily block ordinary new dictation.
            let _lease=self.reserve_update_read(&request.name)?;
            return self.execute_command(window,request).await;
        }
        let request_id=text(&request.payload,"requestId")?;
        if request_id.is_empty()||request_id.len()>128{return Err(ApiError::new("invalid_request_id","ipc","请求身份无效"));}
        let key=format!("{window}:{request_id}");
        let mut fingerprint=request.payload.clone();if let Some(object)=fingerprint.as_object_mut(){object.remove("requestId");}
        let fingerprint=format!("{:x}",Sha256::digest(format!("{}:{}",request.name,fingerprint).as_bytes()));
        let track=!matches!(request.name.as_str(),"session.start"|"session.stop"|"session.cancel"|"session.selectMode"|"recovery.activate");
        let (record,owner)={let mut i=self.inner.lock().unwrap();Self::update_command_available(&i,&request.name)?;
            if let Some(record)=i.requests.get(&key){if record.fingerprint!=fingerprint{return Err(ApiError::new("request_id_conflict","ipc","同一请求身份不能复用为不同操作"));}
                // A replay may still load the current saved detail. Its read
                // lifetime must not fall through an accepted updater gate.
                if track{self.db_command_workers.fetch_add(1,std::sync::atomic::Ordering::SeqCst);}(record.clone(),false)}
            else {while i.requests.len()>=256 {let Some(old)=i.request_order.iter().find(|key|i.requests.get(*key).is_some_and(|r|r.outcome.lock().unwrap().is_some())).cloned() else{return Err(ApiError::new("requests_busy","ipc","正在处理的操作较多，请稍候"));};i.request_order.retain(|key|key!=&old);i.requests.remove(&old);}
                let record=Arc::new(RequestRecord{fingerprint,outcome:Mutex::new(None),completed:tokio::sync::Notify::new()});i.requests.insert(key.clone(),record.clone());i.request_order.push_back(key);
                if track{self.db_command_workers.fetch_add(1,std::sync::atomic::Ordering::SeqCst);}(record,true)}
        };
        if !owner{let _lease=track.then(||CommandLease(Arc::clone(self)));loop {let notified=record.completed.notified();tokio::pin!(notified);notified.as_mut().enable();let outcome=record.outcome.lock().unwrap().clone();if let Some(outcome)=outcome{return match outcome{Ok(value)=>self.replay(value).await,Err(error)=>Err(error)};}notified.await;}}
        // The operation owns its reply and resources, not the IPC receiver.
        // Dropping a caller must not discard a late successful COMMIT.
        let hub=Arc::clone(self);let owned_record=Arc::clone(&record);let window=window.to_owned();let (reply_tx,reply_rx)=tokio::sync::oneshot::channel();
        tokio::spawn(async move{
            let _lease=track.then(||CommandLease(Arc::clone(&hub)));let _owner=RequestOwner(Arc::clone(&owned_record));
            let name=request.name.clone();
            let origin=if matches!(name.as_str(),"session.stop"|"session.cancel"|"session.selectMode"|"asr.retry"|"rewrite.retry"|"result.retrySave"){
                request.payload.get("sessionId").and_then(Value::as_str).zip(request.payload.get("expectedGeneration").and_then(Value::as_u64)).map(|(id,g)|(id.to_owned(),g))
            }else{None};
            let result=hub.execute_command(&window,request).await.map_err(|error|{
                if error.scope.as_deref()==Some("session"){return error;}
                match origin{Some((id,generation))=>error.for_session(&id,generation),None=>error}
            });
            let outcome=match &result{Ok(value)=>Ok(Self::replay_reference(&name,value)),Err(error)=>Err(error.clone())};
            *owned_record.outcome.lock().unwrap()=Some(outcome);drop(_lease);owned_record.completed.notify_waiters();let _=reply_tx.send(result);
        });
        reply_rx.await.map_err(|_|ApiError::new("request_interrupted","ipc","操作已中断，请刷新状态后核对"))?
    }
    fn replay_reference(name:&str,value:&Value)->ReplayValue {
        let id=|field:&str|value.get(field).and_then(Value::as_str).unwrap_or("").to_owned();
        match name {
            "session.start"=>ReplayValue::Safe(value.clone()),
            "personalization.save"=>ReplayValue::Personalization(value["version"].as_u64().unwrap_or(0)),
            "session.stop"|"session.selectMode"|"asr.retry"|"rewrite.retry"|"result.retrySave"|"recovery.activate"=>ReplayValue::Session(value.get("sessionId").or_else(||value.get("id")).and_then(Value::as_str).unwrap_or("").into(),value["generation"].as_u64().unwrap_or(0)),
            "dictionary.save"|"dictionary.import"|"dictionary.importTypeless"|"dictionary.delete"=>ReplayValue::Dictionary(value["version"].as_u64().unwrap_or(0)),
            "revision.correctTerm"=>ReplayValue::Correction(value.pointer("/detail/session/id").and_then(Value::as_str).unwrap_or("").into(),value.pointer("/detail/output/id").and_then(Value::as_str).unwrap_or("").into(),value.pointer("/dictionary/version").and_then(Value::as_u64),serde_json::from_value(value["dictionaryStatus"].clone()).unwrap_or(CorrectionDictionaryStatus::NotRequested)),
            "mode.save"=>ReplayValue::Mode(id("id"),value["revision"].as_u64().unwrap_or(0)),
            "revision.adopt"|"revision.edit"|"revision.restore"|"revision.undo"|"result.useSource"=>ReplayValue::Detail(value.pointer("/session/id").and_then(Value::as_str).unwrap_or("").into()),
            "history.rewrite"|"history.reviewRecovery"=>ReplayValue::Candidate(id("sessionId"),id("id")),
            "mode.preview"|"personalization.compare"=>ReplayValue::Acknowledged,
            "shortcut.capture.begin"=>ReplayValue::Capture(id("captureId")),
            _=>ReplayValue::Safe(value.clone()),
        }
    }
    async fn replay(&self,value:ReplayValue)->Result<Value> {
        let already=||ApiError::new("request_already_processed","ipc","此操作已处理；内容已变化，请刷新查看，不会重复执行");
        match value {
            ReplayValue::Safe(value)=>Ok(value),
            ReplayValue::Personalization(version)=>{let snapshot=self.db.snapshot().personalization;if snapshot.version!=version{return Err(already());}wire(snapshot)},
            ReplayValue::Dictionary(version)=>{let snapshot=self.db.snapshot().dictionary;if snapshot.version!=version{return Err(already());}wire(snapshot)},
            ReplayValue::Correction(id,revision,dictionary_version,dictionary_status)=>{
                let detail=db_detail(self.db_read(DbCommand::GetResult{session_id:id}).await.map_err(|_|already())?)?;
                if detail.output.as_ref().map(|output|output.id.as_str())!=Some(revision.as_str()){return Err(already());}
                let dictionary=if let Some(version)=dictionary_version{let snapshot=self.db.snapshot().dictionary;if snapshot.version!=version{return Err(already());}Some(snapshot)}else{None};
                wire(CorrectionReceipt{detail,dictionary,dictionary_status})
            },
            ReplayValue::Acknowledged=>Err(already()),
            ReplayValue::Session(id,generation)=>{let i=self.inner.lock().unwrap();wire(i.active.as_ref().filter(|s|s.id==id&&s.generation==generation).ok_or_else(already)?.view())},
            ReplayValue::Detail(id)=>db_wire(self.db_read(DbCommand::GetResult{session_id:id}).await.map_err(|_|already())?),
            ReplayValue::Mode(id,revision)=>{let snapshot=db_mode(self.db_read(DbCommand::ModeSnapshot{id:id.clone(),revision:Some(revision)}).await.map_err(|_|already())?)?;wire(ModeRecord{id,name:snapshot.name,base_mode:snapshot.base_mode,rules:snapshot.rules,revision,builtin:false})},
            ReplayValue::Candidate(id,run)=>{let i=self.inner.lock().unwrap();wire(i.candidate.as_ref().filter(|c|c.key==id&&c.run==run&&!c.cancel.is_cancelled()).and_then(|c|c.result.clone()).ok_or_else(already)?)},
            ReplayValue::Capture(id)=>{let i=self.inner.lock().unwrap();if i.shortcut_capture.as_deref()!=Some(&id){return Err(already());}Ok(json!({"captureId":id,"capturing":true}))},
        }
    }
    async fn execute_command(self:&Arc<Self>,window:&str,request:CommandRequest)->Result<Value> {
        let p=request.payload;
        // Recorder copy is restricted to its live session. It must never fall
        // through to the main panel's arbitrary saved-result/source copy API.
        if window=="recording" && matches!(request.name.as_str(),"result.copy"|"recoverable.copy") {
            let hub=Arc::clone(self);let name=request.name;
            return tokio::task::spawn_blocking(move||hub.copy_current_recorder_with(&name,&p,|content|platform::delivery::copy_text(content).map_err(Into::into)))
                .await.map_err(|_|ApiError::new("native_unavailable","result","复制未完成"))?;
        }
        if matches!(request.name.as_str(),"session.stop"|"session.cancel"|"session.selectMode"|"asr.retry"|"rewrite.retry"|"result.retrySave"){
            text(&p,"sessionId")?;number(&p,"expectedGeneration")?;
        }
        // Never retain secret/preview/transcript-bearing requests in the idempotency cache.
        let result=match request.name.as_str() {
            "state.snapshot"=>return self.snapshot(window),
            "personalization.get"=>self.personalization_get(),
            "personalization.save"=>self.personalization_save(&p).await,
            "personalization.compare"=>self.personalization_compare(&p).await,
            "personalization.cancel"=>self.personalization_cancel(&p),
            "personalization.feedback"=>self.personalization_feedback(&p).await,
            "personalization.stats"=>self.personalization_stats(&p).await,
            "diagnostics.get"=>return wire(self.diagnostics.snapshot().map_err(|_|ApiError::new("diagnostics_unavailable","diagnostics","诊断记录暂不可用"))?),
            "session.captionRendered"=>{
                if window!="recording"{return Err(ApiError::new("forbidden","ipc","此回执仅允许录音窗口"));}
                return self.caption_rendered(&p);
            },
            "onboarding.open"|"onboarding.step"|"onboarding.acceptLesson"|"onboarding.dismiss"|"onboarding.finish"=>self.onboarding_command(&request.name,&p).await,
            "preferences.get"=>wire(&self.db.shared_snapshot().preferences),
            "preferences.update" | "preferences.reset"=>self.update_preferences(&p,request.name.ends_with("reset")).await,
            "mode.list"=>wire(&self.db.shared_snapshot().modes),
            "dictionary.list"=>wire(&self.db.shared_snapshot().dictionary),
            "dictionary.save"=>self.dictionary_write(DbCommand::SaveDictionary{draft:parse(p["draft"].clone())?,expected_version:number(&p,"expectedVersion")?}).await,
            "dictionary.import"=>self.dictionary_write(DbCommand::ImportDictionary{terms:parse(p["terms"].clone())?,expected_version:number(&p,"expectedVersion")?}).await,
            "dictionary.importTypeless"=>self.import_typeless_dictionary(number(&p,"expectedVersion")?).await,
            "dictionary.delete"=>self.dictionary_write(DbCommand::DeleteDictionary{entry_id:text(&p,"entryId")?.into(),expected_version:number(&p,"expectedVersion")?}).await,
            "mode.save"=>db_wire(self.db_write(DbCommand::SaveMode{draft:parse(p.get("draft").cloned().unwrap_or(p.clone()))?},self.operation_guard(),DbPriority::Normal).await?),
            "mode.delete"=>{self.db_write(DbCommand::DeleteMode{id:text(&p,"modeId")?.into(),expected_revision:number(&p,"expectedRevision")?},self.operation_guard(),DbPriority::Normal).await?;Ok(Value::Null)},
            "mode.setDefault"=>db_wire(self.db_write(DbCommand::SetDefaultMode{id:text(&p,"modeId")?.into(),expected_version:number(&p,"expectedVersion")?},self.operation_guard(),DbPriority::Normal).await?),
            "mode.preview"=>self.preview(p).await,
            "mode.cancelPreview"=>self.cancel_preview(&p),
            "provider.status"=>{
                let i = self.inner.lock().unwrap();
                let config = self.db.shared_snapshot().provider_config.clone();
                let keys = CredentialAvailability { asr: i.asr_key_configured, rewrite: i.rewrite_key_configured };
                drop(i);
                Self::provider_status(&config, keys)
            },
            "provider.configure"=>{
                let config:ProviderConfig=parse(p.get("config").cloned().unwrap_or(p.clone()))?;cloud::endpoints(&config)?;
                let expected=p.get("expectedVersion").and_then(Value::as_u64).unwrap_or(config.version);let _reservation=self.reserve_settings()?;
                let native_config=config.clone();let keys=tokio::task::spawn_blocking(move||CredentialAvailability::read(&native_config)).await.map_err(|_|ApiError::new("credential_unavailable","credentials","服务配置未完成"))?;
                let saved=self.db_write(DbCommand::SaveProviderConfig{config,expected_version:expected},self.operation_guard(),DbPriority::Normal).await?;keys.apply(&mut self.inner.lock().unwrap());db_wire(saved)
            },
            "credential.status"=>{let i=self.inner.lock().unwrap();Ok(json!({"configured":i.key_configured,"asrCredentialConfigured":i.asr_key_configured,"rewriteCredentialConfigured":i.rewrite_key_configured}))},
            "credential.set"|"credential.delete"=>{
                let _reservation=self.reserve_settings()?;let config=self.db.shared_snapshot().provider_config.clone();
                if number(&p,"expectedProviderVersion")?!=config.version{return Err(ApiError::new("revisionConflict","credentials","服务配置已变化，请重新核对 Key 所属地域与空间"));}
                let stage=credential_stage(&p,&config)?;
                let delete=request.name=="credential.delete";let secret=if delete{None}else{Some(text(&p,"secret")?.to_owned())};let hub=Arc::clone(self);
                let keys=tokio::task::spawn_blocking(move||{let _io=hub.settings_io.lock().unwrap();if let Some(secret)=secret{credentials::set_for(&config,stage,&secret)?;}else{credentials::delete_for(&config,stage)?;}Ok::<_,CloudError>(CredentialAvailability::read(&config))}).await.map_err(|_|ApiError::new("credential_unavailable","credentials","Key 操作未完成"))??;
                keys.apply(&mut self.inner.lock().unwrap());Ok(json!({"configured":keys.asr&&keys.rewrite,"asrCredentialConfigured":keys.asr,"rewriteCredentialConfigured":keys.rewrite}))
            },
            "audio.listDevices"=>wire(platform::audio::enumerate_inputs()?),
            "history.list"=>db_wire(self.db_read(DbCommand::HistoryList{
                filter:p.get("filter").cloned().map(parse).transpose()?.unwrap_or_default(),
                query:p.get("query").and_then(Value::as_str).unwrap_or("").into(),cursor:p.get("cursor").and_then(Value::as_u64).unwrap_or(0),limit:p.get("limit").and_then(Value::as_u64).unwrap_or(20)}).await?),
            "history.get"=>db_wire(self.db_read(DbCommand::GetResult{session_id:text(&p,"sessionId")?.into()}).await?),
            "history.delete"=>{let id=text(&p,"sessionId")?.to_owned();let guard=self.record_guard(&id,0);guard.delete();
                {let mut i=self.inner.lock().unwrap();if let Some(s)=i.active.as_mut().filter(|s|s.id==id){s.revoke_for_deletion();}
                    i.recoveries.retain(|s|s.id!=id);
                    Self::cancel_previews_for_source_locked(&mut i,&id);
                    if i.candidate.as_ref().is_some_and(|c|c.key==id){i.candidate.take().unwrap().cancel.cancel();}}
                self.publish("recovery.changed",Value::Null);
                let result=self.db.submit(DbCommand::DeleteHistory{session_id:id.clone()},None,DbPriority::Critical).map_err(ApiError::from)?.wait().await.map_err(ApiError::from);
                if result.is_ok(){let mut i=self.inner.lock().unwrap();if let Some(s)=i.active.as_mut().filter(|s|s.id==id){s.discard_deleted_content();}}
                db_wire(result?)},
            "usage.today"=>db_wire(self.db_read(DbCommand::UsageToday{date:chrono::Local::now().format("%Y-%m-%d").to_string()}).await?),
            "usage.total"=>db_wire(self.db_read(DbCommand::UsageTotal).await?),
            "usage.activity"=>db_wire(self.db_read(DbCommand::UsageActivity).await?),
            "history.rewrite"=>self.make_candidate(&p,false).await,
            "history.reviewRecovery"=>return self.review_recovery_candidate(&p).await,
            "rewrite.retry"=>self.retry_rewrite(&p).await,
            "history.cancelCandidate"=>{let mut i=self.inner.lock().unwrap();let session=text(&p,"sessionId")?;let run=operation_id(&p,"runId")?;cancel_operation(&mut i,&format!("candidate:{session}:{run}"))?;if i.candidate.as_ref().is_some_and(|c|c.key==session&&run==c.run){if let Some(slot)=i.candidate.take(){slot.cancel.cancel();if let Some(guard)=slot.adopting{let decision=guard.cancel();return Ok(json!({"status":match decision{CancelDecision::Accepted=>"cancelled",CancelDecision::Pending=>"pending",CancelDecision::AlreadyCompleted=>"alreadyCompleted"}}));}}}Ok(Value::Null)},
            "revision.adopt"=>{
                let id=text(&p,"sessionId")?.to_owned();let expected=text(&p,"expectedCurrentRevisionId")?.to_owned();
                let candidate_id=p.get("candidateId").and_then(Value::as_str).or_else(||p.pointer("/candidate/id").and_then(Value::as_str)).ok_or_else(||ApiError::new("invalid_payload","revision","缺少候选身份"))?.to_owned();
                let record_guard=self.history_guard(&id).await?;let adopt_guard=record_guard.operation();
                let candidate={let mut i=self.inner.lock().unwrap();let slot=i.candidate.as_mut().filter(|c|c.key==id&&c.base==expected&&c.run==candidate_id&&!c.cancel.is_cancelled()).ok_or_else(||ApiError::new("candidate_expired","revision","候选已过期，请重新整理"))?;let original=slot.result.as_ref().ok_or_else(||ApiError::new("candidate_expired","revision","候选尚未完成"))?;let candidate=candidate_for_adoption(original,&p)?;if slot.adopting.is_some(){return Err(ApiError::new("candidate_busy","revision","正在采用这个候选，请稍候"));}slot.adopting=Some(Arc::clone(&adopt_guard));candidate};
                let intent=self.reserve_revision_intent(&id);
                let committed=self.db_write(DbCommand::Adopt{session_id:id.clone(),expected_current_revision_id:expected.clone(),candidate},adopt_guard,DbPriority::Normal).await;
                if committed.is_err(){let mut i=self.inner.lock().unwrap();if let Some(slot)=i.candidate.as_mut().filter(|c|c.key==id&&c.run==candidate_id){slot.adopting=None;}}
                let detail=db_detail(committed?)?;
                {let mut i=self.inner.lock().unwrap();if i.candidate.as_ref().is_some_and(|c|c.key==id&&c.run==candidate_id){i.candidate=None;}}
                if expected.is_empty()&&self.sync_first_adoption(&id,&detail){self.publish_session();}
                self.sync_revision_receipt(intent,&detail);wire(detail)
            },
            "revision.edit"=>{
                let id=text(&p,"sessionId")?.to_owned();let command=DbCommand::Edit{session_id:id.clone(),expected_current_revision_id:text(&p,"expectedCurrentRevisionId")?.into(),blocks:parse(p["blocks"].clone())?,created_at:now()};
                let guard=self.history_guard(&id).await?.operation();let intent=self.reserve_revision_intent(&id);
                let detail=db_detail(self.db_write(command,guard,DbPriority::Normal).await?)?;self.sync_revision_receipt(intent,&detail);wire(detail)
            },
            "revision.correctTerm"=>{
                let id=text(&p,"sessionId")?.to_owned();
                let remember=p["remember"].as_bool().ok_or_else(||ApiError::new("invalid_payload","correction","请选择是否记住词条"))?;
                let command=DbCommand::CorrectTerm{session_id:id.clone(),expected_current_revision_id:text(&p,"expectedCurrentRevisionId")?.into(),patch:parse(p["patch"].clone())?,expected_dictionary_version:if remember{Some(number(&p,"expectedDictionaryVersion")?)}else{None},created_at:now()};
                let guard=self.history_guard(&id).await?.operation();let intent=self.reserve_revision_intent(&id);
                let ticket=self.db.submit(command,Some(guard),DbPriority::Normal).map_err(correction_error)?;
                let receipt=match ticket.wait().await.map_err(correction_error)?{DbValue::Correction(receipt)=>receipt,_=>return Err(ApiError::new("storage_protocol","storage","数据库返回类型无效"))};
                self.sync_revision_receipt(intent,&receipt.detail);wire(receipt)
            },
            "revision.restore"=>{
                let id=text(&p,"sessionId")?.to_owned();let command=DbCommand::Restore{session_id:id.clone(),expected_current_revision_id:text(&p,"expectedCurrentRevisionId")?.into(),patch:parse(p["patch"].clone())?,created_at:now()};
                let guard=self.history_guard(&id).await?.operation();let intent=self.reserve_revision_intent(&id);
                let detail=db_detail(self.db_write(command,guard,DbPriority::Normal).await?)?;self.sync_revision_receipt(intent,&detail);wire(detail)
            },
            "revision.undo"=>{
                let id=text(&p,"sessionId")?.to_owned();let command=DbCommand::Undo{session_id:id.clone(),expected_current_revision_id:text(&p,"expectedCurrentRevisionId")?.into(),created_at:now()};
                let guard=self.history_guard(&id).await?.operation();let intent=self.reserve_revision_intent(&id);
                let detail=db_detail(self.db_write(command,guard,DbPriority::Normal).await?)?;self.sync_revision_receipt(intent,&detail);wire(detail)
            },
            "result.copy"=>{
                let result=db_detail(self.db_read(DbCommand::GetResult{session_id:p.get("sessionId").or_else(||p.get("resultId")).and_then(Value::as_str).ok_or_else(||ApiError::new("invalid_payload","ipc","缺少结果身份"))?.into()}).await?)?;
                let content = if p.get("sourceOnly").and_then(Value::as_bool) == Some(true) {
                    if p.get("sourceRevisionId").and_then(Value::as_str) != Some(result.source.id.as_str()) {
                        return Err(ApiError::new("revisionConflict", "result", "识别来源已变化"));
                    }
                    result.source.text()
                } else {
                    let output = result.output.ok_or_else(|| ApiError::new("no_output", "result", "尚未生成结果，可选择复制识别稿"))?;
                    if p.get("outputRevisionId").and_then(Value::as_str).is_some_and(|id| id != output.id) {
                        return Err(ApiError::new("revisionConflict", "result", "成稿已变化，请重新打开记录"));
                    }
                    output.text()
                };
                let hub=Arc::clone(self);tokio::task::spawn_blocking(move||{let _native=hub.native_io.lock().unwrap();platform::delivery::copy_text(&content)}).await.map_err(|_|ApiError::new("native_unavailable","result","复制未完成"))??;Ok(json!({"copied":true}))
            },
            "recoverable.copy"=>self.copy_recoverable(&p),
            "result.useSource"=>self.use_source_async(&p).await,
            "result.retrySave"=>self.retry_save(&p).await,
            "session.start"=>self.start_session().await,
            "recovery.activate"=>self.activate_recovery(&p),
            "recovery.discard"=>self.discard_recovery(&p),
            "session.stop"=>self.stop_session(&p).await,
            "session.cancel"=>self.cancel_session_async(&p).await,
            "session.selectMode"=>self.select_session_mode_async(&p).await,
            "asr.retry"=>self.retry_asr(&p).await,
            "shortcut.capture.begin"=>{let hub=Arc::clone(self);tokio::task::spawn_blocking(move||hub.begin_shortcut_capture(&p)).await.map_err(|_|ApiError::new("native_unavailable","shortcut","快捷键操作未完成"))?},
            "shortcut.capture.cancel"=>{let hub=Arc::clone(self);tokio::task::spawn_blocking(move||hub.cancel_shortcut_capture(&p)).await.map_err(|_|ApiError::new("native_unavailable","shortcut","快捷键操作未完成"))?},
            "window.resizeRecorder"=>{
                if window!="recording"{return Err(ApiError::new("forbidden","ipc","此操作仅允许录音窗口"));}
                let width=p["width"].as_f64().filter(|n|n.is_finite()&&*n>=240.0&&*n<=640.0).ok_or_else(||ApiError::new("invalid_payload","window","浮层宽度无效"))?;
                let height=p["height"].as_f64().filter(|n|n.is_finite()&&*n>=64.0&&*n<=420.0).ok_or_else(||ApiError::new("invalid_payload","window","浮层高度无效"))?;
                let control=self.recorder_control.lock().unwrap().clone().ok_or_else(||ApiError::new("desktop_required","window","需要桌面窗口"))?;
                let menu=p["menuOpen"].as_bool().unwrap_or(false);
                // Win32 focus/geometry can wait on the owning UI thread. It must
                // not occupy a Tokio worker needed for ASR or mode confirmation.
                tokio::task::spawn_blocking(move||control(width,height,menu)).await
                    .map_err(|_|ApiError::new("window_unavailable","window","浮层调整未完成"))??;Ok(Value::Null)
            },
            "window.dismissRecorder"=>{
                if window!="recording"{return Err(ApiError::new("forbidden","ipc","此操作仅允许录音窗口"));}
                let id=text(&p,"sessionId")?.to_owned();let generation=number(&p,"expectedGeneration")?;
                self.validate_recorder_dismiss(&id,generation)?;
                let control=self.recorder_dismiss_control.lock().unwrap().clone().ok_or_else(||ApiError::new("desktop_required","window","需要桌面窗口"))?;
                tokio::task::spawn_blocking(move||control(id,generation)).await.map_err(|_|ApiError::new("window_unavailable","window","收起提示未完成"))??;
                Ok(Value::Null)
            },
            "app.showMain"=>{
                if p["currentResult"].as_bool()==Some(true){self.request_current_result(&p)?;}
                self.native_action("showMain",true)?;Ok(Value::Null)
            },
            "app.ackMainResult"=>{
                let request_id=text(&p,"requestId")?;let mut i=self.inner.lock().unwrap();
                if i.main_result_request.as_ref().is_some_and(|r|r["requestId"].as_str()==Some(request_id)){i.main_result_request=None;}
                Ok(Value::Null)
            },
            "app.quit"=>{self.native_action("quit",true)?;Ok(Value::Null)},
            _=>Err(ApiError::new("unknown_command","ipc","此操作未提供")),
        };
        if result.is_ok() && !matches!(request.name.as_str(),"personalization.get"|"personalization.stats"|"personalization.compare"|"personalization.cancel"|"personalization.feedback"|"preferences.get"|"mode.list"|"dictionary.list"|"usage.today"|"usage.total"|"usage.activity"|"provider.status"|"audio.listDevices"|"history.list"|"history.get"|"credential.status"|"result.copy"|"recoverable.copy"|"mode.preview"|"mode.cancelPreview"|"history.cancelCandidate"|"shortcut.capture.begin"|"shortcut.capture.cancel"|"window.resizeRecorder"|"session.cancel"){self.changed();}
        result
    }

    async fn dictionary_write(&self,command:DbCommand)->Result<Value> {
        let ticket=self.db.submit(command,Some(self.operation_guard().operation()),DbPriority::Normal).map_err(dictionary_error)?;
        db_wire(ticket.wait().await.map_err(dictionary_error)?)
    }

    async fn update_preferences(self:&Arc<Self>,p:&Value,reset:bool)->Result<Value> {
        let old=self.db.shared_snapshot().preferences.clone();let expected=number(p,"expectedVersion")?;
        if old.version!=expected{return Err(ApiError::new("revisionConflict","preferences","设置已变化，请重新读取"));}
        let next:Preferences=if reset{Preferences::default()}else{let mut merged=serde_json::to_value(&old).unwrap();let patch=p.get("patch").unwrap_or(p);if let Some(obj)=patch.as_object(){for(k,v)in obj{if !matches!(k.as_str(),"expectedVersion"|"requestId"|"captureId"){merged[k]=v.clone();}}}parse(merged)?};
        next.app_writing.validate().map_err(|message|ApiError::new("invalid_app_writing","preferences",message))?;
        next.validate_command_shortcuts().map_err(|message|ApiError::new("invalid_command_shortcut","shortcut",message))?;
        {
            let cached = self.db.shared_snapshot();
            if next.command_shortcuts.values().any(|id| !cached.modes.iter().any(|mode| &mode.id == id)) {
                return Err(ApiError::new("invalid_command_shortcut","shortcut","所选指令已删除，请重新选择"));
            }
        }
        self.db_read(DbCommand::ModeSnapshot{id:next.default_mode_id.clone(),revision:None}).await?;
        let reservation=Uuid::new_v4().to_string();let guard;
        {let mut i=self.inner.lock().unwrap();
            if i.settings_pending.is_some(){return Err(ApiError::new("settings_busy","preferences","正在保存设置，请稍候"));}
            if self.db.shared_snapshot().preferences.version!=expected{return Err(ApiError::new("revisionConflict","preferences","设置已变化，请重新读取"));}
            if next.command_shortcuts!=old.command_shortcuts && i.active.as_ref().is_some_and(|s|s.busy()) {
                return Err(ApiError::new("session_busy","shortcut","请结束当前口述后调整指令快捷键"));
            }
            if next.shortcut!=old.shortcut {
                let supplied=p.get("captureId").and_then(Value::as_str);
                if (!reset&&supplied.is_none())||i.shortcut_capture.as_deref()!=supplied{return Err(ApiError::new("capture_expired","shortcut","快捷键录制已结束，请重新录制后保存"));}
                self.auxiliary_available()?;
                if i.active.as_ref().is_some_and(|s|s.busy()){return Err(ApiError::new("session_busy","shortcut","请结束当前口述后更换快捷键"));}
            }
            guard=if next.shortcut!=old.shortcut&&!reset{i.capture_commit_guard.clone().ok_or_else(||ApiError::new("capture_expired","shortcut","快捷键录制已结束"))?.operation()}else{self.operation_guard()};
            i.settings_pending=Some(reservation.clone());
        }
        let _reservation=SettingsLease{hub:Arc::clone(self),id:reservation.clone()};
        let hub=Arc::clone(self);let previous=old.clone();let proposed=next.clone();
        let native=tokio::task::spawn_blocking(move||hub.apply_native_preferences(&previous,&proposed)).await.map_err(|_|ApiError::new("native_unavailable","preferences","本机设置操作未完成"))?;
        if let Err(error)=native{self.inner.lock().unwrap().settings_pending=None;return Err(error);}
        let shortcut_changed = next.shortcut != old.shortcut;
        let result=self.db_write(DbCommand::SavePreferences{next:next.clone(),expected_version:expected},guard,DbPriority::Normal).await;
        if result.is_err(){let hub=Arc::clone(self);let previous=next;let proposed=old;
            let rollback=tokio::task::spawn_blocking(move||hub.apply_native_preferences(&previous,&proposed)).await;
            if !matches!(rollback,Ok(Ok(()))){self.capture_available.store(false,std::sync::atomic::Ordering::SeqCst);self.inner.lock().unwrap().settings_pending=None;return Err(ApiError::new("settings_rollback_failed","native","设置未保存且本机恢复未确认，请重启后核对快捷键与自启动状态"));}
        }
        {
            let mut i=self.inner.lock().unwrap();
            if result.is_ok() && shortcut_changed {
                i.onboarding.shortcut_presses = 0;
                i.onboarding.hotkey_since = Some(std::time::Instant::now());
            }
            if i.settings_pending.as_deref()==Some(&reservation){i.settings_pending=None;}
        }
        db_wire(result?)
    }
    fn apply_native_preferences(&self,old:&Preferences,next:&Preferences)->Result<()> {
        // A native ACK may take time; no session or publication lock is held.
        let _settings=self.settings_io.lock().unwrap();let _shortcut=self.shortcut_io.lock().unwrap();
        let mut hooks=self.hooks.lock().unwrap();
        if next.shortcut!=old.shortcut{hooks.as_mut().ok_or_else(||ApiError::new("shortcut_unavailable","native","快捷键监听未就绪"))?.replace_shortcut(&next.shortcut)?;}
        if next.launch_at_login!=old.launch_at_login{if let Err(error)=self.native_action("autostart",next.launch_at_login){
            if next.shortcut!=old.shortcut{if let Some(h)=hooks.as_mut(){if h.replace_shortcut(&old.shortcut).is_err(){self.capture_available.store(false,std::sync::atomic::Ordering::SeqCst);return Err(ApiError::new("settings_rollback_failed","native","快捷键恢复未确认，请重启应用"));}}}
            return Err(error);
        }}Ok(())
    }

    fn auxiliary_available(&self)->Result<()> {
        if self.quitting.load(std::sync::atomic::Ordering::SeqCst)||!self.capture_available.load(std::sync::atomic::Ordering::SeqCst){return Err(ApiError::new("system_unavailable","operation","系统正在退出或恢复，请稍候"));}Ok(())
    }
    fn cancel_preview(&self,p:&Value)->Result<Value> {
        let run=operation_id(p,"runId")?;let mut i=self.inner.lock().unwrap();
        cancel_operation(&mut i,&format!("preview:{run}"))?;
        if i.preview.as_ref().is_some_and(|(id,_)|id==run){i.preview.take().unwrap().1.cancel();}
        Ok(json!({"runId":run,"cancelled":true}))
    }
    fn update_capture_listener(&self, enabled: bool) -> Result<()> {
        let hooks = self.hooks.lock().unwrap();
        // A macOS permission change can prevent listener startup or terminate
        // the worker between ON and OFF. No worker can retain a capture in
        // those two states. A live worker still owes a real ACK, even when
        // stopping or when a previous request timed out.
        #[cfg(target_os = "macos")]
        if hooks.as_ref().is_none_or(|hook| hook.owner_released()) {
            return if enabled {
                Err(ApiError::new("shortcut_unavailable", "native",
                    "快捷键监听未就绪。请在辅助功能中允许 SpeakMode，返回后重新检查。"))
            } else { Ok(()) };
        }
        hooks.as_ref().ok_or_else(||ApiError::new("shortcut_unavailable","native","快捷键监听未就绪"))?.set_capture(enabled)?;
        Ok(())
    }
    fn begin_shortcut_capture(&self,p:&Value)->Result<Value>{
        self.begin_shortcut_capture_with(p,||self.update_capture_listener(true))
    }
    // The injectable ACK is used only by controller tests; production always
    // waits for HotkeyService's bounded native acknowledgement.
    fn begin_shortcut_capture_with(&self,p:&Value,ack:impl FnOnce()->Result<()>)->Result<Value> {
        let id=operation_id(p,"captureId")?.to_owned();let key=format!("capture:{id}");
        let _io=self.shortcut_io.lock().unwrap();let mut i=self.inner.lock().unwrap();self.auxiliary_available()?;
        if !self.shortcut_capture_available.load(std::sync::atomic::Ordering::SeqCst){return Err(ApiError::new("capture_unavailable","shortcut","请在主窗口内录制快捷键"));}
        if i.settings_pending.is_some()||i.shortcut_capture.is_some()||i.active.as_ref().is_some_and(|s|s.busy())||!i.auxiliary_workers.is_empty()||!platform::audio::capture_resources_released(){return Err(ApiError::new("capture_busy","shortcut","请结束当前口述或快捷键录制后再试"));}
        claim_operation(&mut i,&key)?;
        // Retain ownership even if ON ACK fails: a later explicit OFF or native
        // shutdown is the only proof that capture is no longer active.
        i.shortcut_capture=Some(id.clone());i.capture_commit_guard=Some(Arc::new(CommitGuard::new(format!("capture:{id}"),0)));drop(i);ack()?;
        Ok(json!({"captureId":id,"capturing":true}))
    }
    fn cancel_shortcut_capture(&self,p:&Value)->Result<Value>{self.cancel_shortcut_capture_with(p,||self.update_capture_listener(false))}
    fn cancel_shortcut_capture_with(&self,p:&Value,ack:impl FnOnce()->Result<()>)->Result<Value> {
        let id=operation_id(p,"captureId")?.to_owned();
        {let mut i=self.inner.lock().unwrap();cancel_operation(&mut i,&format!("capture:{id}"))?;
            if i.shortcut_capture.as_deref()!=Some(&id){return Ok(json!({"captureId":id,"capturing":false}));}
            if let Some(guard)=&i.capture_commit_guard{guard.cancel();}
        }
        let _io=self.shortcut_io.lock().unwrap();
        if self.inner.lock().unwrap().shortcut_capture.as_deref()!=Some(&id){return Ok(json!({"captureId":id,"capturing":false}));}
        ack()?;{let mut i=self.inner.lock().unwrap();if i.shortcut_capture.as_deref()==Some(&id){i.shortcut_capture=None;i.capture_commit_guard=None;}}
        self.publish("shortcut.captureCancelled",json!({"captureId":id,"capturing":false}));Ok(json!({"captureId":id,"capturing":false}))
    }
    pub fn cancel_active_shortcut_capture(&self)->Result<()> {
        let id=self.inner.lock().unwrap().shortcut_capture.clone();
        if let Some(id)=id{self.cancel_shortcut_capture(&json!({"captureId":id}))?;}Ok(())
    }
    /// Atomic-only native boundary: never block the UI on an existing ACK.
    pub fn shortcut_capture_focus_changed(&self,focused:bool)->u64 {
        self.shortcut_capture_available.store(focused,std::sync::atomic::Ordering::SeqCst);
        self.shortcut_focus_epoch.fetch_add(1,std::sync::atomic::Ordering::SeqCst)+1
    }
    pub fn cancel_shortcut_capture_id(&self,id:&str)->Result<()> {self.cancel_shortcut_capture(&json!({"captureId":id})).map(|_|())}
    pub fn cancel_shortcut_capture_at_focus_epoch(&self,epoch:u64)->Result<()> {self.cancel_shortcut_capture_at_focus_epoch_with(epoch,||self.update_capture_listener(false))}
    fn cancel_shortcut_capture_at_focus_epoch_with(&self,epoch:u64,ack:impl FnOnce()->Result<()>)->Result<()> {
        let id={let mut i=self.inner.lock().unwrap();
            if self.shortcut_focus_epoch.load(std::sync::atomic::Ordering::SeqCst)!=epoch||self.shortcut_capture_available.load(std::sync::atomic::Ordering::SeqCst){return Ok(());}
            let Some(id)=i.shortcut_capture.clone()else{return Ok(());};cancel_operation(&mut i,&format!("capture:{id}"))?;
            if let Some(guard)=&i.capture_commit_guard{guard.cancel();}id
        };
        let _io=self.shortcut_io.lock().unwrap();
        if self.shortcut_focus_epoch.load(std::sync::atomic::Ordering::SeqCst)!=epoch||self.shortcut_capture_available.load(std::sync::atomic::Ordering::SeqCst)||self.inner.lock().unwrap().shortcut_capture.as_deref()!=Some(&id){return Ok(());}
        ack()?;{let mut i=self.inner.lock().unwrap();if i.shortcut_capture.as_deref()==Some(&id){i.shortcut_capture=None;i.capture_commit_guard=None;}}
        self.publish("shortcut.captureCancelled",json!({"captureId":id,"capturing":false}));Ok(())
    }
    pub(crate) fn cancel_auxiliary(&self) {
        let mut i=self.inner.lock().unwrap();
        Self::cancel_auxiliary_locked(&mut i);
    }
    pub(crate) fn cancel_auxiliary_at_epoch(&self,epoch:u64)->bool {
        let mut i=self.inner.lock().unwrap();if self.lifecycle_epoch.load(std::sync::atomic::Ordering::SeqCst)!=epoch{return false;}
        Self::cancel_auxiliary_locked(&mut i);true
    }
    fn cancel_auxiliary_locked(i:&mut Inner) {
        // A replaced slot may still own a live request. Tokens live in the
        // lease map until its actual future is dropped.
        for token in i.auxiliary_workers.values(){token.cancel();}
        if let Some((_,token))=i.preview.take(){token.cancel();}
        if let Some(slot)=i.candidate.take(){slot.cancel.cancel();if let Some(guard)=slot.adopting{guard.cancel();}}
    }
    #[cfg(test)]
    fn auxiliary_rewrite_snapshot(&self)->(ProviderConfig,DictionarySnapshot) {
        // History does not persist its original vocabulary. An explicit preview
        // or reprocess freezes today's provider and dictionary together once.
        let snapshot=self.db.snapshot();(snapshot.provider_config,snapshot.dictionary)
    }
    async fn preview(self:&Arc<Self>,p:Value)->Result<Value> {
        let key=operation_id(&p,"runId")?.to_owned();let operation=format!("preview:{key}");
        let (_,mode)=preview_options(&p)?;
        let source_input=preview_source_input(&p)?;
        let cancel=CancellationToken::new();
        let (snapshot,epoch)={let mut i=self.inner.lock().unwrap();self.auxiliary_available()?;claim_operation(&mut i,&operation)?;(self.db.snapshot(),self.lifecycle_epoch.load(std::sync::atomic::Ordering::SeqCst))};
        let (config,dictionary)=(snapshot.provider_config,snapshot.dictionary);
        let source=self.load_preview_source(source_input,&key).await?;
        rewrite::validate_source(&source.revision)?;
        cloud::rewrite_endpoint(&config)?;
        let secret=credentials::read_for(&config,CredentialStage::Rewrite)?;
        self.validate_preview_source(&source).await?;
        let lease=self.reserve_preview(&key,&source,cancel.clone(),epoch)?;
        let preview_mode=mode.clone().unwrap_or(ModeSnapshot{mode_id:"light".into(),name:"轻整理".into(),base_mode:BaseMode::Light,rules:String::new(),revision:1});
        let protocol=rewrite::manual_protocol_version(&config,&preview_mode,&source.revision);
        let preview_context=personalization::context_for(&preview_mode,snapshot.preferences.app_writing.output_language,&snapshot.personalization);
        {let mut inner=self.inner.lock().unwrap();if let Some(profile)=preview_context.as_ref().and_then(|c|c.personalization.as_ref()){
            if personalization::revoked(&inner,profile){cancel.cancel();return Err(ApiError::new("cancelled","personalization","画像已停用或删除"));}
            inner.personalization_workers.insert(operation.clone(),profile.clone());
        }}
        let started=std::time::Instant::now();
        let profile_event=personalization::task_event(&key,personalization::PersonalizationEventKind::Preview,preview_context.as_ref(),personalization::PersonalizationEventStatus::Started,0);
        let profile_dispatch=personalization::DispatchTracker::default();let preview_dispatch=&profile_dispatch;
        let _=self.record_personalization_event(profile_event.clone()).await;
        let config=&config;let secret=&secret;let dictionary=&dictionary;
        let personal_config=&snapshot.personalization;
        let language=snapshot.preferences.app_writing.output_language;
        let work=async {
            // User-requested trials are human-reviewed drafts, one call per
            // layout. Never use this result to authorize automatic delivery.
            let result=run_preview_rewrites(mode,&source.revision,cancel.clone(),|mode,source,cancel|async move {
                let context=personalization::context_for(&mode,language,personal_config);
                let execution=preview_dispatch.observe(rewrite::execution::RewriteExecution::for_duration(std::time::Duration::from_secs(20)),context.as_ref());
                rewrite::rewrite_manual_candidate_with_writing_context_execution(config,secret,&mode,&source,dictionary,cancel,context.as_ref(),execution).await.map(|candidate|candidate.draft)
            }).await?;
            self.validate_preview_source(&source).await?;
            Ok::<_,ApiError>(result)
        };
        let completed=(AuxiliaryFuture{future:Some(Box::pin(work)),lease:Some(lease)}).await;
        let status=if cancel.is_cancelled()||completed.as_ref().err().is_some_and(|e|e.code=="cancelled"){personalization::PersonalizationEventStatus::Cancelled}else if completed.is_err(){personalization::PersonalizationEventStatus::Failed}else{personalization::PersonalizationEventStatus::Success};
        let _=self.record_personalization_event(profile_dispatch.finished(&profile_event,status,started.elapsed().as_millis() as u64)).await;
        let result=match completed{Ok(value)=>value,Err(error)=>{let mut i=self.inner.lock().unwrap();if i.preview.as_ref().is_some_and(|(id,_)|id==&key){i.preview=None;}return Err(error.for_operation("application",&key));}};
        let expired={let mut i=self.inner.lock().unwrap();let expired=cancel.is_cancelled()||preview_context.as_ref().and_then(|c|c.personalization.as_ref()).is_some_and(|p|personalization::revoked(&i,p))||!i.preview.as_ref().is_some_and(|(id,_)|id==&key);if i.preview.as_ref().is_some_and(|(id,_)|id==&key){i.preview=None;}expired};
        if expired{let _=self.record_personalization_event(profile_dispatch.finished(&profile_event,personalization::PersonalizationEventStatus::Cancelled,started.elapsed().as_millis() as u64)).await;return Err(ApiError::new("cancelled","preview","试用已过期"));}
        Ok(preview_response(&key,&source,result,protocol))
    }

    async fn make_candidate(self:&Arc<Self>,p:&Value,retry:bool)->Result<Value> {
        let id=text(p,"sessionId")?.to_owned();
        let run=operation_id(p,"runId")?.to_owned();let operation=format!("candidate:{id}:{run}");
        let epoch={let mut i=self.inner.lock().unwrap();self.auxiliary_available()?;claim_operation(&mut i,&operation)?;self.lifecycle_epoch.load(std::sync::atomic::Ordering::SeqCst)};
        let detail=db_detail(self.db_read(DbCommand::GetResult{session_id:id.clone()}).await?)?;
        if let Some(source)=p.get("sourceRevisionId").and_then(Value::as_str){if source!=detail.source.id{return Err(ApiError::new("revisionConflict","rewrite","识别来源已变化"));}}
        let mode=db_mode(self.db_read(DbCommand::ModeSnapshot{id:p.get("modeId").and_then(Value::as_str).unwrap_or(&detail.session.seed.mode_snapshot.mode_id).into(),revision:None}).await?)?;
        let base=detail.output.as_ref().map(|v|v.id.clone()).unwrap_or_default();
        if p.get("baseRevisionId").and_then(Value::as_str).is_some_and(|v|v!=base){return Err(ApiError::new("revisionConflict","rewrite","记录已变化，请重新核对"));}
        let confirmed_context:Option<ConfirmedContext>=p.get("confirmedContext").map(|value|serde_json::from_value(value.clone())
            .map_err(|_|ApiError::new("invalid_confirmation","rewrite","确认内容格式无效"))).transpose()?;
        if let Some(context)=&confirmed_context {
            if p.get("sourceRevisionId").and_then(Value::as_str)!=Some(detail.source.id.as_str()) || p.get("baseRevisionId").and_then(Value::as_str)!=Some(base.as_str()) {
                return Err(ApiError::new("revisionConflict","rewrite","确认内容需要绑定当前记录和识别稿"));
            }
            rewrite::confirmed_candidate::validate(context,&detail.source)?;
        }
        let snapshot=self.db.snapshot();
        let mut writing_context=personalization::context_for(&mode,snapshot.preferences.app_writing.output_language,&snapshot.personalization);
        if let Some(confirmed)=&confirmed_context {if let Some(writing)=writing_context.as_mut(){writing.language=confirmed.language;}}
        let reference=writing_context.as_ref().and_then(|context|context.personalization.clone());
        let (config,dictionary)=(snapshot.provider_config,snapshot.dictionary);
        cloud::rewrite_endpoint(&config)?;
        let secret=credentials::read_for(&config,CredentialStage::Rewrite)?;
        let cancel=CancellationToken::new();
        let current=db_detail(self.db_read(DbCommand::GetResult{session_id:id.clone()}).await?)?;
        let lease={let mut i=self.inner.lock().unwrap();self.auxiliary_available()?;
            if self.lifecycle_epoch.load(std::sync::atomic::Ordering::SeqCst)!=epoch{return Err(ApiError::new("cancelled","rewrite","系统状态变化，候选已取消"));}
            if i.cancelled_operation_ids.contains(&operation){return Err(ApiError::new("cancelled","rewrite","候选已取消"));}
            if i.shortcut_capture.is_some(){return Err(ApiError::new("capture_busy","rewrite","请先结束快捷键录制"));}
            if current.source.id!=detail.source.id||current.output.as_ref().map(|o|o.id.as_str()).unwrap_or("")!=base{return Err(ApiError::new("revisionConflict","rewrite","记录已变化，请重新核对"));}
            if let Some(old)=i.candidate.take(){old.cancel.cancel();if let Some(guard)=old.adopting{guard.cancel();}}
            if reference.as_ref().is_some_and(|p|personalization::revoked(&i,p)){return Err(ApiError::new("cancelled","personalization","画像已停用或删除，请重新整理"));}
            i.candidate=Some(CandidateSlot{personalization:reference.clone(),key:id.clone(),run:run.clone(),cancel:cancel.clone(),base,result:None,adopting:None});
            if let Some(profile)=reference.clone(){i.personalization_workers.insert(operation.clone(),profile);}
            i.auxiliary_workers.insert(operation.clone(),cancel.clone());AuxiliaryLease{hub:Arc::clone(self),key:operation.clone()}
        };
        let started=std::time::Instant::now();
        let event_id=format!("candidate:{:x}",Sha256::digest(operation.as_bytes()));
        let profile_event=personalization::task_event(&event_id,personalization::PersonalizationEventKind::Preview,writing_context.as_ref(),personalization::PersonalizationEventStatus::Started,0);
        let profile_dispatch=personalization::DispatchTracker::default();
        let _=self.record_personalization_event(profile_event.clone()).await;
        let generation=async {
            let execution=profile_dispatch.observe(rewrite::execution::RewriteExecution::for_duration(std::time::Duration::from_millis(rewrite::initial_wait_ms(&detail.source))),writing_context.as_ref());
            if let Some(context)=&confirmed_context {rewrite::confirmed_candidate::generate_with_writing_context_execution(&config,&secret,&mode,&detail.source,&dictionary,context,cancel.clone(),writing_context.as_ref(),execution).await}
            else {rewrite::rewrite_manual_candidate_with_writing_context_execution(&config,&secret,&mode,&detail.source,&dictionary,cancel.clone(),writing_context.as_ref(),execution).await}
        };
        let completed=(AuxiliaryFuture{future:Some(Box::pin(generation)),lease:Some(lease)}).await;
        let status=if cancel.is_cancelled()||completed.as_ref().err().is_some_and(|e|e.code=="cancelled"){personalization::PersonalizationEventStatus::Cancelled}else if completed.as_ref().is_ok_and(|value|value.review_issues.is_empty()){personalization::PersonalizationEventStatus::Success}else{personalization::PersonalizationEventStatus::Failed};
        let _=self.record_personalization_event(profile_dispatch.finished(&profile_event,status,started.elapsed().as_millis() as u64)).await;
        let generated=match completed {
            Ok(value)=>value,Err(error)=>{let mut i=self.inner.lock().unwrap();if i.candidate.as_ref().is_some_and(|slot|slot.key==id&&slot.run==run){i.candidate=None;}return Err(ApiError::from(error).for_operation("application",&run));}
        };
        let candidate=OutputRevision{writing_receipt:personalization::receipt(writing_context.as_ref()),confirmed_context,id:run.clone(),session_id:id.clone(),parent_revision_id:None,base_revision_id:detail.output.as_ref().map(|o|o.id.clone()),source_revision_id:detail.source.id,mode_snapshot:mode,resolved_mode:generated.draft.resolved_mode,rewrite_fallback:None, rewrite_recovery:None,blocks:generated.draft.blocks,kind:RevisionKind::Adopt,creation_reason:if retry{CreationReason::Retry}else{CreationReason::History},created_at:now()};
        let current=db_detail(self.db_read(DbCommand::GetResult{session_id:id.clone()}).await?)?;
        let candidate={let mut i=self.inner.lock().unwrap();
            if i.guards.get(&id).is_some_and(|g|g.is_cancelled())||cancel.is_cancelled()||!i.candidate.as_ref().is_some_and(|s|s.key==id&&s.run==run&&!s.cancel.is_cancelled())||current.output.as_ref().map(|o|o.id.as_str()).unwrap_or("")!=candidate.base_revision_id.as_deref().unwrap_or(""){None}
            else {let candidate=HistoryCandidate{revision:candidate,review_issues:generated.review_issues};i.candidate.as_mut().unwrap().result=Some(candidate.clone());Some(candidate)}
        };
        if let Some(candidate)=candidate{wire(candidate)}else{
            let _=self.record_personalization_event(profile_dispatch.finished(&profile_event,personalization::PersonalizationEventStatus::Cancelled,started.elapsed().as_millis() as u64)).await;
            Err(ApiError::new("revisionConflict","rewrite","当前记录已变化，候选不能覆盖新版本"))
        }
    }
}
