import { useCallback, useEffect, useRef, useState } from "react";
import { ipc } from "../services/ipc";
import type { AppMessages } from "../i18n";
import type { VaultStatus } from "../types";
import { AppIcon, type ShionPoseKey } from "./AppIcon";
import { ShionSprite } from "./ShionSprite";

export type PinModalMode = "setup" | "unlock" | "change";

interface PinVaultModalProps {
  open: boolean;
  mode: PinModalMode;
  vaultStatus: VaultStatus | null;
  copy: AppMessages["workbench"]["vault"];
  onClose: () => void;
  onSuccess: (status: VaultStatus) => void;
  onWiped?: (status: VaultStatus) => void;
}

const PIN_LENGTH = 6;

function normalizeChar(ch: string): string {
  const upper = ch.toUpperCase();
  return /^[0-9A-Z]$/.test(upper) ? upper : "";
}

function normalizePinString(raw: string): string[] {
  const chars: string[] = [];
  for (const ch of raw) {
    const n = normalizeChar(ch);
    if (n) {
      chars.push(n);
      if (chars.length >= PIN_LENGTH) break;
    }
  }
  while (chars.length < PIN_LENGTH) chars.push("");
  return chars;
}

interface PinBoxesProps {
  value: string[];
  masked: boolean;
  hasError: boolean;
  autoFocusFirst?: boolean;
  disabled?: boolean;
  onChange: (next: string[]) => void;
  onSubmitReady?: (code: string) => void;
}

function PinBoxes({
  value,
  masked,
  hasError,
  autoFocusFirst,
  disabled,
  onChange,
  onSubmitReady,
}: PinBoxesProps) {
  const inputRefs = useRef<Array<HTMLInputElement | null>>([]);

  useEffect(() => {
    if (autoFocusFirst) {
      const t = window.setTimeout(() => {
        inputRefs.current[0]?.focus();
      }, 40);
      return () => window.clearTimeout(t);
    }
  }, [autoFocusFirst]);

  const handleCellChange = (idx: number, raw: string) => {
    if (disabled) return;
    const trimmed = raw.trim();
    if (trimmed.length > 1) {
      const pasted = normalizePinString(trimmed);
      onChange(pasted);
      const joined = pasted.join("");
      const firstEmpty = pasted.findIndex((c) => !c);
      const focusIdx = firstEmpty === -1 ? PIN_LENGTH - 1 : firstEmpty;
      inputRefs.current[focusIdx]?.focus();
      if (joined.length === PIN_LENGTH && onSubmitReady) {
        onSubmitReady(joined);
      }
      return;
    }

    const ch = normalizeChar(trimmed);
    const next = [...value];
    next[idx] = ch;
    onChange(next);
    if (ch && idx < PIN_LENGTH - 1) {
      inputRefs.current[idx + 1]?.focus();
    }
    const joined = next.join("");
    if (ch && idx === PIN_LENGTH - 1 && joined.length === PIN_LENGTH && onSubmitReady) {
      onSubmitReady(joined);
    }
  };

  const handleKeyDown = (idx: number, e: React.KeyboardEvent<HTMLInputElement>) => {
    if (disabled) return;
    if (e.key === "Backspace") {
      if (value[idx]) {
        const next = [...value];
        next[idx] = "";
        onChange(next);
        e.preventDefault();
      } else if (idx > 0) {
        const next = [...value];
        next[idx - 1] = "";
        onChange(next);
        inputRefs.current[idx - 1]?.focus();
        e.preventDefault();
      }
    } else if (e.key === "ArrowLeft" && idx > 0) {
      inputRefs.current[idx - 1]?.focus();
      e.preventDefault();
    } else if (e.key === "ArrowRight" && idx < PIN_LENGTH - 1) {
      inputRefs.current[idx + 1]?.focus();
      e.preventDefault();
    } else if (e.key === "Enter") {
      const joined = value.join("");
      if (joined.length === PIN_LENGTH && onSubmitReady) {
        onSubmitReady(joined);
      }
    }
  };

  return (
    <div
      className={`pin-cells-row ${hasError ? "shake" : ""}`}
      onPaste={(e) => {
        if (disabled) return;
        const text = e.clipboardData.getData("text");
        const clean = text.replace(/[^0-9a-zA-Z]/g, "").slice(0, PIN_LENGTH);
        if (clean.length > 0) {
          e.preventDefault();
          const pasted = normalizePinString(clean);
          onChange(pasted);
          const focusIdx = Math.min(PIN_LENGTH - 1, clean.length);
          inputRefs.current[focusIdx]?.focus();
          const joined = pasted.join("");
          if (joined.length === PIN_LENGTH && onSubmitReady) {
            onSubmitReady(joined);
          }
        }
      }}
    >
      {Array.from({ length: PIN_LENGTH }).map((_, idx) => (
        <input
          key={idx}
          ref={(el) => {
            inputRefs.current[idx] = el;
          }}
          type={masked ? "password" : "text"}
          inputMode="text"
          autoComplete="off"
          maxLength={PIN_LENGTH}
          disabled={disabled}
          className={`pin-cell ${value[idx] ? "filled" : ""}`}
          value={value[idx] ?? ""}
          aria-label={`PIN-${idx + 1}`}
          onChange={(e) => handleCellChange(idx, e.target.value)}
          onKeyDown={(e) => handleKeyDown(idx, e)}
          onFocus={(e) => e.currentTarget.select()}
        />
      ))}
    </div>
  );
}

