import { defaultAppWriting, normalizeAppWriting, type AppWritingPreferences } from './appWriting';
import type { NativePreferences } from './services/contracts';
export type RecognitionLanguage='auto'|'zh'|'en';
export type DeliveryMode='insert'|'preview';
export interface Preferences {version:number;shortcut:string;commandShortcuts:Readonly<Record<string,string>>;microphoneId:string|null;language:RecognitionLanguage;delivery:DeliveryMode;softVoiceEnabled:boolean;recorderCaptionsEnabled:boolean;appWriting:AppWritingPreferences;keepHistory:boolean;launchOnStartup:boolean}
export const defaultPreferences:Readonly<Preferences>=Object.freeze({version:1,shortcut:'右 Alt',commandShortcuts:Object.freeze({}),microphoneId:null,language:'auto',delivery:'insert',softVoiceEnabled:false,recorderCaptionsEnabled:false,appWriting:defaultAppWriting,keepHistory:true,launchOnStartup:false});
export const languageLabels:Record<RecognitionLanguage,string>={auto:'自动检测',zh:'中文',en:'English'};
export const shortcutLabel=(value:string)=>value==='alt_right'?'右 Alt':value.split('+').map(part=>({ctrl:'Ctrl',alt:'Alt',shift:'Shift',space:'Space'}[part.toLowerCase()]??part.toUpperCase())).join(' + ');
export const shortcutCanonical=(value:string)=>value==='右 Alt'?'alt_right':value.replace(/\s+/g,'').toLowerCase();
export function fromNativePreferences(value:NativePreferences):Preferences{return {version:value.version,shortcut:shortcutLabel(value.shortcut),commandShortcuts:value.commandShortcuts??defaultPreferences.commandShortcuts,microphoneId:value.microphoneId,language:value.language,delivery:value.deliveryMode==='direct'?'insert':'preview',softVoiceEnabled:value.softVoiceEnabled ?? false,recorderCaptionsEnabled:value.recorderCaptionsEnabled ?? false,appWriting:normalizeAppWriting(value.appWriting),keepHistory:value.keepHistory,launchOnStartup:value.launchAtLogin};}
export function toNativePatch(value:Preferences):Record<string,unknown>{return {shortcut:shortcutCanonical(value.shortcut),commandShortcuts:value.commandShortcuts,microphoneId:value.microphoneId,language:value.language,deliveryMode:value.delivery==='insert'?'direct':'preview',softVoiceEnabled:value.softVoiceEnabled,recorderCaptionsEnabled:value.recorderCaptionsEnabled,appWriting:value.appWriting,keepHistory:value.keepHistory,launchAtLogin:value.launchOnStartup};}


