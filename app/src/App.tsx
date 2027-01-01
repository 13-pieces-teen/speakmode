import {lazy,Suspense,useCallback,useEffect,useMemo,useRef,useState} from 'react';
import {Button} from '@radix-ui/themes';
import {AppShell,type View} from './components/AppShell';
import {HomePage} from './pages/HomePage';
import {useModes} from './hooks/useModes';
import {useDictations} from './hooks/useDictations';
import {useDesktop} from './services/DesktopProvider';
import {NavigationGuardProvider,useNavigationGuard} from './components/NavigationGuard';
import {fromNativePreferences,toNativePatch,type Preferences} from './preferences';
import {fromDetail,type Mode} from './model';
import {errorMessage} from './services/bridge';
import {SessionRecovery} from './components/SessionRecovery';
import {focusInView,focusSection} from './components/focusInView';
import {RetainedRecovery} from './components/RetainedRecovery';
import {MacPermissions} from './components/MacPermissions';
import {WindowChrome} from './components/WindowChrome';
import type {SettingsPageProps} from './pages/SettingsPage';

type Destination=View|NonNullable<SettingsPageProps['initialSection']>;

const HistoryPage=lazy(()=>import('./pages/HistoryPage').then(m=>({default:m.HistoryPage})));
const SettingsPage=lazy(()=>import('./pages/SettingsPage').then(m=>({default:m.SettingsPage})));
const ModesPage=lazy(()=>import('./pages/ModesPage').then(m=>({default:m.ModesPage})));
const DictionaryPage=lazy(()=>import('./pages/DictionaryPage').then(m=>({default:m.DictionaryPage})));
const PersonalizationPage=lazy(()=>import('./pages/PersonalizationPage').then(m=>({default:m.PersonalizationPage})));
const OnboardingFlow=lazy(()=>import('./onboarding/OnboardingFlow').then(m=>({default:m.OnboardingFlow})));
const guideHints={
 welcome:'看看同一句话怎样写成清单、邮件或 AI 任务。',
 setup:'选择麦克风并保存服务配置，就能试着说一句。',
 shortcut:'试一下录音快捷键，也可以直接用按钮练习。',
 chat:'说一句话，对照识别原文和整理结果。',
 document:'试着把几件事列成清单，或跳过这次练习。',
 ready:'查看日常输入方式，完成引导。',
};
const loading=<p className="environment-banner" role="status">正在加载…</p>;
export function App(){
 return <NavigationGuardProvider><AppContent/></NavigationGuardProvider>;
}
function AppContent(){
 const desktop=useDesktop(),dictations=useDictations(),modes=useModes(),navigation=useNavigationGuard();
 const [view,setView]=useState<View>('home'),[selectedId,setSelectedId]=useState<string|null>(null),[modeOrigin,setModeOrigin]=useState<'home'|'settings'>('home'),[modeDirty,setModeDirty]=useState(false),[pendingView,setPendingView]=useState<Destination|null>(null),[error,setError]=useState('');
 const [settingsSection,setSettingsSection]=useState<SettingsPageProps['initialSection']>();
 const [rewriteRequest,setRewriteRequest]=useState<{id:string;mode:Mode;token:string}|null>(null);
 const onRewriteHandled=useCallback((token:string)=>setRewriteRequest(request=>request?.token===token?null:request),[]);
 const [starting,setStarting]=useState(false);
 const preferences=fromNativePreferences(desktop.preferences);
 const autoOpened=useRef(false);
 const recoveryPanel=useRef<HTMLElement>(null);
 const handledResult=useRef<string|null>(null),pendingResult=useRef<string|null>(null);
 const openRecord=useCallback((id:string)=>{
  if(view==='modes'&&modeDirty){pendingResult.current=id;setPendingView('history');return;}
  navigation.request(()=>{setRewriteRequest(null);setSelectedId(id);setView('history');});
 },[view,modeDirty,navigation.request]);
 useEffect(()=>{
  const request=desktop.mainResultRequest;
  if(!request||request.requestId===handledResult.current||desktop.onboarding?.active)return;
  handledResult.current=request.requestId;
  if(request.target==='recovery'){
   // Every page already renders this card. Keep unsaved edits and the current
   // page intact, and never focus another session on a delayed request.
   const live=desktop.session;
   if(live&&(live.sessionId??live.id)===request.sessionId&&live.generation===request.generation
    &&!live.cancelPending&&['failed','incomplete'].includes(live.state.toLowerCase()))focusInView(recoveryPanel.current);
  }else openRecord(request.sessionId);
  void desktop.command('app.ackMainResult',{requestId:request.requestId}).catch(e=>setError(errorMessage(e)));
 },[desktop.mainResultRequest,desktop.session,desktop.onboarding?.active,desktop.command,openRecord]);
 useEffect(()=>{
  if(desktop.status!=='ready'||!desktop.onboarding||autoOpened.current)return;
  if(!desktop.onboarding.progress.autoShow||desktop.onboarding.active){autoOpened.current=true;return;}
  autoOpened.current=true;
  void desktop.command('onboarding.open').then(()=>desktop.refresh()).catch(e=>setError(errorMessage(e)));
 },[desktop.status,desktop.onboarding,desktop.command,desktop.refresh]);
 const showError=(e:unknown)=>setError(errorMessage(e));
 function startRecording(){
  if(!desktop.provider.configured){
   const section=view==='settings'&&document.getElementById('settings-provider');
   if(section)focusSection(section);
   else navigate('provider');
   return;
  }
  // Opening the floating recorder keeps this page and its edit guard mounted.
  if(starting)return;
  setStarting(true);
  void desktop.command('session.start').catch(showError).finally(()=>setStarting(false));
 }
 function commitNavigation(next:Destination){
  setRewriteRequest(null);setModeDirty(false);setPendingView(null);
  if(next==='provider'||next==='recording'||next==='output'||next==='updates'||next==='general'){
   setSettingsSection(next);setView('settings');return;
  }
  if(next==='settings')setSettingsSection(view==='modes'&&modeOrigin==='settings'?'output':undefined);
  if(next==='modes')setModeOrigin(view==='settings'?'settings':'home');
  setView(next);
  if(next==='history')setSelectedId(pendingResult.current);
  pendingResult.current=null;
  if(next==='home')void desktop.searchHistory('').catch(showError);
 }
 function navigate(next:Destination){pendingResult.current=null;if(view==='modes'&&modeDirty){setPendingView(next);return;}navigation.request(()=>commitNavigation(next));}
 function manageModes(origin:'home'|'settings'){navigation.request(()=>{setModeOrigin(origin);setView('modes');});}
 async function updatePreferences(next:Preferences,captureId?:string){await desktop.command('preferences.update',{patch:toNativePatch(next),expectedVersion:desktop.preferences.version,...(captureId?{captureId}:{})});await desktop.refresh();}
 async function updateDefault(mode:Mode){await modes.setDefaultMode(mode);}
 function openOnboarding(){navigation.request(()=>{void desktop.command('onboarding.open').then(()=>desktop.refresh()).catch(showError);});}
 const homeRecords=useMemo(()=>{
  const temporary=desktop.temporaryResult;
  const recent=desktop.recordsQuery||desktop.recordsFiltered ? [] : dictations.records;
  return temporary&&view==='home'?[fromDetail(temporary,true),...recent.filter(r=>r.id!==temporary.session.id)]:recent;
 },[desktop.temporaryResult,desktop.recordsQuery,desktop.recordsFiltered,dictations.records,view]);
 if(desktop.onboarding?.active)return <Suspense fallback={loading}><OnboardingFlow state={desktop.onboarding}/></Suspense>;
 const preparingGuide=desktop.status==='ready'&&desktop.onboarding?.progress.autoShow&&!desktop.onboarding.active&&!error&&!desktop.error;
 if(desktop.available&&(desktop.status==='loading'||preparingGuide))return <div className="onboarding-loading"><WindowChrome available/><p role="status">正在连接 SpeakMode…</p></div>;
 return <AppShell view={view} onNavigate={navigate} starting={starting} onRecorder={startRecording}>
  <MacPermissions/>
  {desktop.status==='ready'&&!desktop.provider.configured&&view!=='settings'&&view!=='home'&&view!=='personalization'&&<div className="environment-banner"><div><strong>先配置云端服务</strong><p>选择语音识别与文字整理服务，保存对应的 API Key 后即可开始口述。</p></div><Button variant="soft" onClick={()=>navigate('provider')}>前往设置</Button></div>}
  {(error||desktop.error)&&<div role="alert" className="environment-banner environment-error"><p>{error||desktop.error}</p><Button variant="soft" color="gray" onClick={()=>{setError('');void desktop.refresh();}}>重新读取</Button></div>}
  {desktop.available&&<SessionRecovery onOpen={openRecord} panelRef={recoveryPanel}/>}
  {desktop.available&&<RetainedRecovery/>}
  {view==='home'&&desktop.onboarding&&!desktop.onboarding.progress.completedAt&&<div className="environment-banner"><div><strong>上手 SpeakMode</strong><p>{guideHints[desktop.onboarding.progress.step]}</p></div><Button variant="soft" onClick={openOnboarding}>{desktop.onboarding.progress.step==='welcome'?'开始使用引导':'继续使用引导'}</Button></div>}
  <Suspense fallback={loading}>
  {view==='home'&&<HomePage preferences={preferences} records={homeRecords} onRewrite={(id,mode)=>navigation.request(()=>{
    setRewriteRequest({id,mode,token:crypto.randomUUID()});setSelectedId(id);setView('history');
  })} onOpen={openRecord} onHistory={date=>{
    // The History page owns the dated request's error and retry controls.
    if(date)void desktop.searchHistory('',{fromDate:date,throughDate:date}).catch(()=>{});
    navigate('history');
  }} onSettings={navigate} onDictionary={()=>navigate('dictionary')} onPersonalization={()=>navigate('personalization')} onManageModes={()=>manageModes('home')}/>}
  {view==='history'&&<HistoryPage rewriteRequest={rewriteRequest} onRewriteHandled={onRewriteHandled} selectedId={selectedId} onSelect={setSelectedId} onPreferences={()=>navigate('general')}/>}
  {view==='dictionary'&&<DictionaryPage/>}
  {view==='personalization'&&<PersonalizationPage onProvider={()=>navigate('provider')} onDictionary={()=>navigate('dictionary')} onSettings={()=>navigate('output')}/>}
  {view==='settings'&&<SettingsPage initialSection={settingsSection} preferences={preferences} onPreferencesChange={updatePreferences} defaultMode={modes.defaultMode} onDefaultModeChange={updateDefault} onManageModes={()=>manageModes('settings')} onOnboarding={openOnboarding}/>}
  {view==='modes'&&<ModesPage onShortcutSettings={()=>navigate('recording')} records={dictations.records.filter(r=>r.detail)} origin={modeOrigin==='home'?'首页':'设置'} onBack={()=>navigate(modeOrigin)} onDirtyChange={setModeDirty} leaving={pendingView!==null} onKeepEditing={()=>{setPendingView(null);pendingResult.current=null;}} onDiscardAndLeave={()=>pendingView&&commitNavigation(pendingView)}/>}
  </Suspense>
 </AppShell>;
}
