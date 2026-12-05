import { useCallback, useEffect, useRef, useState } from "react";
import QRCode from "qrcode";
import { KeyRound, Loader2, QrCode, RefreshCw, X } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";

const MAX_QR_POLL_ERRORS = 5;

export function LoginModal() {
  const { loginModalOpen, closeLoginModal, setAuthenticated } = useAuthStore(
    useShallow((s) => ({
      loginModalOpen: s.loginModalOpen,
      closeLoginModal: s.closeLoginModal,
      setAuthenticated: s.setAuthenticated,
    }))
  );
  const [tab, setTab] = useState<"qr" | "cookie">("qr");

  const [qrDataUrl, setQrDataUrl] = useState<string>("");
  const [qrStatus, setQrStatus] = useState<string>("正在生成二维码...");
  const [qrExpired, setQrExpired] = useState(false);
  const [qrLoading, setQrLoading] = useState(false);
  const pollTimerRef = useRef<number | null>(null);
  const flowIdRef = useRef<number>(0);

  const [cookieInput, setCookieInput] = useState("");
  const [cookieError, setCookieError] = useState<string | null>(null);
  const [cookieSubmitting, setCookieSubmitting] = useState(false);

  const stopPolling = useCallback(() => {
    flowIdRef.current += 1;
    if (pollTimerRef.current !== null) {
      window.clearTimeout(pollTimerRef.current);
      pollTimerRef.current = null;
    }
  }, []);

  const initQrFlow = useCallback(async () => {
    stopPolling();
    const myFlowId = flowIdRef.current;
    let consecutiveErrors = 0;

    setQrLoading(true);
    setQrExpired(false);
    setQrStatus("正在生成二维码...");

    const scheduleNextPoll = (key: string) => {
      if (flowIdRef.current !== myFlowId) return;
      pollTimerRef.current = window.setTimeout(async () => {
        if (flowIdRef.current !== myFlowId) return;
        try {
          const res = await tauriApi.authQrCheck(key);
          if (flowIdRef.current !== myFlowId) return;
          consecutiveErrors = 0;

          if (res.code === 800) {
            setQrExpired(true);
            setQrStatus("二维码已过期，点击刷新");
            return;
          }
          if (res.code === 801) {
            setQrStatus("请使用网易云音乐 App 扫码登录");
            scheduleNextPoll(key);
            return;
          }
          if (res.code === 802) {
            setQrStatus("已扫码，请在手机端确认授权");
            scheduleNextPoll(key);
            return;
          }
          if (res.code === 803) {
            setQrStatus("授权成功，正在同步账号与曲库...");
            let profile = res.profile;
            if (!profile) {
              profile = await tauriApi.authGetAccount().catch(() => null);
            }
            if (!profile) {
              await new Promise((r) => window.setTimeout(r, 400));
              profile = await tauriApi.authGetAccount().catch(() => null);
            }
            if (flowIdRef.current !== myFlowId) return;

            if (profile) {
              await setAuthenticated(profile, res.persistWarning);
            } else {
              setQrExpired(true);
              setQrStatus(
                "授权完成但未获取到账号信息，请刷新重试或改用 Cookie 导入"
              );
            }
            return;
          }

          setQrStatus(
            `登录状态异常 (code=${res.code})${res.message ? `：${res.message}` : ""}`
          );
          scheduleNextPoll(key);
        } catch (err) {
          if (flowIdRef.current !== myFlowId) return;
          consecutiveErrors += 1;
          const msg = getErrorMessage(err);
          if (consecutiveErrors >= MAX_QR_POLL_ERRORS) {
            setQrExpired(true);
            setQrStatus(`轮询连续失败：${msg}，请点击刷新重试`);
            return;
          }
          setQrStatus(`轮询状态失败（重试 ${consecutiveErrors}/${MAX_QR_POLL_ERRORS}）：${msg}`);
          scheduleNextPoll(key);
        }
      }, 2000);
    };

    try {
      const { unikey, qrUrl } = await tauriApi.authQrCreate();
      if (flowIdRef.current !== myFlowId) return;
      const dataUrl = await QRCode.toDataURL(qrUrl, {
        width: 200,
        margin: 2,
        color: {
          dark: "#09090b",
          light: "#f5f5f7",
        },
      });
      if (flowIdRef.current !== myFlowId) return;
      setQrDataUrl(dataUrl);
      setQrStatus("请使用网易云音乐 App 扫码登录");
      setQrLoading(false);
      scheduleNextPoll(unikey);
    } catch (err) {
      if (flowIdRef.current !== myFlowId) return;
      setQrLoading(false);
      setQrExpired(true);
      setQrStatus(`获取二维码失败：${getErrorMessage(err)}`);
    }
  }, [setAuthenticated, stopPolling]);

  useEffect(() => {
    if (loginModalOpen && tab === "qr") {
      void initQrFlow();
    } else {
      stopPolling();
    }
    return () => stopPolling();
  }, [loginModalOpen, tab, initQrFlow, stopPolling]);

  if (!loginModalOpen) return null;

  const handleImportCookie = async () => {
    setCookieError(null);
    setCookieSubmitting(true);
    try {
      const { profile, persistWarning } =
        await tauriApi.authImportCookie(cookieInput);
      setCookieInput("");
      await setAuthenticated(profile, persistWarning);
    } catch (err) {
      setCookieError(getErrorMessage(err));
    } finally {
      setCookieSubmitting(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/75">
      <div className="w-[392px] rounded-cover bg-surface border border-strong shadow-2xl overflow-hidden">
        {/* Header */}
        <div className="px-5 py-4 flex items-center justify-between border-b border-hairline select-none">
          <div>
            <div className="font-mono-num text-[10px] tracking-[0.14em] uppercase text-ink-muted">
              AUTHENTICATION
            </div>
            <h2 className="mt-0.5 text-[15px] font-semibold text-ink-primary">
              登录网易云音乐
            </h2>
          </div>
          <button
            type="button"
            onClick={closeLoginModal}
            aria-label="关闭登录弹窗"
            className="w-7 h-7 flex items-center justify-center rounded-control text-ink-secondary hover:text-ink-primary hover:bg-white/[0.05] transition-colors"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        {/* Mode Switcher */}
        <div className="px-5 pt-4 flex gap-2 select-none">
          <button
            type="button"
            onClick={() => setTab("qr")}
            className={`flex-1 h-8 rounded-control text-[12px] font-medium flex items-center justify-center gap-1.5 border transition-colors ${
              tab === "qr"
                ? "bg-elevated border-strong text-ink-primary"
                : "border-hairline text-ink-secondary hover:text-ink-primary"
            }`}
          >
            <QrCode className="w-3.5 h-3.5" />
            <span>扫码登录</span>
          </button>
          <button
            type="button"
            onClick={() => setTab("cookie")}
            className={`flex-1 h-8 rounded-control text-[12px] font-medium flex items-center justify-center gap-1.5 border transition-colors ${
              tab === "cookie"
                ? "bg-elevated border-strong text-ink-primary"
                : "border-hairline text-ink-secondary hover:text-ink-primary"
            }`}
          >
            <KeyRound className="w-3.5 h-3.5" />
            <span>Cookie 导入</span>
          </button>
        </div>

        {/* Body */}
        <div className="p-5">
          {tab === "qr" ? (
            <div className="flex flex-col items-center">
              <div className="relative w-[196px] h-[196px] rounded-cover bg-canvas border border-hairline flex items-center justify-center overflow-hidden">
                {qrLoading ? (
                  <Loader2 className="w-5 h-5 text-ink-secondary animate-spin" />
                ) : qrDataUrl ? (
                  <img
                    src={qrDataUrl}
                    alt="网易云扫码登录"
                    className={`w-full h-full object-contain ${
                      qrExpired ? "opacity-25" : ""
                    }`}
                  />
                ) : null}

                {qrExpired && !qrLoading && (
                  <button
                    type="button"
                    onClick={() => void initQrFlow()}
                    className="absolute inset-0 flex flex-col items-center justify-center gap-1.5 bg-black/65 text-ink-primary text-[12px] hover:bg-black/75 transition-colors"
                  >
                    <RefreshCw className="w-4 h-4" />
                    <span>点击刷新二维码</span>
                  </button>
                )}
              </div>
              <p className="mt-3.5 text-[12px] text-ink-secondary text-center select-text">
                {qrStatus}
              </p>
              <p className="mt-1 text-[11px] text-ink-muted text-center">
                凭证仅存储于系统原生密钥链，不以明文落盘
              </p>
            </div>
          ) : (
            <div className="space-y-3">
              <textarea
                value={cookieInput}
                onChange={(e) => setCookieInput(e.target.value)}
                rows={4}
                placeholder="粘贴完整 Cookie 字符串（至少包含 MUSIC_U=...）"
                className="w-full p-2.5 rounded-control bg-canvas border border-hairline focus:border-strong focus:outline-none text-[12px] font-mono-num text-ink-primary placeholder:text-ink-muted resize-none"
              />
              {cookieError && (
                <p className="text-[12px] text-signal select-text">
                  {cookieError}
                </p>
              )}
              <button
                type="button"
                disabled={cookieSubmitting || !cookieInput.trim()}
                onClick={() => void handleImportCookie()}
                className="w-full h-9 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-[12.5px] font-semibold flex items-center justify-center gap-2 transition-opacity"
              >
                {cookieSubmitting && (
                  <Loader2 className="w-3.5 h-3.5 animate-spin" />
                )}
                <span>验证并登录</span>
              </button>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
