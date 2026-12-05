import { useCallback, useEffect, useMemo, useState } from "react";
import {
  ArrowRight,
  Check,
  Keyboard,
  Loader2,
  Plus,
  Radio,
  Save,
  SlidersHorizontal,
  Trash2,
  X,
} from "lucide-react";
import type {
  KeyChord,
  KeyRemapTestResult,
  OsKind,
  RemapProfile,
  ShortcutRule,
} from "../types/mesh";
import type { DesktopPageProps } from "../lib/views";
import { api } from "../lib/ipc";
import {
  EMPTY_MODS,
  IDENTITY_SWAP,
  MODIFIER_ROLES,
  MODIFIER_ROLE_LABEL,
  emptyChord,
  keyboardEventToChord,
} from "../lib/keys";
import { cn, osLabel, uid } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { ChordEditor } from "../components/ChordEditor";
import { Keycaps, Modal, Switch } from "../components/ui";

function defaultSwap(): RemapProfile["modifier_swap"] {
  return { ctrl: "meta", alt: "alt", shift: "shift", meta: "ctrl" };
}

function defaultRule(): ShortcutRule {
  return {
    id: uid("rule"),
    enabled: true,
    description: "",
    from: emptyChord("c"),
    to: { kind: "chord", value: emptyChord("c") },
    app_filter: null,
  };
}