export function PinVaultModal({
  open,
  mode,
  vaultStatus,
  copy,
  onClose,
  onSuccess,
  onWiped,
}: PinVaultModalProps) {
  const [step, setStep] = useState<1 | 2 | 3>(1);
  const [cellsA, setCellsA] = useState<string[]>(Array(PIN_LENGTH).fill(""));
  const [cellsB, setCellsB] = useState<string[]>(Array(PIN_LENGTH).fill(""));
  const [cellsOld, setCellsOld] = useState<string[]>(Array(PIN_LENGTH).fill(""));
  const [masked, setMasked] = useState<boolean>(true);
  const [errorMsg, setErrorMsg] = useState<string>("");
  const [shakeTick, setShakeTick] = useState<number>(0);
  const [busy, setBusy] = useState<boolean>(false);
  const [confirmWipe, setConfirmWipe] = useState<boolean>(false);
  const [cooldownSec, setCooldownSec] = useState<number>(0);
  const [recentErrorPose, setRecentErrorPose] = useState<boolean>(false);
  const errorPoseTimerRef = useRef<number | null>(null);

  useEffect(() => {
    if (!open) return;
    setStep(1);
    setCellsA(Array(PIN_LENGTH).fill(""));
    setCellsB(Array(PIN_LENGTH).fill(""));
    setCellsOld(Array(PIN_LENGTH).fill(""));
    setErrorMsg("");
    setShakeTick(0);
    setBusy(false);
    setConfirmWipe(false);
    setCooldownSec(vaultStatus?.locked_out_sec ?? 0);
  }, [open, mode, vaultStatus?.locked_out_sec]);

  useEffect(() => {
    return () => {
      if (errorPoseTimerRef.current !== null) {
        window.clearTimeout(errorPoseTimerRef.current);
        errorPoseTimerRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    if (!open || cooldownSec <= 0) return;
    const t = window.setInterval(() => {
      setCooldownSec((prev) => (prev <= 1 ? 0 : prev - 1));
    }, 1000);
    return () => window.clearInterval(t);
  }, [open, cooldownSec]);

  const triggerError = useCallback((msg: string) => {
    setErrorMsg(msg);
    setShakeTick((n) => n + 1);
    setRecentErrorPose(true);
    if (errorPoseTimerRef.current !== null) {
      window.clearTimeout(errorPoseTimerRef.current);
    }
    errorPoseTimerRef.current = window.setTimeout(() => {
      setRecentErrorPose(false);
      errorPoseTimerRef.current = null;
    }, 950);
  }, []);

  const validateClientPin = useCallback(
    (code: string): boolean => {
      if (code.length !== PIN_LENGTH) {
        triggerError(copy.pinRuleHint);
        return false;
      }
      if (!/[0-9]/.test(code) || !/[A-Z]/.test(code)) {
        triggerError(copy.pinMixError);
        return false;
      }
      return true;
    },
    [copy.pinMixError, copy.pinRuleHint, triggerError],
  );

  const handleSubmitUnlock = useCallback(
    async (pinOverride?: string) => {
      if (busy || cooldownSec > 0) return;
      const code = pinOverride ?? cellsA.join("");
      if (!validateClientPin(code)) return;
      setBusy(true);
      setErrorMsg("");
      try {
        const st = await ipc.unlockVault(code);
        onSuccess(st);
      } catch (e) {
        const msg = String(e);
        setCellsA(Array(PIN_LENGTH).fill(""));
        triggerError(msg);
        void ipc
          .getVaultStatus()
          .then((st) => {
            if (st.locked_out_sec > 0) setCooldownSec(st.locked_out_sec);
          })
          .catch(() => {});
      } finally {
        setBusy(false);
      }
    },
    [busy, cellsA, cooldownSec, onSuccess, triggerError, validateClientPin],
  );

  const handleNextSetupStep1 = useCallback(
    (pinOverride?: string) => {
      const code = pinOverride ?? cellsA.join("");
      if (!validateClientPin(code)) return;
      setErrorMsg("");
      setCellsB(Array(PIN_LENGTH).fill(""));
      setStep(2);
    },
    [cellsA, validateClientPin],
  );

  const handleSubmitSetupStep2 = useCallback(
    async (confirmOverride?: string) => {
      if (busy) return;
      const pin = cellsA.join("");
      const confirmPin = confirmOverride ?? cellsB.join("");
      if (!validateClientPin(confirmPin)) return;
      if (pin !== confirmPin) {
        setCellsB(Array(PIN_LENGTH).fill(""));
        triggerError(copy.pinMismatch);
        return;
      }
      setBusy(true);
      setErrorMsg("");
      try {
        const st = await ipc.setupVaultPin(pin, confirmPin);
        onSuccess(st);
      } catch (e) {
        triggerError(String(e));
      } finally {
        setBusy(false);
      }
    },
    [busy, cellsA, cellsB, copy.pinMismatch, onSuccess, triggerError, validateClientPin],
  );

  const handleChangeStep = useCallback(
    async (codeOverride?: string) => {
      if (busy || cooldownSec > 0) return;
      if (step === 1) {
        const oldCode = codeOverride ?? cellsOld.join("");
        if (!validateClientPin(oldCode)) return;
        setErrorMsg("");
        setStep(2);
        return;
      }
      if (step === 2) {
        const newCode = codeOverride ?? cellsA.join("");
        if (!validateClientPin(newCode)) return;
        setErrorMsg("");
        setCellsB(Array(PIN_LENGTH).fill(""));
        setStep(3);
        return;
      }
      const oldPin = cellsOld.join("");
      const newPin = cellsA.join("");
      const confirmPin = codeOverride ?? cellsB.join("");
      if (newPin !== confirmPin) {
        setCellsB(Array(PIN_LENGTH).fill(""));
        triggerError(copy.pinMismatch);
        return;
      }
      setBusy(true);
      setErrorMsg("");
      try {
        const st = await ipc.changeVaultPin(oldPin, newPin, confirmPin);
        onSuccess(st);
      } catch (e) {
        const msg = String(e);
        if (msg.includes("原密码")) {
          setCellsOld(Array(PIN_LENGTH).fill(""));
          setStep(1);
        }
        triggerError(msg);
        void ipc
          .getVaultStatus()
          .then((st) => {
            if (st.locked_out_sec > 0) {
              setCooldownSec(st.locked_out_sec);
            }
          })
          .catch(() => {});
      } finally {
        setBusy(false);
      }
    },
    [
      busy,
      cellsA,
      cellsB,
      cellsOld,
      cooldownSec,
      copy.pinMismatch,
      onSuccess,
      step,
      triggerError,
      validateClientPin,
    ],
  );

  const handleWipeReset = async () => {
    if (busy) return;
    setBusy(true);
    try {
      const st = await ipc.resetVaultAndWipe();
      setConfirmWipe(false);
      onWiped?.(st);
    } catch (e) {
      triggerError(String(e));
    } finally {
      setBusy(false);
    }
  };

  if (!open) return null;

  const shionGuardianPoseKey: ShionPoseKey = recentErrorPose
    ? "confused"
    : masked
      ? "peekCover"
      : "peekGap";

  const title =
    mode === "setup"
      ? copy.setupTitle
      : mode === "change"
        ? copy.changePinTitle
        : copy.unlockTitle;

  const subtitle =
    mode === "setup"
      ? step === 1
        ? copy.setupStep1
        : copy.setupStep2
      : mode === "change"
        ? step === 1
          ? copy.changeStepOld
          : step === 2
            ? copy.changeStepNew
            : copy.changeStepConfirm
        : copy.unlockSubtitle;

  return (
    <div className="pin-modal-backdrop" onMouseDown={onClose}>
      <div
        className="pin-modal-card"
        onMouseDown={(e) => e.stopPropagation()}
        key={`${mode}-${step}`}
      >
        <div className="pin-modal-header">
          <div className="pin-modal-guardian" aria-hidden="true">
            <ShionSprite
              pose={shionGuardianPoseKey}
              size={68}
              mirror={false}
              className="pin-modal-guardian-img"
            />
          </div>
          <div className="pin-modal-title-group">
            <h3 className="pin-modal-title" style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
              <AppIcon name="lock" size={16} style={{ color: "var(--accent)" }} />
              {title}
            </h3>
            <p className="pin-modal-subtitle">{subtitle}</p>
          </div>
          <button
            type="button"
            className="wx-btn-icon"
            onClick={() => setMasked((v) => !v)}
            title={masked ? copy.showPin : copy.hidePin}
            aria-label={masked ? copy.showPin : copy.hidePin}
          >
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8">
              <path d="M2 12s3.8-7 10-7 10 7 10 7-3.8 7-10 7-10-7-10-7Z" />
              <circle cx="12" cy="12" r="3" />
              {masked && <line x1="4" y1="20" x2="20" y2="4" strokeLinecap="round" />}
            </svg>
          </button>
        </div>

        <div className="pin-modal-rule">{copy.pinRuleHint}</div>

        {mode === "unlock" && (
          <PinBoxes
            key={`unlock-${shakeTick}`}
            value={cellsA}
            masked={masked}
            hasError={shakeTick > 0 && Boolean(errorMsg)}
            autoFocusFirst
            disabled={busy || cooldownSec > 0}
            onChange={(next) => {
              setErrorMsg("");
              setCellsA(next);
            }}
            onSubmitReady={(code) => void handleSubmitUnlock(code)}
          />
        )}

        {mode === "setup" && step === 1 && (
          <PinBoxes
            key={`setup1-${shakeTick}`}
            value={cellsA}
            masked={masked}
            hasError={shakeTick > 0 && Boolean(errorMsg)}
            autoFocusFirst
            disabled={busy}
            onChange={(next) => {
              setErrorMsg("");
              setCellsA(next);
            }}
            onSubmitReady={(code) => handleNextSetupStep1(code)}
          />
        )}

        {mode === "setup" && step === 2 && (
          <PinBoxes
            key={`setup2-${shakeTick}`}
            value={cellsB}
            masked={masked}
            hasError={shakeTick > 0 && Boolean(errorMsg)}
            autoFocusFirst
            disabled={busy}
            onChange={(next) => {
              setErrorMsg("");
              setCellsB(next);
            }}
            onSubmitReady={(code) => void handleSubmitSetupStep2(code)}
          />
        )}

        {mode === "change" && step === 1 && (
          <PinBoxes
            key={`chg1-${shakeTick}`}
            value={cellsOld}
            masked={masked}
            hasError={shakeTick > 0 && Boolean(errorMsg)}
            autoFocusFirst
            disabled={busy || cooldownSec > 0}
            onChange={(next) => {
              setErrorMsg("");
              setCellsOld(next);
            }}
            onSubmitReady={(code) => void handleChangeStep(code)}
          />
        )}

        {mode === "change" && step === 2 && (
          <PinBoxes
            key={`chg2-${shakeTick}`}
            value={cellsA}
            masked={masked}
            hasError={shakeTick > 0 && Boolean(errorMsg)}
            autoFocusFirst
            disabled={busy || cooldownSec > 0}
            onChange={(next) => {
              setErrorMsg("");
              setCellsA(next);
            }}
            onSubmitReady={(code) => void handleChangeStep(code)}
          />
        )}

        {mode === "change" && step === 3 && (
          <PinBoxes
            key={`chg3-${shakeTick}`}
            value={cellsB}
            masked={masked}
            hasError={shakeTick > 0 && Boolean(errorMsg)}
            autoFocusFirst
            disabled={busy}
            onChange={(next) => {
              setErrorMsg("");
              setCellsB(next);
            }}
            onSubmitReady={(code) => void handleChangeStep(code)}
          />
        )}

        {cooldownSec > 0 ? (
          <div className="pin-modal-error">{copy.lockedOutSec(cooldownSec)}</div>
        ) : (
          errorMsg && <div className="pin-modal-error">{errorMsg}</div>
        )}

        {confirmWipe && mode === "unlock" && (
          <div className="pin-wipe-confirm">
            <p>{copy.resetVaultConfirm}</p>
            <div className="wx-row-actions">
              <button
                type="button"
                className="wx-btn"
                disabled={busy}
                onClick={() => setConfirmWipe(false)}
              >
                {copy.cancelBtn}
              </button>
              <button
                type="button"
                className="wx-btn danger"
                disabled={busy}
                onClick={() => void handleWipeReset()}
              >
                {copy.confirmWipeBtn}
              </button>
            </div>
          </div>
        )}

        <div className="pin-modal-footer">
          <div>
            {mode === "unlock" && !confirmWipe && (
              <button
                type="button"
                className="pin-text-link danger"
                disabled={busy}
                onClick={() => setConfirmWipe(true)}
              >
                {copy.forgotPinBtn}
              </button>
            )}
            {((mode === "setup" && step === 2) || (mode === "change" && step > 1)) && (
              <button
                type="button"
                className="pin-text-link"
                disabled={busy}
                onClick={() => {
                  setErrorMsg("");
                  setStep((s) => (s === 3 ? 2 : 1));
                }}
              >
                {copy.prevStepBtn}
              </button>
            )}
          </div>

          <div className="wx-row-actions">
            <button type="button" className="wx-btn" disabled={busy} onClick={onClose}>
              {copy.cancelBtn}
            </button>
            {mode === "unlock" && (
              <button
                type="button"
                className="wx-btn primary"
                disabled={busy || cooldownSec > 0}
                onClick={() => void handleSubmitUnlock()}
              >
                {copy.unlockBtn}
              </button>
            )}
            {mode === "setup" && (
              <button
                type="button"
                className="wx-btn primary"
                disabled={busy}
                onClick={() =>
                  step === 1 ? handleNextSetupStep1() : void handleSubmitSetupStep2()
                }
              >
                {step === 1 ? copy.nextStepBtn : copy.confirmSetupBtn}
              </button>
            )}
            {mode === "change" && (
              <button
                type="button"
                className="wx-btn primary"
                disabled={busy || cooldownSec > 0}
                onClick={() => void handleChangeStep()}
              >
                {step < 3 ? copy.nextStepBtn : copy.confirmChangeBtn}
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
