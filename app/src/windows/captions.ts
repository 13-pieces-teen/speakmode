import type {CaptionItem,LiveSession} from '../services/contracts';

/** Merge a complete DTO snapshot without accepting stale revisions or changing final items. */
export function mergeCaptions(previous:readonly CaptionItem[],incoming:readonly CaptionItem[]):CaptionItem[] {
 // Most ASR updates revise the last item or append to a stable prefix.
 // Preserve those objects and avoid hashing/sorting the accepted prefix. A
 // mismatch may indicate late ordering or a partial snapshot, so fall back.
 if(incoming.length===previous.length){
  let next:CaptionItem[]|undefined;
  let aligned=true;
  for(let i=0;i<incoming.length;i++){
   const old=previous[i],item=incoming[i];
   if(item.id!==old.id||item.captureOrder!==old.captureOrder){aligned=false;break;}
   if(old.final||item.revision<old.revision||(item.revision===old.revision&&!item.final))continue;
   next??=previous.slice();
   next[i]={...item};
  }
  if(aligned)return next??previous as CaptionItem[];
 }
 const items=new Map(previous.map(item=>[item.id,item]));let changed=false;
 for(const item of incoming){
  const old=items.get(item.id);
  if(old?.final){
   if(item.captureOrder!==old.captureOrder){items.set(item.id,{...old,captureOrder:item.captureOrder});changed=true;}
   continue;
  }
  if(old&&item.revision<old.revision)continue;
  if(old&&item.revision===old.revision&&!item.final){
   if(item.captureOrder!==old.captureOrder){items.set(item.id,{...old,captureOrder:item.captureOrder});changed=true;}
   continue;
  }
  if(old&&item.revision===old.revision&&item.final===old.final&&item.text===old.text&&item.captureOrder===old.captureOrder)continue;
  // The provider assembler may resolve a predecessor late; ordering remains authoritative.
  items.set(item.id,{...item});changed=true;
 }
 if(!changed)return previous as CaptionItem[];
 return [...items.values()].sort((a,b)=>a.captureOrder-b.captureOrder);
}

/** Older desktop builds remain readable, but cannot provide a stable per-item prefix. */
export function captionSnapshot(session:LiveSession|null,previous:readonly CaptionItem[]):CaptionItem[] {
 if(session?.captions!==undefined)return session.captions;
 const text=session?.partial||session?.transcript||session?.items?.map(item=>item.text).join(' ')||'';
 if(!text)return [];
 const old=previous.find(item=>item.id==='legacy-caption');
 return [{id:'legacy-caption',text,revision:(old?.revision??0)+(old?.text===text?0:1),final:false,captureOrder:0}];
}

export function hasNewFinal(previous:readonly CaptionItem[],next:readonly CaptionItem[]):boolean {
 if(previous===next)return false;
 let reordered=false;
 for(let i=0;i<next.length;i++){
  if(!next[i].final)continue;
  if(previous[i]?.id!==next[i].id){reordered=true;break;}
  if(!previous[i].final)return true;
 }
 if(!reordered)return false;
 const old=new Map(previous.map(item=>[item.id,item]));
 return next.some(item=>item.final&&!old.get(item.id)?.final);
}

/** Full data is retained separately. The collapsed strip only renders a bounded tail. */
export function captionTail(items:readonly CaptionItem[],maxItems=8,maxChars=1200):CaptionItem[] {
 const result:CaptionItem[]=[];let remaining=maxChars;
 for(let i=items.length-1;i>=0&&result.length<maxItems&&remaining>0;i--){
  const item=items[i],text=item.text;
  if(!text.length)continue;
  // Walk backwards by Unicode scalar, never allocating a full transcript
  // array just to paint the final few characters of a long segment.
  let start=text.length;
  while(start>0&&remaining>0){
   const code=text.charCodeAt(--start);
   if(code>=0xdc00&&code<=0xdfff&&start>0){
    const previous=text.charCodeAt(start-1);
    if(previous>=0xd800&&previous<=0xdbff)start--;
   }
   remaining--;
  }
  result.unshift(start?{...item,text:'…'+text.slice(start)}:item);
 }
 return result;
}

/** Backspacing a short tentative tail must not pull the confirmed prefix to the right. */
export function followCaptionOffset(previous:number,end:number,viewportWidth:number):number {
 if(end===0)return 0; // A complete short correction must never sit outside the strip.
 // Retain at least 65% of the strip when a provider replaces a much longer draft.
 // Such a large correction cannot keep both a fixed anchor and a visible latest tail.
 return Math.min(Math.max(previous,end),end+viewportWidth*.35);
}