export function KeymapStudioPage(_props: DesktopPageProps) {
  const { snapshot, keymap, execute, toast, selectedNodeId, setSelectedNodeId } = useMesh();
  const [draft, setDraft] = useState(() => (keymap ? structuredClone(keymap) : null));
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [scopeNodeId, setScopeNodeId] = useState<string>(selectedNodeId ?? "");
  const [ruleEditorOpen, setRuleEditorOpen] = useState(false);
  const [editingRule, setEditingRule] = useState<ShortcutRule | null>(null);

  const [sourceOs, setSourceOs] = useState<OsKind>("mac_os");
  const [targetOs, setTargetOs] = useState<OsKind>("windows");
  const [targetNodeId, setTargetNodeId] = useState("");
  const [foregroundApp, setForegroundApp] = useState("");
  const [captureActive, setCaptureActive] = useState(false);
  const [captured, setCaptured] = useState<KeyChord | null>(null);
  const [result, setResult] = useState<KeyRemapTestResult | null>(null);
  const [testing, setTesting] = useState(false);

  useEffect(() => {
    if (!keymap) return;
    setDraft(structuredClone(keymap));
    setSelectedId((prev) =>
      prev && keymap.profiles.some((profile) => profile.id === prev)
        ? prev
        : (keymap.profiles[0]?.id ?? null),
    );
  }, [keymap]);

  useEffect(() => {
    const next = selectedNodeId ?? "";
    setScopeNodeId(next);
    if (!draft) return;
    const match = draft.profiles.find((profile) => profile.target_node_id === next);
    if (match) setSelectedId(match.id);
  }, [selectedNodeId]);

  const profiles = draft?.profiles ?? [];
  const visibleProfiles = profiles;
  const profile = profiles.find((item) => item.id === selectedId) ?? profiles[0];
  const dirty = useMemo(
    () => Boolean(draft && keymap && JSON.stringify(draft) !== JSON.stringify(keymap)),
    [draft, keymap],
  );
  const remoteNodes = snapshot?.nodes.filter((node) => !node.is_local) ?? [];
  const localOs = snapshot?.nodes.find((node) => node.is_local)?.os ?? "mac_os";

  useEffect(() => {
    if (!profile) return;
    setSourceOs(profile.source_os);
    setTargetOs(profile.target_os);
    setTargetNodeId(profile.target_node_id ?? scopeNodeId ?? "");
    setResult(null);
    setCaptured(null);
  }, [profile?.id, profile?.source_os, profile?.target_os, profile?.target_node_id, scopeNodeId]);

  const updateProfile = (updater: (current: RemapProfile) => RemapProfile) => {
    if (!draft || !profile) return;
    setDraft({
      ...draft,
      profiles: draft.profiles.map((item) => (item.id === profile.id ? updater(item) : item)),
    });
  };

  const updateModifier = (role: keyof RemapProfile["modifier_swap"], target: RemapProfile["modifier_swap"][typeof role]) => {
    updateProfile((current) => ({
      ...current,
      modifier_swap: { ...current.modifier_swap, [role]: target },
    }));
  };

  const addProfile = () => {
    if (!draft) return;
    const next: RemapProfile = {
      id: uid("profile"),
      name: `方案 ${draft.profiles.length + 1}`,
      source_os: localOs,
      target_os: localOs === "mac_os" ? "windows" : "mac_os",
      target_node_id: null,
      modifier_swap: defaultSwap(),
      shortcut_rules: [],
      scroll_invert: false,
    };
    setDraft({ ...draft, profiles: [...draft.profiles, next] });
    setSelectedId(next.id);
    toast("已新建方案，保存后写入映射矩阵", "info");
  };

  const addOverride = (nodeId: string) => {
    if (!draft || !nodeId) return;
    const node = snapshot?.nodes.find((item) => item.node_id === nodeId);
    if (!node) return;
    const next: RemapProfile = {
      id: uid("profile"),
      name: `${node.name} 覆写`,
      source_os: localOs,
      target_os: node.os,
      target_node_id: node.node_id,
      modifier_swap: defaultSwap(),
      shortcut_rules: [],
      scroll_invert: node.scroll_invert,
    };
    setDraft({ ...draft, profiles: [...draft.profiles, next] });
    setSelectedId(next.id);
    setSelectedNodeId(node.node_id);
    toast(`已创建 ${node.name} 设备级覆写`, "info");
  };

  const removeProfile = () => {
    if (!draft || !profile) return;
    if (draft.profiles.length <= 1) {
      toast("至少保留一个方案", "error");
      return;
    }
    if (!window.confirm(`删除方案「${profile.name}」？`)) return;
    const remaining = draft.profiles.filter((item) => item.id !== profile.id);
    setDraft({ ...draft, profiles: remaining });
    setSelectedId(remaining[0]?.id ?? null);
  };

  const save = async () => {
    if (!draft) return;
    await execute(() => api.saveKeymapConfig(draft), {
      success: "映射矩阵已保存",
      refreshKeymap: true,
    });
  };

  const upsertRule = (rule: ShortcutRule) => {
    if (!profile) return;
    updateProfile((current) => {
      const exists = current.shortcut_rules.some((item) => item.id === rule.id);
      return {
        ...current,
        shortcut_rules: exists
          ? current.shortcut_rules.map((item) => (item.id === rule.id ? rule : item))
          : [...current.shortcut_rules, rule],
      };
    });
    setRuleEditorOpen(false);
    setEditingRule(null);
    toast("规则已更新，保存后写入矩阵", "info");
  };

  const deleteRule = (ruleId: string) => {
    updateProfile((current) => ({
      ...current,
      shortcut_rules: current.shortcut_rules.filter((item) => item.id !== ruleId),
    }));
  };

  const toggleRule = (ruleId: string, enabled: boolean) => {
    updateProfile((current) => ({
      ...current,
      shortcut_rules: current.shortcut_rules.map((item) =>
        item.id === ruleId ? { ...item, enabled } : item,
      ),
    }));
  };

  const runTest = useCallback(
    async (chord: KeyChord) => {
      setTesting(true);
      try {
        const response = await api.testKeyRemap(
          sourceOs,
          targetOs,
          targetNodeId || null,
          foregroundApp.trim() || null,
          chord,
        );
        setCaptured(chord);
        setResult(response);
      } catch (error) {
        toast(`testKeyRemap 失败：${String(error)}`, "error");
      } finally {
        setTesting(false);
      }
    },
    [sourceOs, targetOs, targetNodeId, foregroundApp, toast],
  );

  useEffect(() => {
    if (!captureActive) return;
    const onKeyDown = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === "Escape" && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey) {
        setCaptureActive(false);
        return;
      }
      const chord = keyboardEventToChord(event);
      if (!chord) return;
      setCaptureActive(false);
      void runTest(chord);
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [captureActive, runTest]);

  if (!draft) {
    return (
      <div className="flex h-full items-center justify-center">
        <p className="text-[11px] text-slate-500">正在读取键位映射…</p>
      </div>
    );
  }

  const changeScope = (value: string) => {
    setScopeNodeId(value);
    if (value) setSelectedNodeId(value);
    const first = draft.profiles.find(
      (item) => !value || item.target_node_id === value || item.target_node_id === null,
    );
    if (first) setSelectedId(first.id);
  };

  return (
    <div className="flex h-full min-h-0 w-full overflow-hidden">
      <aside className="flex w-[200px] shrink-0 flex-col border-r border-hairline bg-sidebar">
        <div className="pane-head">
          <span className="font-medium">方案</span>
          <button type="button" className="icon-btn" onClick={addProfile} title="新建方案">
            <Plus size={12} />
          </button>
        </div>

        <div className="min-h-0 flex-1 overflow-y-auto scroll-thin py-1">
          {visibleProfiles.map((item) => {
            const active = item.id === profile?.id;
            const node = item.target_node_id
              ? snapshot?.nodes.find((candidate) => candidate.node_id === item.target_node_id)
              : null;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setSelectedId(item.id)}
                className={cn(
                  "relative flex w-full flex-col gap-1 px-2.5 py-1.5 text-left",
                  active ? "bg-blue-500/[0.13]" : "hover:bg-white/[0.035]",
                )}
              >
                {active ? <span className="absolute bottom-1 left-0 top-1 w-[2px] rounded-r bg-blue-500" /> : null}
                <span className="flex w-full items-center gap-1.5">
                  <Keyboard size={10} className={active ? "text-blue-400" : "text-slate-600"} />
                  <span className="min-w-0 flex-1 truncate text-[11px] font-medium text-slate-300">{item.name}</span>
                  <span className="mono text-[11px] text-slate-600">{item.shortcut_rules.length}</span>
                </span>
                <span className="mono flex w-full items-center gap-1 pl-[16px] text-[11px] text-slate-600">
                  <span>{osLabel(item.source_os)}</span>
                  <ArrowRight size={7} />
                  <span>{osLabel(item.target_os)}</span>
                  {node ? <span className="native-badge ml-auto h-[13px] px-1 text-[11px]">{node.name}</span> : null}
                </span>
              </button>
            );
          })}
        </div>

        <div className="shrink-0 space-y-1 border-t border-hairline p-1.5">
          <button type="button" className="native-btn native-btn-sm w-full" onClick={addProfile}>
            <Plus size={10} />
            新建方案
          </button>
          <select
            className="native-select h-[24px] text-[11px]"
            value=""
            onChange={(event) => {
              const nodeId = event.target.value;
              if (nodeId) addOverride(nodeId);
            }}
          >
            <option value="">+ 设备覆写…</option>
            {remoteNodes.map((node) => (
              <option key={node.node_id} value={node.node_id}>
                {node.name} · {osLabel(node.os)}
              </option>
            ))}
          </select>
          <div className="mono flex items-center justify-between px-1 text-[11px] text-slate-600">
            <span>{profiles.length} 方案</span>
            <span>{profiles.reduce((sum, item) => sum + item.shortcut_rules.length, 0)} 规则</span>
          </div>
        </div>
      </aside>

      <section className="flex min-w-0 flex-1 flex-col">
        {profile ? (
          <>
            <div className="flex h-[34px] shrink-0 items-center gap-2 border-b border-hairline px-2.5">
              <input
                className="native-input h-[24px] w-[180px] border-transparent bg-transparent px-1 text-[12px] font-semibold focus:border-blue-400/60 focus:bg-black/20"
                value={profile.name}
                onChange={(event) => updateProfile((current) => ({ ...current, name: event.target.value }))}
              />
              <select
                className="native-select h-[24px] w-[92px] text-[11px]"
                value={profile.source_os}
                onChange={(event) =>
                  updateProfile((current) => ({ ...current, source_os: event.target.value as OsKind }))
                }
              >
                <option value="mac_os">macOS</option>
                <option value="windows">Windows</option>
                <option value="linux">Linux</option>
              </select>
              <ArrowRight size={9} className="text-slate-600" />
              <select
                className="native-select h-[24px] w-[92px] text-[11px]"
                value={profile.target_os}
                onChange={(event) =>
                  updateProfile((current) => ({ ...current, target_os: event.target.value as OsKind }))
                }
              >
                <option value="mac_os">macOS</option>
                <option value="windows">Windows</option>
                <option value="linux">Linux</option>
              </select>
              <span className="mx-1 h-3.5 w-px bg-white/10" />
              <span className="panel-label text-[11px]">节点</span>
              <select
                className="native-select h-[24px] w-[132px] text-[11px]"
                value={scopeNodeId}
                onChange={(event) => changeScope(event.target.value)}
              >
                <option value="">全部节点</option>
                {snapshot?.nodes.map((node) => (
                  <option key={node.node_id} value={node.node_id}>
                    {node.name}
                  </option>
                ))}
              </select>
              <span className="native-badge">{profile.shortcut_rules.length} 规则</span>
              <button
                type="button"
                className="icon-btn ml-auto hover:text-red-300"
                onClick={removeProfile}
                title="删除方案"
              >
                <Trash2 size={11} />
              </button>
            </div>

            <div className="flex h-[36px] shrink-0 items-center gap-2 border-b border-hairline bg-[#151820] px-2.5">
              <span className="panel-label text-[11px]">修饰键交换</span>
              {MODIFIER_ROLES.map((role) => (
                <div key={role} className="flex items-center gap-1">
                  <span className="native-kbd h-[18px] min-w-[30px] px-1 text-[11px]">{MODIFIER_ROLE_LABEL[role]}</span>
                  <ArrowRight size={8} className="text-slate-600" />
                  <select
                    className="native-select h-[22px] w-[64px] text-[11px]"
                    value={profile.modifier_swap[role]}
                    onChange={(event) => updateModifier(role, event.target.value as RemapProfile["modifier_swap"][typeof role])}
                  >
                    {MODIFIER_ROLES.map((target) => (
                      <option key={target} value={target}>
                        {MODIFIER_ROLE_LABEL[target]}
                      </option>
                    ))}
                  </select>
                </div>
              ))}
              <button
                type="button"
                className="native-btn native-btn-xs"
                onClick={() => updateProfile((current) => ({ ...current, modifier_swap: { ...IDENTITY_SWAP } }))}
                title="重置为恒等映射"
              >
                重置
              </button>
              <div className="ml-auto flex items-center gap-2">
                <span className="text-[11px] text-slate-500">滚轮反转</span>
                <Switch
                  checked={profile.scroll_invert}
                  onChange={(next) => updateProfile((current) => ({ ...current, scroll_invert: next }))}
                  label="方案滚轮反转"
                />
                <span className="mx-1 h-3.5 w-px bg-white/10" />
                {dirty ? (
                  <span className="flex items-center gap-1 text-[11px] text-amber-400">
                    <span className="h-1.5 w-1.5 rounded-full bg-amber-500" />
                    未保存
                  </span>
                ) : null}
                <button type="button" className="native-btn native-btn-sm native-btn-primary" onClick={() => void save()}>
                  <Save size={10} />
                  保存规则
                </button>
              </div>
            </div>

            <div className="flex h-[30px] shrink-0 items-center justify-between border-b border-hairline px-2.5">
              <span className="text-[11px] font-medium text-slate-300">快捷键规则</span>
              <button
                type="button"
                className="native-btn native-btn-xs"
                onClick={() => {
                  setEditingRule(null);
                  setRuleEditorOpen(true);
                }}
              >
                <Plus size={9} />
                添加规则
              </button>
            </div>

            <div className="min-h-0 flex-1 overflow-auto scroll-thin">
              <div className="native-table-head keymap-grid sticky top-0 z-10 h-6 border-b border-hairline bg-[#151820] px-2.5">
                <span>启用</span>
                <span>From · 源组合键</span>
                <span>To · 目标行为</span>
                <span>应用过滤</span>
                <span />
                <span>操作</span>
              </div>
              {profile.shortcut_rules.length === 0 ? (
                <div className="px-4 py-10 text-center">
                  <p className="text-[11px] text-slate-500">该方案还没有例外规则。</p>
                  <button
                    type="button"
                    className="native-btn native-btn-xs mt-2"
                    onClick={() => {
                      setEditingRule(null);
                      setRuleEditorOpen(true);
                    }}
                  >
                    <Plus size={9} />
                    添加第一条
                  </button>
                </div>
              ) : (
                profile.shortcut_rules.map((rule) => (
                  <div
                    key={rule.id}
                    className="keymap-grid border-b border-white/[0.045] px-2.5 py-1 hover:bg-white/[0.025]"
                    style={{ minHeight: 34 }}
                  >
                    <div>
                      <Switch
                        checked={rule.enabled}
                        onChange={(next) => toggleRule(rule.id, next)}
                        label={`${rule.description} 启用`}
                      />
                    </div>
                    <button
                      type="button"
                      className="flex min-w-0 items-center gap-1.5 text-left"
                      onClick={() => {
                        setEditingRule(rule);
                        setRuleEditorOpen(true);
                      }}
                    >
                      <Keycaps chord={rule.from} os={profile.source_os} size="sm" />
                      <span className={cn("truncate text-[11px]", rule.enabled ? "text-slate-400" : "text-slate-600 line-through")}>
                        {rule.description || "未命名"}
                      </span>
                    </button>
                    <div className="flex min-w-0 items-center gap-1">
                      {rule.to.kind === "chord" ? (
                        <Keycaps chord={rule.to.value} os={profile.target_os} accent size="sm" />
                      ) : rule.to.kind === "swallow" ? (
                        <span className="native-badge border-red-400/25 bg-red-500/10 text-red-300">SWALLOW</span>
                      ) : (
                        <span className="native-badge border-cyan-400/25 bg-cyan-500/10 text-cyan-300">PASSTHROUGH</span>
                      )}
                    </div>
                    <button
                      type="button"
                      className="native-badge max-w-full justify-start truncate border-white/[0.07] px-1 text-[11px] text-slate-500"
                      title={rule.app_filter ?? "所有应用"}
                      onClick={() => {
                        setEditingRule(rule);
                        setRuleEditorOpen(true);
                      }}
                    >
                      {rule.app_filter ?? "所有应用"}
                    </button>
                    <span className="mono truncate text-[11px] text-slate-700">{rule.id.slice(-6)}</span>
                    <div className="flex items-center justify-end gap-0.5">
                      <button
                        type="button"
                        className="icon-btn h-5 w-5"
                        onClick={() => {
                          setEditingRule(rule);
                          setRuleEditorOpen(true);
                        }}
                        title="编辑"
                      >
                        <SlidersHorizontal size={9} />
                      </button>
                      <button
                        type="button"
                        className="icon-btn h-5 w-5 hover:text-red-300"
                        onClick={() => deleteRule(rule.id)}
                        title="删除"
                      >
                        <Trash2 size={9} />
                      </button>
                    </div>
                  </div>
                ))
              )}
            </div>

            <div className="flex h-[38px] shrink-0 items-center gap-2 border-t border-hairline bg-[#151820] px-2.5">
              <button
                type="button"
                onClick={() => setCaptureActive(true)}
                className={cn(
                  "flex h-[26px] items-center gap-1.5 rounded-[5px] border px-2 text-[11px] transition",
                  captureActive
                    ? "border-blue-400/60 bg-blue-500/15 text-blue-200"
                    : "border-white/10 bg-black/20 text-slate-400 hover:text-slate-200",
                )}
              >
                {captureActive ? (
                  <Radio size={10} className="animate-pulse text-blue-400" />
                ) : testing ? (
                  <Loader2 size={10} className="spin" />
                ) : (
                  <Keyboard size={10} />
                )}
                {captureActive ? "按下组合键…" : "按键测试"}
              </button>
              <span className="panel-label text-[11px]">IN</span>
              {captured ? <Keycaps chord={captured} os={sourceOs} size="sm" /> : <span className="mono text-[11px] text-slate-600">—</span>}
              <ArrowRight size={9} className="text-slate-600" />
              <span className="panel-label text-[11px]">OUT</span>
              {result?.output.kind === "chord" ? (
                <Keycaps chord={result.output.value} os={targetOs} accent size="sm" />
              ) : result?.output.kind === "swallow" ? (
                <span className="flex items-center gap-1 text-[11px] text-red-300">
                  <X size={9} /> swallowed
                </span>
              ) : result?.output.kind === "passthrough" ? (
                <span className="flex items-center gap-1 text-[11px] text-cyan-300">
                  <Check size={9} /> passthrough
                </span>
              ) : (
                <span className="mono text-[11px] text-slate-600">—</span>
              )}
              {result?.matched_rule_id ? (
                <span className="native-badge h-[14px] border-emerald-500/20 bg-emerald-500/10 px-1 text-[11px] text-emerald-300">
                  RULE
                </span>
              ) : null}
              <div className="ml-auto flex items-center gap-1.5">
                <input
                  className="native-input h-[22px] w-[100px] font-mono text-[11px]"
                  placeholder="前台应用"
                  value={foregroundApp}
                  onChange={(event) => {
                    setForegroundApp(event.target.value);
                    setResult(null);
                  }}
                />
                <select
                  className="native-select h-[22px] w-[104px] text-[11px]"
                  value={targetNodeId}
                  onChange={(event) => {
                    setTargetNodeId(event.target.value);
                    setResult(null);
                  }}
                >
                  <option value="">全局 OS</option>
                  {snapshot?.nodes.map((node) => (
                    <option key={node.node_id} value={node.node_id}>
                      {node.name}
                    </option>
                  ))}
                </select>
              </div>
            </div>
          </>
        ) : (
          <div className="flex flex-1 items-center justify-center text-[11px] text-slate-600">
            当前节点筛选下暂无方案，请新建。
          </div>
        )}
      </section>

      {ruleEditorOpen ? (
        <RuleEditorModal
          initial={editingRule}
          onClose={() => {
            setRuleEditorOpen(false);
            setEditingRule(null);
          }}
          onSave={upsertRule}
        />
      ) : null}
    </div>
  );
}

