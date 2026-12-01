import { useCallback, useEffect, useId, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion, AnimatePresence, useReducedMotion } from "framer-motion";
import { brightnessLabel, volumeCommand, volumeLabel, volumePercent } from "./quicksettings";
import type { VolumeState } from "./quicksettings";

export type SysStats = {
  cpuPercent: number;
  memPercent: number;
  memUsedGb: number;
  memTotalGb: number;
  diskPercent: number;
  diskUsedGb: number;
  diskTotalGb: number;
  diskLabel: string;
};

export type QuickState = {
  brightness: number;
  brightnessSupported: boolean;
  dnd: boolean;
  dndSupported: boolean;
};

// ---------------------------------------------------------------------------
// Quick Settings
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// SVG Icons for Quick Settings
// ---------------------------------------------------------------------------

function DndIcon({ active }: { active: boolean }) {
  if (active) {
    return (
      <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
        <path d="M18 8A6 6 0 0 0 6 8c0 7-3 9-3 9h18s-3-2-3-9" />
        <path d="M13.73 21a2 2 0 0 1-3.46 0" />
        <line x1="2" y1="2" x2="22" y2="22" />
      </svg>
    );
  }
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M18 8A6 6 0 0 0 6 8c0 7-3 9-3 9h18s-3-2-3-9" />
      <path d="M13.73 21a2 2 0 0 1-3.46 0" />
    </svg>
  );
}

function LockIcon() {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <rect x="3" y="11" width="18" height="11" rx="2" ry="2" />
      <path d="M7 11V7a5 5 0 0 1 10 0v4" />
    </svg>
  );
}

function PowerIcon() {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M18.36 6.64a9 9 0 1 1-12.73 0" />
      <line x1="12" y1="2" x2="12" y2="12" />
    </svg>
  );
}

function SleepIcon() {
  return (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z" />
    </svg>
  );
}

function HibernateIcon() {
  return (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z" />
      <path d="M16 6h4l-4 4h4" />
    </svg>
  );
}

/** Speaker with two arcs, or with a slash when the endpoint is muted. */
function SpeakerIcon({ muted }: { muted: boolean }) {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M11 5 6 9H2v6h4l5 4z" />
      {muted ? (
        <>
          <line x1="17" y1="9" x2="23" y2="15" />
          <line x1="23" y1="9" x2="17" y2="15" />
        </>
      ) : (
        <>
          <path d="M15.5 8.5a5 5 0 0 1 0 7" />
          <path d="M18.5 5.5a9 9 0 0 1 0 13" />
        </>
      )}
    </svg>
  );
}

/** Sun over a horizon: the brightness slider's glyph. */
function SunIcon() {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2v2M12 20v2M4.93 4.93l1.42 1.42M17.66 17.66l1.41 1.41M2 12h2M20 12h2M4.93 19.07l1.42-1.42M17.66 6.34l1.41-1.41" />
    </svg>
  );
}

function CloseIcon() {
  return (
    <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round">
      <path d="M6 6l12 12M18 6L6 18" />
    </svg>
  );
}

