import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { detectBrowserLanguage, resolveUiLanguage } from "./i18n";
import type { AppSnapshot, ResolvedLanguage } from "./types";
import { MainWorkbench } from "./windows/MainWorkbench";
import { OverlayBar } from "./windows/OverlayBar";
import { SetupWizard } from "./windows/SetupWizard";

export function App() {
  const isOverlay = window.location.hash === "#overlay";
  const [snapshot, setSnapshot] = useState<AppSnapshot | null>(null);
  const [manualWizardOpen, setManualWizardOpen] = useState<boolean>(false);
  const [systemLang, setSystemLang] = useState<ResolvedLanguage>(() => detectBrowserLanguage());

  useEffect(() => {
    void invoke<string>("get_system_language")
      .then((lang) => {
        setSystemLang(lang === "zh" ? "zh" : "en");
      })
      .catch(() => {});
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

    void invoke<AppSnapshot>("get_snapshot").then((snap) => {
      setSnapshot(snap);
    });

    const unlisten = listen<AppSnapshot>("state-changed", (ev) => {
      setSnapshot(ev.payload);
    });

    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [isOverlay]);

  useEffect(() => {
    if (isOverlay || !snapshot) return;
    const active = resolveUiLanguage(snapshot.config.ui_language, systemLang);
    document.documentElement.lang = active === "zh" ? "zh-CN" : "en";
  }, [isOverlay, snapshot, systemLang]);

  if (isOverlay) {
    return <OverlayBar />;
  }

  if (!snapshot) {
    return null;
  }

  if (snapshot.setup_required || manualWizardOpen) {
    return (
      <SetupWizard
        config={snapshot.config}
        systemLang={systemLang}
        canReturnToMain={!snapshot.setup_required}
        onCompleted={() => {
          setManualWizardOpen(false);
          void invoke<AppSnapshot>("get_snapshot").then((s) => setSnapshot(s));
        }}
        onCancelReturn={() => setManualWizardOpen(false)}
      />
    );
  }

  return (
    <MainWorkbench
      systemLang={systemLang}
      onOpenSetupWizard={() => setManualWizardOpen(true)}
    />
  );
}

export default App;
