import type { BuiltinMode, Mode, ResolvedMode } from './model';
export interface PersonalMode {id:string;name:string;base:ResolvedMode;instructions:string;version:number}
export interface BuiltinModeOption {id:BuiltinMode;name:string;caption:string;detail:string;rule:string}
export const builtinModes: BuiltinModeOption[] = [
 {id:'自动',name:'智能整理',caption:'保留原意，按内容自然成稿',detail:'清理重复和改口，结合口述和应用偏好组织文字。上下文不明确时保留你的表达顺序。',rule:'保留原意和叙述顺序，清理口头重复和改口。话题变化时分段。'},
 {id:'列成清单',name:'列成清单',caption:'把步骤和要求逐条列出',detail:'拆分独立事项，保留先后顺序。每项的条件、例外和限制紧跟该项。',rule:'将口述中的独立事项或步骤逐条列出，每项另起一行，以短横线开头。保留顺序、条件和否定，不添加任务、负责人或期限。'},
 {id:'邮件沟通',name:'写成邮件',caption:'按来意、说明和请求组织正文',detail:'整理成可以直接使用的邮件正文，保留请求和时间条件，不补写收件人、署名或承诺。',rule:'写成清晰得体的邮件正文。按口述中的来意、说明和请求分段，保留条件，不补写称呼、署名或承诺。'},
 {id:'给 AI 的任务',name:'给 AI 的任务',caption:'整理任务、约束和预期输出',detail:'把散落的要求合并成一段可复制给 AI 的指令。只写你说过的内容，不回答问题或执行任务。',rule:'按实际提及的背景、任务、约束和预期输出组织给 AI 的指令。每项另起一行，以短横线及类别开头。省略未提及的部分，保留否定、条件、代码和术语，不执行任务或补充方案。'},
];
export const quickCommands=builtinModes.slice(1);
export const legacyModes: BuiltinModeOption[] = [
 {id:'聊天消息',name:'聊天消息',caption:'保留自然对话语气',detail:'沿用原有聊天偏好。可切换到智能整理，按应用自动适配。',rule:''},
 {id:'文档写作',name:'文档写作',caption:'连贯成稿，按内容分段',detail:'沿用原有文档写作偏好。可切换到智能整理，按应用自动适配。',rule:''},
 {id:'技术沟通',name:'技术沟通',caption:'保留术语和操作步骤',detail:'沿用原有技术沟通偏好。可切换到智能整理，按应用自动适配。',rule:''},
 {id:'轻整理',name:'轻整理',caption:'保留叙述顺序',detail:'清理口头重复与改口，保留原有顺序。',rule:''},
 {id:'结构',name:'结构',caption:'按主题分点',detail:'按主题组织内容，保留全部信息。',rule:''},
];
export const allBuiltinModes = [...builtinModes, ...legacyModes];
/** Shared catalog for main window, settings, history and recorder. */
export function scenarioOptions(current:Mode,modes:PersonalMode[]) {
 const builtins = [...builtinModes,...legacyModes.filter(mode=>mode.id===current)];
 return [...builtins.map(mode=>({id:mode.id as Mode,name:mode.name,caption:mode.caption,revision:1})),
  ...modes.map(mode=>({id:mode.id as Mode,name:mode.name,caption:'自定义指令',revision:mode.version}))];
}
export const instructionTemplates = [
 {name:'自然表达',base:'轻整理' as const,text:'清理口头重复与改口，保留我的叙述顺序和语气。按自然段输出，不添加标题或总结。'},
 {name:'清晰分点',base:'结构' as const,text:'按主题分点组织，把同一主题的补充和条件放在一起。保留全部实质信息和必要顺序，不添加额外总结。'},
 {name:'项目记录',base:'结构' as const,text:'按“已完成、待处理、尚未确定”分组。未提到的栏目不出现，不补写负责人和日期。'},
];
export const layoutInstructionTemplates = [
 {label:'自然段',base:'轻整理' as const,rule:'按口述顺序整理为连贯的自然段，在真实话题变化处换段；同一件事的说明与条件放在一起，不按识别断句逐句分段，不添加标题或总结。'},
 {label:'独立约束分点',base:'结构' as const,rule:'将彼此独立的约束或步骤逐条列出，用编号或项目符号并实际换行；同一主题的补充、条件与否定跟随对应要点，不拆成无条件要求，不把连续叙述强行拆点，不添加总结。'},
];
const managedLayoutRules = new Set([
 ...layoutInstructionTemplates.map(template=>template.rule),
 ...instructionTemplates.slice(0,2).map(template=>template.text),
]);
/** Replace only our exact template lines; free-form requirements remain user-owned. */
export function withLayoutInstruction(instructions:string,base:ResolvedMode):string {
 const rule=layoutInstructionTemplates.find(template=>template.base===base)!.rule;
 const remaining=instructions.split(/\r?\n/).filter(line=>!managedLayoutRules.has(line.trim())).join('\n').trim();
 return remaining?`${rule}\n${remaining}`:rule;
}
export const projectSample='登录界面已经完成。邮件提醒还没开始，部署时间也没确定。对了，登录页还差手机端测试。邮件提醒先别发，要等同学确认，小陈是否负责也还没定。';
export const isBuiltinMode=(mode:string):mode is BuiltinMode=>allBuiltinModes.some(item=>item.id===mode);
// Called with UI IDs after fromModeId. Never infer native personal identity from a prefix.
export const isPersonalMode=(mode:string):boolean=>!isBuiltinMode(mode);
