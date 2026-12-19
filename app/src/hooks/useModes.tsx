import {createContext,useContext,useMemo,type ReactNode} from 'react';
import {useDesktop} from '../services/DesktopProvider';
import {commandName,fromModeId,toModeId,type Mode} from '../model';
import type {ModeRecord,NativePreferences} from '../services/contracts';
import {isPersonalMode,type PersonalMode} from '../modes';
export type ModeDraft=Omit<PersonalMode,'version'>&{expectedRevision:number|null};
interface Catalog {modes:PersonalMode[];defaultMode:Mode;setDefaultMode:(mode:Mode)=>Promise<void>;saveMode:(mode:ModeDraft)=>Promise<PersonalMode>;removeMode:(id:PersonalMode['id'])=>Promise<void>;findMode:(id:Mode)=>PersonalMode|undefined;label:(id:Mode)=>string;sessionAvailable:boolean}
const ModeContext=createContext<Catalog|null>(null);
function personal(record:ModeRecord):PersonalMode{return {id:record.id,name:record.name,base:record.baseMode==='structure'?'结构':'轻整理',instructions:record.rules,version:record.revision};}
export function ModeProvider({children}:{children:ReactNode}) {
 const {modes:records,preferences:{version,defaultModeId},available,command,acceptPreferences,refresh}=useDesktop();
 // Audio levels and caption ticks do not change the mode catalog.
 const modes=useMemo(()=>records.filter(m=>!m.builtin).map(personal),[records]);
 const catalog=useMemo<Catalog>(()=>{
  const findMode=(id:Mode)=>modes.find(m=>m.id===id);
  return {
   modes,defaultMode:fromModeId(defaultModeId),sessionAvailable:available,findMode,
   label:id=>findMode(id)?.name??(isPersonalMode(id)?'自定义指令':commandName(id)),
   setDefaultMode:async mode=>{
    const saved=await command<NativePreferences>('mode.setDefault',{modeId:toModeId(mode),expectedVersion:version});
    acceptPreferences(saved);await refresh();
   },
   saveMode:async draft=>{
    const saved=await command<ModeRecord>('mode.save',{draft:{id:draft.expectedRevision===null?null:draft.id,name:draft.name.trim(),baseMode:draft.base==='结构'?'structure':'light',rules:draft.instructions.trim(),expectedRevision:draft.expectedRevision}});
    await refresh();return personal(saved);
   },
   removeMode:async id=>{await command('mode.delete',{modeId:id,expectedRevision:findMode(id)?.version});await refresh();}
  };
 },[modes,defaultModeId,available,command,version,acceptPreferences,refresh]);
 return <ModeContext.Provider value={catalog}>{children}</ModeContext.Provider>;
}
export function useModes(){const value=useContext(ModeContext);if(!value)throw new Error('ModeProvider is required');return value;}

