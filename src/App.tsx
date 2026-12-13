import { Component, type ErrorInfo, type ReactNode, useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { detectBrowserLanguage, resolveUiLanguage } from "./i18n";
import { AppIcon, SHION_AVATAR } from "./components/AppIcon";
import type { AppSnapshot, EngineSource, ResolvedLanguage } from "./types";
import { MainWorkbench } from "./windows/MainWorkbench";
import { OverlayBar } from "./windows/OverlayBar";
import { SetupWizard } from "./windows/SetupWizard";

interface ErrorBoundaryProps {
  children: ReactNode;
  systemLang: ResolvedLanguage;
}

interface ErrorBoundaryState {
  errorMessage: string | null;
}

class AppErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  state: ErrorBoundaryState = { errorMessage: null };

  static getDerivedStateFromError(error: unknown): ErrorBoundaryState {
    const msg = error instanceof Error ? `${error.name}: ${error.message}` : String(error);
    return { errorMessage: msg || "Unknown UI render error" };
  }

  componentDidCatch(error: unknown, info: ErrorInfo) {
    const stack = info.componentStack ? ` | ${info.componentStack.slice(0, 200)}` : "";
    const msg = error instanceof Error ? `${error.message}${stack}` : String(error);
    void invoke("report_frontend_error", { message: msg }).catch(() => {});
  }

  render() {
    if (!this.state.errorMessage) {
      return this.props.children;
    }

    const isZh = this.props.systemLang === "zh";
    return (
      <BootShellShell
        isZh={isZh}
        title={isZh ? "界面渲染遇到异常" : "UI Render Error"}
        detail={this.state.errorMessage}
        isError
        onRetry={() => window.location.reload()}
      />
    );
  }
}

