import {memo,useLayoutEffect,useMemo,useRef,useState} from 'react';
import {ArrowDownIcon,ChevronDownIcon} from '@radix-ui/react-icons';
import type {CaptionItem,LiveSession} from '../services/contracts';
import {captionSnapshot,captionTail,followCaptionOffset,hasNewFinal,mergeCaptions} from './captions';

function useCaptionItems(identity:string,session:LiveSession|null){
 const latest=useRef<{identity:string;items:CaptionItem[]}>({identity,items:[]});
 const frame=useRef(0),[display,setDisplay]=useState(latest.current);
 useLayoutEffect(()=>{
  if(latest.current.identity!==identity)latest.current={identity,items:[]};
  const phase=(session?.state??'idle').toLowerCase(),previous=latest.current.items;
  const next=['idle','cancelled'].includes(phase)?[]:mergeCaptions(previous,captionSnapshot(session,previous));
  const critical=hasNewFinal(previous,next)||phase!=='recording'||!!session?.error;
  latest.current={identity,items:next};
  const commit=()=>{frame.current=0;setDisplay(old=>old.identity===latest.current.identity&&old.items===latest.current.items?old:latest.current);};
  if(critical){cancelAnimationFrame(frame.current);commit();}
  else if(!frame.current)frame.current=requestAnimationFrame(commit);
 },[identity,session?.captions,session?.partial,session?.transcript,session?.items,session?.state,session?.error]);
 useLayoutEffect(()=>()=>{cancelAnimationFrame(frame.current);frame.current=0;},[]);
 return display.identity===identity?display.items:[];
}

const Segment=memo(function Segment({item}:{item:CaptionItem}){
 return <span className="recorder-caption-segment" data-caption-id={item.id} data-caption-revision={item.revision} data-final={item.final}>{item.text}</span>;
});

