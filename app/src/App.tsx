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
import {focusInView} from './components/focusInView';
import {RetainedRecovery} from './components/RetainedRecovery';
import {WindowChrome} from './components/WindowChrome';

const HistoryPage=lazy(()=>import('./pages/HistoryPage').then(m=>({default:m.HistoryPage})));
const SettingsPage=lazy(()=>import('./pages/SettingsPage').then(m=>({default:m.SettingsPage})));
const ModesPage=lazy(()=>import('./pages/ModesPage').then(m=>({default:m.ModesPage})));
const DictionaryPage=lazy(()=>import('./pages/DictionaryPage').then(m=>({default:m.DictionaryPage})));
const PersonalizationPage=lazy(()=>import('./pages/PersonalizationPage').then(m=>({default:m.PersonalizationPage})));
const OnboardingFlow=lazy(()=>import('./onboarding/OnboardingFlow').then(m=>({default:m.OnboardingFlow})));
const loading=<p className="environment-banner" role="status">正在加载…</p>;
export function App(){
 return <NavigationGuardProvider><AppContent/></NavigationGuardProvider>;
}
function AppContent(){
 const desktop=useDesktop(),dictations=useDictations(),modes=useModes(),navigation=useNavigationGuard();
 const [view,setView]=useState<View>('home'),[selectedId,setSelectedId]=useState<string|null>(null),[modeOrigin,setModeOrigin]=useState<'home'|'settings'>('home'),[modeDirty,setModeDirty]=useState(false),[pendingView,setPendingView]=useState<View|'recorder'|null>(null),[error,setError]=useState('');
 const preferences=fromNativePreferences(desktop.preferences);
 const autoOpened=useRef(false);
 const recoveryPanel=useRef<HTMLElement>(null);
 const handledResult=useRef<string|null>(null),pendingResult=useRef<string|null>(null);
 const openRecord=useCallback((id:string)=>{
  if(view==='modes'&&modeDirty){pendingResult.current=id;setPendingView('history');return;}
  navigation.request(()=>{setSelectedId(id);setView('history');});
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
 function commitNavigation(next:View|'recorder'){
  setModeDirty(false);setPendingView(null);
  if(next==='recorder'){void desktop.command('session.start').catch(showError);return;}
  setView(next);
  if(next==='history')setSelectedId(pendingResult.current);
  pendingResult.current=null;
  if(next==='home')void desktop.searchHistory('').catch(showError);
 }
 function navigate(next:View|'recorder'){pendingResult.current=null;if(view==='modes'&&modeDirty){setPendingView(next);return;}navigation.request(()=>commitNavigation(next));}
 function manageModes(origin:'home'|'settings'){navigation.request(()=>{setModeOrigin(origin);setView('modes');});}
 async function updatePreferences(next:Preferences,captureId?:string){await desktop.command('preferences.update',{patch:toNativePatch(next),expectedVersion:desktop.preferences.version,...(captureId?{captureId}:{})});await desktop.refresh();}
 async function updateDefault(mode:Mode){await modes.setDefaultMode(mode);}
 function openOnboarding(){navigation.request(()=>{void desktop.command('onboarding.open').then(()=>desktop.refresh()).catch(showError);});}
 const homeRecords=useMemo(()=>{
  const temporary=desktop.temporaryResult;
  return temporary&&view==='home'?[fromDetail(temporary,true),...dictations.records.filter(r=>r.id!==temporary.session.id)]:dictations.records;
 },[desktop.temporaryResult,dictations.records,view]);
 if(desktop.onboarding?.active)return <Suspense fallback={loading}><OnboardingFlow state={desktop.onboarding}/></Suspense>;
 const preparingGuide=desktop.status==='ready'&&desktop.onboarding?.progress.autoShow&&!desktop.onboarding.active&&!error&&!desktop.error;
 if(desktop.available&&(desktop.status==='loading'||preparingGuide))return <div className="onboarding-loading"><WindowChrome available/><p role="status">正在连接 SpeakMode…</p></div>;
 return <AppShell view={view} onNavigate={navigate} onRecorder={()=>navigate('recorder')}>
  {!desktop.available&&<div className="environment-banner" role="status"><strong>请在 SpeakMode 桌面应用中使用</strong><p>此浏览器页面只展示界面。录音、云服务、历史和设置均从桌面原生服务读取，这里不会生成示例数据。</p></div>}
  {desktop.available&&desktop.status==='loading'&&<p role="status" className="environment-banner">正在连接桌面服务…</p>}
  {desktop.available&&!desktop.provider.configured&&view!=='settings'&&<div className="environment-banner"><div><strong>先配置云端服务</strong><p>选择语音识别与文字整理服务，保存对应的 API Key 后即可开始口述。</p></div><Button variant="soft" onClick={()=>navigate('settings')}>前往设置</Button></div>}
  {(error||desktop.error)&&<div role="alert" className="environment-banner environment-error"><p>{error||desktop.error}</p><Button variant="soft" color="gray" onClick={()=>{setError('');void desktop.refresh();}}>重新读取</Button></div>}
  {desktop.available&&<SessionRecovery onOpen={openRecord} panelRef={recoveryPanel}/>}
  {desktop.available&&<RetainedRecovery/>}
  {view==='home'&&desktop.onboarding&&!desktop.onboarding.progress.completedAt&&<div className="environment-banner"><div><strong>用两次口述，熟悉 SpeakMode</strong><p>设置服务、测试快捷键，在聊天与文档场景中练习。</p></div><Button variant="soft" onClick={openOnboarding}>{desktop.onboarding.progress.step==='welcome'?'开始使用引导':'继续使用引导'}</Button></div>}
  <Suspense fallback={loading}>
  {view==='home'&&<HomePage preferences={preferences} records={homeRecords} defaultMode={modes.defaultMode} onDefaultModeChange={updateDefault} onOpen={openRecord} onHistory={()=>navigate('history')} onSettings={()=>navigate('settings')} onPersonalization={()=>navigate('personalization')} onManageModes={()=>manageModes('home')}/>}
  {view==='history'&&<HistoryPage selectedId={selectedId} onSelect={setSelectedId}/>}
  {view==='dictionary'&&<DictionaryPage/>}
  {view==='personalization'&&<PersonalizationPage onSkip={()=>navigate('home')} onDictionary={()=>navigate('dictionary')} onSettings={()=>navigate('settings')}/>}
  {view==='settings'&&<SettingsPage preferences={preferences} onPreferencesChange={updatePreferences} defaultMode={modes.defaultMode} onDefaultModeChange={updateDefault} onManageModes={()=>manageModes('settings')} onOnboarding={openOnboarding}/>}
  {view==='modes'&&<ModesPage records={dictations.records.filter(r=>r.detail)} origin={modeOrigin==='home'?'首页':'设置'} onBack={()=>navigate(modeOrigin)} onDirtyChange={setModeDirty} leaving={pendingView!==null} onKeepEditing={()=>{setPendingView(null);pendingResult.current=null;}} onDiscardAndLeave={()=>pendingView&&commitNavigation(pendingView)}/>}
  </Suspense>
 </AppShell>;
}