export function QuickSettingsWidget({ active = true }: { active?: boolean }) {
  const fieldId = useId();
  const reducedMotion = useReducedMotion() ?? false;
  const [vol, setVol] = useState<VolumeState>({ level: 0.5, muted: false });
  const [bright, setBright] = useState(50);
  const [brightSupported, setBrightSupported] = useState(true);
  const [dnd, setDnd] = useState(false);
  const [dndSupported, setDndSupported] = useState(true);
  const [actionError, setActionError] = useState("");
  const [powerMenu, setPowerMenu] = useState(false);
  const [confirmShutdown, setConfirmShutdown] = useState(false);
  useEffect(() => {
    if (!active) {
      setConfirmShutdown(false);
      setPowerMenu(false);
    }
  }, [active]);
  useEffect(() => {
    if (!powerMenu) return;
    const escape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      if (confirmShutdown) setConfirmShutdown(false);
      else setPowerMenu(false);
    };
    window.addEventListener("keydown", escape, true);
    return () => window.removeEventListener("keydown", escape, true);
  }, [powerMenu, confirmShutdown]);
  // A refused write must not look like a successful one: the value goes red and
  // the slider is re-read from Windows instead of keeping the optimistic level.
  const [volumeFailed, setVolumeFailed] = useState(false);
  const [brightFailed, setBrightFailed] = useState(false);

  useEffect(() => {
    let live = true;
    void invoke<VolumeState>("volume_get")
      .then((res) => {
        if (live) setVol(res);
      })
      .catch(() => {
        if (live) setVolumeFailed(true);
      });
    void invoke<QuickState>("quicksettings_get")
      .then((qs) => {
        if (!live) return;
        setBright(qs.brightness);
        setBrightSupported(qs.brightnessSupported);
        setDnd(qs.dnd);
        setDndSupported(qs.dndSupported);
      })
      .catch(() => {
        if (live) { setBrightSupported(false); setDndSupported(false); }
      });
    return () => {
      live = false;
    };
  }, []);

  const reReadVolume = useCallback(() => {
    void invoke<VolumeState>("volume_get")
      .then((res) => setVol(res))
      .catch(() => {});
  }, []);

  const latestBright = useRef<number | null>(null);
  const brightTimer = useRef<number | null>(null);
  const brightInFlight = useRef(false);

  const flushBrightness = useCallback(() => {
    brightTimer.current = null;
    // One write at a time: the panel settles before it answers, and a queue of
    // stale drag positions would make the backlight chase the thumb from
    // behind. The newest value is kept and sent as soon as this one lands.
    if (brightInFlight.current) return;
    const value = latestBright.current;
    latestBright.current = null;
    if (value === null) return;
    brightInFlight.current = true;
    void invoke("brightness_set", { value })
      .then(() => setBrightFailed(false))
      .catch((error) => {
        console.error("brightness_set failed:", error);
        setBrightFailed(true);
        // The display is the only authority on what it accepted; if it cannot
        // even be read, the row stops pretending it is adjustable.
        void invoke<QuickState>("quicksettings_get")
          .then((qs) => {
            setBright(qs.brightness);
            setBrightSupported(qs.brightnessSupported);
          })
          .catch(() => setBrightSupported(false));
      })
      .finally(() => {
        brightInFlight.current = false;
        if (latestBright.current !== null) {
          brightTimer.current = window.setTimeout(flushBrightness, 0);
        }
      });
  }, []);

  // A drag that ends inside the throttle window still has to reach the panel.
  useEffect(
    () => () => {
      if (brightTimer.current !== null) {
        window.clearTimeout(brightTimer.current);
        flushBrightness();
      }
    },
    [flushBrightness],
  );

  const handleVolume = useCallback((level: number) => {
    const next = volumeCommand(level);
    setVol(next);
    void invoke("volume_set", next)
      .then(() => setVolumeFailed(false))
      .catch((error) => {
        console.error("volume_set failed:", error);
        setVolumeFailed(true);
        reReadVolume();
      });
  }, [reReadVolume]);

  const toggleMute = useCallback(() => {
    const next = { level: vol.level, muted: !vol.muted };
    setVol(next);
    void invoke("volume_set", next)
      .then(() => setVolumeFailed(false))
      .catch((error) => {
        console.error("volume_set failed:", error);
        setVolumeFailed(true);
        reReadVolume();
      });
  }, [vol, reReadVolume]);

  const handleBrightness = useCallback((value: number) => {
    setBright(value);
    // A drag emits an event per pixel, and every write makes the panel settle
    // before it answers. Keep only the newest value and let one write fly at a
    // time, so the backlight follows the thumb instead of a queue of stale
    // positions.
    latestBright.current = value;
    if (brightTimer.current !== null) return;
    brightTimer.current = window.setTimeout(flushBrightness, 100);
  }, [flushBrightness]);

  const toggleDnd = useCallback(() => {
    void invoke<boolean>("dnd_toggle")
      .then((res) => setDnd(res))
      .catch((error) => setActionError(String(error)));
  }, []);

  const powerAction = (command: string) => {
    setActionError("");
    void invoke(command).catch(error => setActionError(String(error)));
  };

  return (
    <div className="notch-qs-widget">
      {actionError && <span role="alert" className="notch-widget-notice">{actionError}</span>}
      <AnimatePresence mode="wait">
        {powerMenu && confirmShutdown ? (
          <motion.div
            key="confirm-shutdown"
            className="notch-qs-power-view notch-qs-confirm"
            role="alertdialog"
            aria-label="Konfirmasi matikan komputer"
            initial={{ opacity: 0, scale: reducedMotion ? 1 : 0.95 }}
            animate={{ opacity: 1, scale: 1 }}
            exit={{ opacity: 0, scale: reducedMotion ? 1 : 0.95 }}
            transition={{ duration: reducedMotion ? 0.08 : 0.15 }}
          >
            <p className="notch-qs-confirm-text">Matikan komputer sekarang?</p>
            <div className="notch-qs-confirm-actions">
              <button
                type="button"
                className="notch-qs-confirm-btn"
                onClick={() => setConfirmShutdown(false)}
              >
                Batal
              </button>
              <button
                type="button"
                className="notch-qs-confirm-btn notch-qs-confirm-btn--danger"
                onClick={() => {
                  setConfirmShutdown(false);
                  powerAction("system_shutdown");
                }}
              >
                Matikan
              </button>
            </div>
          </motion.div>
        ) : powerMenu ? (
          <motion.div
            key="power"
            className="notch-qs-power-view"
            initial={{ opacity: 0, scale: reducedMotion ? 1 : 0.95 }}
            animate={{ opacity: 1, scale: 1 }}
            exit={{ opacity: 0, scale: reducedMotion ? 1 : 0.95 }}
            transition={{ duration: reducedMotion ? 0.08 : 0.15 }}
          >
            <div className="notch-qs-power-head">
              <button
                type="button"
                className="notch-qs-power-back"
                onClick={() => {
                  setConfirmShutdown(false);
                  setPowerMenu(false);
                }}
                aria-label="Kembali"
                title="Kembali"
              >
                <CloseIcon />
              </button>
            </div>
            <div className="notch-qs-power-grid">
              <button
                type="button"
                className="notch-qs-power-btn"
                onClick={() => powerAction("system_sleep")}
                aria-label="Sleep"
                title="Sleep"
              >
                <SleepIcon />
              </button>
              <button
                type="button"
                className="notch-qs-power-btn"
                onClick={() => powerAction("system_hibernate")}
                aria-label="Hibernasi"
                title="Hibernasi"
              >
                <HibernateIcon />
              </button>
              <button
                type="button"
                className="notch-qs-power-btn notch-qs-danger"
                onClick={() => setConfirmShutdown(true)}
                aria-label="Matikan komputer"
                title="Matikan"
              >
                <PowerIcon />
              </button>
            </div>
          </motion.div>
        ) : (
          <motion.div
            key="controls"
            className="notch-qs-main-view"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: reducedMotion ? 0.08 : 0.15 }}
          >
            {/* Slider Volume */}
            <div className="notch-qs-row">
              <label htmlFor={`${fieldId}-volume`} className="notch-qs-field-label">Volume</label>
              <input
                id={`${fieldId}-volume`}
                type="range"
                className="notch-qs-slider"
                min={0}
                max={100}
                value={volumePercent(vol.level)}
                onChange={(e) => handleVolume(Number(e.target.value) / 100)}
                aria-label="Volume"
              />
              <span
                className="notch-qs-value"
                data-failed={volumeFailed ? "true" : "false"}
                title={volumeFailed ? "Sistem menolak perubahan volume" : undefined}
              >
                {volumeLabel(vol.level, vol.muted)}
              </span>
            </div>

            {/* Slider Kecerahan */}
            <div className="notch-qs-row">
              <label htmlFor={`${fieldId}-brightness`} className="notch-qs-field-label"><span aria-hidden="true"><SunIcon /></span>Kecerahan</label>
              <input
                id={`${fieldId}-brightness`}
                type="range"
                className="notch-qs-slider"
                min={0}
                max={100}
                value={bright}
                disabled={!brightSupported}
                onChange={(e) => handleBrightness(Number(e.target.value))}
                aria-label="Kecerahan layar"
              />
              <span
                className="notch-qs-value"
                data-failed={brightFailed ? "true" : "false"}
                title={
                  brightSupported
                    ? brightFailed ? "Layar menolak perubahan kecerahan" : undefined
                    : "Layar ini tidak dapat diatur kecerahannya"
                }
              >
                {brightnessLabel(bright, brightSupported)}
              </span>
            </div>

            {/* Tombol Aksi */}
            <div className="notch-qs-actions">
              <button type="button" className="notch-qs-btn notch-qs-icon-btn" onClick={toggleMute}
                aria-label={vol.muted ? "Bunyikan audio" : "Senyapkan audio"} aria-pressed={vol.muted}>
                <SpeakerIcon muted={vol.muted || vol.level === 0} />
              </button>
              <button
                type="button"
                className={`notch-qs-btn${dnd ? " active" : ""}`}
                onClick={toggleDnd} disabled={!dndSupported}
                aria-pressed={dnd}
                aria-label={dnd ? "Nonaktifkan DND" : "Aktifkan DND"}
                title={!dndSupported ? "DND tidak didukung di sistem ini" : dnd ? "DND Aktif" : "DND Mati"}
              >
                <DndIcon active={dnd} />
              </button>
              <button
                type="button"
                className="notch-qs-btn"
                onClick={() => powerAction("system_lock")}
                aria-label="Kunci Layar"
                title="Kunci Layar"
              >
                <LockIcon />
              </button>
              <button
                type="button"
                className="notch-qs-btn"
                onClick={() => setPowerMenu(true)}
                aria-label="Buka menu daya"
                title="Menu Daya"
              >
                <PowerIcon />
              </button>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

// ---------------------------------------------------------------------------
// System Monitor
// ---------------------------------------------------------------------------

function MetricLane({
  percent,
  label,
  valueText,
  subText,
}: {
  percent: number;
  label: string;
  valueText: string;
  subText?: string;
}) {
  const clamped = Math.max(0, Math.min(100, percent));

  return (
    <div className="notch-metric-lane">
      <div className="notch-metric-reading"><span>{label}</span><span>{subText && <small>{subText}</small>}<strong>{valueText}</strong></span></div>
      <div className="notch-metric-track" aria-hidden="true">
        <span className={clamped > 85 ? "high" : undefined} style={{ width: `${clamped}%` }} />
      </div>
    </div>
  );
}

export function SystemMonitorWidget({ active = true }: { active?: boolean }) {
  const [status, setStatus] = useState<"loading" | "ready" | "error">("loading");
  const [stats, setStats] = useState<SysStats>({
    cpuPercent: 0,
    memPercent: 0,
    memUsedGb: 0,
    memTotalGb: 0,
    diskPercent: 0,
    diskUsedGb: 0,
    diskTotalGb: 0,
    diskLabel: "C:",
  });

  useEffect(() => {
    if (!active) return;
    let unmounted = false;
    const fetchStats = () => {
      void invoke<SysStats>("sysinfo_stats")
        .then((res) => {
          if (unmounted) return;
          setStats((prev) =>
            Math.round(prev.cpuPercent) === Math.round(res.cpuPercent) &&
            Math.round(prev.memPercent) === Math.round(res.memPercent) &&
            prev.memUsedGb.toFixed(1) === res.memUsedGb.toFixed(1) &&
            Math.round(prev.diskPercent) === Math.round(res.diskPercent) &&
            Math.round(prev.diskUsedGb) === Math.round(res.diskUsedGb) &&
            prev.diskLabel === res.diskLabel
              ? prev
              : res,
          );
          setStatus("ready");
        })
        .catch(() => { if (!unmounted) setStatus("error"); });
    };

    fetchStats();
    const id = setInterval(fetchStats, 2000);
    return () => {
      unmounted = true;
      clearInterval(id);
    };
  }, [active]);

  return (
    <div className="notch-sysmon-widget">
      {status !== "ready" ? <p className="notch-widget-notice" role="status">{status === "loading" ? "Membaca penggunaan sistem…" : "Data sistem belum tersedia. Mencoba lagi…"}</p> :
      <div className="notch-system-readings">
        <MetricLane
          percent={stats.cpuPercent}
          label="CPU"
          valueText={`${Math.round(stats.cpuPercent)}%`}
        />
        <MetricLane
          percent={stats.memPercent}
          label="RAM"
          valueText={`${Math.round(stats.memPercent)}%`}
          subText={`${stats.memUsedGb.toFixed(1)}G`}
        />
        <MetricLane
          percent={stats.diskPercent}
          label={`Disk (${stats.diskLabel})`}
          valueText={`${Math.round(stats.diskPercent)}%`}
          subText={`${Math.round(stats.diskUsedGb)}G`}
        />
      </div>}
    </div>
  );
}
