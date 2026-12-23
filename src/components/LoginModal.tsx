import { useCallback, useEffect, useRef, useState } from "react";
import { ExternalLink, Globe, KeyRound, Loader2, X } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { useAnimatedPresence } from "@/hooks/useAnimatedPresence";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";

export function LoginModal() {
  const { loginModalOpen, closeLoginModal, setAuthenticated } = useAuthStore(
    useShallow((s) => ({
      loginModalOpen: s.loginModalOpen,
      closeLoginModal: s.closeLoginModal,
      setAuthenticated: s.setAuthenticated,
    }))
  );
  const { shouldRender, visible } = useAnimatedPresence(loginModalOpen, 200);
  const [tab, setTab] = useState<"web" | "cookie">("web");

  const [webOpening, setWebOpening] = useState(false);
  const [webPolling, setWebPolling] = useState(false);
  const [webStatus, setWebStatus] = useState<string>(
    "在独立官方页面中完成扫码、短信或密码登录，成功后将自动同步会话"
  );
  const [webError, setWebError] = useState<string | null>(null);
  const pollTimerRef = useRef<number | null>(null);
  const flowIdRef = useRef<number>(0);
  const wasOpenRef = useRef<boolean>(false);
  const pendingCancelRef = useRef<Promise<void> | null>(null);

  const [cookieInput, setCookieInput] = useState("");
  const [cookieError, setCookieError] = useState<string | null>(null);
  const [cookieSubmitting, setCookieSubmitting] = useState(false);

  const enqueueBackendCancel = useCallback((task: () => Promise<unknown>) => {
    const prev = pendingCancelRef.current ?? Promise.resolve();
    const next: Promise<void> = prev
      .catch(() => {})
      .then(() =>
        task().then(
          () => {},
          () => {}
        )
      )
      .finally(() => {
        if (pendingCancelRef.current === next) {
          pendingCancelRef.current = null;
        }
      });
    pendingCancelRef.current = next;
  }, []);

  const stopPolling = useCallback(
    (closeWindow = false, cancelBackendFlow = false) => {
      flowIdRef.current += 1;
      if (pollTimerRef.current !== null) {
        window.clearTimeout(pollTimerRef.current);
        pollTimerRef.current = null;
      }
      setWebOpening(false);
      setWebPolling(false);
      setCookieSubmitting(false);
      if (closeWindow) {
        // authWebLoginClose also invalidates backend AuthCoordinator generation
        enqueueBackendCancel(() => tauriApi.authWebLoginClose());
      } else if (cancelBackendFlow) {
        enqueueBackendCancel(() => tauriApi.authCancelFlow());
      }
    },
    [enqueueBackendCancel]
  );

  const handleOpenWebLogin = useCallback(async () => {
    stopPolling(false);
    const myFlowId = flowIdRef.current;

    setWebOpening(true);
    setWebError(null);
    setWebStatus("正在打开网易云音乐官方登录窗口...");

    const scheduleCheck = () => {
      if (flowIdRef.current !== myFlowId) return;
      pollTimerRef.current = window.setTimeout(async () => {
        if (flowIdRef.current !== myFlowId) return;
        try {
          const res = await tauriApi.authWebLoginCheck();
          if (flowIdRef.current !== myFlowId) return;

          if (res.status === "authenticated" && res.result) {
            setWebPolling(false);
            setWebStatus("登录成功，正在同步账号与曲库...");
            await setAuthenticated(res.result.profile, res.result.persistWarning);
            return;
          }

          if (res.status === "closed") {
            setWebPolling(false);
            setWebStatus("官方登录窗口已关闭，如需登录请重新打开");
            return;
          }

          scheduleCheck();
        } catch (err) {
          if (flowIdRef.current !== myFlowId) return;
          setWebPolling(false);
          setWebError(`读取登录状态失败：${getErrorMessage(err)}`);
        }
      }, 1200);
    };

    try {
      if (pendingCancelRef.current) {
        await pendingCancelRef.current;
        if (flowIdRef.current !== myFlowId) return;
      }
      await tauriApi.authWebLoginOpen();
      if (flowIdRef.current !== myFlowId) return;
      setWebOpening(false);
      setWebPolling(true);
      setWebStatus(
        "请在弹出的官方页面点击右上角「登录」，登录完成后将自动捕获凭证并关闭窗口"
      );
      scheduleCheck();
    } catch (err) {
      if (flowIdRef.current !== myFlowId) return;
      setWebOpening(false);
      setWebPolling(false);
      setWebError(`无法打开官方登录窗口：${getErrorMessage(err)}`);
    }
  }, [setAuthenticated, stopPolling]);

  useEffect(() => {
    if (loginModalOpen) {
      wasOpenRef.current = true;
      return;
    }
    if (wasOpenRef.current) {
      wasOpenRef.current = false;
      stopPolling(true, false);
      setCookieSubmitting(false);
      setWebError(null);
      setCookieError(null);
      setWebStatus(
        "在独立官方页面中完成扫码、短信或密码登录，成功后将自动同步会话"
      );
    }
  }, [loginModalOpen, stopPolling]);

  useEffect(() => {
    return () => {
      if (wasOpenRef.current) {
        wasOpenRef.current = false;
        stopPolling(true, false);
      }
    };
  }, [stopPolling]);

  if (!shouldRender) return null;

  const handleClose = () => {
    closeLoginModal();
  };

  const handleImportCookie = async () => {
    const myFlowId = ++flowIdRef.current;
    setCookieError(null);
    setCookieSubmitting(true);
    try {
      if (pendingCancelRef.current) {
        await pendingCancelRef.current;
        if (flowIdRef.current !== myFlowId) return;
      }
      const { profile, persistWarning } =
        await tauriApi.authImportCookie(cookieInput);
      if (flowIdRef.current !== myFlowId) return;
      setCookieInput("");
      await setAuthenticated(profile, persistWarning);
    } catch (err) {
      if (flowIdRef.current !== myFlowId) return;
      setCookieError(getErrorMessage(err));
    } finally {
      if (flowIdRef.current === myFlowId) {
        setCookieSubmitting(false);
      }
    }
  };

  return (
    <div
      className={`fixed inset-0 z-50 flex items-center justify-center bg-black/75 backdrop-blur-[2px] transition-opacity duration-200 ease-[cubic-bezier(0.22,1,0.36,1)] ${
        visible ? "opacity-100" : "opacity-0 pointer-events-none"
      }`}
    >
      <div
        className={`w-[412px] rounded-modal bg-surface border border-strong shadow-[0_14px_32px_-12px_rgba(0,0,0,0.58)] overflow-hidden transition-all duration-200 ease-[cubic-bezier(0.22,1,0.36,1)] ${
          visible ? "opacity-100 scale-100 translate-y-0" : "opacity-0 scale-[0.975] translate-y-2"
        }`}
      >
        {/* Header */}
        <div className="px-5 py-4 flex items-center justify-between border-b border-hairline select-none">
          <div>
            <div className="font-mono-num text-2xs tracking-[0.14em] uppercase text-ink-muted">
              AUTHENTICATION
            </div>
            <h2 className="mt-0.5 text-[15px] font-semibold text-ink-primary">
              登录网易云音乐
            </h2>
          </div>
          <button
            type="button"
            onClick={handleClose}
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
            onClick={() => setTab("web")}
            className={`flex-1 h-8 rounded-control text-body-sm font-medium flex items-center justify-center gap-1.5 border transition-colors ${
              tab === "web"
                ? "bg-elevated border-strong text-ink-primary"
                : "border-hairline text-ink-secondary hover:text-ink-primary"
            }`}
          >
            <Globe className="w-3.5 h-3.5" />
            <span>官方网页登录</span>
          </button>
          <button
            type="button"
            onClick={() => {
              stopPolling(true);
              setTab("cookie");
            }}
            className={`flex-1 h-8 rounded-control text-body-sm font-medium flex items-center justify-center gap-1.5 border transition-colors ${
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
          {tab === "web" ? (
            <div className="space-y-4">
              <div className="p-4 rounded-cover bg-canvas border border-hairline space-y-2.5">
                <div className="flex items-center gap-2 font-mono-num text-2xs tracking-[0.12em] uppercase text-ink-muted">
                  <span
                    className={`w-1.5 h-1.5 rounded-full ${
                      webPolling ? "bg-signal signal-pulse" : "bg-ink-muted"
                    }`}
                  />
                  <span>
                    {webPolling
                      ? "WAITING FOR OFFICIAL SIGN-IN"
                      : "OFFICIAL MUSIC.163.COM SESSION"}
                  </span>
                </div>
                <p className="text-body text-ink-secondary leading-relaxed select-text">
                  {webStatus}
                </p>
                {webError && (
                  <p className="text-body-sm text-signal select-text">
                    {webError}
                  </p>
                )}
              </div>

              <button
                type="button"
                disabled={webOpening}
                onClick={() => void handleOpenWebLogin()}
                className="w-full h-9 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-45 text-ink-inverse text-body font-semibold flex items-center justify-center gap-2 transition-opacity"
              >
                {webOpening || webPolling ? (
                  <Loader2 className="w-3.5 h-3.5 animate-spin" />
                ) : (
                  <ExternalLink className="w-3.5 h-3.5" />
                )}
                <span>
                  {webOpening
                    ? "正在打开..."
                    : webPolling
                      ? "重新聚焦官方登录窗口"
                      : "打开网易云官方登录窗口"}
                </span>
              </button>

              <p className="text-caption text-ink-muted text-center leading-relaxed">
                无痕隔离官方环境，自动规避第三方扫码风控；凭证仅存于系统原生密钥链
              </p>
            </div>
          ) : (
            <div className="space-y-3">
              <textarea
                value={cookieInput}
                onChange={(e) => setCookieInput(e.target.value)}
                rows={4}
                placeholder="粘贴完整 Cookie 字符串（至少包含 MUSIC_U=...）"
                className="w-full p-2.5 rounded-control bg-canvas border border-hairline focus:border-strong focus:outline-none text-body-sm font-mono-num text-ink-primary placeholder:text-ink-muted resize-none"
              />
              {cookieError && (
                <p className="text-body-sm text-signal select-text">
                  {cookieError}
                </p>
              )}
              <button
                type="button"
                disabled={cookieSubmitting || !cookieInput.trim()}
                onClick={() => void handleImportCookie()}
                className="w-full h-9 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-body font-semibold flex items-center justify-center gap-2 transition-opacity"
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
