import { useEffect, useRef } from "react";
import { audioEngine } from "@/services/audioEngine";

interface SwissOscilloscopeProps {
  active: boolean;
  className?: string;
}

/**
 * 4K DPR-scaled Swiss Dual-Trace Oscilloscope Ribbon.
 * Draws a razor-sharp 1.55px quadratic-Bezier waveform with a faint previous-frame
 * phosphor trail, subtle 0-axis calibration hairline, cosine edge taper, and
 * Signal Red (#ff3b1f) transient peak bloom on musical hits.
 * Automatically settles to a flat resting hairline and stops rAF (0% idle CPU)
 * when paused, muted, window-hidden, or reduced-motion is enabled.
 */
export function SwissOscilloscope({
  active,
  className = "",
}: SwissOscilloscopeProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const pointCount = 128;
    const rawWave = new Float32Array(pointCount);
    const mainWave = new Float32Array(pointCount);
    const ghostWave = new Float32Array(pointCount);
    const edgeWindow = new Float32Array(pointCount);
    for (let i = 0; i < pointCount; i++) {
      const t = pointCount > 1 ? i / (pointCount - 1) : 0.5;
      edgeWindow[i] = Math.pow(Math.sin(Math.PI * t), 1.45);
    }

    let width = canvas.clientWidth || 480;
    let height = canvas.clientHeight || 28;
    let dpr = Math.min(3, Math.max(1, window.devicePixelRatio || 1));

    const syncCanvasSize = () => {
      const nextW = Math.max(1, Math.round(canvas.clientWidth || width));
      const nextH = Math.max(1, Math.round(canvas.clientHeight || height));
      const nextDpr = Math.min(3, Math.max(1, window.devicePixelRatio || 1));
      if (
        nextW !== width ||
        nextH !== height ||
        nextDpr !== dpr ||
        canvas.width !== Math.round(nextW * nextDpr) ||
        canvas.height !== Math.round(nextH * nextDpr)
      ) {
        width = nextW;
        height = nextH;
        dpr = nextDpr;
        canvas.width = Math.round(width * dpr);
        canvas.height = Math.round(height * dpr);
      }
    };

    const tracePath = (values: Float32Array, midY: number, amp: number) => {
      const stepX = pointCount > 1 ? width / (pointCount - 1) : width;
      ctx.beginPath();
      ctx.moveTo(0, midY + values[0] * amp);
      for (let i = 1; i < pointCount - 1; i++) {
        const x = i * stepX;
        const y = midY + values[i] * amp;
        const nextX = (i + 1) * stepX;
        const nextY = midY + values[i + 1] * amp;
        ctx.quadraticCurveTo(x, y, (x + nextX) * 0.5, (y + nextY) * 0.5);
      }
      ctx.lineTo(width, midY + values[pointCount - 1] * amp);
    };

    const drawFrame = (signalHeat: number, resting: boolean) => {
      syncCanvasSize();
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, width, height);

      const midY = Math.round(height * 0.5) + 0.5;
      const maxAmp = height * 0.44;

      // 1. Subtle 0-axis calibration hairline (always cleanly visible as precision anchor)
      const axisGrad = ctx.createLinearGradient(0, 0, width, 0);
      axisGrad.addColorStop(0, "rgba(255, 255, 255, 0)");
      axisGrad.addColorStop(0.14, resting ? "rgba(245, 245, 247, 0.22)" : "rgba(255, 255, 255, 0.13)");
      axisGrad.addColorStop(0.5, resting ? "rgba(245, 245, 247, 0.30)" : "rgba(255, 255, 255, 0.16)");
      axisGrad.addColorStop(0.86, resting ? "rgba(245, 245, 247, 0.22)" : "rgba(255, 255, 255, 0.13)");
      axisGrad.addColorStop(1, "rgba(255, 255, 255, 0)");

      ctx.save();
      ctx.strokeStyle = axisGrad;
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(0, midY);
      ctx.lineTo(width, midY);
      ctx.stroke();
      ctx.restore();

      if (resting) return;

      // 2. Previous-frame ghost phosphor trail
      const ghostGrad = ctx.createLinearGradient(0, 0, width, 0);
      const ghostColor =
        signalHeat > 0.12
          ? `rgba(255, 59, 31, ${(0.16 + signalHeat * 0.32).toFixed(3)})`
          : "rgba(245, 245, 247, 0.24)";
      ghostGrad.addColorStop(0, "rgba(245, 245, 247, 0)");
      ghostGrad.addColorStop(0.12, ghostColor);
      ghostGrad.addColorStop(0.88, ghostColor);
      ghostGrad.addColorStop(1, "rgba(245, 245, 247, 0)");

      ctx.save();
      ctx.strokeStyle = ghostGrad;
      ctx.lineWidth = 1.15;
      ctx.lineCap = "round";
      ctx.lineJoin = "round";
      tracePath(ghostWave, midY, maxAmp);
      ctx.stroke();
      ctx.restore();

      // 3. Main razor-sharp bright white trace (with Signal Red transient peak bloom)
      const mainGrad = ctx.createLinearGradient(0, 0, width, 0);
      mainGrad.addColorStop(0, "rgba(245, 245, 247, 0)");
      mainGrad.addColorStop(0.08, "rgba(245, 245, 247, 0.88)");
      mainGrad.addColorStop(0.5, "rgba(255, 255, 255, 0.98)");
      mainGrad.addColorStop(0.92, "rgba(245, 245, 247, 0.88)");
      mainGrad.addColorStop(1, "rgba(245, 245, 247, 0)");

      ctx.save();
      ctx.strokeStyle = mainGrad;
      ctx.lineWidth = 1.55;
      ctx.lineCap = "round";
      ctx.lineJoin = "round";
      if (signalHeat > 0.05) {
        ctx.shadowColor = `rgba(255, 59, 31, ${(signalHeat * 0.72).toFixed(3)})`;
        ctx.shadowBlur = 9;
      }
      tracePath(mainWave, midY, maxAmp);
      ctx.stroke();
      ctx.restore();

      // 4. Crisp Signal Red crest accent overlay on strong musical transients
      if (signalHeat > 0.14) {
        const redGrad = ctx.createLinearGradient(0, 0, width, 0);
        const redAlpha = Math.min(0.82, (signalHeat - 0.1) * 0.95);
        redGrad.addColorStop(0, "rgba(255, 59, 31, 0)");
        redGrad.addColorStop(0.24, `rgba(255, 59, 31, ${(redAlpha * 0.65).toFixed(3)})`);
        redGrad.addColorStop(0.5, `rgba(255, 59, 31, ${redAlpha.toFixed(3)})`);
        redGrad.addColorStop(0.76, `rgba(255, 59, 31, ${(redAlpha * 0.65).toFixed(3)})`);
        redGrad.addColorStop(1, "rgba(255, 59, 31, 0)");

        ctx.save();
        ctx.strokeStyle = redGrad;
        ctx.lineWidth = 1.25;
        ctx.lineCap = "round";
        ctx.lineJoin = "round";
        tracePath(mainWave, midY, maxAmp);
        ctx.stroke();
        ctx.restore();
      }
    };

    const reducedMotion =
      typeof window !== "undefined" &&
      typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches;

    let agcPeak = 0.28;
    let avgRms = 0.08;
    let signalHeat = 0;
    let rafId: number | null = null;
    let running = false;

    const resizeObserver =
      typeof ResizeObserver !== "undefined"
        ? new ResizeObserver(() => {
            syncCanvasSize();
            if (!running) {
              drawFrame(0, true);
            }
          })
        : null;
    resizeObserver?.observe(canvas);

    if (!active || reducedMotion) {
      audioEngine.setWaveformEnabled?.(false);
      drawFrame(0, true);
      return () => {
        resizeObserver?.disconnect();
      };
    }

    const tick = () => {
      rafId = null;
      if (!running || document.visibilityState !== "visible") return;

      const sample = audioEngine.sampleWaveform?.(rawWave) ?? {
        active: false,
        peak: 0,
        rms: 0,
      };

      if (sample.active) {
        // Gentle Auto-Gain Control keeps both quiet intros and loud drops graceful
        const targetAgc = Math.max(0.14, sample.peak * 1.14);
        agcPeak +=
          targetAgc > agcPeak
            ? (targetAgc - agcPeak) * 0.28
            : (targetAgc - agcPeak) * 0.025;

        // Detect crisp transient bursts (kicks, snares, chord attacks) for Signal Red bloom
        const rmsJump = sample.rms - avgRms;
        avgRms += (sample.rms - avgRms) * 0.07;
        const burst =
          sample.peak > 0.36 || rmsJump > 0.035
            ? Math.min(1, Math.max((sample.peak - 0.26) * 1.7, rmsJump * 11))
            : 0;
        signalHeat =
          burst > signalHeat
            ? signalHeat + (burst - signalHeat) * 0.48
            : Math.max(0, signalHeat - 0.055);

        const invGain = 1 / agcPeak;
        for (let i = 0; i < pointCount; i++) {
          const normalized = Math.max(-1, Math.min(1, rawWave[i] * invGain));
          const target = normalized * edgeWindow[i];
          const prevMain = mainWave[i];
          const nextMain = prevMain + (target - prevMain) * 0.56;
          mainWave[i] = nextMain;
          ghostWave[i] += (nextMain - ghostWave[i]) * 0.16;
        }
        drawFrame(signalHeat, false);
      } else {
        let maxAbs = 0;
        signalHeat = Math.max(0, signalHeat - 0.08);
        for (let i = 0; i < pointCount; i++) {
          mainWave[i] *= 0.78;
          ghostWave[i] *= 0.78;
          const a = Math.max(Math.abs(mainWave[i]), Math.abs(ghostWave[i]));
          if (a > maxAbs) maxAbs = a;
        }
        if (maxAbs < 0.004 && signalHeat <= 0.01) {
          mainWave.fill(0);
          ghostWave.fill(0);
          drawFrame(0, true);
        } else {
          drawFrame(signalHeat, false);
        }
      }

      rafId = window.requestAnimationFrame(tick);
    };

    const startLoop = () => {
      if (running || document.visibilityState !== "visible") return;
      running = true;
      audioEngine.setWaveformEnabled?.(true);
      rafId = window.requestAnimationFrame(tick);
    };

    const stopLoop = () => {
      running = false;
      audioEngine.setWaveformEnabled?.(false);
      if (rafId !== null) {
        window.cancelAnimationFrame(rafId);
        rafId = null;
      }
    };

    const onVisibilityChange = () => {
      if (document.visibilityState === "visible") {
        startLoop();
      } else {
        stopLoop();
        mainWave.fill(0);
        ghostWave.fill(0);
        drawFrame(0, true);
      }
    };

    document.addEventListener("visibilitychange", onVisibilityChange);
    startLoop();

    return () => {
      document.removeEventListener("visibilitychange", onVisibilityChange);
      resizeObserver?.disconnect();
      stopLoop();
    };
  }, [active]);

  return (
    <canvas
      ref={canvasRef}
      aria-hidden="true"
      className={`block w-full h-[28px] shrink-0 select-none ${className}`}
    />
  );
}
