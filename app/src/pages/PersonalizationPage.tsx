import { hasPrimaryModifier, primaryAria, primaryModifier } from '../platform';
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { AlertDialog, Button, Checkbox, Select, Switch, TextArea, TextField } from '@radix-ui/themes';
import {
  ArrowRightIcon,
  ChevronRightIcon,
  GlobeIcon,
  Pencil2Icon,
  PersonIcon,
  PlusIcon,
  ReaderIcon,
  TrashIcon,
} from '@radix-ui/react-icons';
import { useDesktop } from '../services/DesktopProvider';
import { useNavigationGuard } from '../components/NavigationGuard';
import { PageHeading } from '../components/ui';
import { errorMessage } from '../services/bridge';
import {
  defaultStyle,
  hasPersonalizationForScene,
  isPersonalizationConfig,
  personalizationConflict,
  personalizationError,
  sceneNames,
  scenes,
  styleOptions,
  templates,
  type PersonalizationConfig,
  type PersonalizationProfile,
  type PersonalizationStyle,
} from '../services/personalization';
import { PersonalizationStats, type Statistics } from './PersonalizationStats';
import { PersonalizationTrial } from './PersonalizationTrial';
import { StyleEditor, WritingPreview, type StyleScope } from './PersonalizationStyle';
import './personalization.css';

const demo: PersonalizationConfig = {
  version: 1,
  enabled: false,
  activeProfileId: null,
  profiles: [],
  preferences: { ...defaultStyle },
  sceneOverrides: [],
};
const tabs = [
  ['background', '工作背景'],
  ['style', '表达习惯'],
  ['scope', '作用范围'],
] as const;
type Panel = (typeof tabs)[number][0];
type ConfigRead = PersonalizationConfig & {
  capability?: { supported: boolean; protocol: string; modelQuality: string };
};
const copy = <T,>(value: T): T => structuredClone(value);
const count = (value: string) => Array.from(value).length;

