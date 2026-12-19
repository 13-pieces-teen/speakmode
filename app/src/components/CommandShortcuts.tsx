import { useState } from 'react';
import { Button, Kbd, Select } from '@radix-ui/themes';
import { useModes } from '../hooks/useModes';
import { fromModeId, toModeId } from '../model';
import { scenarioOptions } from '../modes';
import { shortcutCanonical, type Preferences } from '../preferences';

const slots = Array.from({length:8}, (_,i)=>`F${i+1}`);
const chord = (key:string)=>`Ctrl + Shift + ${key}`;

export function CommandShortcuts({disabled,preferences,onChange}:{
  disabled:boolean;
  preferences:Preferences;
  onChange:(bindings:Record<string,string>)=>void;
}) {
  const catalog=useModes();
  const bindings=preferences.commandShortcuts;
  const [choice,setChoice]=useState('');
  const [key,setKey]=useState('');
  const taken=new Set(Object.values(bindings));
  const options=scenarioOptions('自动',catalog.modes).filter(item=>!taken.has(toModeId(item.id)));
  const main=shortcutCanonical(preferences.shortcut).replace(/(ctrl|shift)_(left|right)/g,'$1').split('+').sort().join('+');
  const free=slots.filter(slot=>!bindings[slot] && shortcutCanonical(chord(slot)).split('+').sort().join('+')!==main);
  const selected=options.some(item=>toModeId(item.id)===choice)?choice:'';
  const slot=free.includes(key)?key:free[0];
  function unbind(slot:string) {
    const next={...bindings};
    delete next[slot];
    onChange(next);
  }
  return <div className="command-bindings">
    {taken.size>0 && <ul aria-label="已绑定的指令快捷键">
      {Object.keys(bindings).sort().map(key=>{
        const name=catalog.label(fromModeId(bindings[key]));
        return <li key={key}>
          <span>{name}</span><Kbd>{chord(key)}</Kbd>
          <Button type="button" size="1" variant="ghost" color="gray" disabled={disabled}
            aria-label={`解除${name}快捷键`} onClick={()=>unbind(key)}>解除</Button>
        </li>;
      })}
    </ul>}
    {options.length>0 && slot ? <>
      <Select.Root value={selected} onValueChange={setChoice} disabled={disabled}>
        <Select.Trigger className="settings-select settings-mode-select" id="command-binding-mode"
          aria-label="指令快捷键" aria-describedby="command-binding-mode-description" placeholder="选择要绑定的指令" />
        <Select.Content position="popper" className="settings-mode-menu">
          {options.map(item=><Select.Item key={item.id} value={toModeId(item.id)}>
            <span className="settings-mode-option-label">{item.name}</span>
          </Select.Item>)}
        </Select.Content>
      </Select.Root>
      {selected && <div>
        <Select.Root value={slot} onValueChange={setKey} disabled={disabled}>
          <Select.Trigger className="settings-select" aria-label="指令组合键" />
          <Select.Content>{free.map(item=><Select.Item key={item} value={item}>{chord(item)}</Select.Item>)}</Select.Content>
        </Select.Root>
        <Button disabled={disabled} onClick={()=>onChange({...bindings,[slot]:selected})}>绑定</Button>
      </div>}
    </> : <p className="settings-control-hint" id="command-binding-mode" tabIndex={-1}>
      {slot?'可用指令都已绑定。':'组合键已用完，请先解除已有绑定。'}
    </p>}
  </div>;
}