function BootShellShell({
  isZh,
  title,
  detail,
  isError,
  onRetry,
}: {
  isZh: boolean;
  title: string;
  detail: string;
  isError: boolean;
  onRetry?: () => void;
}) {
  const [copied, setCopied] = useState(false);

  return (
    <div
      className="wx-shell"
      style={{
        flexDirection: "column",
        background: "#f4f8ff",
        color: "#182e50",
      }}
    >
      <div className="wx-titlebar" data-tauri-drag-region>
        <button
          type="button"
          className="wx-win-btn"
          aria-label={isZh ? "最小化" : "Minimize"}
          onClick={() => void invoke("minimize_main_window").catch(() => {})}
        >
          <AppIcon name="minimize" size={13} />
        </button>
        <button
          type="button"
          className="wx-win-btn close"
          aria-label={isZh ? "关闭窗口" : "Close"}
          onClick={() => void invoke("hide_main_window").catch(() => window.close())}
        >
          <AppIcon name="close" size={13} />
        </button>
      </div>

      <div
        data-tauri-drag-region
        style={{
          flex: 1,
          display: "flex",
          flexDirection: "column",
          alignItems: "center",
          justifyContent: "center",
          gap: 12,
          padding: 28,
          textAlign: "center",
        }}
      >
        <img
          src={SHION_AVATAR}
          alt="ShionType"
          style={{
            width: 56,
            height: 56,
            borderRadius: 14,
            boxShadow: "0 8px 22px rgba(35, 95, 199, 0.14)",
          }}
        />
        <div style={{ fontSize: 17, fontWeight: 700 }}>{title}</div>
        <div
          style={{
            maxWidth: 520,
            fontSize: 13,
            lineHeight: 1.55,
            color: isError ? "#b91c1c" : "#576e8d",
            background: isError ? "#fef2f2" : "transparent",
            border: isError ? "1px solid #fecaca" : "none",
            borderRadius: 10,
            padding: isError ? "10px 14px" : 0,
            wordBreak: "break-word",
          }}
        >
          {detail}
        </div>
        {isError && (
          <div style={{ display: "flex", gap: 8, marginTop: 4 }}>
            {onRetry && (
              <button type="button" className="wx-btn primary" onClick={onRetry}>
                {isZh ? "重新加载" : "Reload"}
              </button>
            )}
            <button
              type="button"
              className="wx-btn"
              onClick={() => {
                void navigator.clipboard.writeText(detail).then(() => {
                  setCopied(true);
                  window.setTimeout(() => setCopied(false), 1800);
                });
              }}
            >
              {copied ? (isZh ? "已复制" : "Copied") : isZh ? "复制报错" : "Copy Error"}
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

export function App() {
  const isOverlay = window.location.hash === "#overlay";
  const [snapshot, setSnapshot] = useState<AppSnapshot | null>(null);
  const [bootError, setBootError] = useState<string | null>(null);
  const [manualWizardOpen, setManualWizardOpen] = useState<boolean>(false);
  const [wizardInitialMode, setWizardInitialMode] = useState<EngineSource | undefined>(undefined);
  const [systemLang, setSystemLang] = useState<ResolvedLanguage>(() => detectBrowserLanguage());

  useEffect(() => {
    void invoke<string>("get_system_language")
      .then((lang) => {
        setSystemLang(lang === "zh" ? "zh" : "en");
      })
      .catch(() => {});
  }, []);

  const loadInitialSnapshot = useCallback(async (cancelledRef: { current: boolean }) => {
    setBootError(null);
    let lastErr: unknown = null;
    for (let attempt = 0; attempt < 6; attempt += 1) {
      if (cancelledRef.current) return;
      try {
        const snap = await invoke<AppSnapshot>("get_snapshot");
        if (!cancelledRef.current) {
          setSnapshot(snap);
          setBootError(null);
        }
        return;
      } catch (err) {
        lastErr = err;
        await new Promise((r) => window.setTimeout(r, 350));
      }
    }
    if (!cancelledRef.current) {
      const msg = lastErr instanceof Error ? lastErr.message : String(lastErr || "IPC timeout");
      setBootError(msg);
      void invoke("report_frontend_error", { message: `get_snapshot failed: ${msg}` }).catch(() => {});
    }
  }, []);

  useEffect(() => {
    if (isOverlay) {
      document.documentElement.classList.add("overlay-mode");
      document.body.classList.add("overlay-mode");
      return () => {
        document.documentElement.classList.remove("overlay-mode");
        document.body.classList.remove("overlay-mode");
      };
    }

    document.documentElement.classList.remove("overlay-mode");
    document.body.classList.remove("overlay-mode");

    void invoke("mark_ui_ready").catch(() => {});

    const onWinError = (ev: ErrorEvent) => {
      const msg = ev.message || (ev.error instanceof Error ? ev.error.message : "Window error");
      void invoke("report_frontend_error", { message: msg }).catch(() => {});
    };
    const onUnhandled = (ev: PromiseRejectionEvent) => {
      const msg = ev.reason instanceof Error ? ev.reason.message : String(ev.reason);
      void invoke("report_frontend_error", { message: `unhandledrejection: ${msg}` }).catch(() => {});
    };
    window.addEventListener("error", onWinError);
    window.addEventListener("unhandledrejection", onUnhandled);

    const cancelledRef = { current: false };
    void loadInitialSnapshot(cancelledRef);

    const unlisten = listen<AppSnapshot>("state-changed", (ev) => {
      setSnapshot(ev.payload);
      setBootError(null);
    });

    return () => {
      cancelledRef.current = true;
      window.removeEventListener("error", onWinError);
      window.removeEventListener("unhandledrejection", onUnhandled);
      void unlisten.then((fn) => fn());
    };
  }, [isOverlay, loadInitialSnapshot]);

  useEffect(() => {
    if (isOverlay || !snapshot) return;
    const active = resolveUiLanguage(snapshot.config.ui_language, systemLang);
    document.documentElement.lang = active === "zh" ? "zh-CN" : "en";
  }, [isOverlay, snapshot, systemLang]);

  if (isOverlay) {
    return <OverlayBar />;
  }

  if (!snapshot) {
    const isZh = systemLang === "zh";
    return (
      <BootShellShell
        isZh={isZh}
        title={bootError ? (isZh ? "启动初始化失败" : "Startup Failed") : "ShionType"}
        detail={
          bootError
            ? bootError
            : isZh
              ? "正在连接本地语音引擎与配置中心..."
              : "Connecting to local speech runtime..."
        }
        isError={Boolean(bootError)}
        onRetry={() => void loadInitialSnapshot({ current: false })}
      />
    );
  }

  return (
    <AppErrorBoundary systemLang={systemLang}>
      {snapshot.setup_required || manualWizardOpen ? (
        <SetupWizard
          config={snapshot.config}
          systemLang={systemLang}
          initialMode={wizardInitialMode}
          canReturnToMain={!snapshot.setup_required}
          onCompleted={() => {
            setManualWizardOpen(false);
            setWizardInitialMode(undefined);
            void invoke<AppSnapshot>("get_snapshot").then((s) => setSnapshot(s));
          }}
          onCancelReturn={() => {
            setManualWizardOpen(false);
            setWizardInitialMode(undefined);
          }}
        />
      ) : (
        <MainWorkbench
          systemLang={systemLang}
          onOpenSetupWizard={(mode) => {
            setWizardInitialMode(mode);
            setManualWizardOpen(true);
          }}
        />
      )}
    </AppErrorBoundary>
  );
}

export default App;