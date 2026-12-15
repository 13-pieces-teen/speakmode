import {useEffect,useLayoutEffect,useMemo,useRef} from 'react';
import {initialWaveform,stepWaveform,waveformQuiet,waveformScale,WAVEFORM_BARS,type WaveformSample} from './waveform';

export function RecorderWaveform({level,receivedAt}:{level:number;receivedAt?:number}){
 const bars=useRef<(HTMLSpanElement|null)[]>([]),frame=useRef(0),sample=useRef<WaveformSample|null>(null),legacySeeded=useRef(false);
 const display=useRef<ReturnType<typeof initialWaveform>|null>(null),live=useRef(true),reduce=useRef(false);
 if(display.current===null)display.current=initialWaveform(performance.now());
 const animate=useRef<(now:number)=>void>(()=>{});
 animate.current=now=>{
  if(!live.current)return;
  const previous=display.current!,next=stepWaveform(previous,sample.current,now);display.current=next;
  // Imperative leaf updates keep waveform frames out of the Mode/caption tree.
  const historyChanged=previous.history!==next.history;
  for(let index=historyChanged?0:WAVEFORM_BARS-1;index<WAVEFORM_BARS;index++){
   const bar=bars.current[index];if(!bar)continue;
   const value=!reduce.current&&index===WAVEFORM_BARS-1?next.envelope:next.history[index];
   const scale=Number(waveformScale(value).toFixed(4)),transform=`scaleY(${scale})`;
   if(bar.style.transform!==transform){
    bar.style.transform=transform;
    // Counteract vertical scaling so each 3px bar ends in round caps, even at rest.
    bar.style.borderRadius=`50% / ${(1.5/scale).toFixed(2)}px`;
   }
  }
  frame.current=waveformQuiet(next,sample.current,now)?0:requestAnimationFrame(animate.current);
 };
 useEffect(()=>{
  live.current=true;const motion=matchMedia('(prefers-reduced-motion: reduce)');reduce.current=motion.matches;
  const changed=()=>{reduce.current=motion.matches;};motion.addEventListener('change',changed);
  return()=>{live.current=false;cancelAnimationFrame(frame.current);frame.current=0;motion.removeEventListener('change',changed);};
 },[]);
 useLayoutEffect(()=>{
  // Only event receipts renew freshness. A source snapshot is not an audio heartbeat.
  // Legacy snapshots can seed a visible level once, then decay if no events follow.
  if(!Number.isFinite(receivedAt)&&legacySeeded.current){
   if(!frame.current&&sample.current)frame.current=requestAnimationFrame(animate.current);
   return;
  }
  legacySeeded.current=true;
  sample.current={rms:level,receivedAt:Number.isFinite(receivedAt)?receivedAt!:performance.now()};
  if(!frame.current)frame.current=requestAnimationFrame(animate.current);
 },[level,receivedAt]);
 return useMemo(()=><div className="recorder-level-bars" aria-hidden="true" data-signal="microphone-rms">{Array.from({length:WAVEFORM_BARS},(_,index)=><span key={index} ref={element=>{bars.current[index]=element;}} style={{transform:`scaleY(${waveformScale(0)})`}}/>)}</div>,[]);
}