/** The caption interaction owns a reading snapshot; it never freezes provider intake. */
export function CaptionStrip({identity,session,reportRender}:{identity:string;session:LiveSession|null;reportRender?:(token:string,asrAttemptId:string|null)=>void}){
 const items=useCaptionItems(identity,session);
 const [expanded,setExpanded]=useState(false),[hovered,setHovered]=useState(false),[focused,setFocused]=useState(false),[held,setHeld]=useState<CaptionItem[]|null>(null),[offset,setOffset]=useState(0);
 const viewport=useRef<HTMLButtonElement>(null),line=useRef<HTMLSpanElement>(null),track=useRef<HTMLSpanElement>(null),previousStart=useRef('');
 // Hold on pointer movement, not synthetic enter when the expanded panel
 // collapses under a stationary pointer on keyboard return to live.
 const resumeAt=useRef<{x:number;y:number}|null>(null);
 const renderAcks=useRef(new Set<string>()),report=useRef(reportRender);report.current=reportRender;
 const holding=expanded||hovered||focused,visible=holding&&held?held:items;
 const hasCaption=useMemo(()=>items.some(item=>item.text),[items]);
 const shown=useMemo(()=>expanded?visible:captionTail(visible),[expanded,visible]);
 const hasDisplayedCaption=useMemo(()=>shown.some(item=>item.text.trim()),[shown]);
 const start=shown.length?`${shown[0].id}:${shown[0].text.startsWith('…')?shown[0].text.length:0}`:'';
 const newCaptions=holding&&held!==null&&held!==items;
 useLayoutEffect(()=>{setExpanded(false);setHovered(false);setFocused(false);setHeld(null);setOffset(0);previousStart.current='';resumeAt.current=null;renderAcks.current.clear();},[identity]);
 useLayoutEffect(()=>{
  if(!holding)setHeld(null);
  else if(held===null)setHeld(items);
 },[holding,held,items]);
 useLayoutEffect(()=>{
  if(!line.current||!track.current||holding)return;
  const measure=()=>{
   if(!line.current||!track.current)return;
   const width=line.current.clientWidth,end=Math.max(0,track.current.scrollWidth-width),reset=previousStart.current!==start;
   previousStart.current=start;
   setOffset(old=>reset?end:followCaptionOffset(old,end,width));
  };
  measure();const observer=new ResizeObserver(measure);observer.observe(line.current);observer.observe(track.current);
  return()=>observer.disconnect();
 },[items,holding,start]);
 useLayoutEffect(()=>{
  const token=session?.captionRenderToken,attempt=session?.asrAttemptId??null;
  if(!token||!hasDisplayedCaption||!report.current)return;
  const key=`${identity}:${attempt??''}:${token}`;if(renderAcks.current.has(key))return;
  let frame=0;
  const schedule=()=>{
   if(document.visibilityState!=='visible'||frame)return;
   frame=requestAnimationFrame(()=>{
    frame=0;
    if(!viewport.current?.getClientRects().length||!track.current?.textContent?.trim()||document.visibilityState!=='visible'||renderAcks.current.has(key))return;
    renderAcks.current.add(key);
    if(renderAcks.current.size>8)renderAcks.current.delete(renderAcks.current.values().next().value!);
    report.current?.(token,attempt);
   });
  };
  schedule();document.addEventListener('visibilitychange',schedule);
  return()=>{cancelAnimationFrame(frame);document.removeEventListener('visibilitychange',schedule);};
 },[identity,session?.captionRenderToken,session?.asrAttemptId,hasDisplayedCaption]);
 if(!hasCaption)return null;
 const hold=()=>setHeld(old=>old??items);
 function resume(event?:React.MouseEvent<HTMLButtonElement>){
  resumeAt.current=event?.detail?{x:event.clientX,y:event.clientY}:null;
  // Preserve the tab position on keyboard return without holding the old caption.
  if(!event?.detail)viewport.current?.focus({preventScroll:true});
  else viewport.current?.blur();
  setExpanded(false);setHovered(false);setFocused(false);setHeld(null);previousStart.current='';
 }
 return <div className="recorder-caption" data-expanded={expanded} data-following={!holding} data-clipped={!expanded&&offset>0}
  onKeyDown={event=>{
   if(event.key==='Escape'&&holding){event.preventDefault();event.stopPropagation();resume();}
  }}>
  <button ref={viewport} className="recorder-caption-viewport" aria-label="查看当前识别字幕，点击展开或收起" aria-describedby="recorder-caption-text" aria-expanded={expanded}
   onClick={event=>{if(expanded){resume(event);return;}hold();setExpanded(true);}}
   onKeyDown={event=>{
    const pane=line.current;
    if(!expanded||!pane||pane.scrollHeight<=pane.clientHeight)return;
    const steps:Record<string,number>={ArrowDown:24,ArrowUp:-24,PageDown:pane.clientHeight,PageUp:-pane.clientHeight,Home:-pane.scrollHeight,End:pane.scrollHeight};
    const step=steps[event.key];
    if(step){event.preventDefault();pane.scrollTop+=step;}
   }}
   onPointerMove={event=>{
    if(hovered)return;
    const at=resumeAt.current;
    if(at&&Math.abs(event.clientX-at.x)<2&&Math.abs(event.clientY-at.y)<2)return;
    resumeAt.current=null;hold();setHovered(true);
   }} onPointerLeave={()=>{resumeAt.current=null;setHovered(false);}}
   onFocus={event=>{if(event.currentTarget.matches(':focus-visible')){hold();setFocused(true);}}} onBlur={()=>setFocused(false)}>
   <span ref={line} className="recorder-caption-line">
    <span ref={track} id="recorder-caption-text" className="recorder-caption-track" style={{transform:expanded?'none':`translateX(-${offset}px)`}}>
     {shown.map(item=><Segment key={item.id} item={item}/>)}
    </span>
   </span>
   <ChevronDownIcon className="recorder-caption-chevron" aria-hidden="true"/>
  </button>
  {expanded&&<div className="recorder-caption-reading" data-unread={newCaptions}>
    <span role="status">{newCaptions?'有新字幕 · 阅读位置已保留':'已暂停跟随字幕'}</span>
    <button type="button" onClick={resume} title="返回实时字幕 (Esc)"><ArrowDownIcon aria-hidden="true"/>返回实时</button>
  </div>}
 </div>;
}
