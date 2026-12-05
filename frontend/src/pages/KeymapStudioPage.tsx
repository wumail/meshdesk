import { useCallback, useEffect, useMemo, useState } from "react";
import {
  ArrowLeftRight,
  ArrowRight,
  Check,
  ChevronDown,
  Command,
  Keyboard,
  Laptop,
  Pencil,
  Plus,
  Radio,
  RotateCcw,
  Save,
  ScanLine,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  X,
  Zap,
} from "lucide-react";
import type {
  KeyChord,
  KeyRemapTestResult,
  ModifierRole,
  OsKind,
  RemapMatrixConfig,
  RemapProfile,
  ShortcutRule,
} from "../types/mesh";
import { api } from "../lib/ipc";
import {
  EMPTY_MODS,
  IDENTITY_SWAP,
  KEY_GROUPS,
  MODIFIER_ROLES,
  MODIFIER_ROLE_LABEL,
  emptyChord,
  formatChord,
  keyboardEventToChord,
  keyLabel,
} from "../lib/keys";
import { cn, osLabel, uid } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { ChordEditor } from "../components/ChordEditor";
import { Keycaps, Modal, PageHeader, Switch } from "../components/ui";

function defaultSwap(target: OsKind): RemapProfile["modifier_swap"] {
  if (target === "mac_os") return { ctrl: "meta", alt: "alt", shift: "shift", meta: "ctrl" };
  if (target === "windows") return { ctrl: "meta", alt: "alt", shift: "shift", meta: "ctrl" };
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

export function KeymapStudioPage() {
  const { snapshot, keymap, execute, toast } = useMesh();
  const [draft, setDraft] = useState<RemapMatrixConfig | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [ruleEditorOpen, setRuleEditorOpen] = useState(false);
  const [editingRule, setEditingRule] = useState<ShortcutRule | null>(null);
  const [deviceMenuOpen, setDeviceMenuOpen] = useState(false);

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

  const profile = draft?.profiles.find((item) => item.id === selectedId) ?? draft?.profiles[0];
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
    setTargetNodeId(profile.target_node_id ?? "");
    setResult(null);
    setCaptured(null);
  }, [profile?.id]);

  const updateProfile = (updater: (current: RemapProfile) => RemapProfile) => {
    if (!draft || !profile) return;
    setDraft({
      ...draft,
      profiles: draft.profiles.map((item) => (item.id === profile.id ? updater(item) : item)),
    });
  };

  const addProfile = () => {
    if (!draft) return;
    const index = draft.profiles.length + 1;
    const next: RemapProfile = {
      id: uid("profile"),
      name: `自定义规则集 ${index}`,
      source_os: localOs,
      target_os: localOs === "mac_os" ? "windows" : "mac_os",
      target_node_id: null,
      modifier_swap: defaultSwap(localOs === "mac_os" ? "windows" : "mac_os"),
      shortcut_rules: [],
      scroll_invert: false,
    };
    setDraft({ ...draft, profiles: [...draft.profiles, next] });
    setSelectedId(next.id);
    toast("已新建规则集，记得保存映射矩阵", "info");
  };

  const addOverride = (nodeId: string) => {
    if (!draft) return;
    const node = snapshot?.nodes.find((item) => item.node_id === nodeId);
    if (!node) return;
    const next: RemapProfile = {
      id: uid("profile"),
      name: `${node.name} 覆写`,
      source_os: localOs,
      target_os: node.os,
      target_node_id: node.node_id,
      modifier_swap: defaultSwap(node.os),
      shortcut_rules: [],
      scroll_invert: node.scroll_invert,
    };
    setDraft({ ...draft, profiles: [...draft.profiles, next] });
    setSelectedId(next.id);
    setDeviceMenuOpen(false);
    toast(`已创建 ${node.name} 的设备级覆写`, "info");
  };

  const removeProfile = () => {
    if (!draft || !profile) return;
    if (draft.profiles.length <= 1) {
      toast("至少保留一个规则集", "error");
      return;
    }
    if (!window.confirm(`删除规则集「${profile.name}」？`)) return;
    const remaining = draft.profiles.filter((item) => item.id !== profile.id);
    setDraft({ ...draft, profiles: remaining });
    setSelectedId(remaining[0]?.id ?? null);
  };

  const save = async () => {
    if (!draft) return;
    await execute(() => api.saveKeymapConfig(draft), {
      success: "映射矩阵已保存 · save_keymap_config",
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

  const setAppFilter = (ruleId: string, value: string) => {
    updateProfile((current) => ({
      ...current,
      shortcut_rules: current.shortcut_rules.map((item) =>
        item.id === ruleId ? { ...item, app_filter: value.trim() ? value : null } : item,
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
        toast(`test_key_remap 失败：${String(error)}`, "error");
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
      if (
        event.key === "Escape" &&
        !event.ctrlKey &&
        !event.altKey &&
        !event.metaKey &&
        !event.shiftKey
      ) {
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

  if (!draft) return null;

  return (
    <div className="page-enter flex flex-col gap-4">
      <PageHeader
        eyebrow="02 · Matrix Remapper"
        title="键位映射工作室"
        description="按源 / 目标 OS 构建修饰键交换矩阵与快捷键例外规则，实时预览跨平台翻译结果。保存后写入 save_keymap_config。"
        actions={
          <>
            <span
              className={cn(
                "badge h-[26px] px-2.5",
                dirty
                  ? "border-amber-300/25 bg-amber-400/10 text-amber-200"
                  : "border-teal-300/20 bg-teal-400/10 text-teal-200",
              )}
            >
              {dirty ? "UNSAVED CHANGES" : "MATRIX SYNCED"}
            </span>
            <button type="button" className="btn btn-primary" onClick={() => void save()}>
              <Save size={13} />
              保存映射矩阵
            </button>
          </>
        }
      />

      <div className="grid gap-4 xl:grid-cols-[286px_minmax(0,1fr)_356px]">
        <aside className="space-y-3">
          <div className="glass overflow-hidden rounded-2xl">
            <div className="flex items-center justify-between border-b border-white/[0.06] px-3.5 py-3">
              <div>
                <div className="panel-title mb-1">Profiles</div>
                <h3 className="text-[12.5px] font-semibold text-slate-200">映射规则集</h3>
              </div>
              <button type="button" className="btn btn-ghost btn-icon" onClick={addProfile} title="新建规则集">
                <Plus size={14} />
              </button>
            </div>
            <div className="space-y-1.5 p-2">
              {draft.profiles.map((item) => {
                const isActive = item.id === profile?.id;
                const node = item.target_node_id
                  ? snapshot?.nodes.find((candidate) => candidate.node_id === item.target_node_id)
                  : null;
                return (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => setSelectedId(item.id)}
                    className={cn(
                      "w-full rounded-xl border px-3 py-2.5 text-left transition",
                      isActive
                        ? "border-teal-300/25 bg-teal-400/[0.075]"
                        : "border-transparent hover:border-white/[0.08] hover:bg-white/[0.03]",
                    )}
                  >
                    <div className="flex items-center gap-2">
                      <Command
                        size={13}
                        className={isActive ? "text-teal-300" : "text-slate-500"}
                      />
                      <span
                        className={cn(
                          "min-w-0 flex-1 truncate text-[12px] font-medium",
                          isActive ? "text-teal-50" : "text-slate-300",
                        )}
                      >
                        {item.name}
                      </span>
                      <span className="font-mono text-[8.5px] text-slate-600">
                        {item.shortcut_rules.length}
                      </span>
                    </div>
                    <div className="mt-1.5 flex flex-wrap items-center gap-1">
                      <span className="badge h-[17px] border-white/10 px-1.5 text-[8px] text-slate-400">
                        {osLabel(item.source_os)}
                      </span>
                      <ArrowRight size={9} className="text-slate-600" />
                      <span className="badge h-[17px] border-white/10 px-1.5 text-[8px] text-slate-400">
                        {osLabel(item.target_os)}
                      </span>
                      {node ? (
                        <span className="badge h-[17px] border-indigo-300/20 bg-indigo-400/10 px-1.5 text-[8px] text-indigo-200">
                          {node.name}
                        </span>
                      ) : null}
                    </div>
                  </button>
                );
              })}
            </div>
            <div className="relative border-t border-white/[0.06] p-2">
              <button
                type="button"
                className="btn btn-sm w-full justify-between"
                onClick={() => setDeviceMenuOpen((prev) => !prev)}
              >
                <span className="flex items-center gap-1.5">
                  <Laptop size={11} />
                  按单台设备覆写
                </span>
                <ChevronDown size={11} className={cn("transition", deviceMenuOpen && "rotate-180")} />
              </button>
              {deviceMenuOpen ? (
                <div className="absolute left-2 right-2 top-[42px] z-20 overflow-hidden rounded-lg border border-white/[0.1] bg-[#0b1322] p-1 shadow-2xl">
                  {remoteNodes.length === 0 ? (
                    <p className="px-2 py-2 text-[10.5px] text-slate-500">暂无远端设备</p>
                  ) : (
                    remoteNodes.map((node) => (
                      <button
                        key={node.node_id}
                        type="button"
                        className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-[11px] text-slate-300 hover:bg-white/[0.05]"
                        onClick={() => addOverride(node.node_id)}
                      >
                        <Laptop size={11} className="text-slate-500" />
                        <span className="min-w-0 flex-1 truncate">{node.name}</span>
                        <span className="font-mono text-[8px] text-slate-600">{osLabel(node.os)}</span>
                      </button>
                    ))
                  )}
                </div>
              ) : null}
            </div>
          </div>

          <div className="glass rounded-2xl p-3.5">
            <div className="panel-title mb-2">Panic hotkey</div>
            <div className="flex items-center gap-1.5">
              <Keycaps chord={{ key: "escape", mods: { ctrl: true, alt: true, shift: true, meta: false } }} />
            </div>
            <p className="mt-2 text-[10px] leading-relaxed text-slate-500">
              全局紧急释放：立即停止输入转发并回到本机。标签由 Rust 端下发：
              <span className="font-mono text-slate-400"> {draft.panic_hotkey_label}</span>
            </p>
          </div>

          <div className="glass rounded-2xl p-3.5">
            <div className="panel-title mb-2">Matrix stats</div>
            <div className="grid grid-cols-2 gap-2">
              <MiniStat label="Profiles" value={String(draft.profiles.length)} />
              <MiniStat
                label="Rules"
                value={String(draft.profiles.reduce((sum, item) => sum + item.shortcut_rules.length, 0))}
              />
              <MiniStat label="Source" value={osLabel(profile?.source_os ?? "mac_os")} />
              <MiniStat label="Target" value={osLabel(profile?.target_os ?? "windows")} />
            </div>
          </div>
        </aside>

        <main className="min-w-0 space-y-4">
          {profile ? (
            <>
              <section className="glass overflow-hidden rounded-2xl">
                <div className="flex flex-wrap items-center gap-3 border-b border-white/[0.06] px-4 py-3">
                  <div className="flex min-w-0 flex-1 items-center gap-2.5">
                    <div className="flex h-9 w-9 items-center justify-center rounded-xl border border-teal-300/20 bg-teal-400/10 text-teal-200">
                      <Keyboard size={16} />
                    </div>
                    <input
                      className="field h-[34px] max-w-[300px] border-transparent bg-transparent px-1 text-[14px] font-semibold focus:border-teal-300/30 focus:bg-black/20"
                      value={profile.name}
                      onChange={(event) =>
                        updateProfile((current) => ({ ...current, name: event.target.value }))
                      }
                    />
                  </div>
                  <div className="flex items-center gap-2">
                    <select
                      className="field h-[32px] w-[112px] text-[11px]"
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
                    <ArrowRight size={12} className="text-slate-600" />
                    <select
                      className="field h-[32px] w-[112px] text-[11px]"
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
                    <button
                      type="button"
                      className="btn btn-ghost btn-icon text-slate-500 hover:text-rose-200"
                      onClick={removeProfile}
                      title="删除规则集"
                    >
                      <Trash2 size={13} />
                    </button>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-3 border-b border-white/[0.06] px-4 py-2.5">
                  <div className="flex items-center gap-2">
                    <span className="panel-title">Target override</span>
                    <select
                      className="field h-[30px] w-[210px] text-[11px]"
                      value={profile.target_node_id ?? ""}
                      onChange={(event) =>
                        updateProfile((current) => ({
                          ...current,
                          target_node_id: event.target.value || null,
                        }))
                      }
                    >
                      <option value="">全局 · 按 OS 匹配</option>
                      {snapshot?.nodes.map((node) => (
                        <option key={node.node_id} value={node.node_id}>
                          {node.name}
                        </option>
                      ))}
                    </select>
                  </div>
                  <div className="ml-auto flex items-center gap-2">
                    <span className="text-[10.5px] text-slate-400">Scroll invert</span>
                    <Switch
                      checked={profile.scroll_invert}
                      onChange={(next) =>
                        updateProfile((current) => ({ ...current, scroll_invert: next }))
                      }
                      label="Profile scroll invert"
                    />
                  </div>
                </div>

                <div className="p-4">
                  <div className="mb-3 flex items-center justify-between">
                    <div>
                      <div className="panel-title mb-1">Modifier swap matrix</div>
                      <h3 className="text-[13px] font-semibold text-slate-100">修饰键交换矩阵</h3>
                    </div>
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() =>
                        updateProfile((current) => ({ ...current, modifier_swap: { ...IDENTITY_SWAP } }))
                      }
                    >
                      <RotateCcw size={11} />
                      重置恒等映射
                    </button>
                  </div>

                  <div className="rounded-xl border border-white/[0.07] bg-black/20 p-2.5">
                    <div className="grid grid-cols-[74px_24px_minmax(0,1fr)] items-center gap-2 border-b border-white/[0.05] px-1 pb-2">
                      <span className="panel-title text-[8px]">Source</span>
                      <span />
                      <div className="grid grid-cols-4 gap-1">
                        {MODIFIER_ROLES.map((role) => (
                          <span
                            key={role}
                            className="text-center font-mono text-[8.5px] uppercase tracking-[0.12em] text-slate-600"
                          >
                            {MODIFIER_ROLE_LABEL[role]}
                          </span>
                        ))}
                      </div>
                    </div>
                    {MODIFIER_ROLES.map((sourceRole) => {
                      const target = profile.modifier_swap[sourceRole];
                      return (
                        <div
                          key={sourceRole}
                          className="grid grid-cols-[74px_24px_minmax(0,1fr)] items-center gap-2 border-b border-white/[0.035] px-1 py-1.5 last:border-b-0"
                        >
                          <div className="flex items-center gap-1.5">
                            <kbd className="kbd h-[22px] min-w-[46px]">{MODIFIER_ROLE_LABEL[sourceRole]}</kbd>
                          </div>
                          <ArrowRight size={12} className="text-slate-600" />
                          <div className="grid grid-cols-4 gap-1">
                            {MODIFIER_ROLES.map((targetRole) => (
                              <button
                                key={targetRole}
                                type="button"
                                onClick={() =>
                                  updateProfile((current) => ({
                                    ...current,
                                    modifier_swap: {
                                      ...current.modifier_swap,
                                      [sourceRole]: targetRole,
                                    },
                                  }))
                                }
                                className={cn(
                                  "h-[27px] rounded-md border font-mono text-[10px] transition",
                                  target === targetRole
                                    ? "border-teal-300/40 bg-teal-400/15 text-teal-100 shadow-[0_0_16px_-8px_rgba(94,234,212,0.8)]"
                                    : "border-white/[0.07] bg-white/[0.02] text-slate-500 hover:border-white/[0.14] hover:text-slate-300",
                                )}
                              >
                                {MODIFIER_ROLE_LABEL[targetRole]}
                              </button>
                            ))}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                  <div className="mt-2 flex flex-wrap items-center gap-1.5 font-mono text-[9px] text-slate-500">
                    {MODIFIER_ROLES.map((role) => (
                      <span key={role} className="rounded border border-white/[0.07] bg-white/[0.02] px-1.5 py-0.5">
                        {MODIFIER_ROLE_LABEL[role]} → {MODIFIER_ROLE_LABEL[profile.modifier_swap[role]]}
                      </span>
                    ))}
                  </div>
                </div>
              </section>

              <section className="glass overflow-hidden rounded-2xl">
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-white/[0.06] px-4 py-3">
                  <div>
                    <div className="panel-title mb-1">Shortcut exceptions</div>
                    <h3 className="text-[13px] font-semibold text-slate-100">快捷键例外规则</h3>
                  </div>
                  <button
                    type="button"
                    className="btn btn-sm btn-primary"
                    onClick={() => {
                      setEditingRule(null);
                      setRuleEditorOpen(true);
                    }}
                  >
                    <Plus size={11} />
                    添加规则
                  </button>
                </div>

                <div className="hidden grid-cols-[40px_minmax(0,1.2fr)_minmax(0,1fr)_minmax(0,1fr)_150px_58px] gap-2 border-b border-white/[0.05] px-4 py-2 font-mono text-[8px] uppercase tracking-[0.12em] text-slate-600 lg:grid">
                  <span>On</span>
                  <span>Description</span>
                  <span>From</span>
                  <span>To</span>
                  <span>App filter</span>
                  <span />
                </div>

                <div className="divide-y divide-white/[0.04]">
                  {profile.shortcut_rules.length === 0 ? (
                    <div className="px-4 py-8 text-center">
                      <p className="text-[11.5px] text-slate-500">该规则集还没有例外规则。</p>
                      <button
                        type="button"
                        className="btn btn-sm mt-3"
                        onClick={() => {
                          setEditingRule(null);
                          setRuleEditorOpen(true);
                        }}
                      >
                        <Plus size={11} />
                        添加第一条规则
                      </button>
                    </div>
                  ) : (
                    profile.shortcut_rules.map((rule) => (
                      <div
                        key={rule.id}
                        className="grid grid-cols-1 gap-2 px-4 py-2.5 transition hover:bg-white/[0.018] lg:grid-cols-[40px_minmax(0,1.2fr)_minmax(0,1fr)_minmax(0,1fr)_150px_58px] lg:items-center"
                      >
                        <div>
                          <Switch
                            checked={rule.enabled}
                            onChange={(next) => toggleRule(rule.id, next)}
                            label={`${rule.description} enabled`}
                          />
                        </div>
                        <div className="min-w-0">
                          <p
                            className={cn(
                              "truncate text-[11.5px] font-medium",
                              rule.enabled ? "text-slate-200" : "text-slate-500 line-through",
                            )}
                          >
                            {rule.description || "未命名规则"}
                          </p>
                          <p className="mt-0.5 font-mono text-[8px] text-slate-600">{rule.id}</p>
                        </div>
                        <div className="flex items-center gap-1">
                          <Keycaps chord={rule.from} os={profile.source_os} size="sm" />
                        </div>
                        <div className="flex items-center gap-1">
                          {rule.to.kind === "chord" ? (
                            <Keycaps chord={rule.to.value} os={profile.target_os} accent size="sm" />
                          ) : rule.to.kind === "swallow" ? (
                            <span className="badge border-rose-300/20 bg-rose-400/10 text-rose-200">SWALLOW</span>
                          ) : (
                            <span className="badge border-sky-300/20 bg-sky-400/10 text-sky-200">PASSTHROUGH</span>
                          )}
                        </div>
                        <div>
                          <input
                            className="field h-[27px] w-full font-mono text-[9.5px]"
                            placeholder="所有应用"
                            value={rule.app_filter ?? ""}
                            onChange={(event) => setAppFilter(rule.id, event.target.value)}
                          />
                        </div>
                        <div className="flex items-center justify-end gap-1">
                          <button
                            type="button"
                            className="btn btn-ghost btn-icon h-[26px] w-[26px]"
                            onClick={() => {
                              setEditingRule(rule);
                              setRuleEditorOpen(true);
                            }}
                            title="编辑规则"
                          >
                            <Pencil size={11} />
                          </button>
                          <button
                            type="button"
                            className="btn btn-ghost btn-icon h-[26px] w-[26px] hover:text-rose-200"
                            onClick={() => deleteRule(rule.id)}
                            title="删除规则"
                          >
                            <Trash2 size={11} />
                          </button>
                        </div>
                      </div>
                    ))
                  )}
                </div>
              </section>
            </>
          ) : (
            <div className="glass rounded-2xl p-8 text-center text-slate-500">
              暂无规则集，请先新建。
            </div>
          )}
        </main>

        <aside className="min-w-0 space-y-4">
          <section className="glass overflow-hidden rounded-2xl">
            <div className="flex items-center justify-between border-b border-white/[0.06] px-4 py-3">
              <div>
                <div className="panel-title mb-1">Live tester</div>
                <h3 className="flex items-center gap-1.5 text-[13px] font-semibold text-slate-100">
                  <ScanLine size={13} className="text-teal-300" />
                  Key Remap Tester
                </h3>
              </div>
              <span className="badge border-teal-300/20 bg-teal-400/10 text-teal-200">test_key_remap</span>
            </div>

            <div className="space-y-3 p-3.5">
              <div className="grid grid-cols-2 gap-2">
                <label className="block">
                  <span className="panel-title mb-1.5 block text-[8px]">Source OS</span>
                  <select
                    className="field h-[31px] text-[11px]"
                    value={sourceOs}
                    onChange={(event) => {
                      setSourceOs(event.target.value as OsKind);
                      setResult(null);
                    }}
                  >
                    <option value="mac_os">macOS</option>
                    <option value="windows">Windows</option>
                    <option value="linux">Linux</option>
                  </select>
                </label>
                <label className="block">
                  <span className="panel-title mb-1.5 block text-[8px]">Target OS</span>
                  <select
                    className="field h-[31px] text-[11px]"
                    value={targetOs}
                    onChange={(event) => {
                      setTargetOs(event.target.value as OsKind);
                      setResult(null);
                    }}
                  >
                    <option value="mac_os">macOS</option>
                    <option value="windows">Windows</option>
                    <option value="linux">Linux</option>
                  </select>
                </label>
              </div>

              <label className="block">
                <span className="panel-title mb-1.5 block text-[8px]">Target node (optional)</span>
                <select
                  className="field h-[31px] text-[11px]"
                  value={targetNodeId}
                  onChange={(event) => {
                    setTargetNodeId(event.target.value);
                    setResult(null);
                  }}
                >
                  <option value="">全局 · 按 OS 匹配</option>
                  {snapshot?.nodes.map((node) => (
                    <option key={node.node_id} value={node.node_id}>
                      {node.name}
                    </option>
                  ))}
                </select>
              </label>

              <label className="block">
                <span className="panel-title mb-1.5 block text-[8px]">Foreground app</span>
                <input
                  className="field h-[31px] font-mono text-[11px]"
                  placeholder="terminal / wezterm / wt.exe"
                  value={foregroundApp}
                  onChange={(event) => {
                    setForegroundApp(event.target.value);
                    setResult(null);
                  }}
                />
                <div className="mt-1.5 flex flex-wrap gap-1">
                  {["terminal", "wezterm", "wt.exe", "iterm2"].map((app) => (
                    <button
                      key={app}
                      type="button"
                      className="rounded border border-white/[0.07] bg-white/[0.02] px-1.5 py-0.5 font-mono text-[8.5px] text-slate-500 transition hover:text-slate-300"
                      onClick={() => {
                        setForegroundApp(app);
                        setResult(null);
                      }}
                    >
                      {app}
                    </button>
                  ))}
                </div>
              </label>

              <button
                type="button"
                onClick={() => setCaptureActive(true)}
                className={cn(
                  "group relative flex w-full flex-col items-center justify-center rounded-xl border border-dashed px-3 py-5 transition",
                  captureActive
                    ? "border-teal-300/60 bg-teal-400/[0.08]"
                    : "border-white/[0.12] bg-black/20 hover:border-teal-300/30 hover:bg-teal-400/[0.03]",
                )}
              >
                {captureActive ? (
                  <>
                    <Radio size={18} className="animate-pulse text-teal-300" />
                    <span className="mt-2 text-[11.5px] font-medium text-teal-100">请按下任意键组合…</span>
                    <span className="mt-1 font-mono text-[8.5px] uppercase tracking-[0.12em] text-teal-300/60">
                      Esc 取消 · capturing
                    </span>
                  </>
                ) : (
                  <>
                    <Keyboard size={18} className="text-slate-500 transition group-hover:text-teal-300" />
                    <span className="mt-2 text-[11.5px] font-medium text-slate-300">点击后按下键盘组合</span>
                    <span className="mt-1 font-mono text-[8.5px] uppercase tracking-[0.12em] text-slate-600">
                      or pick a preset below
                    </span>
                  </>
                )}
              </button>

              <div className="flex flex-wrap gap-1">
                {[
                  { label: "Cmd+C", chord: { key: "c" as const, mods: { ...EMPTY_MODS, meta: true } } },
                  { label: "Cmd+Tab", chord: { key: "tab" as const, mods: { ...EMPTY_MODS, meta: true } } },
                  { label: "Ctrl+C", chord: { key: "c" as const, mods: { ...EMPTY_MODS, ctrl: true } } },
                  { label: "Alt+Tab", chord: { key: "tab" as const, mods: { ...EMPTY_MODS, alt: true } } },
                ].map((preset) => (
                  <button
                    key={preset.label}
                    type="button"
                    className="btn btn-xs font-mono"
                    disabled={testing}
                    onClick={() => void runTest(preset.chord)}
                  >
                    {preset.label}
                  </button>
                ))}
              </div>

              {dirty ? (
                <p className="rounded-lg border border-amber-300/15 bg-amber-400/[0.05] px-2.5 py-2 text-[9.5px] leading-relaxed text-amber-200/70">
                  测试使用已保存的矩阵；当前有未保存修改，保存后再测试最新规则。
                </p>
              ) : null}
            </div>
          </section>

          <section className="glass overflow-hidden rounded-2xl">
            <div className="border-b border-white/[0.06] px-4 py-3">
              <div className="panel-title mb-1">Translation preview</div>
              <h3 className="text-[13px] font-semibold text-slate-100">实时翻译结果</h3>
            </div>
            <div className="p-3.5">
              {!captured ? (
                <div className="rounded-xl border border-dashed border-white/[0.09] px-3 py-7 text-center">
                  <Sparkles size={16} className="mx-auto text-slate-600" />
                  <p className="mt-2 text-[10.5px] text-slate-500">按下组合键后在这里查看精确翻译。</p>
                </div>
              ) : (
                <div className="space-y-3">
                  <div className="rounded-xl border border-white/[0.07] bg-black/25 p-3">
                    <div className="flex items-center justify-between">
                      <span className="panel-title text-[8px]">Input · {osLabel(sourceOs)}</span>
                      {result?.matched_rule_id ? (
                        <span className="badge border-teal-300/20 bg-teal-400/10 text-[8px] text-teal-200">
                          RULE MATCH
                        </span>
                      ) : (
                        <span className="badge text-[8px]">MATRIX</span>
                      )}
                    </div>
                    <div className="mt-2">
                      <Keycaps chord={captured} os={sourceOs} />
                    </div>
                  </div>
                  <div className="flex items-center justify-center gap-2">
                    <ArrowLeftRight size={14} className="text-teal-300" />
                    <span className="font-mono text-[8.5px] uppercase tracking-[0.14em] text-slate-600">
                      remapped
                    </span>
                  </div>
                  <div className="rounded-xl border border-teal-300/20 bg-teal-400/[0.045] p-3">
                    <div className="flex items-center justify-between">
                      <span className="panel-title text-[8px] text-teal-200/60">Output · {osLabel(targetOs)}</span>
                      {result?.matched_rule_id ? (
                        <span className="font-mono text-[8px] text-slate-500">{result.matched_rule_id}</span>
                      ) : null}
                    </div>
                    <div className="mt-2">
                      {result?.output.kind === "chord" ? (
                        <Keycaps chord={result.output.value} os={targetOs} accent />
                      ) : result?.output.kind === "swallow" ? (
                        <div className="flex items-center gap-2 text-[11.5px] font-medium text-rose-200">
                          <X size={13} />
                          已吞掉 / Swallowed
                        </div>
                      ) : (
                        <div className="flex items-center gap-2 text-[11.5px] font-medium text-sky-200">
                          <Check size={13} />
                          原样透传 / Passthrough
                        </div>
                      )}
                    </div>
                  </div>
                  <div className="space-y-1 font-mono text-[9px] text-slate-500">
                    <div className="flex justify-between gap-2">
                      <span>profile</span>
                      <span className="truncate text-slate-300">{result?.profile_name ?? "—"}</span>
                    </div>
                    <div className="flex justify-between gap-2">
                      <span>source → target</span>
                      <span className="text-slate-300">
                        {osLabel(sourceOs)} → {osLabel(targetOs)}
                      </span>
                    </div>
                    <div className="flex justify-between gap-2">
                      <span>foreground</span>
                      <span className="truncate text-slate-300">{foregroundApp || "—"}</span>
                    </div>
                  </div>
                </div>
              )}
            </div>
          </section>

          <div className="glass rounded-2xl p-3.5">
            <div className="flex items-start gap-2">
              <Zap size={13} className="mt-0.5 shrink-0 text-indigo-300" />
              <p className="text-[10px] leading-relaxed text-slate-500">
                修饰键矩阵先应用，随后按顺序匹配例外规则。`passthrough` 会跳过交换，适合终端
                <span className="font-mono text-slate-400"> Ctrl+C </span>
                等中断信号。
              </p>
            </div>
          </div>
        </aside>
      </div>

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

function MiniStat({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded-lg border border-white/[0.06] bg-white/[0.02] px-2 py-1.5">
      <p className="font-mono text-[7.5px] uppercase tracking-[0.12em] text-slate-600">{label}</p>
      <p className="mt-0.5 truncate text-[11px] font-medium text-slate-200">{value}</p>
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
      title={initial ? "编辑快捷键例外规则" : "添加快捷键例外规则"}
      subtitle="定义源组合键到目标组合键的精确翻译，可限定前台应用进程名。"
      icon={<SlidersHorizontal size={16} />}
      width="max-w-xl"
      footer={
        <>
          <button type="button" className="btn" onClick={onClose}>
            取消
          </button>
          <button
            type="button"
            className="btn btn-primary"
            onClick={() => onSave({ ...rule, description: rule.description.trim() || "自定义快捷键" })}
          >
            <Check size={13} />
            应用规则
          </button>
        </>
      }
    >
      <div className="space-y-3.5">
        <label className="block">
          <span className="panel-title mb-1.5 block">Description</span>
          <input
            className="field"
            placeholder="例如：复制 / Copy"
            value={rule.description}
            onChange={(event) => setRule({ ...rule, description: event.target.value })}
          />
        </label>

        <div>
          <div className="mb-1.5 flex items-center justify-between">
            <span className="panel-title">From chord</span>
            <span className="font-mono text-[8.5px] text-slate-600">{formatChord(rule.from)}</span>
          </div>
          <ChordEditor value={rule.from} onChange={(from) => setRule({ ...rule, from })} />
        </div>

        <div>
          <span className="panel-title mb-1.5 block">Target behavior</span>
          <div className="seg mb-2">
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
            <p className="rounded-lg border border-white/[0.07] bg-black/20 px-3 py-2.5 text-[10.5px] leading-relaxed text-slate-500">
              {rule.to.kind === "swallow"
                ? "匹配时完全吞掉该组合键，不向目标节点发送任何按键。"
                : "匹配时跳过修饰键交换，将原始组合键原样发送到目标节点。"}
            </p>
          )}
        </div>

        <label className="block">
          <span className="panel-title mb-1.5 block">App filter (optional)</span>
          <input
            className="field font-mono text-[11.5px]"
            placeholder="terminal|wezterm|wt.exe"
            value={rule.app_filter ?? ""}
            onChange={(event) =>
              setRule({ ...rule, app_filter: event.target.value.trim() ? event.target.value : null })
            }
          />
          <p className="mt-1.5 text-[9.5px] text-slate-600">
            使用 | 分隔多个子串，匹配目标节点前台应用/进程名；留空表示所有应用。
          </p>
        </label>

        <div className="flex items-center justify-between rounded-lg border border-white/[0.07] bg-white/[0.02] px-3 py-2">
          <div>
            <p className="text-[11px] text-slate-300">启用此规则</p>
            <p className="mt-0.5 font-mono text-[8.5px] text-slate-600">{rule.id}</p>
          </div>
          <Switch
            checked={rule.enabled}
            onChange={(enabled) => setRule({ ...rule, enabled })}
            label="Rule enabled"
          />
        </div>
      </div>
    </Modal>
  );
}
