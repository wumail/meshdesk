import {
  ArrowDownToLine,
  CheckCircle2,
  Copy,
  ExternalLink,
  Loader2,
  RefreshCw,
  RotateCw,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import { RELEASES_URL, type UpdaterSnapshot } from "../lib/updater";
import { copyText, formatBytes, fullTime } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { InlineNotice, Meter, Modal } from "./ui";

export function UpdateModal({
  open,
  onClose,
  updater,
  onCheck,
  onInstall,
  onRelaunch,
}: {
  open: boolean;
  onClose: () => void;
  updater: UpdaterSnapshot;
  onCheck: () => void;
  onInstall: () => void;
  onRelaunch: () => void;
}) {
  const { toast } = useMesh();
  const busy =
    updater.status === "checking" ||
    updater.status === "downloading" ||
    updater.status === "installing";

  return (
    <Modal
      open={open}
      onClose={busy && updater.status !== "checking" ? () => {} : onClose}
      title="软件更新"
      subtitle="通过 Minisign 数字签名校验与 GitHub Releases 增量获取桌面端新版本。"
      icon={
        updater.status === "available" ? (
          <Sparkles size={16} className="text-emerald-400" />
        ) : (
          <ArrowDownToLine size={16} className="text-blue-400" />
        )
      }
      width="max-w-xl"
      footer={
        <>
          <button
            type="button"
            className="native-btn mr-auto"
            onClick={async () => {
              const ok = await copyText(RELEASES_URL);
              toast(ok ? "已复制 GitHub Releases 下载页链接" : "复制失败", ok ? "success" : "error");
            }}
          >
            <ExternalLink size={12} />
            <span>复制发布页链接</span>
          </button>

          {updater.status !== "downloading" && updater.status !== "installing" ? (
            <button
              type="button"
              className="native-btn"
              disabled={updater.status === "checking"}
              onClick={onCheck}
            >
              <RefreshCw size={12} className={updater.status === "checking" ? "spin" : ""} />
              <span>重新检查</span>
            </button>
          ) : null}

          {updater.status === "available" ? (
            <button type="button" className="native-btn native-btn-primary" onClick={onInstall}>
              <ArrowDownToLine size={12} />
              <span>下载并重启更新</span>
            </button>
          ) : updater.status === "ready_to_restart" ? (
            <button type="button" className="native-btn native-btn-primary" onClick={onRelaunch}>
              <RotateCw size={12} />
              <span>立即重启应用</span>
            </button>
          ) : (
            <button
              type="button"
              className="native-btn"
              disabled={updater.status === "downloading" || updater.status === "installing"}
              onClick={onClose}
            >
              关闭
            </button>
          )}
        </>
      }
    >
      <div className="space-y-3">
        {/* Version status card */}
        <div className="inspector-card flex items-center justify-between gap-3">
          <div>
            <div className="panel-label">当前版本</div>
            <div className="mono mt-1 flex items-center gap-2 text-[14px] font-semibold text-slate-100">
              <span>v{updater.currentVersion}</span>
              {updater.latestVersion ? (
                <>
                  <span className="text-[#727a8a]">→</span>
                  <span className="text-emerald-300">v{updater.latestVersion}</span>
                </>
              ) : null}
            </div>
            {updater.checkedAt ? (
              <p className="mono mt-1 text-[11px] text-[#7d8696]">
                上次检查：{fullTime(updater.checkedAt)}
              </p>
            ) : null}
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            {updater.status === "checking" ? (
              <span className="native-badge border-blue-400/30 bg-blue-500/12 text-blue-200">
                <Loader2 size={11} className="spin" />
                正在检查…
              </span>
            ) : updater.status === "available" ? (
              <span className="native-badge border-emerald-500/30 bg-emerald-500/12 text-emerald-300">
                <Sparkles size={11} />
                发现新版本
              </span>
            ) : updater.status === "up_to_date" ? (
              <span className="native-badge border-emerald-500/25 bg-emerald-500/10 text-emerald-300">
                <CheckCircle2 size={11} />
                已是最新
              </span>
            ) : updater.status === "downloading" || updater.status === "installing" ? (
              <span className="native-badge border-blue-400/30 bg-blue-500/12 text-blue-200">
                <Loader2 size={11} className="spin" />
                {updater.status === "installing" ? "正在验证与安装…" : "正在下载…"}
              </span>
            ) : updater.status === "ready_to_restart" ? (
              <span className="native-badge border-emerald-500/30 bg-emerald-500/15 text-emerald-300">
                准备重启
              </span>
            ) : (
              <span className="native-badge">
                <ShieldCheck size={11} className="text-blue-400" />
                Minisign 签名保护
              </span>
            )}
          </div>
        </div>

        {/* Download / install progress */}
        {updater.status === "downloading" ||
        updater.status === "installing" ||
        updater.status === "ready_to_restart" ? (
          <div className="inspector-card space-y-2">
            <div className="flex items-center justify-between text-[12px]">
              <span className="text-slate-200">
                {updater.status === "ready_to_restart"
                  ? "新版本安装包已就绪，重启后生效"
                  : updater.status === "installing"
                    ? "校验签名并替换应用文件…"
                    : "正在下载签名更新包…"}
              </span>
              <span className="mono text-[11.5px] font-medium text-blue-300">
                {updater.progressPct}%
              </span>
            </div>
            <Meter
              value={updater.progressPct}
              tone={updater.status === "ready_to_restart" ? "teal" : "blue"}
              className="h-[5px]"
            />
            <div className="mono flex items-center justify-between text-[11px] text-[#7d8696]">
              <span>
                {formatBytes(updater.downloadedBytes)}
                {updater.totalBytes ? ` / ${formatBytes(updater.totalBytes)}` : ""}
              </span>
              <span className="flex items-center gap-1 text-emerald-300/90">
                <ShieldCheck size={11} />
                SHA & Minisign 校验
              </span>
            </div>
          </div>
        ) : null}

        {/* Release notes */}
        {updater.latestVersion ? (
          <div className="inspector-card space-y-2">
            <div className="flex items-center justify-between">
              <span className="panel-label">版本更新说明</span>
              {updater.pubDate ? (
                <span className="mono text-[11px] text-[#7d8696]">
                  {fullTime(updater.pubDate)}
                </span>
              ) : null}
            </div>
            <pre className="select-text max-h-[200px] overflow-y-auto scroll-thin whitespace-pre-wrap break-words rounded-md border border-white/[0.06] bg-[#0b0d11] p-3 font-mono text-[11.5px] leading-relaxed text-slate-200">
              {updater.notes?.trim() || "包含界面优化、稳定性改进与 bug 修复。"}
            </pre>
          </div>
        ) : null}

        {/* Up-to-date or preview notice */}
        {updater.status === "up_to_date" ? (
          <InlineNotice kind="info">
            {updater.isPreview
              ? `当前正运行在浏览器预览模式（v${updater.currentVersion}）；原生桌面端启动后将自动查询 GitHub Releases 上的 latest.json 进行静默验签更新。`
              : `当前 MeshDesk v${updater.currentVersion} 已是最新版本，后续新版本发布后将自动提示一键升级。`}
          </InlineNotice>
        ) : null}

        {updater.status === "error" && updater.error ? (
          <InlineNotice kind="warn">
            <div className="space-y-1.5">
              <p>{updater.error}</p>
              <button
                type="button"
                className="native-btn native-btn-xs"
                onClick={async () => {
                  const ok = await copyText(updater.error ?? "");
                  toast(ok ? "已复制错误信息" : "复制失败", ok ? "success" : "error");
                }}
              >
                <Copy size={10} />
                <span>复制详情</span>
              </button>
            </div>
          </InlineNotice>
        ) : null}
      </div>
    </Modal>
  );
}
