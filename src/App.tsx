import { Component, type ErrorInfo, type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { ipc, listenEvent } from "./services/ipc";
import { detectBrowserLanguage, getMessages, resolveUiLanguage } from "./i18n";
import { AppIcon, SHION_AVATAR } from "./components/AppIcon";
import type { AppSnapshot, ResolvedLanguage } from "./types";
import { MainWorkbench } from "./windows/MainWorkbench";
import { OverlayBar } from "./windows/OverlayBar";
import { SetupOnboarding } from "./windows/SetupOnboarding";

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
    void ipc.reportFrontendError(msg).catch(() => {});
  }

  render() {
    if (!this.state.errorMessage) {
      return this.props.children;
    }

    const bt = getMessages(this.props.systemLang).boot;
    return (
      <BootShellShell
        systemLang={this.props.systemLang}
        title={bt.renderErrorTitle}
        detail={this.state.errorMessage}
        isError
        onRetry={() => window.location.reload()}
      />
    );
  }
}

function BootShellShell({
  systemLang,
  title,
  detail,
  isError,
  onRetry,
}: {
  systemLang: ResolvedLanguage;
  title: string;
  detail: string;
  isError: boolean;
  onRetry?: () => void;
}) {
  const [copied, setCopied] = useState(false);
  const msg = getMessages(systemLang);
  const bt = msg.boot;

  return (
    <div className="wx-shell wx-boot-shell">
      <div className="wx-titlebar" data-tauri-drag-region>
        <button
          type="button"
          className="wx-win-btn"
          aria-label={msg.onboarding.btnMinimizeAria}
          onClick={() => void ipc.minimizeMainWindow().catch(() => {})}
        >
          <AppIcon name="minimize" size={13} />
        </button>
        <button
          type="button"
          className="wx-win-btn close"
          aria-label={msg.onboarding.btnCloseAria}
          onClick={() => void ipc.hideMainWindow().catch(() => window.close())}
        >
          <AppIcon name="close" size={13} />
        </button>
      </div>

      <div className="wx-boot-center" data-tauri-drag-region>
        <div className="wx-boot-card">
          <img src={SHION_AVATAR} alt="ShionType" className="wx-boot-avatar" />
          <div className="wx-boot-title">{title}</div>
          <div className={`wx-boot-detail ${isError ? "is-error" : ""}`}>{detail}</div>
          {!isError && <div className="wx-boot-spinner" aria-hidden="true" />}
          {isError && (
            <div className="wx-boot-actions">
              {onRetry && (
                <button type="button" className="wx-btn primary" onClick={onRetry}>
                  {bt.btnReload}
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
                {copied ? bt.btnCopied : bt.btnCopyError}
              </button>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

export function App() {
  const isOverlay = window.location.hash === "#overlay";
  const [snapshot, setSnapshot] = useState<AppSnapshot | null>(null);
  const [bootError, setBootError] = useState<string | null>(null);
  const [systemLang, setSystemLang] = useState<ResolvedLanguage>(() => detectBrowserLanguage());
  const [showOnboarding, setShowOnboarding] = useState<boolean>(false);
  const [workbenchInitialTab, setWorkbenchInitialTab] = useState<"voice" | "engine" | undefined>(
    undefined,
  );
  const onboardingDecidedRef = useRef<boolean>(false);

  useEffect(() => {
    void ipc
      .getSystemLanguage()
      .then((lang) => {
        setSystemLang(resolveUiLanguage(lang, detectBrowserLanguage()));
      })
      .catch(() => {});
  }, []);

  const loadInitialSnapshot = useCallback(async (cancelledRef: { current: boolean }) => {
    setBootError(null);
    let lastErr: unknown = null;
    for (let attempt = 0; attempt < 6; attempt += 1) {
      if (cancelledRef.current) return;
      try {
        const snap = await ipc.getSnapshot();
        if (!cancelledRef.current) {
          if (!onboardingDecidedRef.current) {
            onboardingDecidedRef.current = true;
            setShowOnboarding(Boolean(snap.setup_required));
          }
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
      void ipc.reportFrontendError(`get_snapshot failed: ${msg}`).catch(() => {});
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

    void ipc.markUiReady().catch(() => {});

    const onWinError = (ev: ErrorEvent) => {
      const msg = ev.message || (ev.error instanceof Error ? ev.error.message : "Window error");
      void ipc.reportFrontendError(msg).catch(() => {});
    };
    const onUnhandled = (ev: PromiseRejectionEvent) => {
      const msg = ev.reason instanceof Error ? ev.reason.message : String(ev.reason);
      void ipc.reportFrontendError(`unhandledrejection: ${msg}`).catch(() => {});
    };
    window.addEventListener("error", onWinError);
    window.addEventListener("unhandledrejection", onUnhandled);

    const cancelledRef = { current: false };
    void loadInitialSnapshot(cancelledRef);

    const unlisten = listenEvent("state-changed", (payload) => {
      setSnapshot(payload);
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
    document.documentElement.lang = active === "zh" ? "zh-CN" : active;
  }, [isOverlay, snapshot, systemLang]);

  if (isOverlay) {
    return <OverlayBar />;
  }

  if (!snapshot) {
    const bt = getMessages(systemLang).boot;
    return (
      <BootShellShell
        systemLang={systemLang}
        title={bootError ? bt.bootFailedTitle : bt.bootTitle}
        detail={bootError ? bootError : bt.bootConnecting}
        isError={Boolean(bootError)}
        onRetry={() => void loadInitialSnapshot({ current: false })}
      />
    );
  }

  return (
    <AppErrorBoundary systemLang={systemLang}>
      {showOnboarding ? (
        <SetupOnboarding
          snapshot={snapshot}
          systemLang={systemLang}
          onComplete={(targetTab, refreshedSnapshot) => {
            if (refreshedSnapshot) {
              setSnapshot(refreshedSnapshot);
            }
            setWorkbenchInitialTab(targetTab);
            setShowOnboarding(false);
          }}
        />
      ) : (
        <MainWorkbench systemLang={systemLang} initialTab={workbenchInitialTab} />
      )}
    </AppErrorBoundary>
  );
}

export default App;