function RuleEditorModal({
  initial,
  onClose,
  onSave,
}: {
  initial: ShortcutRule | null;
  onClose: () => void;
  onSave: (rule: ShortcutRule) => void;
}) {
  const [rule, setRule] = useState<ShortcutRule>(() => initial ?? defaultRule());

  const setTargetKind = (kind: "chord" | "swallow" | "passthrough") => {
    if (kind === "chord") {
      setRule({
        ...rule,
        to: {
          kind: "chord",
          value: rule.to.kind === "chord" ? rule.to.value : emptyChord("c"),
        },
      });
    } else {
      setRule({ ...rule, to: { kind } });
    }
  };

  return (
    <Modal
      open
      onClose={onClose}
      title={initial ? "编辑快捷键规则" : "添加快捷键规则"}
      subtitle="定义源组合键到目标组合键的精确翻译，可限定前台应用。"
      icon={<SlidersHorizontal size={13} />}
      width="max-w-lg"
      footer={
        <>
          <button type="button" className="native-btn" onClick={onClose}>
            取消
          </button>
          <button
            type="button"
            className="native-btn native-btn-primary"
            onClick={() => onSave({ ...rule, description: rule.description.trim() || "自定义快捷键" })}
          >
            <Check size={11} />
            应用规则
          </button>
        </>
      }
    >
      <div className="space-y-3">
        <label className="block">
          <span className="panel-label mb-1 block">描述</span>
          <input
            className="native-input"
            placeholder="快捷键用途"
            value={rule.description}
            onChange={(event) => setRule({ ...rule, description: event.target.value })}
          />
        </label>

        <div>
          <span className="panel-label mb-1 block">From · 源组合键</span>
          <ChordEditor value={rule.from} onChange={(from) => setRule({ ...rule, from })} />
        </div>

        <div>
          <span className="panel-label mb-1 block">To · 目标行为</span>
          <div className="seg mb-1.5">
            {(
              [
                ["chord", "映射组合键"],
                ["swallow", "吞掉"],
                ["passthrough", "透传"],
              ] as const
            ).map(([kind, label]) => (
              <button
                key={kind}
                type="button"
                className={cn("seg-btn", rule.to.kind === kind && "seg-btn-active")}
                onClick={() => setTargetKind(kind)}
              >
                {label}
              </button>
            ))}
          </div>
          {rule.to.kind === "chord" ? (
            <ChordEditor
              value={rule.to.value}
              onChange={(value) => setRule({ ...rule, to: { kind: "chord", value } })}
            />
          ) : (
            <p className="surface-flat px-2.5 py-2 text-[11px] leading-relaxed text-slate-500">
              {rule.to.kind === "swallow"
                ? "匹配时完全吞掉该组合键，不向目标节点发送任何按键。"
                : "匹配时跳过修饰键交换，将原始组合键原样发送到目标节点。"}
            </p>
          )}
        </div>

        <label className="block">
          <span className="panel-label mb-1 block">App filter · 应用过滤</span>
          <input
            className="native-input mono text-[11px]"
            placeholder="terminal|wezterm|wt.exe"
            value={rule.app_filter ?? ""}
            onChange={(event) =>
              setRule({ ...rule, app_filter: event.target.value.trim() ? event.target.value : null })
            }
          />
          <p className="mt-1 text-[11px] text-slate-600">使用 | 分隔多个子串；留空表示所有应用。</p>
        </label>

        <div className="surface-flat flex items-center justify-between px-2.5 py-1.5">
          <span className="text-[11px] text-slate-400">启用此规则</span>
          <Switch checked={rule.enabled} onChange={(enabled) => setRule({ ...rule, enabled })} label="启用规则" />
        </div>
      </div>
    </Modal>
  );
}
