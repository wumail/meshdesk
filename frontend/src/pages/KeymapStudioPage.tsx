import { useCallback, useEffect, useMemo, useState } from "react";
import {
  ArrowRight,
  Check,
  Keyboard,
  Loader2,
  Pencil,
  Plus,
  Radio,
  RotateCcw,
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
  IDENTITY_SWAP,
  MODIFIER_ROLES,
  MODIFIER_ROLE_LABEL,
  emptyChord,
  keyboardEventToChord,
} from "../lib/keys";
import { cn, osLabel, uid } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { ChordEditor } from "../components/ChordEditor";
import { EmptyState, Keycaps, Modal, Switch } from "../components/ui";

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

  const updateModifier = (
    role: keyof RemapProfile["modifier_swap"],
    target: RemapProfile["modifier_swap"][typeof role],
  ) => {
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
    toast("规则已更新，保存后生效", "info");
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
        toast(`按键测试失败：${String(error)}`, "error");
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
        <p className="text-[12px] text-[#7d8696]">正在读取键位映射矩阵…</p>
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

  const matchedRule =
    result?.matched_rule_id && profile
      ? profile.shortcut_rules.find((item) => item.id === result.matched_rule_id)
      : null;

  return (
    <div className="flex h-full min-h-0 w-full overflow-hidden">
      {/* Left Profiles Sidebar */}
      <aside className="flex w-[228px] shrink-0 flex-col border-r border-hairline bg-sidebar">
        <div className="pane-head">
          <span className="text-[12.5px] font-semibold text-slate-200">映射方案</span>
          <button type="button" className="icon-btn h-6 w-6" onClick={addProfile} title="新建方案">
            <Plus size={13} />
          </button>
        </div>

        <div className="min-h-0 flex-1 space-y-1 overflow-y-auto scroll-thin p-2">
          {profiles.map((item) => {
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
                  "flex w-full flex-col gap-1.5 rounded-lg border px-2.5 py-2 text-left transition",
                  active
                    ? "border-blue-400/35 bg-blue-500/[0.12] shadow-[inset_0_1px_0_rgba(255,255,255,0.06)]"
                    : "border-transparent hover:border-white/[0.06] hover:bg-white/[0.04]",
                )}
              >
                <div className="flex w-full items-center gap-2">
                  <Keyboard size={13} className={active ? "text-blue-400" : "text-[#7d8696]"} />
                  <span
                    className={cn(
                      "min-w-0 flex-1 truncate text-[12px] font-medium",
                      active ? "text-white" : "text-slate-200",
                    )}
                  >
                    {item.name}
                  </span>
                  <span className="native-badge h-[18px] px-1.5 text-[10.5px]">
                    {item.shortcut_rules.length}
                  </span>
                </div>
                <div className="mono flex w-full items-center gap-1.5 pl-[21px] text-[10.5px] text-[#8f97a6]">
                  <span>{osLabel(item.source_os)}</span>
                  <ArrowRight size={10} className="text-[#727a8a]" />
                  <span>{osLabel(item.target_os)}</span>
                  {node ? (
                    <span className="ml-auto truncate rounded bg-white/[0.07] px-1.5 py-0.5 text-[10px] leading-none text-slate-300">
                      {node.name}
                    </span>
                  ) : null}
                </div>
              </button>
            );
          })}
        </div>

        <div className="shrink-0 space-y-2 border-t border-hairline bg-[#11141a] p-2.5">
          <button type="button" className="native-btn native-btn-sm w-full" onClick={addProfile}>
            <Plus size={12} />
            <span>新建方案</span>
          </button>
          <select
            className="native-select h-[28px] text-[11.5px]"
            value=""
            onChange={(event) => {
              const nodeId = event.target.value;
              if (nodeId) addOverride(nodeId);
            }}
          >
            <option value="">+ 添加设备覆写…</option>
            {remoteNodes.map((node) => (
              <option key={node.node_id} value={node.node_id}>
                {node.name} · {osLabel(node.os)}
              </option>
            ))}
          </select>
          <div className="mono flex items-center justify-between px-1 text-[11px] text-[#7d8696]">
            <span>{profiles.length} 套方案</span>
            <span>{profiles.reduce((sum, item) => sum + item.shortcut_rules.length, 0)} 条规则</span>
          </div>
        </div>
      </aside>

      {/* Main Editor */}
      <section className="flex min-w-0 flex-1 flex-col">
        {profile ? (
          <>
            {/* Profile Toolbar */}
            <div className="flex h-[48px] shrink-0 items-center gap-2 border-b border-hairline bg-sidebar px-3.5">
              <input
                className="native-input h-[30px] min-w-[120px] max-w-[180px] flex-1 border-transparent bg-transparent px-1.5 text-[14px] font-semibold text-slate-100 focus:border-blue-400/60 focus:bg-[#0d0f13]"
                value={profile.name}
                onChange={(event) =>
                  updateProfile((current) => ({ ...current, name: event.target.value }))
                }
              />

              <div className="flex shrink-0 items-center gap-1.5">
                <select
                  className="native-select h-[28px] w-[104px] shrink-0"
                  value={profile.source_os}
                  onChange={(event) =>
                    updateProfile((current) => ({
                      ...current,
                      source_os: event.target.value as OsKind,
                    }))
                  }
                >
                  <option value="mac_os">macOS</option>
                  <option value="windows">Windows</option>
                  <option value="linux">Linux</option>
                </select>
                <ArrowRight size={13} className="shrink-0 text-[#727a8a]" />
                <select
                  className="native-select h-[28px] w-[104px] shrink-0"
                  value={profile.target_os}
                  onChange={(event) =>
                    updateProfile((current) => ({
                      ...current,
                      target_os: event.target.value as OsKind,
                    }))
                  }
                >
                  <option value="mac_os">macOS</option>
                  <option value="windows">Windows</option>
                  <option value="linux">Linux</option>
                </select>
              </div>

              <span className="h-4 w-px shrink-0 bg-white/10" />

              <div className="flex shrink-0 items-center gap-1.5">
                <span className="shrink-0 whitespace-nowrap text-[11.5px] text-[#8f97a6]">范围</span>
                <select
                  className="native-select h-[28px] w-[152px] shrink-0"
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
              </div>

              <div className="ml-auto flex shrink-0 items-center gap-1.5">
                {dirty ? (
                  <span className="flex items-center gap-1.5 text-[11.5px] font-medium text-amber-300">
                    <span className="h-1.5 w-1.5 rounded-full bg-amber-400" />
                    未保存
                  </span>
                ) : null}
                <button
                  type="button"
                  className="icon-btn hover:text-red-300"
                  onClick={removeProfile}
                  title="删除当前方案"
                >
                  <Trash2 size={14} />
                </button>
                <button
                  type="button"
                  className={cn("native-btn native-btn-sm", dirty && "native-btn-primary")}
                  onClick={() => void save()}
                >
                  <Save size={12} />
                  <span>保存规则</span>
                </button>
              </div>
            </div>

            {/* Modifier Swap Matrix Card */}
            <div className="border-b border-hairline bg-[#0f1218] p-3">
              <div className="inspector-card space-y-2.5">
                <div className="flex items-center justify-between gap-3">
                  <div className="flex items-center gap-2">
                    <span className="panel-label">修饰键交换矩阵</span>
                    <span className="text-[11.5px] text-[#7d8696]">
                      物理键按下时自动映射为目标系统修饰键
                    </span>
                  </div>
                  <div className="flex items-center gap-3">
                    <div className="flex items-center gap-2">
                      <span className="text-[11.5px] text-[#a3aab8]">滚轮反转</span>
                      <Switch
                        checked={profile.scroll_invert}
                        onChange={(next) =>
                          updateProfile((current) => ({ ...current, scroll_invert: next }))
                        }
                        label="方案滚轮反转"
                      />
                    </div>
                    <span className="h-3.5 w-px bg-white/10" />
                    <button
                      type="button"
                      className="native-btn native-btn-xs"
                      onClick={() =>
                        updateProfile((current) => ({
                          ...current,
                          modifier_swap: { ...IDENTITY_SWAP },
                        }))
                      }
                      title="重置为恒等映射"
                    >
                      <RotateCcw size={11} />
                      <span>重置恒等</span>
                    </button>
                  </div>
                </div>

                <div className="grid grid-cols-2 gap-2.5 lg:grid-cols-4">
                  {MODIFIER_ROLES.map((role) => {
                    const swapped = profile.modifier_swap[role] !== role;
                    return (
                      <div
                        key={role}
                        className={cn(
                          "flex items-center justify-between gap-2 rounded-lg border px-2.5 py-2 transition",
                          swapped
                            ? "border-blue-400/30 bg-blue-500/[0.08]"
                            : "border-white/[0.07] bg-[#11141a]",
                        )}
                      >
                        <span className={cn("native-kbd", swapped && "native-kbd-accent")}>
                          {MODIFIER_ROLE_LABEL[role]}
                        </span>
                        <ArrowRight
                          size={12}
                          className={swapped ? "text-blue-300" : "text-[#727a8a]"}
                        />
                        <select
                          className="native-select h-[26px] w-[84px] text-[11.5px]"
                          value={profile.modifier_swap[role]}
                          onChange={(event) =>
                            updateModifier(
                              role,
                              event.target.value as RemapProfile["modifier_swap"][typeof role],
                            )
                          }
                        >
                          {MODIFIER_ROLES.map((target) => (
                            <option key={target} value={target}>
                              {MODIFIER_ROLE_LABEL[target]}
                            </option>
                          ))}
                        </select>
                      </div>
                    );
                  })}
                </div>
              </div>
            </div>

            {/* Rules Subheader */}
            <div className="flex h-[38px] shrink-0 items-center justify-between border-b border-hairline bg-sidebar px-3.5">
              <div className="flex items-center gap-2">
                <span className="text-[12.5px] font-semibold text-slate-200">快捷键例外规则</span>
                <span className="native-badge">{profile.shortcut_rules.length} 条</span>
              </div>
              <button
                type="button"
                className="native-btn native-btn-sm native-btn-primary"
                onClick={() => {
                  setEditingRule(null);
                  setRuleEditorOpen(true);
                }}
              >
                <Plus size={12} />
                <span>添加规则</span>
              </button>
            </div>

            {/* Rules Table */}
            <div className="min-h-0 flex-1 overflow-auto scroll-thin">
              <div className="native-table-head keymap-grid sticky top-0 z-10 h-8 border-b border-hairline bg-[#13161c] px-3.5">
                <span>启用</span>
                <span>源组合键 · 说明</span>
                <span>目标行为</span>
                <span>应用范围</span>
                <span className="text-right">操作</span>
              </div>

              {profile.shortcut_rules.length === 0 ? (
                <EmptyState
                  icon={<Keyboard size={18} />}
                  title="当前方案暂无快捷键例外规则"
                  description="修饰键交换已自动生效；添加组合键规则可覆盖 Mac ⌘Tab / ⌘Q / 终端 Ctrl+C 等场景。"
                  action={
                    <button
                      type="button"
                      className="native-btn native-btn-sm native-btn-primary"
                      onClick={() => {
                        setEditingRule(null);
                        setRuleEditorOpen(true);
                      }}
                    >
                      <Plus size={12} />
                      <span>添加第一条规则</span>
                    </button>
                  }
                />
              ) : (
                profile.shortcut_rules.map((rule) => (
                  <div
                    key={rule.id}
                    className="group keymap-grid border-b border-white/[0.045] px-3.5 py-2 transition hover:bg-white/[0.03]"
                    style={{ minHeight: 44 }}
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
                      className="flex min-w-0 items-center gap-2.5 text-left"
                      onClick={() => {
                        setEditingRule(rule);
                        setRuleEditorOpen(true);
                      }}
                    >
                      <Keycaps chord={rule.from} os={profile.source_os} size="sm" />
                      <span
                        className={cn(
                          "truncate text-[12px]",
                          rule.enabled ? "text-slate-200" : "text-[#727a8a] line-through",
                        )}
                      >
                        {rule.description || "未命名规则"}
                      </span>
                    </button>

                    <div className="flex min-w-0 items-center gap-1.5">
                      {rule.to.kind === "chord" ? (
                        <Keycaps chord={rule.to.value} os={profile.target_os} accent size="sm" />
                      ) : rule.to.kind === "swallow" ? (
                        <span className="native-badge border-red-400/30 bg-red-500/12 text-red-300">
                          SWALLOW · 拦截
                        </span>
                      ) : (
                        <span className="native-badge border-cyan-400/30 bg-cyan-500/12 text-cyan-300">
                          PASSTHROUGH · 透传
                        </span>
                      )}
                    </div>

                    <div>
                      <button
                        type="button"
                        className="native-badge max-w-full justify-start truncate border-white/[0.08] px-2 text-[#a3aab8] hover:border-white/15 hover:text-slate-200"
                        title={rule.app_filter ?? "所有应用"}
                        onClick={() => {
                          setEditingRule(rule);
                          setRuleEditorOpen(true);
                        }}
                      >
                        {rule.app_filter ?? "全部应用"}
                      </button>
                    </div>

                    <div className="flex items-center justify-end gap-1 opacity-70 transition group-hover:opacity-100">
                      <button
                        type="button"
                        className="icon-btn"
                        onClick={() => {
                          setEditingRule(rule);
                          setRuleEditorOpen(true);
                        }}
                        title="编辑规则"
                      >
                        <Pencil size={13} />
                      </button>
                      <button
                        type="button"
                        className="icon-btn hover:text-red-300"
                        onClick={() => deleteRule(rule.id)}
                        title="删除规则"
                      >
                        <Trash2 size={13} />
                      </button>
                    </div>
                  </div>
                ))
              )}
            </div>

            {/* Live Key Test Dock */}
            <div className="flex h-[52px] shrink-0 items-center gap-3 border-t border-hairline bg-sidebar px-3.5">
              <button
                type="button"
                onClick={() => setCaptureActive(true)}
                className={cn(
                  "native-btn h-[32px] px-3",
                  captureActive
                    ? "border-blue-400/60 bg-blue-500/20 text-blue-100"
                    : "border-white/15 bg-[#1f2430] text-slate-200",
                )}
              >
                {captureActive ? (
                  <Radio size={13} className="animate-pulse text-blue-300" />
                ) : testing ? (
                  <Loader2 size={13} className="spin text-blue-400" />
                ) : (
                  <Keyboard size={13} className="text-blue-400" />
                )}
                <span>{captureActive ? "请按下组合键…" : "按键实时测试"}</span>
              </button>

              <div className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden">
                <span className="panel-label shrink-0">IN</span>
                {captured ? (
                  <Keycaps chord={captured} os={sourceOs} size="sm" />
                ) : (
                  <span className="mono text-[11.5px] text-[#727a8a]">等待输入</span>
                )}
                <ArrowRight size={13} className="shrink-0 text-[#727a8a]" />
                <span className="panel-label shrink-0">OUT</span>
                {result?.output.kind === "chord" ? (
                  <Keycaps chord={result.output.value} os={targetOs} accent size="sm" />
                ) : result?.output.kind === "swallow" ? (
                  <span className="flex items-center gap-1 text-[12px] font-medium text-red-300">
                    <X size={13} /> 已拦截
                  </span>
                ) : result?.output.kind === "passthrough" ? (
                  <span className="flex items-center gap-1 text-[12px] font-medium text-cyan-300">
                    <Check size={13} /> 原样透传
                  </span>
                ) : (
                  <span className="mono text-[11.5px] text-[#727a8a]">—</span>
                )}
                {result?.matched_rule_id ? (
                  <span className="native-badge ml-1 truncate border-emerald-500/25 bg-emerald-500/12 text-emerald-300">
                    命中: {matchedRule?.description || result.matched_rule_id}
                  </span>
                ) : null}
              </div>

              <div className="flex shrink-0 items-center gap-2">
                <input
                  className="native-input mono h-[28px] w-[124px] text-[11.5px]"
                  placeholder="模拟前台应用"
                  value={foregroundApp}
                  onChange={(event) => {
                    setForegroundApp(event.target.value);
                    setResult(null);
                  }}
                />
                <select
                  className="native-select h-[28px] w-[126px] text-[11.5px]"
                  value={targetNodeId}
                  onChange={(event) => {
                    setTargetNodeId(event.target.value);
                    setResult(null);
                  }}
                >
                  <option value="">全局默认</option>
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
          <div className="flex flex-1 items-center justify-center text-[12px] text-[#7d8696]">
            当前节点筛选下暂无方案，请点击左下角新建。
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
      subtitle="定义源组合键到目标组合键的精确映射，并可按前台进程名限定生效范围。"
      icon={<SlidersHorizontal size={15} className="text-blue-400" />}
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
            <Check size={12} />
            <span>应用规则</span>
          </button>
        </>
      }
    >
      <div className="space-y-3.5">
        <label className="block">
          <span className="panel-label mb-1.5 block">规则说明</span>
          <input
            className="native-input"
            placeholder="例如：终端 Ctrl+C 透传"
            value={rule.description}
            onChange={(event) => setRule({ ...rule, description: event.target.value })}
          />
        </label>

        <div>
          <span className="panel-label mb-1.5 block">From · 源组合键</span>
          <ChordEditor value={rule.from} onChange={(from) => setRule({ ...rule, from })} />
        </div>

        <div>
          <span className="panel-label mb-1.5 block">To · 目标行为</span>
          <div className="seg mb-2">
            {(
              [
                ["chord", "映射组合键"],
                ["swallow", "拦截吞掉"],
                ["passthrough", "原样透传"],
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
            <p className="surface-flat px-3 py-2.5 text-[12px] leading-relaxed text-[#8f97a6]">
              {rule.to.kind === "swallow"
                ? "匹配时直接拦截该组合键，不向目标节点注入任何按键事件。"
                : "匹配时跳过全局修饰键交换，将原始物理组合键原样发送到目标节点。"}
            </p>
          )}
        </div>

        <label className="block">
          <span className="panel-label mb-1.5 block">应用进程过滤（可选）</span>
          <input
            className="native-input mono"
            placeholder="terminal|wezterm|wt.exe"
            value={rule.app_filter ?? ""}
            onChange={(event) =>
              setRule({ ...rule, app_filter: event.target.value.trim() ? event.target.value : null })
            }
          />
          <p className="mt-1 text-[11px] text-[#7d8696]">使用 | 分隔多个进程关键字；留空则对所有应用生效。</p>
        </label>

        <div className="surface-flat flex items-center justify-between px-3 py-2">
          <span className="text-[12px] text-slate-200">启用此规则</span>
          <Switch checked={rule.enabled} onChange={(enabled) => setRule({ ...rule, enabled })} label="启用规则" />
        </div>
      </div>
    </Modal>
  );
}