export function PersonalizationPage({
  onDictionary,
  onSettings,
  onProvider,
}: {
  onDictionary: () => void;
  onSettings: () => void;
  onProvider: () => void;
}) {
  const desktop = useDesktop(),
    navigation = useNavigationGuard();
  const [saved, setSaved] = useState<ConfigRead | null>(desktop.available ? null : demo),
    [draft, setDraft] = useState<PersonalizationConfig | null>(desktop.available ? null : demo);
  const [loading, setLoading] = useState(desktop.available),
    [saving, setSaving] = useState(false);
  const [readError, setReadError] = useState(''),
    [saveError, setSaveError] = useState(''),
    [notice, setNotice] = useState('');
  const [stats, setStats] = useState<Statistics | null>(null),
    [statsError, setStatsError] = useState(''),
    [period, setPeriod] = useState<'week' | 'all'>('week'),
    [statsLoading, setStatsLoading] = useState(false);
  const periodRef = useRef(period);
  const [tab, setTab] = useState<Panel>('style'),
    [profileId, setProfileId] = useState<string | null>(null),
    [styleScene, setStyleScene] = useState<StyleScope>('global');
  const [deleteProfile, setDeleteProfile] = useState<string | null>(null),
    [latestConflict, setLatestConflict] = useState<ConfigRead | null>(null);
  const [comparing, setComparing] = useState(false);
  const [trialMode, setTrialMode] = useState(desktop.preferences.defaultModeId);
  const mounted = useRef(false),
    readRun = useRef(0),
    statsRun = useRef(0),
    savingRef = useRef(false),
    compareRef = useRef(false),
    draftRef = useRef(draft),
    savedRef = useRef(saved);
  draftRef.current = draft;
  savedRef.current = saved;
  const dirty = Boolean(
    desktop.available && saved && draft && JSON.stringify(savedWithoutCapability(saved)) !== JSON.stringify(draft),
  );
  const invalid = draft ? personalizationError(draft) : '';
  const invalidProfile =
    invalid && draft
      ? draft.profiles.find((profile) =>
          personalizationError({ ...draft, activeProfileId: null, profiles: [profile], sceneOverrides: [] }),
        )
      : null;
  const savebar = useRef<HTMLDivElement>(null);
  function keepFieldVisible() {
    const field = document.activeElement;
    if (!savebar.current || !(field instanceof HTMLElement) || !field.closest('.personalization-editor')) return;
    const fieldRect = field.getBoundingClientRect(),
      barRect = savebar.current.getBoundingClientRect();
    if (fieldRect.bottom > barRect.top - 8) field.scrollIntoView({ block: 'center', behavior: 'instant' });
  }
  // The sticky bar appears on the first change and grows with validation errors.
  useLayoutEffect(keepFieldVisible, [dirty, invalid, saveError]);
  const active = draft?.profiles.find((profile) => profile.id === draft.activeProfileId);

  const edited = draft?.profiles.find((profile) => profile.id === profileId) ?? active ?? draft?.profiles[0];
  const applySaved = useCallback((next: ConfigRead, resetSelection = false) => {
    const config = savedWithoutCapability(next);
    savedRef.current = next;
    draftRef.current = config;
    setSaved(next);
    setDraft(config);
    setLatestConflict(null);
    setSaveError('');
    setProfileId((id) =>
      !resetSelection && config.profiles.some((p) => p.id === id)
        ? id
        : (config.activeProfileId ?? config.profiles[0]?.id ?? null),
    );
  }, []);
  const read = useCallback(async () => {
    if (!desktop.available) return;
    const run = ++readRun.current;
    setLoading(true);
    setReadError('');
    try {
      const next = await desktop.command<ConfigRead>('personalization.get');
      if (!isPersonalizationConfig(next)) throw new Error('未收到有效的画像设置，请重新读取。');
      if (mounted.current && run === readRun.current) {
        applySaved(next, true);
      }
    } catch (error) {
      if (mounted.current && run === readRun.current) setReadError(errorMessage(error));
    } finally {
      if (mounted.current && run === readRun.current) setLoading(false);
    }
  }, [desktop.available, desktop.command, applySaved]);
  const readStats = useCallback(async () => {
    if (!desktop.available) return;
    const run = ++statsRun.current;
    setStatsLoading(true);
    setStats(null);
    setStatsError('');
    try {
      const next = await desktop.command<Statistics>('personalization.stats', { window: periodRef.current });
      if (mounted.current && run === statsRun.current) setStats(next);
    } catch (error) {
      if (mounted.current && run === statsRun.current) {
        const message = errorMessage(error);
        setStatsError(
          message === 'personalization_statistics_incomplete'
            ? '部分个性化统计未能保存，本次运行暂不展示汇总。统计失败不会删除识别稿或成稿，可以继续正常使用。'
            : message,
        );
      }
    } finally {
      if (mounted.current && run === statsRun.current) setStatsLoading(false);
    }
  }, [desktop.available, desktop.command]);

  useEffect(() => {
    mounted.current = true;
    void read();
    return () => {
      mounted.current = false;
      readRun.current++;
      statsRun.current++;
    };
  }, [read]);
  useEffect(() => {
    periodRef.current = period;
    void readStats();
  }, [readStats, period]);
  const save = useCallback(
    async (enable = false) => {
      const current = draftRef.current,
        before = savedRef.current;
      if (!current || !before || savingRef.current || !desktop.available) throw new Error('当前无法保存。');
      if (compareRef.current && current.enabled) throw new Error('请先等待对照结束或取消，再保存画像。');
      const error = personalizationError(current);
      if (error) {
        setSaveError(error);
        throw new Error(error);
      }
      savingRef.current = true;
      setSaving(true);
      setSaveError('');
      setNotice('');
      try {
        const config = enable ? { ...current, enabled: true } : current;
        const next = await desktop.command<ConfigRead>('personalization.save', {
          config,
          expectedVersion: current.version,
        });
        if (!isPersonalizationConfig(next)) throw new Error('保存结果未能确认。草稿已保留，请重新读取后核对。');
        if (!mounted.current) return;
        applySaved({ ...next, capability: next.capability ?? before.capability });
        setNotice(
          !next.enabled
            ? before.enabled
              ? '已停用画像，设置仍保留。'
              : '已保存，个性化仍处于关闭状态。'
            : scenes.some((scene) => hasPersonalizationForScene(next, scene))
              ? '已保存，下次整理时生效。'
              : '已保存，暂时没有适用的背景或表达习惯。',
        );
        void readStats();
      } catch (error) {
        if (mounted.current) {
          setSaveError(
            personalizationConflict(error)
              ? '设置已在别处更新。你的草稿仍在，请先核对最新版本。'
              : errorMessage(error),
          );
          if (personalizationConflict(error)) {
            try {
              const next = await desktop.command<ConfigRead>('personalization.get');
              if (isPersonalizationConfig(next) && mounted.current) setLatestConflict(next);
            } catch {
              if (mounted.current) setSaveError('暂时无法读取最新设置。草稿已保留，请重试保存。');
            }
          }
        }
        throw error;
      } finally {
        savingRef.current = false;
        if (mounted.current) setSaving(false);
      }
    },
    [desktop.command, desktop.available, readStats, applySaved],
  );
  function discard() {
    if (!saved) return;
    applySaved(saved, true);
    setNotice('已放弃修改。');
  }
  useEffect(() => {
    navigation.register({
      dirty: dirty || comparing || saving,
      pending: comparing || saving,
      save,
      discard: () => {
        if (savedRef.current) applySaved(savedRef.current, true);
      },
    });
    return () => navigation.register(null);
  }, [navigation.register, dirty, comparing, saving, save, applySaved]);
  useEffect(() => {
    if (!dirty) return;
    const guard = (event: BeforeUnloadEvent) => {
      event.preventDefault();
    };
    globalThis.addEventListener('beforeunload', guard);
    return () => globalThis.removeEventListener('beforeunload', guard);
  }, [dirty]);
  function update(mutator: (config: PersonalizationConfig) => void) {
    if (savingRef.current || compareRef.current) return;
    setDraft((before) => {
      if (!before) return before;
      const next = copy(before);
      mutator(next);
      return next;
    });
    setNotice('');
    setSaveError('');
  }
  function activate(id: string | null) {
    setProfileId(id ?? draft?.profiles[0]?.id ?? null);
    update((config) => {
      config.activeProfileId = id;
    });
  }
  function updateProfile(patch: Partial<PersonalizationProfile>) {
    if (!edited) return;
    update((config) => {
      const target = config.profiles.find((item) => item.id === edited.id);
      if (target) Object.assign(target, patch);
    });
  }
  function addProfile(index: number) {
    if (!draft || draft.profiles.length >= 3) return;
    const template = templates[index],
      id = crypto.randomUUID();
    update((config) => {
      config.profiles.push({
        id,
        name: template.name === '自定义' ? '我的身份' : template.name,
        profession: template.profession,
        domain: template.domain,
        description: '',
        tasks: [...template.tasks],
        audience: template.audience,
        scenes: [...template.scenes],
        instructions: '',
      });
      config.activeProfileId = id;
    });
    setProfileId(id);
    setTab('background');
  }
  function setStyle(next: PersonalizationStyle) {
    update((config) => {
      if (styleScene === 'global') config.preferences = next;
      else {
        const index = config.sceneOverrides.findIndex((item) => item.scene === styleScene);
        if (index < 0) config.sceneOverrides.push({ scene: styleScene, preferences: next });
        else config.sceneOverrides[index].preferences = next;
      }
    });
  }

  const style =
    styleScene === 'global'
      ? draft?.preferences
      : draft?.sceneOverrides.find((item) => item.scene === styleScene)?.preferences;
  function chooseScope(scope: StyleScope) {
    setStyleScene(scope);
    // A dedicated writing style should be tried in its own scene when available.
    const mode = scope === 'general' ? 'auto' : scope;
    if (scope !== 'global' && desktop.modes.some((item) => item.id === mode)) setTrialMode(mode);
  }
  const blocked = loading || saving || comparing;
  const applicable = draft && scenes.some((scene) => hasPersonalizationForScene({ ...draft, enabled: true }, scene));
  const noConsent = dirty && draft && !draft.enabled && !saved?.enabled && applicable;
  const panel = useRef<HTMLDivElement>(null);
  function edit(next: Panel) {
    setTab(next);
    if (panel.current && panel.current.getBoundingClientRect().top < 0)
      panel.current.scrollIntoView({ block: 'start' });
  }
  function setComparingState(value: boolean) {
    compareRef.current = value;
    setComparing(value);
  }
  async function disableWhileComparing() {
    if (!saved || savingRef.current) return;
    const off = { ...savedWithoutCapability(saved), enabled: false };
    draftRef.current = off;
    setDraft(off);
    try {
      await save();
    } catch {
      if (mounted.current) setDraft(savedWithoutCapability(saved));
    }
  }
  return (
    <div
      className="personalization-page"
      onKeyDown={(event) => {
        if (
          event.defaultPrevented ||
          event.nativeEvent.isComposing ||
          event.altKey ||
          event.shiftKey ||
          !hasPrimaryModifier(event) ||
          event.key.toLowerCase() !== 's'
        )
          return;
        event.preventDefault();
        if (!event.repeat && dirty && !invalid && !blocked && deleteProfile === null && !latestConflict)
          void save().catch(() => {});
      }}
    >
      <div className="personalization-heading">
        <PageHeading title="个性化" />
        {desktop.available && (
          <label className="personalization-master">
            启用个性化
            <Switch
              checked={draft?.enabled ?? false}
              disabled={!saved || loading || saving}
              onCheckedChange={(enabled) => {
                if (!enabled && comparing) void disableWhileComparing();
                else
                  update((config) => {
                    config.enabled = enabled;
                  });
              }}
            />
          </label>
        )}
      </div>
      <p className="personalization-notice" role="status" aria-live="polite">
        {!desktop.available
          ? '浏览器仅供预览。修改不会保存，也不会调用文字服务。'
          : loading
            ? '正在读取个性化设置…'
            : notice}
      </p>
      {readError && (
        <div className="personalization-error" role="alert">
          <p>{readError}</p>
          <Button variant="soft" onClick={() => void read()}>
            重新读取
          </Button>
        </div>
      )}
      {draft && saved && !loading && (
        <div className="personalization-content">
          <div className="personalization-columns">
            <div
              className="personalization-editor"
              ref={panel}
              onFocus={(event) => {
                if (event.target.matches(':focus-visible')) keepFieldVisible();
              }}
            >
              <div className="personalization-current">
                <span className="personalization-avatar" aria-hidden="true">
                  {active?.name.trim() ? Array.from(active.name.trim())[0] : <PersonIcon />}
                </span>
                <div className="identity-info">
                  {draft.profiles.length ? (
                    <Select.Root
                      value={draft.activeProfileId ?? 'none'}
                      onValueChange={(id) => activate(id === 'none' ? null : id)}
                      disabled={blocked}
                    >
                      <Select.Trigger
                        aria-label="当前身份"
                        title={active?.name ?? '仅使用表达习惯'}
                        className="personalization-identity"
                        variant="ghost"
                      />
                      <Select.Content>
                        <Select.Item value="none">仅使用表达习惯</Select.Item>
                        {draft.profiles.map((profile) => (
                          <Select.Item value={profile.id} key={profile.id}>
                            {profile.name || '未命名身份'}
                          </Select.Item>
                        ))}
                      </Select.Content>
                    </Select.Root>
                  ) : (
                    <strong>仅使用表达习惯</strong>
                  )}
                  <span>
                    {active
                      ? active.scenes.length
                        ? '背景用于' + active.scenes.map((scene) => sceneNames[scene]).join('、')
                        : '还未选择使用背景的场合'
                      : '不填写职业也能设置写法'}
                  </span>
                </div>
                <Button
                  variant="soft"
                  disabled={blocked}
                  onClick={() => {
                    if (tab === 'background') {
                      edit('style');
                      return;
                    }
                    setProfileId(active?.id ?? draft.profiles[0]?.id ?? null);
                    edit('background');
                  }}
                >
                  {tab === 'background' ? (
                    '返回写法'
                  ) : draft.profiles.length ? (
                    <>
                      <Pencil2Icon />
                      编辑画像
                    </>
                  ) : (
                    <>
                      <PlusIcon />
                      添加身份
                    </>
                  )}
                </Button>
              </div>
              <div className="personalization-tabs" role="tablist" aria-label="个性化设置">
                {tabs.map(([value, label], i) => (
                  <button
                    key={value}
                    id={`personalization-tab-${value}`}
                    role="tab"
                    aria-controls={`personalization-panel-${value}`}
                    aria-selected={tab === value}
                    tabIndex={tab === value ? 0 : -1}
                    onKeyDown={(event) => {
                      const index = (
                        { Home: 0, End: 2, ArrowLeft: (i + 2) % 3, ArrowRight: (i + 1) % 3 } as Record<string, number>
                      )[event.key];
                      if (typeof index !== 'number') return;
                      event.preventDefault();
                      const next = tabs[index][0];
                      setTab(next);
                      document.getElementById(`personalization-tab-${next}`)?.focus();
                    }}
                    onClick={() => edit(value)}
                  >
                    {label}
                  </button>
                ))}
              </div>
              <fieldset disabled={blocked} className="personalization-fieldset">
                <div
                  id={`personalization-panel-${tab}`}
                  role="tabpanel"
                  aria-labelledby={`personalization-tab-${tab}`}
                >
                  {tab === 'style' && (
                    <StyleEditor
                      config={draft}
                      scope={styleScene}
                      onScope={chooseScope}
                      value={style}
                      onChange={setStyle}
                      onRemove={() =>
                        update((config) => {
                          config.sceneOverrides = config.sceneOverrides.filter((item) => item.scene !== styleScene);
                        })
                      }
                    />
                  )}
                  {tab !== 'style' &&
                    (!edited ? (
                      <div className="profile-choices">
                        <h2>添加工作背景</h2>
                        <p>选择一个起点，内容可以修改。职业建议需要你主动采用。</p>
                        {templates.map((item, index) => (
                          <button type="button" key={item.name} onClick={() => addProfile(index)}>
                            <strong>{item.name}</strong>
                            <span>{item.tasks.join('、') || '从空白开始'}</span>
                            <ArrowRightIcon />
                          </button>
                        ))}
                      </div>
                    ) : (
                      <>
                        <div className="personalization-profile-toolbar">
                          <Select.Root value={edited.id} onValueChange={setProfileId}>
                            <Select.Trigger
                              title={edited.name}
                              aria-label={tab === 'background' ? '要编辑的身份' : '设置作用范围的身份'}
                            />
                            <Select.Content>
                              {draft.profiles.map((profile) => (
                                <Select.Item value={profile.id} key={profile.id}>
                                  {profile.name || '未命名身份'}
                                </Select.Item>
                              ))}
                            </Select.Content>
                          </Select.Root>
                          <Select.Root
                            value=""
                            onValueChange={(value) => addProfile(Number(value))}
                            disabled={draft.profiles.length >= 3 || blocked}
                          >
                            <Select.Trigger placeholder="添加身份" aria-label="添加身份" />
                            <Select.Content>
                              {templates.map((item, i) => (
                                <Select.Item key={item.name} value={String(i)}>
                                  {item.name}
                                </Select.Item>
                              ))}
                            </Select.Content>
                          </Select.Root>
                          <small>{draft.profiles.length} / 3</small>
                        </div>
                        {edited.id !== active?.id && (
                          <div className="editing-other">
                            正在编辑非当前身份
                            <Button variant="soft" onClick={() => activate(edited.id)}>
                              设为当前身份
                            </Button>
                          </div>
                        )}
                        {tab === 'background' ? (
                          <div className="profile-fields">
                            <div className="personalization-form-grid">
                              <Field
                                label="身份名称"
                                value={edited.name}
                                limit={80}
                                onChange={(name) => updateProfile({ name })}
                              />
                              <Field
                                label="职业"
                                value={edited.profession}
                                limit={80}
                                placeholder="例如软件开发、银行客户经理"
                                onChange={(profession) => updateProfile({ profession })}
                              />
                              <Field
                                label="细分领域"
                                value={edited.domain}
                                limit={120}
                                placeholder="例如后端开发、信贷分析"
                                onChange={(domain) => updateProfile({ domain })}
                              />
                              <Field
                                label="主要沟通对象"
                                value={edited.audience}
                                limit={120}
                                placeholder="例如同事、客户、研究伙伴"
                                onChange={(audience) => updateProfile({ audience })}
                              />
                            </div>
                            <Field
                              label="工作描述（可选）"
                              value={edited.description}
                              multiline
                              limit={300}
                              placeholder="用一两句话描述你的工作方向，无需填写完整履历。"
                              onChange={(description) => updateProfile({ description })}
                            />
                            <label className="personalization-field">
                              常见任务<span className="personalization-caption">最多 8 项，用顿号分隔</span>
                              <TaskInput
                                key={edited.id}
                                value={edited.tasks}
                                onChange={(tasks) => updateProfile({ tasks })}
                              />
                            </label>
                            <Field
                              label="补充表达要求（可选）"
                              value={edited.instructions}
                              multiline
                              limit={500}
                              placeholder="例如，整理工作文档时，把独立事项分点写。"
                              onChange={(instructions) => updateProfile({ instructions })}
                            />
                            <div className="personalization-profile-footer">
                              <p>领域背景帮助理解你说过的内容，具体事实仍以本次口述为准。</p>
                              <Button variant="ghost" color="red" onClick={() => setDeleteProfile(edited.id)}>
                                <TrashIcon />
                                删除身份
                              </Button>
                            </div>
                          </div>
                        ) : (
                          <div className="profile-scope">
                            <h2>在哪些场合参考工作背景？</h2>
                            <p>只在勾选的场合参考当前身份。表达习惯由所有身份共用，可以按场合单独调整。</p>
                            <div className="personalization-scenes">
                              {scenes.map((scene) => {
                                const custom = draft.sceneOverrides.some((item) => item.scene === scene);
                                return (
                                  <div key={scene}>
                                    <label>
                                      <Checkbox
                                        aria-label={sceneNames[scene]}
                                        checked={edited.scenes.includes(scene)}
                                        onCheckedChange={(checked) =>
                                          updateProfile({
                                            scenes: checked
                                              ? [...edited.scenes, scene]
                                              : edited.scenes.filter((value) => value !== scene),
                                          })
                                        }
                                      />
                                      {sceneNames[scene]}
                                    </label>
                                    <button
                                      type="button"
                                      onClick={() => {
                                        chooseScope(scene);
                                        edit('style');
                                      }}
                                      aria-label={`调整${sceneNames[scene]}的表达习惯`}
                                    >
                                      {custom ? '单独写法' : '通用写法'}
                                      <ChevronRightIcon />
                                    </button>
                                  </div>
                                );
                              })}
                            </div>
                            <p>
                              对比试写时，智能整理、清单、AI 任务和自定义指令使用「通用」。整理优先保留原意，再按本次指令和表达习惯调整。
                            </p>
                          </div>
                        )}
                      </>
                    ))}
                </div>
              </fieldset>
            </div>
            <WritingPreview style={style ?? draft.preferences} scope={styleScene} />
            {desktop.available && (
              <PersonalizationTrial
                config={draft}
                supported={saved.capability?.supported !== false}
                modeId={trialMode}
                setModeId={setTrialMode}
                untested={saved.capability?.modelQuality === 'notEvaluated'}
                dirty={dirty}
                saving={saving}
                canSave={!invalid && !latestConflict}
                save={save}
                comparing={comparing}
                setComparing={setComparingState}
                onProvider={onProvider}
                onStats={readStats}
                onNotice={setNotice}
                onEnable={() =>
                  update((config) => {
                    config.enabled = true;
                  })
                }
                onStyle={() => {
                  edit('style');
                  document.getElementById('personalization-tab-style')?.focus({ preventScroll: true });
                }}
              />
            )}
          </div>
          <section className="personalization-linked" aria-label="相关设置">
            <button type="button" onClick={onDictionary} aria-label="打开个人词典">
              <ReaderIcon aria-hidden="true" />
              个人词典<span>{desktop.dictionary ? `${desktop.dictionary.entries.length} 个词条` : '管理词条'}</span>
              <ChevronRightIcon aria-hidden="true" />
            </button>
            <button type="button" onClick={onSettings}>
              <GlobeIcon aria-hidden="true" />
              成稿语言
              <span>{desktop.preferences.appWriting?.outputLanguage === 'english' ? '英文' : '跟随口述'}</span>
              <ChevronRightIcon aria-hidden="true" />
            </button>
          </section>
          {desktop.available && (
            <PersonalizationStats
              stats={stats}
              error={statsError}
              loading={statsLoading}
              period={period}
              onPeriod={setPeriod}
              onRetry={readStats}
            />
          )}
          {(dirty || saveError) && (
            <div className="personalization-savebar" ref={savebar}>
              <div>
                <strong>{saving ? '正在保存…' : '修改尚未保存'}</strong>
                {invalid || saveError ? (
                  <span role="alert">{saveError || invalid}</span>
                ) : (
                  <span>
                    {!draft.enabled
                      ? saved.enabled
                        ? '停用会取消正在使用画像的任务。'
                        : '个性化已关闭，保存后不会自动启用。'
                      : !applicable
                        ? '还没有实际生效的习惯或身份背景。'
                        : draft.profiles.length < saved.profiles.length
                          ? '删除身份会取消引用它的任务。'
                          : '保存后用于下一次整理。'}
                  </span>
                )}
                {invalidProfile && (tab !== 'background' || edited?.id !== invalidProfile.id) && (
                  <Button
                    variant="soft"
                    size="1"
                    onClick={() => {
                      setProfileId(invalidProfile.id);
                      edit('background');
                    }}
                  >
                    查看需要修改的身份
                  </Button>
                )}
                {latestConflict && (
                  <details
                    onToggle={(event) => {
                      if (event.currentTarget.open) event.currentTarget.scrollIntoView({ block: 'nearest' });
                    }}
                  >
                    <summary>查看最新设置，再决定是否覆盖</summary>
                    <p>
                      最新 v{latestConflict.version} · {latestConflict.enabled ? '已启用' : '已停用'} ·{' '}
                      {latestConflict.profiles.find((profile) => profile.id === latestConflict.activeProfileId)
                        ?.name ?? '只使用表达习惯'}
                    </p>
                    {latestConflict.profiles.map((profile) => (
                      <div key={profile.id}>
                        <strong>{profile.name}</strong>
                        <p>
                          {[
                            profile.profession,
                            profile.domain,
                            profile.audience,
                            profile.description,
                            profile.tasks.join('、'),
                            profile.instructions,
                            profile.scenes.map((scene) => sceneNames[scene]).join('、'),
                          ]
                            .filter(Boolean)
                            .join(' · ')}
                        </p>
                      </div>
                    ))}
                    <StyleSummary value={latestConflict.preferences} />
                    {latestConflict.sceneOverrides.map((item) => (
                      <div key={item.scene}>
                        <strong>{sceneNames[item.scene]}场合覆盖</strong>
                        <StyleSummary value={item.preferences} />
                      </div>
                    ))}
                    <div className="personalization-actions">
                      <Button
                        variant="soft"
                        onClick={() => {
                          applySaved(latestConflict, true);
                          setNotice('已放弃草稿并载入最新设置。');
                        }}
                      >
                        放弃草稿，使用最新设置
                      </Button>
                      <Button
                        variant="soft"
                        onClick={() => {
                          savedRef.current = latestConflict;
                          setSaved(latestConflict);
                          update((config) => {
                            config.version = latestConflict.version;
                          });
                          setLatestConflict(null);
                          setNotice('草稿已保留，请核对后再次保存。');
                        }}
                      >
                        确认用当前草稿覆盖 v{latestConflict.version}
                      </Button>
                    </div>
                  </details>
                )}
              </div>
              {!latestConflict && (
                <div className="personalization-actions">
                  <Button variant="ghost" color="gray" disabled={saving || comparing} onClick={discard}>
                    放弃修改
                  </Button>
                  <Button
                    aria-keyshortcuts={primaryAria + "+S"}
                    title={`保存修改 (${primaryModifier} + S)`}
                    variant={noConsent ? 'soft' : 'solid'}
                    disabled={!dirty || !!invalid || comparing}
                    loading={saving}
                    onClick={() => void save().catch(() => {})}
                  >
                    保存修改
                  </Button>
                  {noConsent && (
                    <Button
                      disabled={!!invalid || saving || comparing}
                      onClick={() => void save(true).catch(() => {})}
                    >
                      启用并保存
                    </Button>
                  )}
                </div>
              )}
            </div>
          )}
        </div>
      )}
      <AlertDialog.Root
        open={deleteProfile !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteProfile(null);
        }}
      >
        <AlertDialog.Content maxWidth="460px">
          <AlertDialog.Title>删除这个身份？</AlertDialog.Title>
          <AlertDialog.Description>
            点击“保存修改”后生效。将取消引用这个身份的未完成任务并清除相关参考详情，个人词典和历史正文会保留。
          </AlertDialog.Description>
          <div className="personalization-actions">
            <AlertDialog.Cancel>
              <Button variant="soft" color="gray">
                保留身份
              </Button>
            </AlertDialog.Cancel>
            <Button
              color="red"
              onClick={() => {
                update((config) => {
                  config.profiles = config.profiles.filter((profile) => profile.id !== deleteProfile);
                  if (config.activeProfileId === deleteProfile) config.activeProfileId = null;
                });
                setProfileId(null);
                setDeleteProfile(null);
              }}
            >
              从草稿删除
            </Button>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Root>
    </div>
  );
}
function savedWithoutCapability(config: ConfigRead): PersonalizationConfig {
  const { version, enabled, activeProfileId, profiles, preferences, sceneOverrides } = config;
  return copy({ version, enabled, activeProfileId, profiles, preferences, sceneOverrides });
}
function Field({
  label,
  value,
  limit,
  onChange,
  placeholder,
  multiline = false,
}: {
  label: string;
  value: string;
  limit: number;
  onChange: (value: string) => void;
  placeholder?: string;
  multiline?: boolean;
}) {
  const length = count(value),
    tooLong = length > limit;
  return (
    <label className="personalization-field">
      <span className="personalization-field-heading">
        {label}
        <small data-invalid={tooLong}>
          {length} / {limit} 字{tooLong ? ' · 请缩短，草稿不会被截断' : ''}
        </small>
      </span>
      {multiline ? (
        <TextArea
          value={value}
          rows={3}
          aria-invalid={tooLong}
          onChange={(event) => onChange(event.target.value)}
          placeholder={placeholder}
        />
      ) : (
        <TextField.Root
          value={value}
          aria-invalid={tooLong}
          onChange={(event) => onChange(event.target.value)}
          placeholder={placeholder}
        />
      )}
    </label>
  );
}
function TaskInput({ value, onChange }: { value: string[]; onChange: (value: string[]) => void }) {
  const [text, setText] = useState(value.join('、')),
    focused = useRef(false);
  useEffect(() => {
    if (!focused.current) setText(value.join('、'));
  }, [value]);
  return (
    <TextField.Root
      aria-label="常见任务"
      value={text}
      onFocus={() => {
        focused.current = true;
      }}
      onBlur={() => {
        focused.current = false;
        setText(value.join('、'));
      }}
      onChange={(event) => {
        setText(event.target.value);
        onChange(
          event.target.value
            .split(/[、,，]/u)
            .map((item) => item.trim())
            .filter(Boolean),
        );
      }}
      placeholder="技术讨论、项目进展、客户沟通"
    />
  );
}
function StyleSummary({ value }: { value: PersonalizationStyle }) {
  return (
    <p>
      句子：{({ default: '按场合决定', concise: '更紧凑', complete: '完整句子' } as const)[value.sentenceStyle]}
      ；语气：{value.tone === 'formal' ? '正式' : '自然'}；
      {styleOptions.map((option) => `${option.label}：${value[option.key] ? '开' : '关'}`).join('；')}。
    </p>
  );
}
