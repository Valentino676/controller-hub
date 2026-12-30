import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { check } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import {
  Activity, Battery, BrainCircuit, CheckCircle2, ChevronRight, Download, Gamepad2, Home, Info, Layers3,
  RefreshCw, Settings, ShieldCheck, SlidersHorizontal, Usb, Zap, Minus, Square, X, Gauge
} from "lucide-react";

type Device = {
  name: string;
  model: string;
  connection: "usb" | "bluetooth" | "unknown";
  transport: string;
  vendorId: number;
  productId: number;
  interfaceNumber: number;
};
type ControllerInput = {
  leftStickX: number; leftStickY: number; rightStickX: number; rightStickY: number;
  leftTrigger: number; rightTrigger: number; dpad: number;
  cross: boolean; circle: boolean; square: boolean; triangle: boolean;
  l1: boolean; r1: boolean; l2Pressed: boolean; r2Pressed: boolean;
  create: boolean; options: boolean; l3: boolean; r3: boolean; ps: boolean;
  touchpadClick: boolean; mute: boolean; batteryPercent: number | null;
  charging: boolean | null; reportAgeMs: number | null;
};
type RuntimeStatus = {
  appVersion: string; platform: string; controllerBackend: string;
  controllerConnected: boolean; implementationStage: string;
};
type ControllerState = {
  devices: Device[];
  input: ControllerInput | null;
  lastError: string | null;
};
type HidLatencyMetrics = {
  connected: boolean; reportCount: number; intervalSamples: number;
  recentIntervalsUs: number[];
  averageIntervalUs: number | null; medianIntervalUs: number | null;
  p95IntervalUs: number | null; p99IntervalUs: number | null;
  maximumIntervalUs: number | null; jitterUs: number | null;
  lastIntervalUs: number | null; lastReportAgeUs: number | null;
  delayedReportIntervals: number;
  forwardCount: number;
  averageForwardAgeUs: number | null;
  maximumForwardAgeUs: number | null;
  averagePipeWriteUs: number | null;
  maximumPipeWriteUs: number | null;
};
type GameProfile = {
  id: string; displayName: string; executableNames: string[];
  preferredStrategy: string; deadzoneLeft: number; deadzoneRight: number;
  invertX: boolean; invertY: boolean;
  audioCaptureEnabled: boolean;
};
type LearningHostStatus = { state: "disabled" | "enabled" | "paused" | "error"; error: string | null };
type PendingHapticFeedback = { requestId: number; eventType: string; expiresInMs: number };
type HudCaptureConsent = { schemaVersion: number; granted: boolean };
type HudReading = { confidence: number; speedKmh: number | null; rpm: number | null; gear: number | null };

type FiveMTelemetrySnapshot = {
  running: boolean;
  processId: number | null;
  estimate: {
    state: string; confidence: number; engineActivity: number;
    loadTrend: number; sampleAgeMs: number; valid: boolean;
  };
  vehicleMatch: { label: string; confidence: number } | null;
  attribution: { role: string; confidence: number; reason: string; mayDriveSelfHaptics: boolean; mayUpdateSelfProfile: boolean };
  fusedTelemetry: {
    status: string; confidence: number; sampleAgeMs: number;
    scope: string; speedKmh: number | null; rpm: number | null;
    throttle: number | null; brake: number | null; gear: number | null;
    engineActivity: number | null; mayDriveSelfHaptics: boolean;
  };
  scene: { tracks: Array<{ trackId: number; sourceKey: string; role: string; confidence: number; sampleCount: number; modelKey: string | null }>; droppedObservations: number };
  vehicleModel: string | null;
  vehicleModelHash: number | null;
  vehicleReferenceFound: boolean;
  adaptiveTriggers: { throttleResistance: number; brakeResistance: number; speedRatio: number; engineRevRatio: number } | null;
  selfLearningAuthorized: boolean;
  lastError: string | null;
};

function buildLatencyChartPoints(intervals: number[] | undefined): string {
  if (!intervals || intervals.length < 2) return "";
  const minimum = Math.min(...intervals);
  const maximum = Math.max(...intervals);
  const range = Math.max(maximum - minimum, 1);
  return intervals.map((value, index) => {
    const x = 2 + (index / (intervals.length - 1)) * 186;
    const y = 38 - ((value - minimum) / range) * 30;
    return x.toFixed(1) + "," + y.toFixed(1);
  }).join(" ");
}

const UPDATER_ENABLED = import.meta.env.VITE_UPDATER_ENABLED === "true";
const FIVEM_ENABLED = import.meta.env.VITE_FIVEM_ENABLED === "true";
const XINPUT_ENABLED = import.meta.env.VITE_XINPUT_ENABLED === "true";

const nav = [
  { id: "overview", label: "Übersicht", Icon: Home },
  { id: "profiles", label: "Profile", Icon: SlidersHorizontal },
  { id: "games", label: "Spiele", Icon: Gamepad2 },
  { id: "controller", label: "Controller", Icon: Gamepad2 },
  { id: "haptics", label: "HAPTIC INTELLIGENCE", Icon: BrainCircuit },
  ...(FIVEM_ENABLED ? [{ id: "latency", label: "Latency Lab", Icon: Activity }] : []),
  { id: "updates", label: "Updates", Icon: Download },
  { id: "settings", label: "Einstellungen", Icon: Settings },
  { id: "info", label: "Info", Icon: Info },
];

const testerButtonGroups = [
  {
    title: "Aktionstasten",
    buttons: [
      { key: "triangle", label: "Dreieck", symbol: "△", tone: "green" },
      { key: "circle", label: "Kreis", symbol: "○", tone: "red" },
      { key: "cross", label: "Kreuz", symbol: "✕", tone: "blue" },
      { key: "square", label: "Viereck", symbol: "□", tone: "pink" },
    ],
  },
  {
    title: "Schulter & Sticks",
    buttons: [
      { key: "l1", label: "L1", symbol: "L1" },
      { key: "r1", label: "R1", symbol: "R1" },
      { key: "l2Pressed", label: "L2", symbol: "L2" },
      { key: "r2Pressed", label: "R2", symbol: "R2" },
      { key: "l3", label: "L3", symbol: "L3" },
      { key: "r3", label: "R3", symbol: "R3" },
    ],
  },
  {
    title: "Systemtasten",
    buttons: [
      { key: "create", label: "Create", symbol: "CREATE" },
      { key: "options", label: "Options", symbol: "OPTIONS" },
      { key: "ps", label: "PS", symbol: "PS" },
      { key: "touchpadClick", label: "Touchpad", symbol: "TOUCH" },
      { key: "mute", label: "Mute", symbol: "MUTE" },
    ],
  },
] as const;

const dpadCells = [
  { value: 7, symbol: "↖", label: "Oben links" },
  { value: 0, symbol: "↑", label: "Oben" },
  { value: 1, symbol: "↗", label: "Oben rechts" },
  { value: 6, symbol: "←", label: "Links" },
  { value: 8, symbol: "·", label: "Neutral" },
  { value: 2, symbol: "→", label: "Rechts" },
  { value: 5, symbol: "↙", label: "Unten links" },
  { value: 4, symbol: "↓", label: "Unten" },
  { value: 3, symbol: "↘", label: "Unten rechts" },
];

function PlaystationMark({ className = "" }: { className?: string }) {
  return <img className={className} src="/playstation-mark.png" alt="" aria-hidden="true" />;
}

export default function App() {
  const appWindow = getCurrentWindow();
  const [active, setActive] = useState("overview");
  const [hapticEnabled, setHapticEnabled] = useState(false);
  const [hapticIntensity, setHapticIntensity] = useState(70);
  const [hapticLoading, setHapticLoading] = useState(true);
  const [hapticMessage, setHapticMessage] = useState("");
  const [status, setStatus] = useState<RuntimeStatus | null>(null);
  const [devices, setDevices] = useState<Device[]>([]);
  const [input, setInput] = useState<ControllerInput | null>(null);
  const [profiles, setProfiles] = useState<GameProfile[]>([]);
  const [activeGameProfile, setActiveGameProfile] = useState<GameProfile | null>(null);
  const [editingProfile, setEditingProfile] = useState<GameProfile | null>(null);
  const [runtimeError, setRuntimeError] = useState("");
  const [hardwareMessage, setHardwareMessage] = useState("");
  const [compatibilityRunning, setCompatibilityRunning] = useState(false);
  const [universalXInputEnabled, setUniversalXInputEnabled] = useState(false);
  const [compatibilitySettingsLoading, setCompatibilitySettingsLoading] = useState(true);
  const [compatibilitySettingsBusy, setCompatibilitySettingsBusy] = useState(false);
  const [compatibilityGame, setCompatibilityGame] = useState<string | null>(null);
  const [compatibilityMessage, setCompatibilityMessage] = useState("");
  const universalXInputEnabledRef = useRef(universalXInputEnabled);
  universalXInputEnabledRef.current = universalXInputEnabled;
  const compatibilitySettingsLoadedRef = useRef(false);
  const autoStartBusyRef = useRef(false);
  const autoStartBlockedRef = useRef(false);
  const autoStartedSessionRef = useRef(false);
  const autoManagedSessionRef = useRef(false);
  const lastXInputProfileKeyRef = useRef<string | null>(null);
  const [telemetry, setTelemetry] = useState<FiveMTelemetrySnapshot | null>(null);
  const [telemetryMessage, setTelemetryMessage] = useState("");
  const [localDriveAssist, setLocalDriveAssist] = useState(false);
  const [localDriveAssistBusy, setLocalDriveAssistBusy] = useState(false);
  const [hudCaptureConsent, setHudCaptureConsent] = useState(false);
  const [hudCaptureConsentLoaded, setHudCaptureConsentLoaded] = useState(false);
  const [hudCaptureBusy, setHudCaptureBusy] = useState(false);
  const [hudCaptureMessage, setHudCaptureMessage] = useState("");
  const [referenceEdition, setReferenceEdition] = useState<"legacy" | "enhanced">("legacy");
  const [vehiclesMetaFile, setVehiclesMetaFile] = useState<File | null>(null);
  const [handlingMetaFile, setHandlingMetaFile] = useState<File | null>(null);
  const [referenceBusy, setReferenceBusy] = useState(false);
  const [vehicleLabel, setVehicleLabel] = useState("");
  const [learningBusy, setLearningBusy] = useState(false);
  const [engineLearningBusy, setEngineLearningBusy] = useState(false);
  const [learningStatus, setLearningStatus] = useState<LearningHostStatus | null>(null);
  const [learningMessage, setLearningMessage] = useState("");
  const [pendingHapticFeedback, setPendingHapticFeedback] = useState<PendingHapticFeedback | null>(null);
  const [hapticFeedbackMessage, setHapticFeedbackMessage] = useState("");
  const [hapticFeedbackBusy, setHapticFeedbackBusy] = useState(false);
  const [profileError, setProfileError] = useState("");
  const [audioConsentBusy, setAudioConsentBusy] = useState(false);
  const [availableUpdate, setAvailableUpdate] = useState<Awaited<ReturnType<typeof check>>>(null);
  const [updateState, setUpdateState] = useState<"idle" | "disabled" | "checking" | "current" | "available" | "installing" | "restarting" | "error">("idle");
  const [updateMessage, setUpdateMessage] = useState("");
  const [updateProgress, setUpdateProgress] = useState(0);
  const [driverBusy, setDriverBusy] = useState(false);
  const [driverMessage, setDriverMessage] = useState("");
  const driverInstallSucceeded = /erfolgreich|alreadycurrent|sdk erkannt/i.test(driverMessage) && !/fehlgeschlagen|error|failed/i.test(driverMessage);
  const [hidhideBusy, setHidhideBusy] = useState(false);
  const [hidhideMessage, setHidhideMessage] = useState("");
  const [latencyRunning, setLatencyRunning] = useState(false);
  const latencyRunningRef = useRef(false);
  const [hidLatency, setHidLatency] = useState<HidLatencyMetrics | null>(null);
  const [latencyStats, setLatencyStats] = useState({ samples: 0, average: 0, p95: 0, maximum: 0, jitter: 0, changes: 0, lastInterval: 0 });
  const [latencySessions, setLatencySessions] = useState<Array<{ date: string; samples: number; average: number; p95: number; maximum: number; jitter: number; changes: number; usbAverage?: number | null; usbP95?: number | null; usbP99?: number | null; usbJitter?: number | null; usbDelayed?: number; forwardCount?: number; forwardAge?: number | null; pipeWrite?: number | null }>>(() => {
    try { return JSON.parse(localStorage.getItem("controllerHubLatencySessions") ?? "[]"); } catch { return []; }
  });
  const latencyRef = useRef({ lastAt: 0, intervals: [] as number[], lastInput: "", changes: 0 });

  useEffect(() => {
    if (active !== "settings" || learningStatus?.state !== "enabled") return;
    let mounted = true;
    let busy = false;
    const refreshLearningStatus = async () => {
      if (busy) return;
      busy = true;
      try {
        const [status, pending] = await Promise.all([
          invoke<LearningHostStatus>("get_learning_status"),
          invoke<PendingHapticFeedback | null>("get_pending_haptic_feedback"),
        ]);
        if (mounted) {
          setLearningStatus(status);
          setPendingHapticFeedback(pending);
        }
      } catch (error) {
        if (mounted) setLearningMessage("Learning-Status nicht verfügbar: " + String(error));
      } finally { busy = false; }
    };
    void refreshLearningStatus();
    const timer = window.setInterval(() => { void refreshLearningStatus(); }, 2000);
    return () => { mounted = false; window.clearInterval(timer); };
  }, [active, learningStatus?.state]);

  useEffect(() => {
    let mounted = true;
    void Promise.all([
      invoke<LearningHostStatus>("get_learning_status"),
      invoke<PendingHapticFeedback | null>("get_pending_haptic_feedback"),
    ])
      .then(([status, pending]) => {
        if (mounted) {
          setLearningStatus(status);
          setPendingHapticFeedback(pending);
        }
      })
      .catch((error) => { if (mounted) setLearningMessage("Learning-Status nicht verfügbar: " + String(error)); });
    return () => { mounted = false; };
  }, []);

  useEffect(() => {
    let mounted = true;
    void invoke<{ enabled: boolean; intensity: number }>("get_haptic_settings")
      .then((settings) => {
        if (!mounted) return;
        setHapticEnabled(settings.enabled);
        setHapticIntensity(settings.intensity);
      })
      .catch((error) => { if (mounted) setHapticMessage("Einstellungen konnten nicht geladen werden: " + String(error)); })
      .finally(() => { if (mounted) setHapticLoading(false); });
    return () => { mounted = false; };
  }, []);

  useEffect(() => {
    if (!FIVEM_ENABLED) return;
    let mounted = true;
    let busy = false;
    const refreshTelemetry = async () => {
      if (busy) return;
      busy = true;
      try {
        const snapshot = await invoke<FiveMTelemetrySnapshot>("get_fivem_telemetry_snapshot");
        if (mounted) {
          setTelemetry(snapshot);
          if (snapshot.lastError) setTelemetryMessage(snapshot.lastError);
        }
      } catch (error) {
        if (mounted) setTelemetryMessage("Telemetrie-Status nicht verfügbar: " + String(error));
      } finally { busy = false; }
    };
    void refreshTelemetry();
    const timer = window.setInterval(() => { void refreshTelemetry(); }, 500);
    return () => { mounted = false; window.clearInterval(timer); };
  }, []);


  const importVehicleReference = async () => {
    if (!vehiclesMetaFile || !handlingMetaFile || referenceBusy) return;
    setReferenceBusy(true);
    setTelemetryMessage("");
    try {
      // Reject oversized files before reading them into memory. This keeps
      // the import flow bounded even when the user selects an unexpected archive.
      if (vehiclesMetaFile.size > 32 * 1024 * 1024 || handlingMetaFile.size > 32 * 1024 * 1024) {
        throw new Error("Jede META-Datei darf maximal 32 MiB groß sein.");
      }
      const [vehiclesXml, handlingXml] = await Promise.all([
        vehiclesMetaFile.text(),
        handlingMetaFile.text(),
      ]);
      const report = await invoke<{ vehicles: number; withHandling: number; withoutHandling: number; edition: string }>(
        "import_gta_vehicle_reference",
        { edition: referenceEdition, vehiclesFileName: vehiclesMetaFile.name, handlingFileName: handlingMetaFile.name, vehiclesXml, handlingXml },
      );
      setTelemetryMessage(
        `${report.edition === "legacy" ? "GTA V Legacy" : "GTA V Enhanced"} importiert: ${report.vehicles} Fahrzeuge, ${report.withHandling} mit Handling-Daten.`,
      );
      setVehiclesMetaFile(null);
      setHandlingMetaFile(null);
      const snapshot = await invoke<FiveMTelemetrySnapshot>("get_fivem_telemetry_snapshot");
      setTelemetry(snapshot);
    } catch (error) {
      setTelemetryMessage("Fahrzeugdatenbank konnte nicht importiert werden: " + String(error));
    } finally {
      setReferenceBusy(false);
    }
  };

  const labelCurrentVehicle = async () => {
    const label = vehicleLabel.trim();
    if (!label || learningBusy || !telemetry?.selfLearningAuthorized) return;
    setLearningBusy(true);
    setTelemetryMessage("");
    try {
      const count = await invoke<number>("label_fivem_vehicle", { label });
      setTelemetryMessage(`Fahrzeugprofil „${label}“ gespeichert. Insgesamt ${count} getrennte Profile.`);
      setVehicleLabel("");
      const snapshot = await invoke<FiveMTelemetrySnapshot>("get_fivem_telemetry_snapshot");
      setTelemetry(snapshot);
    } catch (error) {
      setTelemetryMessage("Fahrzeuglernen abgelehnt: " + String(error));
    } finally {
      setLearningBusy(false);
    }
  };

  const submitHapticFeedback = async (feedback: "positive" | "neutral" | "negative") => {
    const pending = pendingHapticFeedback;
    if (!pending) return;
    setHapticFeedbackMessage("");
    setHapticFeedbackBusy(true);
    try {
      await invoke("submit_haptic_feedback", { requestId: pending.requestId, feedback });
      setPendingHapticFeedback(null);
      setHapticFeedbackMessage("Danke! Deine Bewertung wurde lokal übernommen.");
    } catch (error) {
      setHapticFeedbackMessage("Bewertung konnte nicht übernommen werden: " + String(error));
      try {
        setPendingHapticFeedback(await invoke<PendingHapticFeedback | null>("get_pending_haptic_feedback"));
      } catch { /* keep the last visible candidate */ }
    } finally {
      setHapticFeedbackBusy(false);
    }
  };

  const toggleLearningEngine = async () => {
    if (engineLearningBusy || !learningStatus) return;
    const enable = learningStatus.state !== "enabled";
    setEngineLearningBusy(true);
    setLearningMessage("");
    try {
      await invoke("set_learning_enabled", { enabled: enable });
      const next = await invoke<LearningHostStatus>("get_learning_status");
      setLearningStatus(next);
      setLearningMessage(enable ? "Learning Engine aktiviert. Sie wartet ereignisbasiert auf Lernereignisse." : "Learning Engine deaktiviert. Das gespeicherte Modell bleibt erhalten.");
    } catch (error) {
      setLearningMessage("Learning Engine konnte nicht umgeschaltet werden: " + String(error));
      try { setLearningStatus(await invoke<LearningHostStatus>("get_learning_status")); } catch { /* retain last known state */ }
    } finally {
      setEngineLearningBusy(false);
    }
  };

  const persistHapticSettings = async (enabled: boolean, intensity: number) => {
    setHapticMessage("");
    try {
      await invoke("save_haptic_settings", { settings: { enabled, intensity } });
      setHapticEnabled(enabled);
      setHapticIntensity(intensity);
      setHapticMessage("Einstellungen gespeichert.");
    } catch (error) {
      setHapticMessage("Speichern fehlgeschlagen: " + String(error));
    }
  };

  const persistCompatibilityMode = async (enabled: boolean) => {
    if (compatibilitySettingsBusy) return;
    setCompatibilitySettingsBusy(true);
    setCompatibilityMessage("");
    try {
      await invoke("save_controller_compatibility_settings", { settings: { universalXInputEnabled: enabled } });
      universalXInputEnabledRef.current = enabled;
      compatibilitySettingsLoadedRef.current = true;
      setUniversalXInputEnabled(enabled);
      if (!enabled) {
        autoStartBlockedRef.current = false;
        const recoveryStatus = await invoke<string>("stop_xinput_compatibility");
        autoStartedSessionRef.current = false;
        autoManagedSessionRef.current = false;
        setCompatibilityRunning(false);
        setCompatibilityGame(null);
        setCompatibilityMessage(recoveryStatus || "Nativer DualSense-Modus aktiv. Der virtuelle Xbox-Controller wurde beendet.");
      } else {
        // An explicit off/on cycle is the user's consent to retry the UAC start.
        autoStartBlockedRef.current = false;
        autoStartedSessionRef.current = false;
        setCompatibilityMessage("Universeller XInput-Modus aktiviert. Warte auf den DualSense …");
      }
    } catch (error) {
      setCompatibilityMessage("Kompatibilitätsmodus konnte nicht geändert werden: " + String(error));
      try {
        const saved = await invoke<{ universalXInputEnabled: boolean }>("get_controller_compatibility_settings");
        universalXInputEnabledRef.current = saved.universalXInputEnabled;
        setUniversalXInputEnabled(saved.universalXInputEnabled);
      } catch { /* retain the last confirmed UI state */ }
    } finally {
      setCompatibilitySettingsBusy(false);
    }
  };

  useEffect(() => {
    let mounted = true;
    void invoke<string>("get_hidhide_recovery_status")
      .then((message) => {
        if (mounted && (message.startsWith("HidHide-Wiederherstellung ausstehend") || message.startsWith("HIDHIDE_RESTORED_"))) {
          setCompatibilityMessage(message);
        }
      })
      .catch(() => { /* Recovery diagnostics remain available in the native startup log. */ });
    void invoke<{ universalXInputEnabled: boolean }>("get_controller_compatibility_settings")
      .then((settings) => {
        if (!mounted) return;
        universalXInputEnabledRef.current = settings.universalXInputEnabled;
        compatibilitySettingsLoadedRef.current = true;
        setUniversalXInputEnabled(settings.universalXInputEnabled);
      })
      .catch((error) => {
        if (mounted) setCompatibilityMessage("Kompatibilitätseinstellung konnte nicht geladen werden: " + String(error));
      })
      .finally(() => {
        if (mounted) setCompatibilitySettingsLoading(false);
      });
    return () => { mounted = false; };
  }, []);

  useEffect(() => {
    let mounted = true;
    const diagnostic = (component: string, message: string) => {
      void invoke("write_startup_diagnostic", { component, message }).catch(() => {
        // Diagnostics must never interfere with normal application startup.
      });
    };
    const onWindowError = (event: ErrorEvent) => {
      diagnostic("webview", `window_error message=${event.message} source=${event.filename} line=${event.lineno} column=${event.colno}`);
    };
    const onUnhandledRejection = (event: PromiseRejectionEvent) => {
      diagnostic("webview", `unhandled_rejection reason=${String(event.reason)}`);
    };
    window.addEventListener("error", onWindowError);
    window.addEventListener("unhandledrejection", onUnhandledRejection);
    diagnostic("frontend", "app_effect_mounted");
    diagnostic("frontend", "initial_ipc_requests_starting");
    let refreshing = false;
    let lastLatencyMetricsAt = 0;
    let unlistenShutdownBlocked: (() => void) | undefined;

    void listen<string>("helper-shutdown-blocked", (event) => {
      if (mounted) {
        setRuntimeError(event.payload);
      }
    }).then((unlisten) => {
      unlistenShutdownBlocked = unlisten;
      if (!mounted) unlisten();
    }).catch((error) => {
      if (mounted) setRuntimeError("Fenster-Schließschutz konnte nicht initialisiert werden: " + String(error));
    });

    // Runtime metadata does not change while the app is running.
    void invoke<RuntimeStatus>("get_runtime_status")
      .then((runtime) => {
        diagnostic("frontend", "get_runtime_status_resolved");
        if (mounted) setStatus(runtime);
      })
      .catch((e) => {
        diagnostic("frontend", `get_runtime_status_rejected error=${String(e)}`);
        if (mounted) setRuntimeError(String(e));
      });

    const refresh = async () => {
      // State reads are served from the central HID worker's cache. The guard
      // still prevents IPC requests from stacking if the app is under load.
      if (refreshing) return;
      refreshing = true;

      try {
        const state = await invoke<ControllerState>("get_controller_state");
        if (!mounted) return;
        if (performance.now() - lastLatencyMetricsAt >= 250) {
          lastLatencyMetricsAt = performance.now();
          void invoke<HidLatencyMetrics>("get_hid_latency_metrics")
            .then((metrics) => { if (mounted) setHidLatency(metrics); })
            .catch(() => { if (mounted) setHidLatency(null); });
        }
        if (latencyRunningRef.current) {
          const now = performance.now();
          const tracker = latencyRef.current;
          if (tracker.lastAt > 0) {
            tracker.intervals.push(now - tracker.lastAt);
            if (tracker.intervals.length > 6000) tracker.intervals.shift();
          }
          tracker.lastAt = now;
          // Count only actual controls. reportAgeMs and battery metadata can change
          // between polls without the user touching the controller.
          const currentInput = state.input;
          const fingerprint = currentInput ? JSON.stringify([
            currentInput.leftStickX, currentInput.leftStickY,
            currentInput.rightStickX, currentInput.rightStickY,
            currentInput.leftTrigger, currentInput.rightTrigger, currentInput.dpad,
            currentInput.cross, currentInput.circle, currentInput.square, currentInput.triangle,
            currentInput.l1, currentInput.r1, currentInput.l2Pressed, currentInput.r2Pressed,
            currentInput.create, currentInput.options, currentInput.l3, currentInput.r3,
            currentInput.ps, currentInput.touchpadClick, currentInput.mute,
          ]) : "disconnected";
          if (tracker.lastInput && fingerprint !== tracker.lastInput) tracker.changes += 1;
          tracker.lastInput = fingerprint;
          const sorted = [...tracker.intervals].sort((a, b) => a - b);
          const average = sorted.length ? sorted.reduce((sum, value) => sum + value, 0) / sorted.length : 0;
          const p95 = sorted.length ? sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * 0.95) - 1)] : 0;
          const maximum = sorted.length ? sorted[sorted.length - 1] : 0;
          const variance = sorted.length ? sorted.reduce((sum, value) => sum + (value - average) ** 2, 0) / sorted.length : 0;
          setLatencyStats({ samples: sorted.length, average, p95, maximum, jitter: Math.sqrt(variance), changes: tracker.changes, lastInterval: tracker.intervals[tracker.intervals.length - 1] ?? 0 });
        }
        setDevices(state.devices);
        setInput(state.input);
        setRuntimeError(state.lastError ?? "");
      } catch (e) {
        diagnostic("frontend", `get_controller_state_rejected error=${String(e)}`);
        if (mounted) setRuntimeError(String(e));
      } finally {
        refreshing = false;
      }
    };

    void refresh();
    // The HID worker samples continuously; refresh the cached state at 60 Hz so
    // button, trigger and stick feedback feels immediate in the controller tester.
    // The in-flight guard prevents overlapping Tauri IPC requests under load.
    const timer = window.setInterval(() => { void refresh(); }, 16);

    void invoke<GameProfile[]>("get_game_profiles")
      .then((saved) => {
        if (mounted) {
          diagnostic("frontend", "get_game_profiles_resolved");
          setProfiles(saved);
          setProfileError("");
        }
      })
      .catch((e) => {
        diagnostic("frontend", `get_game_profiles_rejected error=${String(e)}`);
        if (mounted) setProfileError(String(e));
      });

    let gameDetectionBusy = false;
    let fiveMTelemetryProcessIdentity: string | null = null;
    const refreshActiveGame = async () => {
      if (!compatibilitySettingsLoadedRef.current || gameDetectionBusy) return;
      gameDetectionBusy = true;
      let profileQueryFailed = false;
      let compatibilityTargetQueryFailed = false;
      try {
        const [profile, fiveMProcessId, controllerState, helperAlive, compatibilityTarget] = await Promise.all([
          // A profile-store or process-query failure must not abort the routing
          // decision. The independent compatibility query fails closed below.
          invoke<GameProfile | null>("get_running_game_profile").catch((error) => {
            profileQueryFailed = true;
            if (mounted) setProfileError("Spielprofil konnte nicht erkannt werden: " + String(error));
            return null;
          }),
          // FiveM telemetry is optional. A transient process-list failure must
          // not abort universal XInput routing or be mistaken for process exit.
          FIVEM_ENABLED ? invoke<string | null>("get_fivem_process_id").catch(() => undefined) : Promise.resolve(null),
          // If the controller snapshot is unavailable, treat the source as
          // disconnected so a system-wide virtual controller is not left active.
          invoke<ControllerState>("get_controller_state").catch((error) => ({
            devices: [],
            input: null,
            lastError: "Controller-Status konnte nicht gelesen werden: " + String(error),
          })),
          invoke<boolean>("get_xinput_compatibility_status").catch(() => null),
          invoke<{ executable: string; strategy: "native_dualsense" | "xinput_compatibility" | "unsupported"; reason: string } | null>("get_running_compatibility_target")
            .catch((error) => {
              compatibilityTargetQueryFailed = true;
              if (mounted) setProfileError("Spielkontext konnte nicht zuverlässig geprüft werden: " + String(error));
              return null;
            }),
        ]);
        if (mounted) {
          const previouslyManaged = autoManagedSessionRef.current;
          // null means the IPC query failed: preserve the last confirmed state
          // and do not infer process exit or start HidHide recovery.
          if (helperAlive !== null) setCompatibilityRunning(helperAlive);
          if (helperAlive === false) {
            setCompatibilityGame(null);
            autoManagedSessionRef.current = false;
            autoStartedSessionRef.current = false;
            if (previouslyManaged) {
              autoStartBlockedRef.current = true;
              setCompatibilityMessage("Der XInput-Helper wurde unerwartet beendet. Die unabhängige HidHide-Wiederherstellung wird gestartet; automatischer Neustart bleibt bis zur nächsten bewussten Freigabe gesperrt.");
              void invoke("stop_xinput_compatibility")
                .catch(() => { /* stop may report pending recovery after confirming the helper exited */ })
                .then(() => invoke<string>("recover_hidhide_now"))
                .then((message) => { if (mounted) setCompatibilityMessage(message); })
                .catch((error) => {
                  if (mounted) setCompatibilityMessage("HidHide-Wiederherstellung fehlgeschlagen. Der physische Controller kann weiterhin maskiert sein: " + String(error));
                });
            }
          }
        }
        if (!mounted) return;
        // A failed process/profile snapshot is not evidence that the game exited.
        // Preserve the last confirmed profile and helper route until a complete
        // snapshot is available; never publish a default/stale profile on error.
        if (profileQueryFailed || compatibilityTargetQueryFailed) return;
        setActiveGameProfile(profile);

        // Universal mode is system-wide and deliberately independent of a
        // curated executable list. It stays ready for any XInput-capable game.
        const universalMode = XINPUT_ENABLED && universalXInputEnabledRef.current;
        const usbDualSenseCount = controllerState.devices.filter((device) =>
          device.vendorId === 0x054c && (device.productId === 0x0ce6 || device.productId === 0x0df2)
          && device.connection === "usb"
        ).length;
        // The current HID backend supports exactly one active DualSense.
        // Never start system-wide XInput when multiple physical sources exist.
        const usbDualSenseConnected = usbDualSenseCount === 1;
        const nativeDualSenseGame = compatibilityTarget?.strategy === "native_dualsense";
        const targetBlocksXInput = compatibilityTarget !== null &&
          compatibilityTarget.strategy !== "xinput_compatibility";
        const shouldRunXInput = universalMode && !targetBlocksXInput && usbDualSenseConnected;
        if (compatibilitySettingsLoadedRef.current && shouldRunXInput) {
          if (!autoStartedSessionRef.current && !autoStartBusyRef.current && !autoStartBlockedRef.current) {
            autoStartBusyRef.current = true;
            autoStartedSessionRef.current = true;
            setCompatibilityMessage("DualSense erkannt. Universelle XInput-Ausgabe wird gestartet …");
            try {
              const result = await invoke<string>("start_xinput_compatibility", { profile });
              lastXInputProfileKeyRef.current = JSON.stringify(profile ?? null);
              autoManagedSessionRef.current = true;
              if (mounted) {
                setCompatibilityRunning(true);
                setCompatibilityGame("Systemweit");
                setCompatibilityMessage("Universelle XInput-Ausgabe aktiv: " + result);
              }
            } catch (error) {
              autoStartedSessionRef.current = false;
              // Do not show another UAC prompt every five-second poll after a
              // denial or startup failure. Retry only after disconnect/reconnect
              // or an explicit off/on toggle by the user.
              autoStartBlockedRef.current = true;
              if (mounted) {
                setCompatibilityRunning(false);
                setCompatibilityGame(null);
                setCompatibilityMessage("XInput-Ausgabe konnte nicht gestartet werden: " + String(error));
              }
              // A helper can fail after HidHide was enabled but before the
              // session handshake completed. Recover only when a journal proves
              // that masking is still pending; a plain UAC denial stays silent.
              void invoke<string>("get_hidhide_recovery_status")
                .then((recoveryStatus) => {
                  if (!recoveryStatus.startsWith("HidHide-Wiederherstellung ausstehend")) return null;
                  return invoke("stop_xinput_compatibility")
                    .catch(() => { /* stop confirms the helper exit before recovery */ })
                    .then(() => invoke<string>("recover_hidhide_now"));
                })
                .then((recoveryResult) => {
                  if (mounted && recoveryResult?.startsWith("HIDHIDE_RESTORED_")) {
                    setCompatibilityMessage(recoveryResult);
                  }
                })
                .catch((recoveryError) => {
                  if (mounted) setCompatibilityMessage("XInput-Start fehlgeschlagen und HidHide-Wiederherstellung nicht bestätigt: " + String(recoveryError));
                });
            } finally {
              autoStartBusyRef.current = false;
            }
          }
          if (helperAlive === true) {
            const profileKey = JSON.stringify(profile ?? null);
            if (profileKey !== lastXInputProfileKeyRef.current && !autoStartBusyRef.current) {
              autoStartBusyRef.current = true;
              try {
                await invoke("update_xinput_profile", { profile });
                lastXInputProfileKeyRef.current = profileKey;
                if (mounted) setCompatibilityMessage("Aktives Spielprofil wurde auf die laufende XInput-Ausgabe übertragen.");
              } catch (error) {
                if (mounted) setCompatibilityMessage("Aktives Spielprofil konnte nicht live übernommen werden: " + String(error));
              } finally {
                autoStartBusyRef.current = false;
              }
            }
          }
        } else if (!universalMode || targetBlocksXInput) {
          autoStartBlockedRef.current = false;
          autoStartedSessionRef.current = false;
          if (targetBlocksXInput && mounted) {
            const detail = compatibilityTarget?.reason || "Die erkannte Spielkonfiguration ist nicht eindeutig.";
            setCompatibilityMessage(
              (nativeDualSenseGame
                ? "Native DualSense-Unterstützung erkannt (" + compatibilityTarget?.executable + "). "
                : "Keine eindeutige Eingabestrategie für " + compatibilityTarget?.executable + ". ") +
              detail + " Virtueller XInput-Controller bleibt deaktiviert."
            );
          }
          if (helperAlive === true && !autoStartBusyRef.current) {
            autoStartBusyRef.current = true;
            try {
              await invoke("stop_xinput_compatibility");
              autoManagedSessionRef.current = false;
              if (mounted) {
                setCompatibilityRunning(false);
                setCompatibilityGame(null);
              }
            } catch (error) {
              if (mounted) setCompatibilityMessage("Virtueller Controller konnte nicht beendet werden: " + String(error));
            } finally {
              autoStartBusyRef.current = false;
            }
          }
        } else if (universalMode && !usbDualSenseConnected) {
          autoStartBlockedRef.current = false;
          if (helperAlive === true && autoManagedSessionRef.current && !autoStartBusyRef.current) {
            // Do not leave a stale virtual gamepad behind after the physical
            // DualSense disconnects. Only stop sessions that this auto-manager owns.
            autoStartBusyRef.current = true;
            try {
              await invoke("stop_xinput_compatibility");
              autoStartedSessionRef.current = false;
              autoManagedSessionRef.current = false;
              if (mounted) {
                setCompatibilityRunning(false);
                setCompatibilityGame(null);
                setCompatibilityMessage("DualSense getrennt. Die virtuelle XInput-Ausgabe wurde beendet.");
              }
            } catch (error) {
              // Keep ownership flags set so the next poll retries the safe stop.
              if (mounted) setCompatibilityMessage("DualSense getrennt, aber der virtuelle Controller konnte nicht beendet werden: " + String(error));
            } finally {
              autoStartBusyRef.current = false;
            }
          } else if (helperAlive === false) {
            setCompatibilityMessage(usbDualSenseCount > 1
              ? "Mehrere DualSense-Controller erkannt. Bitte bis zur Unterstützung mehrerer Geräte nur einen per USB anschließen."
              : "Warte auf einen verbundenen DualSense per USB …");
          }
        }

        // FiveM telemetry follows the actual GTA process identity, not only a
        // boolean. A fast FiveM restart can replace the PID between two polls
        // without ever producing a false "not running" sample.
        if (FIVEM_ENABLED && fiveMProcessId !== undefined && fiveMProcessId !== null && fiveMTelemetryProcessIdentity !== fiveMProcessId) {
          try {
            if (fiveMTelemetryProcessIdentity !== null) {
              await invoke("stop_fivem_telemetry");
              fiveMTelemetryProcessIdentity = null;
            }
            const snapshot = await invoke<FiveMTelemetrySnapshot>("start_fivem_telemetry");
            fiveMTelemetryProcessIdentity = fiveMProcessId;
            if (mounted) { setTelemetry(snapshot); setTelemetryMessage(""); }
          } catch (telemetryError) {
            if (mounted) setTelemetryMessage("FiveM erkannt, aber Telemetrie konnte nicht gestartet werden: " + String(telemetryError));
          }
        } else if (FIVEM_ENABLED && fiveMProcessId === null && fiveMTelemetryProcessIdentity !== null) {
          try {
            await invoke("stop_fivem_telemetry");
            fiveMTelemetryProcessIdentity = null;
            if (mounted) { setTelemetry(null); setLocalDriveAssist(false); }
          } catch (telemetryStopError) {
            if (mounted) setTelemetryMessage("FiveM-Telemetrie konnte nicht beendet werden: " + String(telemetryStopError));
          }
        }
      } catch {
        // A failed process-list read must not be interpreted as a game closing.
      } finally {
        gameDetectionBusy = false;
      }
    };
    // Start system-wide XInput shortly after app startup when the saved mode and USB controller allow it.
    const gameDetectionStartup = window.setTimeout(() => { void refreshActiveGame(); }, 3000);
    // Re-evaluate native-vs-XInput routing promptly when a game starts or exits.
    const gameDetectionTimer = window.setInterval(() => { void refreshActiveGame(); }, 1000);
    // Keep the visible helper state fresh without rerunning process/game detection.
    const compatibilityStatusTimer = window.setInterval(() => {
      void invoke<boolean>("get_xinput_compatibility_status")
        .then((helperAlive) => {
          if (mounted) {
            setCompatibilityRunning(helperAlive);
            if (!helperAlive) setCompatibilityGame(null);
          }
        })
        .catch(() => { /* Preserve the last confirmed state when IPC is unavailable. */ });
    }, 1000);


    return () => {
      diagnostic("frontend", "app_effect_cleanup");
      mounted = false;
      window.removeEventListener("error", onWindowError);
      window.removeEventListener("unhandledrejection", onUnhandledRejection);
      unlistenShutdownBlocked?.();
      window.clearInterval(timer);
      window.clearTimeout(gameDetectionStartup);
      window.clearInterval(gameDetectionTimer);
      window.clearInterval(compatibilityStatusTimer);
    };
  }, []);

  useEffect(() => {
    if (hapticEnabled || !localDriveAssist) return;
    // The native set_haptic_profile(false) path already serializes and confirms
    // the trigger reset before publishing haptics-off. Only mirror that state here.
    setLocalDriveAssist(false);
  }, [hapticEnabled, localDriveAssist]);

  useEffect(() => {
    if (!FIVEM_ENABLED) return;
    let mounted = true;
    void invoke<HudCaptureConsent>("get_fivem_hud_capture_consent")
      .then((consent) => {
        if (mounted) {
          setHudCaptureConsent(consent.granted);
          setHudCaptureConsentLoaded(true);
        }
      })
      .catch((error) => {
        if (mounted) {
          // A corrupt or unreadable preference remains deny-by-default, but
          // the user must still be able to overwrite it with a fresh decision.
          setHudCaptureConsent(false);
          setHudCaptureConsentLoaded(true);
          setHudCaptureMessage("HUD-Freigabe konnte nicht geladen werden und bleibt gesperrt: " + String(error));
        }
      });
    return () => { mounted = false; };
  }, []);

  const toggleLocalDriveAssist = async () => {
    if (localDriveAssistBusy) return;
    const enabled = !localDriveAssist;
    setLocalDriveAssistBusy(true);
    try {
      await invoke("set_fivem_local_drive_assist", { enabled });
      setLocalDriveAssist(enabled);
      setTelemetryMessage(enabled
        ? "Lokale Fahrassistenz aktiv: R2 steuert Gaswiderstand, L2 Bremswiderstand. Keine Server-Ressource erforderlich."
        : "Lokale Fahrassistenz beendet; beide Trigger wurden zurückgesetzt.");
    } catch (error) {
      setTelemetryMessage("Lokale Fahrassistenz konnte nicht geändert werden: " + String(error));
    } finally {
      setLocalDriveAssistBusy(false);
    }
  };

  const updateHudCaptureConsent = async (granted: boolean) => {
    if (hudCaptureBusy) return;
    setHudCaptureBusy(true);
    setHudCaptureMessage("");
    try {
      const consent = await invoke<HudCaptureConsent>("set_fivem_hud_capture_consent", { granted });
      setHudCaptureConsent(consent.granted);
      setHudCaptureMessage(consent.granted
        ? "HUD-Aufnahme freigegeben. Windows zeigt den systemseitigen Aufnahmehinweis."
        : "HUD-Aufnahme widerrufen; gespeicherter OCR-Kontext wurde gelöscht.");
    } catch (error) {
      // Revocation closes the native in-memory gate before persistence. Keep
      // the UI deny-by-default even when the disk write reports an error.
      if (!granted) setHudCaptureConsent(false);
      setHudCaptureMessage("HUD-Freigabe konnte nicht geändert werden: " + String(error));
    } finally {
      setHudCaptureBusy(false);
    }
  };

  const captureHudFrame = async () => {
    if (!hudCaptureConsent || hudCaptureBusy) return;
    setHudCaptureBusy(true);
    setHudCaptureMessage("");
    try {
      const reading = await invoke<HudReading | null>("process_fivem_hud_frame");
      const snapshot = await invoke<FiveMTelemetrySnapshot>("get_fivem_telemetry_snapshot");
      setTelemetry(snapshot);
      setHudCaptureMessage(reading
        ? `HUD erkannt: ${reading.speedKmh ?? "—"} km/h · ${reading.rpm ?? "—"} RPM · Gang ${reading.gear ?? "—"} (nur Kontext, keine Fahrer-/Haptikfreigabe).`
        : "Im aktuellen HUD-Bild wurden keine eindeutig beschrifteten Fahrzeugwerte erkannt.");
    } catch (error) {
      setHudCaptureMessage("HUD-Aufnahme/OCR fehlgeschlagen: " + String(error));
    } finally {
      setHudCaptureBusy(false);
    }
  };

  const runHardwareTest = async (command: string, args?: Record<string, unknown>) => {
    try {
      await invoke(command, args);
      setHardwareMessage("Befehl gesendet. Hardware-Verhalten muss noch am Controller geprüft werden.");
    } catch (e) {
      setHardwareMessage(String(e));
    }
  };

  const updateAudioCaptureConsent = async (enabled: boolean) => {
    if (!editingProfile || audioConsentBusy) return;
    const profileId = editingProfile.id;
    const isPersisted = profiles.some((profile) => profile.id === profileId);
    // A newly-created profile does not exist in profiles.json yet. Keep the
    // user's choice in the editor and apply consent only after saveProfile persists it.
    if (!isPersisted) {
      setEditingProfile((current) => current && current.id === profileId
        ? { ...current, audioCaptureEnabled: enabled }
        : current);
      return;
    }
    setAudioConsentBusy(true);
    setProfileError("");
    try {
      await invoke("set_game_audio_capture_consent", {
        profileId,
        enabled,
      });
      setEditingProfile((current) => current && current.id === profileId
        ? { ...current, audioCaptureEnabled: enabled }
        : current);
      setProfiles((current) => current.map((profile) =>
        profile.id === profileId ? { ...profile, audioCaptureEnabled: enabled } : profile
      ));
    } catch (error) {
      setProfileError("Audio-Freigabe konnte nicht geändert werden: " + String(error));
    } finally {
      setAudioConsentBusy(false);
    }
  };

  const createProfile = () => {
    setEditingProfile({
      id: "custom-" + crypto.randomUUID(),
      displayName: "Neues Spielprofil",
      executableNames: ["game.exe"],
      preferredStrategy: "native_first",
      deadzoneLeft: 0.08,
      deadzoneRight: 0.08,
      invertX: false,
      invertY: false,
      audioCaptureEnabled: false,
    });
    setProfileError("");
  };

  const saveProfile = async () => {
    if (!editingProfile) return;
    try {
      await invoke("save_game_profile", { profile: editingProfile });
      // New-profile audio consent is deliberately applied after persistence,
      // because the backend consent command only updates existing profiles.
      if (editingProfile.audioCaptureEnabled) {
        await invoke("set_game_audio_capture_consent", {
          profileId: editingProfile.id,
          enabled: true,
        });
      }
      setProfiles((current) => {
        const savedProfile = { ...editingProfile };
        const existingIndex = current.findIndex((profile) => profile.id === savedProfile.id);
        if (existingIndex < 0) return [...current, savedProfile];
        return current.map((profile) => profile.id === savedProfile.id ? savedProfile : profile);
      });
      setEditingProfile(null);
      setProfileError("");
    } catch (error) {
      setProfileError("Profil konnte nicht gespeichert werden: " + String(error));
    }
  };

  const deleteProfile = async (profile: GameProfile) => {
    if (profile.id === "gta-v" || profile.id === "steam") return;
    if (!window.confirm("Spielprofil „" + profile.displayName + "“ wirklich dauerhaft löschen?")) return;
    try {
      await invoke("delete_game_profile", { profileId: profile.id });
      setProfiles((current) => current.filter((item) => item.id !== profile.id));
      setEditingProfile((current) => current?.id === profile.id ? null : current);
      setProfileError("");
    } catch (error) {
      setProfileError("Profil konnte nicht gelöscht werden: " + String(error));
    }
  };


  const removeXInputDriver = async () => {
    const accepted = window.confirm(
      "HIDMaestro-Treiber entfernen? Das kann auch andere Programme beeinträchtigen, die HIDMaestro verwenden. Der offizielle Uninstaller zeigt vor dem Entfernen eine Vorschau. Fortfahren?"
    );
    if (!accepted) return;
    try {
      await invoke("remove_xinput_driver");
      setDriverMessage("Der HIDMaestro-Uninstaller wurde mit Windows-UAC geöffnet. Bitte seine Vorschau prüfen.");
    } catch (e) {
      setDriverMessage(String(e));
    }
  };

  const installDriver = async () => {
    const accepted = window.confirm("HIDMaestro-Treiber jetzt installieren? Dafür wird Windows-Administratorzugriff benötigt. Der Treiber wird systemweit installiert. Secure Boot und die Windows-Treibersignaturprüfung bleiben aktiviert. Fortfahren?");
    if (!accepted) return;
    setDriverBusy(true);
    setDriverMessage("Treiberinstallation wird gestartet. Bitte die Windows-UAC-Abfrage bestätigen …");
    try {
      const result = await invoke<string>("install_xinput_driver");
      setDriverMessage(result);
    } catch (e) {
      setDriverMessage("Treiberinstallation fehlgeschlagen: " + String(e));
    } finally { setDriverBusy(false); }
  };

  const installHidHide = async () => {
    const accepted = window.confirm(
      "HidHide für die universelle Controller-Kompatibilität installieren?\n\nController Hub installiert den offiziellen, digital signierten Nefarius-HidHide-Treiber systemweit. Windows fragt dafür nach Administratorrechten. Der Treiber filtert Controller-Geräte auf Kernel-Ebene. Ein Windows-Neustart kann erforderlich sein. Fortfahren?"
    );
    if (!accepted) return;
    setHidhideBusy(true);
    setHidhideMessage("Prüfe den mitgelieferten Installer-Hash. Bitte die Windows-UAC-Abfrage bestätigen …");
    try {
      const result = await invoke<string>("install_hidhide_driver");
      setHidhideMessage(result);
    } catch (error) {
      setHidhideMessage("HidHide-Installation fehlgeschlagen: " + String(error));
    } finally {
      setHidhideBusy(false);
    }
  };

  const checkForUpdates = async () => {
    if (!UPDATER_ENABLED) {
      setUpdateState("disabled");
      setUpdateMessage("Der Update-Dienst ist für diesen Build nicht aktiviert.");
      return;
    }
    setUpdateState("checking");
    setUpdateMessage("Suche nach einer neuen Version …");
    try {
      const result = await check();
      setAvailableUpdate(result);
      if (result) {
        setUpdateState("available");
        setUpdateMessage(`Version ${result.version} ist verfügbar.`);
      } else {
        setUpdateState("current");
        setUpdateMessage("Controller Hub ist auf dem neuesten Stand.");
      }
    } catch (e) {
      setUpdateState("error");
      setUpdateMessage(`Update-Prüfung fehlgeschlagen: ${String(e)}`);
    }
  };

  // Check the configured channel shortly after startup so users are informed
  // about signed updates without having to discover the Updates page first.
  // The check is intentionally read-only; installation remains an explicit action.
  useEffect(() => {
    if (!UPDATER_ENABLED) return;
    const startupCheck = window.setTimeout(() => {
      void checkForUpdates();
    }, 1500);
    return () => window.clearTimeout(startupCheck);
  }, []);

  const installAvailableUpdate = async () => {
    if (!availableUpdate) return;
    // Never interrupt a virtual controller session during an update.
    if (compatibilityRunning) {
      setUpdateState("error");
      setUpdateMessage("Update blockiert: Stoppe zuerst die aktive Controller-Kompatibilität. Eine laufende Sitzung wird nicht unterbrochen.");
      return;
    }
    setUpdateState("installing");
    setUpdateProgress(0);
    setUpdateMessage("Update wird sicher heruntergeladen …");
    let downloaded = 0;
    let total = 0;
    try {
      // Disarm FiveM-only output producers before NSIS starts. The backend
      // independently resets both triggers when the HID/controller service exits.
      if (FIVEM_ENABLED) {
        // Fail closed: never let the updater proceed if the trigger reset or
        // telemetry shutdown cannot be confirmed by the native backend.
        await invoke("set_fivem_local_drive_assist", { enabled: false });
        setLocalDriveAssist(false);
        await invoke("stop_fivem_telemetry");
      }
      // Always ask the native XInput service to confirm a safe shutdown before
      // NSIS starts. The frontend flag can be stale after a helper crash or
      // reconnect, while the installer hook independently blocks active helpers.
      // Builds without the XInput feature do not expose this command.
      if (XINPUT_ENABLED) {
        await invoke("stop_xinput_compatibility");
      }
      await availableUpdate.downloadAndInstall((event) => {
        if (event.event === "Started") {
          total = event.data.contentLength ?? 0;
          setUpdateMessage("Download gestartet …");
        } else if (event.event === "Progress") {
          downloaded += event.data.chunkLength;
          if (total > 0) {
            const percent = Math.min(100, Math.round((downloaded / total) * 100));
            setUpdateProgress(percent);
            setUpdateMessage(`Update wird geladen: ${percent}%`);
          } else {
            setUpdateMessage("Update wird heruntergeladen …");
          }
        } else if (event.event === "Finished") {
          setUpdateProgress(100);
          setUpdateState("restarting");
          setUpdateMessage("Download abgeschlossen. Controller Hub wird neu gestartet …");
        }
      });
      await relaunch();
    } catch (e) {
      setUpdateState("error");
      setUpdateMessage(`Update konnte nicht installiert werden: ${String(e)}`);
    }
  };

  const connected = devices.length > 0 || Boolean(status?.controllerConnected);
  const title = nav.find((item) => item.id === active)?.label ?? "Übersicht";
  const device = devices[0];

  const runWindowAction = (action: () => Promise<void>) => {
    void action().catch((error) => {
      setRuntimeError(`Fenstersteuerung fehlgeschlagen: ${String(error)}`);
    });
  };


  return (
    <main className="app-shell">
      <div className="window-titlebar">
        <div
          className="window-drag-region"
          data-tauri-drag-region="true"
          role="presentation"
          onMouseDown={(event) => {
            if (event.button === 0) runWindowAction(() => appWindow.startDragging());
          }}
          onDoubleClick={() => runWindowAction(() => appWindow.toggleMaximize())}
        ><div className="window-app-brand" data-tauri-drag-region="true"><PlaystationMark/><span className="window-brand-copy"><strong>Controller Hub</strong><small>DualSense für PC</small></span><span className="window-version-pill">v{status?.appVersion ?? "0.3.1-dev.1"}</span></div></div>
        <div className="window-controls">
          <button
            type="button"
            aria-label="Minimieren"
            title="Minimieren"
            onClick={(event) => {
              event.stopPropagation();
              runWindowAction(() => appWindow.minimize());
            }}
          ><Minus size={14} strokeWidth={1.7} /></button>
          <button
            type="button"
            aria-label="Maximieren oder Wiederherstellen"
            title="Maximieren / Wiederherstellen"
            onClick={(event) => {
              event.stopPropagation();
              runWindowAction(() => appWindow.toggleMaximize());
            }}
          ><Square size={14} strokeWidth={1.7} /></button>
          <button
            type="button"
            aria-label="Schließen"
            title="Schließen"
            className="window-close"
            onClick={async (event) => {
              event.stopPropagation();
              if (compatibilityRunning) {
                const accepted = window.confirm("Die Controller-Kompatibilität ist noch aktiv. Vor dem Schließen wird versucht, den virtuellen Controller sauber zu stoppen. Fortfahren?");
                if (!accepted) return;
                try {
                  if (compatibilityRunning) {
                    await invoke("stop_xinput_compatibility");
                    setCompatibilityRunning(false);
                    setCompatibilityGame(null);
                  }
                } catch (error) {
                  setRuntimeError("Controller Hub bleibt geöffnet, weil der XInput-Helfer nicht sauber gestoppt werden konnte: " + String(error));
                  return;
                }
              }
              runWindowAction(() => appWindow.close());
            }}
          ><X size={16} strokeWidth={1.8} /></button>
        </div>
      </div>
      <aside className="sidebar">
        <div className="brand">
          <div className="brand-mark"><PlaystationMark /></div>
          <div className="brand-name">Controller Hub</div>
        </div>
        <nav className="navigation" aria-label="Hauptnavigation">
          {nav.map(({ id, label, Icon }) => (
            <button key={id} className={"nav-link " + (active === id ? "active" : "")} onClick={() => setActive(id)} aria-current={active === id ? "page" : undefined}>
              <Icon size={34} strokeWidth={1.7} /><span>{label}</span>
            </button>
          ))}
        </nav>
        <div className="sidebar-footer">
          <span className={"sidebar-connection-dot " + (connected ? "online" : "")} />
          <span>{connected ? "Controller verbunden" : "Controller getrennt"}</span>
          
        </div>
      </aside>

      <section className="main-area">
        {active === "overview" ? (
          <div className="dashboard-page dashboard-reference">
            <header className="dashboard-welcome">
              <div><h1>Willkommen zurück</h1><p>Dein Controller. Deine Spiele. Volle Kontrolle.</p></div>
            </header>
            <div className="reference-top-grid">
              <section className="reference-panel reference-controller">
                <div className="reference-controller-visual"><img src="/gta6-dualsense.webp" alt="GTA VI DualSense Wireless Controller" /></div>
                <div className="reference-controller-info">
                  <h2>{device?.model ?? "DualSense™ Wireless Controller"}</h2>
                  <span className={"reference-usb-pill " + (connected ? "online" : "")}><Usb size={16}/>{connected ? "Verbunden (USB)" : "Nicht verbunden"}</span>
                  <div className="reference-status-line"><Battery size={18}/><span>Akku</span><strong>{input?.batteryPercent != null ? input.batteryPercent + " %" : "—"}</strong></div>
                  <div className="reference-battery-track"><i style={{width:(input?.batteryPercent ?? 0)+"%"}} /></div>
                  <div className="reference-status-line"><Activity size={18}/><span>Rumble (Vibration)</span><strong>Hardwaretest</strong></div>
                  <div className="reference-status-line"><Gamepad2 size={18}/><span>Adaptive Trigger</span><strong>Hardwaretest</strong></div>
                  <div className="reference-status-line"><Zap size={18}/><span>LED / Licht</span><strong>Controller</strong></div>
                </div>
              </section>
              <section className="reference-panel reference-profile">
                <div className="reference-panel-heading"><Layers3 size={25}/><h2>Aktives Profil</h2></div>
                <button className="reference-profile-current" onClick={()=>setActive("profiles")}><Gamepad2 size={28}/><strong>{activeGameProfile?.displayName ?? "Standard (Allgemein)"}</strong><ChevronRight size={22}/></button>
                <div className="reference-profile-actions"><button onClick={()=>setActive("profiles")}><RefreshCw size={17}/>Profil wechseln</button><button onClick={()=>setActive("profiles")}><SlidersHorizontal size={17}/>Bearbeiten</button><button onClick={()=>setActive("profiles")}><span className="reference-plus">+</span>Neu</button></div>
              </section>
            </div>
            <div className="reference-middle-grid">
              <section className="reference-panel reference-quick">
                <div className="reference-panel-heading"><Zap size={25}/><h2>Schnellaktionen</h2></div>
                <div className="reference-action-grid">
                  <button onClick={()=>setActive("games")}><Gamepad2 size={28}/><span>Spiele<br/>verwalten</span></button>
                  <button onClick={()=>setActive("profiles")}><SlidersHorizontal size={28}/><span>Profil-<br/>Einstellungen</span></button>
                  <button onClick={()=>setActive("updates")}><Layers3 size={28}/><span>Treiber<br/>verwalten</span></button>
                  <button onClick={()=>void checkForUpdates()}><Download size={28}/><span>Updates<br/>prüfen</span></button>
                </div>
              </section>
              <section className="reference-panel reference-games">
                <button className="reference-games-heading" onClick={()=>setActive("games")}><Gamepad2 size={28}/><span><strong>Spiele</strong><small>Verwalte deine Spiele und Profile</small></span><ChevronRight size={22}/></button>
                <div className="reference-game-grid">
                  {FIVEM_ENABLED ? <button onClick={()=>setActive("games")}><strong className="reference-game-mark fivem">F</strong><span>FiveM<small>(GTA RP)</small></span></button> : <button onClick={()=>setActive("games")}><Gamepad2 size={30}/><span>Spiele<small>Integrationen</small></span></button>}
                  <button onClick={()=>setActive("games")}><strong className="reference-game-mark gtav">V</strong><span>GTA V<small>Profil öffnen</small></span></button>
                  <button onClick={()=>setActive("games")}><Gamepad2 size={30}/><span>Weitere Spiele<small>(global)</small></span></button>
                  <button onClick={()=>setActive("games")}><span className="reference-plus">+</span><span>Spiel<small>hinzufügen</small></span></button>
                </div>
              </section>
            </div>
            <div className="reference-bottom-grid">
              <button className="reference-panel reference-latency" onClick={()=>setActive("latency")}>
                <div className="reference-panel-heading"><Gauge size={25}/><h2>Latenz / Performance</h2></div>
                <div className="reference-latency-visual">
                  <strong className="reference-latency-value">{hidLatency?.averageIntervalUs != null ? "Ø "+(hidLatency.averageIntervalUs/1000).toFixed(1)+" ms" : "Ø —"}</strong>
                  <svg className="reference-latency-chart" viewBox="0 0 190 44" role="img" aria-label="Verlauf der letzten USB-Report-Abstände"><defs><linearGradient id="latencyFill" x1="0" x2="0" y1="0" y2="1"><stop offset="0" stopColor="#00e78c" stopOpacity=".28"/><stop offset="1" stopColor="#00e78c" stopOpacity="0"/></linearGradient></defs>{(() => { const intervals = hidLatency?.recentIntervalsUs; return intervals && intervals.length > 1 ? <><polygon points={"2,42 " + buildLatencyChartPoints(intervals) + " 188,42"} fill="url(#latencyFill)"/><polyline points={buildLatencyChartPoints(intervals)} fill="none" stroke="#00e78c" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round"/></> : <text x="95" y="25" fill="#8294ad" fontSize="9" textAnchor="middle">Warte auf USB-Reports …</text>; })()}</svg>
                </div>
                <div className="reference-latency-footer"><span>P95: {hidLatency?.p95IntervalUs != null ? (hidLatency.p95IntervalUs/1000).toFixed(1)+" ms" : "—"} <i>•</i> Jitter: {(hidLatency?.intervalSamples ?? 0) > 1 && hidLatency?.jitterUs != null ? (hidLatency.jitterUs/1000).toFixed(2)+" ms" : "—"}</span><strong><i/> USB-Intervall</strong></div>
              </button>
              <section className="reference-panel reference-driver">
                <div className="reference-panel-heading"><Layers3 size={25}/><h2>Treiber <small>(HIDMaestro)</small></h2></div>
                <div className="reference-driver-status"><span className="reference-driver-current">{driverInstallSucceeded ? "Aktueller Treiber installiert" : "Treiberstatus prüfen"}</span><span className={"reference-driver-badge " + (driverInstallSucceeded ? "is-active" : "is-unverified")}>{driverInstallSucceeded ? <><CheckCircle2 size={15}/> Treiber aktiv</> : <>Nicht bestätigt</>}</span></div>
                <button onClick={()=>setActive("updates")}><RefreshCw size={16}/>Treiber verwalten</button>
              </section>
              <section className="reference-panel reference-updates">
                <div className="reference-panel-heading"><Download size={25}/><h2>Updates</h2></div>
                <p>{updateMessage || "Du nutzt die neueste Dev-Version."}</p>
                <span className="reference-version-pill"><i/> {status?.appVersion ?? "Dev-Version"}</span>
                <button onClick={()=>void checkForUpdates()} disabled={updateState==="checking"||updateState==="installing"}><RefreshCw size={16}/>Auf Updates prüfen</button>
              </section>
            </div>
          </div>
        ) : active === "controller" ? (
          <div className="console-page controller-page">
            <div className="console-page-heading">
              <div className="console-eyebrow">CONTROLLER HUB / CONTROLLER</div>
              <h1>Controller</h1>
              <p>Dein DualSense – Verbindung, Eingaben und Hardwaretests an einem Ort.</p>
            </div>
            <section className="device-summary-card">
              <div className="summary-controller-mark"><Gamepad2 size={34} /></div>
              <div className="summary-copy"><strong>{device?.model ?? "DualSense Wireless Controller"}</strong><span>{device?.name ?? "Warte auf USB-Verbindung"}</span></div>
              <div className="summary-meta"><span>VERBINDUNG</span><strong>{connected ? "Verbunden · " + (device?.transport ?? "USB") : "Nicht verbunden"}</strong></div>
              <div className="summary-meta"><span>AKKUSTAND</span><strong>{input?.batteryPercent != null ? input.batteryPercent + "%" : "—"}</strong></div>
              <div className={"summary-state " + (connected ? "online" : "")}><i />{connected ? "Aktiv" : "Wartet"}</div>
            </section>
            <div className="controller-tester-intro">
              <div><div className="console-eyebrow">LIVE-DIAGNOSE</div><h2>Controller-Tester</h2></div>
              <span className={"live-state " + (input ? "online" : "")}><i />{input ? "Signal empfangen" : "Warte auf Eingaben"}</span>
            </div>

            <div className="tester-main-grid">
              <section className="tester-card tester-analog-card">
                <div className="tester-card-heading"><div><div className="console-eyebrow">ANALOGE EINGABEN</div><h2>Analogsticks</h2></div><span className="tester-live-tag">{input ? "LIVE" : "KEIN SIGNAL"}</span></div>
                <div className="tester-stick-grid">
                  {[
                    { id: "left", label: "LINKER STICK", x: input?.leftStickX ?? 128, y: input?.leftStickY ?? 128 },
                    { id: "right", label: "RECHTER STICK", x: input?.rightStickX ?? 128, y: input?.rightStickY ?? 128 },
                  ].map((stick) => (
                    <div className="tester-stick-panel" key={stick.id}>
                      <div className="tester-stick-label">{stick.label}</div>
                      <div className="tester-stick-visual"><span className="tester-stick-axis tester-stick-axis-x" /><span className="tester-stick-axis tester-stick-axis-y" /><span className="tester-stick-ring tester-stick-ring-outer" /><span className="tester-stick-ring tester-stick-ring-inner" /><i className="tester-stick-dot" style={{ transform: "translate(calc(-50% + " + ((stick.x - 128) * 0.32) + "px), calc(-50% + " + ((stick.y - 128) * 0.32) + "px))" }} /></div>
                      <div className="tester-axis-values"><span>X <strong>{stick.x}</strong></span><span>Y <strong>{stick.y}</strong></span></div>
                    </div>
                  ))}
                </div>
                <p className="tester-footnote">Bewege beide Sticks in alle Richtungen und prüfe, ob sie sauber in die Mitte zurückkehren.</p>
              </section>

              <section className="tester-card tester-dpad-card">
                <div className="tester-card-heading"><div><div className="console-eyebrow">RICHTUNGSEINGABE</div><h2>D-Pad</h2></div><span className="tester-value-pill">{input ? input.dpad : "—"}</span></div>
                <div className="tester-dpad-grid">
                  {dpadCells.map((cell) => <div key={cell.value} className={"tester-dpad-cell " + (input && input.dpad === cell.value && cell.value !== 8 ? "active" : "") + (cell.value === 8 ? " neutral" : "")} title={cell.label}>{cell.symbol}</div>)}
                </div>
                <p className="tester-footnote">{input ? (input.dpad === 8 ? "Keine Richtung gedrückt." : "D-Pad-Eingabe erkannt.") : "Warte auf D-Pad-Eingabe."}</p>
              </section>

              <section className="tester-card tester-trigger-card">
                <div className="tester-card-heading"><div><div className="console-eyebrow">ANALOGE SCHULTERTASTEN</div><h2>Trigger</h2></div><span className="tester-live-tag">{input ? "LIVE" : "KEIN SIGNAL"}</span></div>
                {[
                  { label: "L2", value: input?.leftTrigger ?? 0, pressed: Boolean(input?.l2Pressed) },
                  { label: "R2", value: input?.rightTrigger ?? 0, pressed: Boolean(input?.r2Pressed) },
                ].map((trigger) => (
                  <div className="tester-trigger-row" key={trigger.label}>
                    <div className="tester-trigger-copy"><strong>{trigger.label}</strong><span>{Math.round((trigger.value / 255) * 100)}%</span></div>
                    <div className="tester-trigger-track"><span style={{ width: ((trigger.value / 255) * 100) + "%" }} /></div>
                    <small>{trigger.pressed ? "Gedrückt" : trigger.value > 0 ? "Teilweise betätigt" : "Nicht gedrückt"}</small>
                  </div>
                ))}
              </section>
            </div>

            <section className="tester-card tester-buttons-card">
              <div className="tester-card-heading"><div><div className="console-eyebrow">TASTEN-ERKENNUNG</div><h2>Buttons</h2></div><span className="tester-live-tag">{input ? "LIVE" : "KEIN SIGNAL"}</span></div>
              <div className="tester-button-groups">
                {testerButtonGroups.map((group) => (
                  <div className="tester-button-group" key={group.title}>
                    <div className="tester-group-title">{group.title}</div>
                    <div className="tester-button-grid">
                      {group.buttons.map((button) => (
                        <div key={button.key} className={["tester-button", input?.[button.key] ? "pressed" : "", "tone" in button ? "tone-" + button.tone : ""].filter(Boolean).join(" ")}>
                          <strong>{button.symbol}</strong><span>{button.label}</span>
                        </div>
                      ))}
                    </div>
                  </div>
                ))}
              </div>
              <p className="tester-footnote">Drücke jede Taste einzeln. Aktive Tasten werden blau hervorgehoben.</p>
            </section>

            <section className="tester-card tester-output-card">
              <div className="tester-card-heading"><div><div className="console-eyebrow">HAPTIK & AUSGABE</div><h2>Hardware-Tests</h2></div><span className="tester-output-tag">USB · EXPERIMENTELL</span></div>
              <p className="tester-footnote tester-output-warning">Rumble und Trigger-Effekte senden echte Ausgabebefehle. Bitte nicht während eines laufenden Spiels testen.</p>
              <div className="output-actions">
                <button className="test-action" disabled={!connected} onClick={() => void runHardwareTest("test_controller_rumble")}>Rumble testen</button>
                {["soft", "firm", "weapon", "off"].map((name) => <button className="test-action" disabled={!connected} key={name} onClick={() => void runHardwareTest("apply_trigger_preset", { name })}>{name === "off" ? "Trigger zurücksetzen" : "Trigger: " + (name === "weapon" ? "Weapon" : name === "soft" ? "Soft" : "Firm")}</button>)}
              </div>
              {hardwareMessage && <p className="output-feedback">{hardwareMessage}</p>}
            </section>

          </div>
        ) : active === "latency" && FIVEM_ENABLED ? (
          <div className="console-page latency-page">
            <div className="console-page-heading"><div className="console-eyebrow">CONTROLLER HUB / PERFORMANCE</div><h1>Latency Lab</h1><p>Echtzeitmessung, Auswertung und Vergleich deiner DualSense-Eingaben.</p></div>
            <section className="latency-status-card">
              <div className="latency-status-copy"><span className={"latency-live-dot " + (latencyRunning ? "active" : "")} /><div><strong>{latencyRunning ? "Messung läuft" : "Messung pausiert"}</strong><small>{connected ? "DualSense über USB erkannt" : "Controller verbinden, um Eingaben zu messen"}</small></div></div>
              <button className="console-primary-button" disabled={!connected && !latencyRunning} onClick={() => {
                if (latencyRunning) {
                  latencyRunningRef.current = false;
                  setLatencyRunning(false);
                  const session = {
                    date: new Date().toLocaleString("de-DE"),
                    samples: latencyStats.samples,
                    average: latencyStats.average,
                    p95: latencyStats.p95,
                    maximum: latencyStats.maximum,
                    jitter: latencyStats.jitter,
                    changes: latencyStats.changes,
                    usbAverage: hidLatency?.averageIntervalUs != null ? hidLatency.averageIntervalUs / 1000 : null,
                    usbP95: hidLatency?.p95IntervalUs != null ? hidLatency.p95IntervalUs / 1000 : null,
                    usbP99: hidLatency?.p99IntervalUs != null ? hidLatency.p99IntervalUs / 1000 : null,
                    usbJitter: hidLatency?.jitterUs != null ? hidLatency.jitterUs / 1000 : null,
                    usbDelayed: hidLatency?.delayedReportIntervals ?? 0,
                    forwardCount: hidLatency?.forwardCount ?? 0,
                    forwardAge: hidLatency?.averageForwardAgeUs != null ? hidLatency.averageForwardAgeUs / 1000 : null,
                    pipeWrite: hidLatency?.averagePipeWriteUs != null ? hidLatency.averagePipeWriteUs / 1000 : null,
                  };
                  setLatencySessions((current) => {
                    const next = [session, ...current].slice(0, 20);
                    try { localStorage.setItem("controllerHubLatencySessions", JSON.stringify(next)); } catch { /* Storage is optional. */ }
                    return next;
                  });
                } else {
                  void invoke("reset_hid_latency_metrics").catch((error) => setRuntimeError("USB-Messung konnte nicht zurückgesetzt werden: " + String(error)));
                  latencyRef.current = { lastAt: 0, intervals: [], lastInput: "", changes: 0 };
                  latencyRunningRef.current = true;
                  setLatencyStats({ samples: 0, average: 0, p95: 0, maximum: 0, jitter: 0, changes: 0, lastInterval: 0 });
                  setLatencyRunning(true);
                }
              }}>{latencyRunning ? "Messung beenden & speichern" : "Messung starten"}</button>
            </section>
            <section className="tester-card latency-explainer">
              <div className="tester-card-heading"><div><div className="console-eyebrow">NATIVE USB-HID-TELEMETRIE</div><h2>Empfang der Controller-Reports</h2></div><span className="tester-output-tag">{hidLatency?.connected ? "LIVE" : "WARTET"}</span></div>
              <div className="latency-metric-grid">
                <article className="latency-metric-card"><span>Ø REPORT-ABSTAND</span><strong>{hidLatency?.averageIntervalUs != null ? (hidLatency.averageIntervalUs / 1000).toFixed(2) : "—"} <small>ms</small></strong><em>Monotone Zeitstempel direkt nach HID-Report-Empfang</em></article>
                <article className="latency-metric-card"><span>MEDIAN</span><strong>{hidLatency?.medianIntervalUs != null ? (hidLatency.medianIntervalUs / 1000).toFixed(2) : "—"} <small>ms</small></strong><em>50. Perzentil der Report-Abstände</em></article>
                <article className="latency-metric-card"><span>P95 / P99</span><strong>{hidLatency?.p95IntervalUs != null ? (hidLatency.p95IntervalUs / 1000).toFixed(2) : "—"} <small>/ {hidLatency?.p99IntervalUs != null ? (hidLatency.p99IntervalUs / 1000).toFixed(2) : "—"} ms</small></strong><em>Hohe Perzentile der Empfangsabstände</em></article>
                <article className="latency-metric-card"><span>MAXIMALER ABSTAND</span><strong>{hidLatency?.maximumIntervalUs != null ? (hidLatency.maximumIntervalUs / 1000).toFixed(2) : "—"} <small>ms</small></strong><em>Größter Abstand im rollierenden Fenster</em></article>
                <article className="latency-metric-card"><span>JITTER</span><strong>{hidLatency?.jitterUs != null ? (hidLatency.jitterUs / 1000).toFixed(2) : "—"} <small>ms</small></strong><em>Standardabweichung der Report-Abstände</em></article>
                <article className="latency-metric-card"><span>LETZTER REPORT</span><strong>{hidLatency?.lastReportAgeUs != null ? (hidLatency.lastReportAgeUs / 1000).toFixed(2) : "—"} <small>ms alt</small></strong><em>{hidLatency?.reportCount.toLocaleString("de-DE") ?? "0"} Reports empfangen</em></article>
                <article className="latency-metric-card"><span>VERSPÄTETE REPORT-ABSTÄNDE</span><strong>{hidLatency?.delayedReportIntervals.toLocaleString("de-DE") ?? "—"}</strong><em>Abstände über dem 1,5-fachen des beobachteten Medians</em></article>
                <article className="latency-metric-card"><span>USB-REPORT-INTERVALLE</span><strong>{hidLatency?.intervalSamples.toLocaleString("de-DE") ?? "—"}</strong><em>Bis zu 4.096 letzte Intervalle in der Statistik</em></article>
                <article className="latency-metric-card"><span>REPORT-ALTER BEIM WEITERLEITEN</span><strong>{hidLatency?.averageForwardAgeUs != null ? (hidLatency.averageForwardAgeUs / 1000).toFixed(2) : "—"} <small>ms Ø</small></strong><em>{hidLatency?.forwardCount.toLocaleString("de-DE") ?? "0"} Reports im universellen XInput-Pfad weitergeleitet</em></article>
                <article className="latency-metric-card"><span>PIPE-SCHREIBDAUER</span><strong>{hidLatency?.averagePipeWriteUs != null ? (hidLatency.averagePipeWriteUs / 1000).toFixed(3) : "—"} <small>ms Ø</small></strong><em>Gemessene Dauer von write_all zum XInput-Helfer</em></article>
                <article className="latency-metric-card"><span>LETZTES INTERVALL</span><strong>{hidLatency?.lastIntervalUs != null ? (hidLatency.lastIntervalUs / 1000).toFixed(2) : "—"} <small>ms</small></strong><em>Abstand zwischen den zwei letzten Reports</em></article>
              </div>
            </section>
            <div className="latency-metric-grid">
              <article className="latency-metric-card"><span>Ø APP-ABFRAGE</span><strong>{latencyStats.average.toFixed(2)} <small>ms</small></strong><em>Separater Abstand erfolgreicher UI-Abfragen</em></article>
              <article className="latency-metric-card"><span>P95 APP-ABFRAGE</span><strong>{latencyStats.p95.toFixed(2)} <small>ms</small></strong><em>95 % der UI-Abfrageabstände liegen darunter</em></article>
              <article className="latency-metric-card"><span>ERKANNTE ZUSTANDSÄNDERUNGEN</span><strong>{latencyStats.changes.toLocaleString("de-DE")}</strong><em>In der Oberfläche beobachtete Eingabeänderungen</em></article>
            </div>
            <section className="tester-card latency-explainer"><div className="tester-card-heading"><div><div className="console-eyebrow">MESSGRENZEN</div><h2>Was diese Messung aussagt</h2></div><span className="tester-output-tag">SOFTWAREMESSUNG</span></div><p>Die nativen Werte werden direkt nach dem erfolgreichen USB-HID-Report-Empfang mit einer monotonen Hochleistungsuhr erfasst. Angezeigt werden die Abstände zwischen empfangenen Reports – nicht die elektrische Bus-Pollingrate und nicht die physische Taste-zu-Report-Latenz. Die App-Abfragewerte sind davon getrennt.</p><p>Die Report-Statistik wertet ein rollierendes Fenster der letzten 4.096 Intervalle aus. Verspätete Report-Abstände werden relativ zum beobachteten Median (über 1,5×) gezählt. Im universellen XInput-Pfad messen wir zusätzlich das Alter des Reports beim Weiterleiten und die Dauer des Named-Pipe-Schreibvorgangs. Windows-Treiber, virtuelle Geräteverarbeitung und die Reaktion des Spiels liegen außerhalb dieser Messgrenze.</p></section>
            <section className="tester-card latency-history-card"><div className="tester-card-heading"><div><div className="console-eyebrow">VERLAUF</div><h2>Gespeicherte Messsitzungen</h2></div><button className="profile-cancel-button" onClick={() => { setLatencySessions([]); try { localStorage.removeItem("controllerHubLatencySessions"); } catch { /* Storage is optional. */ } }}>Verlauf löschen</button></div>{latencySessions.length ? <div className="latency-history-list">{latencySessions.map((session, index) => <div className="latency-history-row" key={session.date + index}><div><strong>{session.date}</strong><small>{session.samples.toLocaleString("de-DE")} Intervalle · {session.changes.toLocaleString("de-DE")} Änderungen</small></div><span>Ø {session.average.toFixed(2)} ms</span><span>P95 {session.p95.toFixed(2)} ms</span><span>Jitter {session.jitter.toFixed(2)} ms</span>{session.usbAverage != null && <span>USB Ø {session.usbAverage.toFixed(2)} ms</span>}{session.usbP95 != null && <span>USB P95 {session.usbP95.toFixed(2)} ms</span>}{session.usbP99 != null && <span>USB P99 {session.usbP99.toFixed(2)} ms</span>}{session.usbDelayed != null && <span>Verspätete Abstände {session.usbDelayed}</span>}{session.forwardCount != null && <span>Weiterleitungen {session.forwardCount}</span>}{session.forwardAge != null && <span>Weiterleitungsalter Ø {session.forwardAge.toFixed(2)} ms</span>}{session.pipeWrite != null && <span>Pipe Ø {session.pipeWrite.toFixed(3)} ms</span>}</div>)}</div> : <p className="tester-footnote">Noch keine gespeicherten Messungen. Starte eine Messung und beende sie, um eine Sitzung abzulegen.</p>}</section>
          </div>
        ) : active === "haptics" ? (
          <div className="console-page haptics-page haptic-intelligence-v2">
            <div className="haptic-v2-heading">
              <div className="console-eyebrow">CONTROLLER HUB / <span>HAPTIC INTELLIGENCE</span></div>
              <div className="haptic-v2-title">
                <Activity size={43} strokeWidth={1.8} />
                <div><h1>HAPTIC <span>INTELLIGENCE</span></h1><p>Intelligente, kontextbasierte Haptik für ein realistischeres Spielerlebnis.</p></div>
              </div>
              <div className="haptic-v2-controller-art" aria-hidden="true"><Gamepad2 size={190} strokeWidth={1.05} /></div>
            </div>

            <section className={"haptic-v2-master " + (hapticEnabled ? "enabled" : "disabled")}>
              <div className="haptic-v2-master-icon"><Activity size={43} /></div>
              <div className="haptic-v2-master-copy">
                <h2>Haptic Intelligence</h2>
                <p>Adaptive Vibrations- und Trigger-Steuerung mit intelligenter Ereignisverarbeitung.</p>
                <span className={"haptic-v2-pill " + (hapticEnabled ? "on" : "off")}><i />{hapticEnabled ? "AKTIVIERT" : "DEAKTIVIERT"}</span>
              </div>
              <button className={"haptic-v2-switch " + (hapticEnabled ? "on" : "")} role="switch" aria-checked={hapticEnabled} aria-label="Haptic Intelligence aktivieren oder deaktivieren" disabled={hapticLoading} onClick={() => void persistHapticSettings(!hapticEnabled, hapticIntensity)}>
                <span />
              </button>
            </section>

            <div className="haptic-v2-grid">
              <div className="haptic-v2-left">
                <section className="haptic-v2-card haptic-v2-intensity">
                  <div className="haptic-v2-card-title">
                    <SlidersHorizontal size={27} />
                    <div><h2>Intensität</h2><p>Stärke der haptischen Effekte anpassen.</p></div>
                    <strong>{hapticIntensity} <small>%</small></strong>
                  </div>
                  <input aria-label="Haptik-Intensität" type="range" min="0" max="100" value={hapticIntensity} disabled={hapticLoading} onChange={(event) => setHapticIntensity(Number(event.target.value))} />
                  <div className="haptic-v2-range-labels"><span>Dezent</span><span>Kräftig</span></div>
                  <button className="haptic-v2-save" disabled={hapticLoading} onClick={() => void persistHapticSettings(hapticEnabled, hapticIntensity)}>{hapticLoading ? "Speichert …" : "Intensität speichern"} <ChevronRight size={16} /></button>
                  {hapticMessage && <div className="haptic-v2-feedback">{hapticMessage}</div>}
                </section>

                <section className="haptic-v2-card haptic-v2-features">
                  <div className="haptic-v2-card-title"><Layers3 size={27} /><div><h2>Komponenten</h2><p>Stand der integrierten Haptik-Bausteine.</p></div></div>
                  <div className="haptic-v2-feature-grid">
                    <div><Zap size={23} /><strong>Regelkern</strong><span className="ready">Integriert</span></div>
                    <div><ShieldCheck size={23} /><strong>Einstellungen</strong><span className="ready">Gespeichert</span></div>
                    <div><Activity size={23} /><strong>FiveM-Events</strong><span className="pending">In Arbeit</span></div>
                    <div><Gamepad2 size={23} /><strong>Motor-Ausgabe</strong><span className="pending">Noch offen</span></div>
                  </div>
                </section>
              </div>

              <section className="haptic-v2-card haptic-v2-engine">
                <div className="haptic-v2-card-title"><Gauge size={28} /><div><h2>Haptic-Engine</h2><p>Status der Haptik-Verarbeitung.</p></div></div>
                <div className="haptic-v2-engine-list">
                  <div><span className="state-check">✓</span><strong>Regelbasierter Kern</strong><em className="ready">Integriert</em></div>
                  <div><span className="state-check">✓</span><strong>Lokale Speicherung</strong><em className="ready">Aktiv</em></div>
                  <div><span className="state-pending">…</span><strong>FiveM-Ereigniserkennung</strong><em className="pending">Ausstehend</em></div>
                  <div><span className="state-pending">…</span><strong>Live-Motorsteuerung</strong><em className="pending">Ausstehend</em></div>
                  <div><span className="state-pending">…</span><strong>Performance-Messung</strong><em className="pending">Ausstehend</em></div>
                </div>
                <p className="haptic-v2-engine-note">Die Anzeige zeigt den tatsächlichen Entwicklungsstand. Nicht freigeschaltete Funktionen werden erst nach Integration und Hardwaretests als aktiv markiert.</p>
              </section>
            </div>

            <section className="haptic-v2-note">
              <ShieldCheck size={25} />
              <div><strong>Für minimale Systemlast entwickelt</strong><span>Ereignisbasierte Verarbeitung ohne Blockieren des Controller-Eingabepfads. CPU-, RAM- und Latenzwerte werden vor der Freigabe gemessen.</span></div>
            </section>
          </div>
        ) : active === "profiles" ? (
          <div className="console-page">
            <div className="console-page-heading"><div className="console-eyebrow">CONTROLLER HUB / PROFILE</div><h1>Profile</h1><p>Deine gespeicherten Controller-Konfigurationen.</p></div>
            <button className="console-primary-button" onClick={createProfile}>Neues Spielprofil erstellen</button>
            {profileError && <p className="profile-error">{profileError}</p>}
            {XINPUT_ENABLED && <section className="tester-card tester-output-card">
              <div className="tester-card-heading">
                <div><div className="console-eyebrow">UNIVERSAL CONTROLLER COMPATIBILITY</div><h2>Controller-Kompatibilitätsmodus</h2></div>
                <span className={"tester-output-tag " + (compatibilityRunning ? "channel-state" : "")}>{compatibilityRunning ? "XINPUT AKTIV" : universalXInputEnabled ? "BEREIT" : "NATIV"}</span>
              </div>
              <p className="tester-footnote">
                Aktiviert die systemweite virtuelle Xbox-Steuerung für Spiele mit XInput-Unterstützung. HidHide maskiert dabei den physischen DualSense für Spiele, während Controller Hub weiter darauf zugreifen kann. Deaktiviert beendet die virtuelle Ausgabe und gibt den physischen Controller für native Unterstützung frei. Raw-Input-Spiele können den physischen Controller trotz Maskierung unter Umständen weiterhin erkennen.
              </p>
              <div className="tester-card-heading">
                <div><strong>{universalXInputEnabled ? "Universeller XInput-Modus" : "Native DualSense-Unterstützung"}</strong><p className="tester-footnote">{universalXInputEnabled ? "Der virtuelle Xbox-Controller wird bei verbundenem DualSense automatisch gestartet." : "Die virtuelle Xbox-Ausgabe bleibt aus. Native Controller-Unterstützung des Spiels kann verwendet werden."}</p></div>
                <button className={"haptic-v2-switch " + (universalXInputEnabled ? "on" : "")} role="switch" aria-checked={universalXInputEnabled} aria-label="Universelle XInput-Kompatibilität aktivieren oder deaktivieren" disabled={compatibilitySettingsLoading || compatibilitySettingsBusy} onClick={() => void persistCompatibilityMode(!universalXInputEnabled)}>
                  <span />
                </button>
              </div>
              {compatibilityGame && compatibilityRunning && <p className="output-feedback">Ausgabe: {compatibilityGame}</p>}
              {compatibilityMessage && <p className="output-feedback">{compatibilityMessage}</p>}
              <p className="tester-footnote">Haptic Intelligence bleibt in beiden Modi aktiv und gibt eigene Effekte über den separaten HID-Ausgabepfad aus. Die konfliktfreie Mischung mit gleichzeitig gesendeten nativen Spiel-Haptikreports wird noch separat validiert.</p>
            </section>}
            {FIVEM_ENABLED && <section className="tester-card tester-output-card profile-fivem-card">
              <div className="tester-card-heading">
                <div><div className="console-eyebrow">FIVEM / LOKALE TELEMETRIE</div><h2>Fahrzeug- und Motoranalyse</h2></div>
                <span className={"tester-output-tag " + (telemetry?.running ? "channel-state" : "")}>{telemetry?.running ? "CAPTURE LIVE" : "WARTET"}</span>
              </div>
              <p className="tester-footnote">Lokale Prozess-Audioanalyse ohne Server-Script. Die Werte sind technische Schätzungen und noch keine echten RPM-, Gang- oder Geschwindigkeitsdaten.</p>
              <div className="profile-editor fivem-reference-tools">
                <div className="tester-card-heading">
                  <div><div className="console-eyebrow">SERVERFREIER MODUS</div><h3>Lokale Fahrassistenz</h3></div>
                  <span className={"tester-output-tag " + (localDriveAssist ? "channel-state" : "")}>{localDriveAssist ? "AKTIV" : "INAKTIV"}</span>
                </div>
                <p className="tester-footnote">Nach deiner ausdrücklichen Aktivierung werden die physischen DualSense-Achsen R2 (Gas) und L2 (Bremse) in progressive Trigger-Widerstände umgesetzt. Die Funktion benötigt keine Server-Ressource und erkennt weder Fahrersitz noch Fahrzeugzustand automatisch.</p>
                <button className="test-action" disabled={localDriveAssistBusy || !connected || !telemetry?.running || !hapticEnabled} onClick={() => void toggleLocalDriveAssist()}>
                  {localDriveAssistBusy ? "Wird umgeschaltet …" : localDriveAssist ? "Fahrassistenz stoppen" : "Ich fahre – Fahrassistenz aktivieren"}
                </button>
                {!hapticEnabled && <p className="tester-footnote">Aktiviere zuerst Haptic Intelligence.</p>}
              </div>
              {telemetryMessage && <p className="output-feedback">{telemetryMessage}</p>}
              <div className="profile-editor fivem-reference-tools">
                <div className="tester-card-heading">
                  <div><div className="console-eyebrow">WINDOWS GRAPHICS CAPTURE / OCR</div><h3>HUD-Erkennung (Einzelaufnahme)</h3></div>
                  <span className={"tester-output-tag " + (hudCaptureConsent ? "channel-state" : "")}>{hudCaptureConsent ? "FREIGEGEBEN" : "GESPERRT"}</span>
                </div>
                <p className="tester-footnote">Erfasst ausschließlich ein sichtbares Fenster des verifizierten FiveM-Prozesses. Bilder werden nicht gespeichert. OCR liefert nur Geschwindigkeit, Drehzahl und Gang; es kann weder Fahrersitz noch Self-Learning oder adaptive Trigger freigeben. Hinweis: Windows.Media.Ocr ist offiziell nur für Desktop-Apps mit Package Identity unterstützt; im aktuellen NSIS-Build bleibt die OCR-Ausführung experimentell.</p>
                <div className="settings-row">
                  <div><strong>Lokale HUD-Aufnahme erlauben</strong><span>Deine Freigabe wird lokal gespeichert und kann jederzeit widerrufen werden.</span></div>
                  <button type="button" className="console-primary-button" disabled={!hudCaptureConsentLoaded || hudCaptureBusy} onClick={() => void updateHudCaptureConsent(!hudCaptureConsent)}>{!hudCaptureConsentLoaded ? "Freigabestatus wird geladen …" : hudCaptureBusy ? "Bitte warten …" : hudCaptureConsent ? "Freigabe widerrufen" : "Aufnahme freigeben"}</button>
                </div>
                <button className="test-action" disabled={!hudCaptureConsent || !telemetry?.running || hudCaptureBusy} onClick={() => void captureHudFrame()}>
                  {hudCaptureBusy ? "FiveM-Fenster wird erfasst …" : "HUD einmal auslesen"}
                </button>
                {hudCaptureMessage && <p className="output-feedback">{hudCaptureMessage}</p>}
              </div>
              <div className="latency-metric-grid">
                <article className="latency-metric-card"><span>FAHRZEUG-ZUORDNUNG</span><strong>{telemetry?.attribution?.role ? telemetry.attribution.role.replace(/_/g, " ") : "—"}</strong><em>{telemetry?.attribution?.mayDriveSelfHaptics ? "Eigene Fahrzeugdaten freigegeben" : "Keine Freigabe für eigene Fahrzeug-Haptik"}</em></article>
                <article className="latency-metric-card"><span>TELEMETRIE-FUSION</span><strong>{telemetry?.fusedTelemetry?.status ? telemetry.fusedTelemetry.status.replace(/_/g, " ") : "—"}</strong><em>{telemetry?.fusedTelemetry?.mayDriveSelfHaptics ? "Für eigene Fahrzeug-Haptik freigegeben" : "Nur Fallback / keine eigene Haptik"}</em></article>
                <article className="latency-metric-card"><span>ERKANNTER ZUSTAND</span><strong>{telemetry?.estimate.state ? telemetry.estimate.state.replace(/_/g, " ") : "—"}</strong><em>{telemetry?.estimate.valid ? "Schätzung gültig" : "Keine sichere Motorerkennung"}</em></article>
                <article className="latency-metric-card"><span>ANALYSE-KONFIDENZ</span><strong>{telemetry ? Math.round(telemetry.estimate.confidence * 100) + " %" : "—"}</strong><em>Konfidenz der aktuellen Audio-Inferenz</em></article>
                <article className="latency-metric-card"><span>MOTORAKTIVITÄT</span><strong>{telemetry ? Math.round(telemetry.estimate.engineActivity * 100) + " %" : "—"}</strong><em>Signalstärke, keine Drehzahl</em></article>
                <article className="latency-metric-card"><span>DATENALTER</span><strong>{telemetry && telemetry.estimate.sampleAgeMs < Number.MAX_SAFE_INTEGER ? telemetry.estimate.sampleAgeMs + " ms" : "—"}</strong><em>{telemetry?.processId ? "FiveM PID " + telemetry.processId : "Kein aktiver Capture-Prozess"}</em></article>
                <article className="latency-metric-card"><span>GTA-{referenceEdition.toUpperCase()}-REFERENZ</span><strong>{telemetry?.vehicleModel || "—"}</strong><em>{telemetry?.vehicleReferenceFound ? "In " + (referenceEdition === "legacy" ? "Legacy" : "Enhanced") + "-Datenbank gefunden" : "Keine bestätigte Referenzzuordnung"}</em></article>
                <article className="latency-metric-card"><span>SELF-LEARNING</span><strong>{telemetry?.selfLearningAuthorized ? "FREIGEGEBEN" : "GESPERRT"}</strong><em>{telemetry?.scene?.tracks?.length ?? 0} getrennte Szenenquelle(n) · {telemetry?.scene?.droppedObservations ?? 0} verworfen</em></article>
                <article className="latency-metric-card"><span>DUALSENSE R2 / L2</span><strong>{telemetry?.adaptiveTriggers ? Math.round(telemetry.adaptiveTriggers.throttleResistance * 100) + " % / " + Math.round(telemetry.adaptiveTriggers.brakeResistance * 100) + " %" : "GESPERRT"}</strong><em>{telemetry?.adaptiveTriggers ? "Adaptive Triggerwerte · Gas / Bremse" : "Warten auf frische Self-Telemetrie"}</em></article>
              </div>
              {telemetry?.attribution && <p className="tester-footnote">Zuordnungsgrund: {telemetry.attribution.reason.replace(/_/g, " ")} · {Math.round(telemetry.attribution.confidence * 100)} %. Audio allein wird niemals deinem eigenen Fahrzeug zugeordnet.</p>}
              {telemetry?.vehicleMatch?.label && <p className="output-feedback">Gelernter Fahrzeugtyp: {telemetry.vehicleMatch.label} · {Math.round(telemetry.vehicleMatch.confidence * 100)} %</p>}

              <div className="profile-editor fivem-reference-tools">
                <div className="tester-card-heading">
                  <div><div className="console-eyebrow">OFFLINE-REFERENZDATENBANK</div><h3>GTA-Fahrzeugdaten importieren</h3></div>
                  <span className="tester-output-tag">LOKAL</span>
                </div>
                <p className="tester-footnote">Importiert die originalen vehicles.meta und handling.meta aus deiner lokalen GTA-Installation. Legacy und Enhanced bleiben getrennt; Referenzwerte werden niemals als Live-Telemetrie behandelt.</p>
                <label className="profile-field">GTA-Version
                  <select value={referenceEdition} onChange={(event) => {
                    const edition = event.target.value as "legacy" | "enhanced";
                    setReferenceEdition(edition);
                    void invoke("set_gta_vehicle_reference_edition", { edition })
                      .catch((error) => setTelemetryMessage("GTA-Referenzedition konnte nicht umgestellt werden: " + String(error)));
                  }}>
                    <option value="legacy">GTA V Legacy (FiveM Legacy – primär)</option>
                    <option value="enhanced">GTA V Enhanced (separate Referenz)</option>
                  </select>
                </label>
                <label className="profile-field">vehicles.meta
                  <input type="file" accept=".meta,.xml,text/xml,application/xml" onChange={(event) => setVehiclesMetaFile(event.target.files?.[0] ?? null)} />
                  <span className="tester-footnote">{vehiclesMetaFile?.name ?? "Keine Datei ausgewählt"}</span>
                </label>
                <label className="profile-field">handling.meta
                  <input type="file" accept=".meta,.xml,text/xml,application/xml" onChange={(event) => setHandlingMetaFile(event.target.files?.[0] ?? null)} />
                  <span className="tester-footnote">{handlingMetaFile?.name ?? "Keine Datei ausgewählt"}</span>
                </label>
                <button className="test-action" disabled={!vehiclesMetaFile || !handlingMetaFile || referenceBusy} onClick={() => void importVehicleReference()}>
                  {referenceBusy ? "Daten werden geprüft und importiert …" : "Fahrzeugreferenz importieren"}
                </button>
              </div>
              <div className="profile-editor fivem-reference-tools">
                <div className="tester-card-heading">
                  <div><div className="console-eyebrow">KONTROLLIERTES LERNEN</div><h3>Eigenes Fahrzeug kalibrieren</h3></div>
                  <span className={"tester-output-tag " + (telemetry?.selfLearningAuthorized ? "channel-state" : "")}>{telemetry?.selfLearningAuthorized ? "FREIGEGEBEN" : "GESPERRT"}</span>
                </div>
                <p className="tester-footnote">Ein Profil wird nur gespeichert, wenn der lokale FiveM-Adapter aktuell den Fahrersitz bestätigt und die Fusion Gas und Bremse freigibt. Audio allein reicht nicht.</p>
                <label className="profile-field">Profilname
                  <input value={vehicleLabel} maxLength={64} placeholder="z. B. Sportwagen" onChange={(event) => setVehicleLabel(event.target.value)} />
                </label>
                <button className="test-action" disabled={!vehicleLabel.trim() || !telemetry?.selfLearningAuthorized || learningBusy} onClick={() => void labelCurrentVehicle()}>
                  {learningBusy ? "Profil wird gelernt …" : "Eigenes Fahrzeugprofil speichern"}
                </button>
              </div>

              {(telemetryMessage || telemetry?.lastError) && <p className="output-feedback">{telemetryMessage || telemetry?.lastError}</p>}
            </section>}
            {editingProfile && (
              <section className="profile-editor">
                <div className="tester-card-heading">
                  <div><div className="console-eyebrow">PROFILEINSTELLUNGEN</div><h2>{editingProfile.displayName}</h2></div>
                  <button className="profile-cancel-button" onClick={() => setEditingProfile(null)}>Abbrechen</button>
                </div>
                <label className="profile-field">Profilname
                  <input value={editingProfile.displayName} onChange={(event) => setEditingProfile({ ...editingProfile, displayName: event.target.value })} />
                </label>
                <label className="profile-field">Spielprozesse (.exe, durch Komma getrennt)
                  <input value={editingProfile.executableNames.join(", ")} onChange={(event) => setEditingProfile({ ...editingProfile, executableNames: event.target.value.split(",").map((name) => name.trim()).filter(Boolean) })} />
                </label>
                <label className="profile-field">Bevorzugte Eingabestrategie
                  <select value={editingProfile.preferredStrategy} onChange={(event) => setEditingProfile({ ...editingProfile, preferredStrategy: event.target.value })}>
                    <option value="native_first">Native Unterstützung bevorzugen</option>
                    <option value="compatibility">Kompatibilitätsmodus bevorzugen</option>
                  </select>
                </label>
                <div className="profile-editor-grid">
                  <label className="profile-field">Linke Deadzone
                    <input type="number" min="0" max="0.95" step="0.01" value={editingProfile.deadzoneLeft} onChange={(event) => setEditingProfile({ ...editingProfile, deadzoneLeft: Number(event.target.value) })} />
                  </label>
                  <label className="profile-field">Rechte Deadzone
                    <input type="number" min="0" max="0.95" step="0.01" value={editingProfile.deadzoneRight} onChange={(event) => setEditingProfile({ ...editingProfile, deadzoneRight: Number(event.target.value) })} />
                  </label>
                </div>
                <div className="profile-toggle-row">
                  <label><input type="checkbox" checked={editingProfile.invertX} onChange={(event) => setEditingProfile({ ...editingProfile, invertX: event.target.checked })} /> X-Achse invertieren</label>
                  <label><input type="checkbox" checked={editingProfile.invertY} onChange={(event) => setEditingProfile({ ...editingProfile, invertY: event.target.checked })} /> Y-Achse invertieren</label>
                </div>
                <div className="profile-toggle-row">
                  <label>
                    <input
                      type="checkbox"
                      checked={editingProfile.audioCaptureEnabled ?? false}
                      disabled={audioConsentBusy}
                      onChange={(event) => void updateAudioCaptureConsent(event.target.checked)}
                    />
                    Audio-Analyse für dieses Spiel erlauben
                  </label>
                  <span className="tester-footnote">
                    {audioConsentBusy ? "Audio-Freigabe wird gespeichert …" : "Standardmäßig deaktiviert. Erfasst nur numerische Audio-Merkmale; keine Audioaufnahme wird ohne deine Freigabe gestartet."}
                  </span>
                </div>
                <button className="console-primary-button" onClick={() => void saveProfile()}>Profil speichern</button>
              </section>
            )}
            <div className="profile-list">
              {profiles.map((profile) => (
                <article className={"profile-row " + (activeGameProfile?.id === profile.id ? "active-profile" : "")} key={profile.id}>
                  <div className="profile-avatar"><Gamepad2 size={22} /></div>
                  <div className="profile-main"><strong>{profile.displayName}</strong><span>{profile.executableNames.join(" · ")}</span></div>
                  <div className="profile-meta"><span>DEADZONE</span><strong>{Math.round(profile.deadzoneLeft * 100)}%</strong></div>
                  <span className="profile-native">{activeGameProfile?.id === profile.id ? "AKTIV" : profile.preferredStrategy === "native_first" ? "NATIVE FIRST" : "KOMPATIBILITÄT"}</span>
                  <button className="profile-edit-button" onClick={() => setEditingProfile({ ...profile, executableNames: [...profile.executableNames] })}>Bearbeiten</button>
                  <button className="profile-edit-button" disabled={profile.id === "gta-v" || profile.id === "steam"} title={profile.id === "gta-v" || profile.id === "steam" ? "Integriertes Standardprofil" : "Profil löschen"} onClick={() => void deleteProfile(profile)}>Löschen</button>
                </article>
              ))}
            </div>
            {profiles.length === 0 && <div className="console-empty-card"><Layers3 size={28}/><strong>Noch keine Profile</strong><span>Gespeicherte Spielprofile werden hier angezeigt.</span></div>}
          </div>
        ) : active === "games" ? (
          <div className="console-page">
            <div className="console-page-heading"><div className="console-eyebrow">CONTROLLER HUB / SPIELE</div><h1>Spiele</h1><p>Controller Hub überwacht laufende Prozesse und wählt das passende gespeicherte Profil.</p></div>
            <div className="games-feature-card">
              <div className="games-feature-icon"><Gamepad2 size={42}/></div>
              <div><div className="console-eyebrow">AUTOMATISCHE SPIELERKENNUNG</div><h2>{activeGameProfile ? activeGameProfile.displayName : "Kein unterstütztes Spiel erkannt"}</h2><p>{activeGameProfile ? "Aktives Profil · " + activeGameProfile.executableNames.join(", ") : "Sobald ein Spiel aus deinen Profilen gestartet wird, erscheint es hier automatisch."}</p></div>
              <span className={activeGameProfile ? "channel-state" : "coming-label"}>{activeGameProfile ? "AKTIV" : "BEREIT"}</span>
            </div>
          </div>
        ) : active === "updates" ? (
          <div className="console-page">
            <div className="console-page-heading"><div className="console-eyebrow">CONTROLLER HUB / SYSTEM</div><h1>Updates</h1><p>Controller Hub bleibt mit signierten Updates auf dem neuesten Stand.</p></div>
            <section className="update-console-card">
              <div className="update-console-icon"><Download size={30}/></div>
              <div className="update-console-copy">
                <div className="console-eyebrow">SOFTWARE-UPDATER</div>
                <h2>Controller Hub {status?.appVersion ?? "0.1.2"}</h2>
                <p>{updateMessage || "Prüfe, ob eine neue Development-Version verfügbar ist."}</p>
                {updateState === "installing" && <div className="update-progress"><span style={{ width: updateProgress + "%" }}/></div>}
              </div>
              <button className="console-primary-button" onClick={() => void checkForUpdates()} disabled={updateState === "checking" || updateState === "installing" || updateState === "restarting"}>
                <RefreshCw size={17} className={updateState === "checking" ? "spinning" : ""}/>
                {updateState === "checking" ? "Prüfe …" : "Updates prüfen"}
              </button>
              {updateState === "available" && <button className="console-install-button" onClick={() => void installAvailableUpdate()}>Jetzt installieren</button>}
            </section>
            {XINPUT_ENABLED && <section className="update-console-card driver-console-card">
              <div className="update-console-icon"><ShieldCheck size={30}/></div>
              <div className="update-console-copy">
                <div className="console-eyebrow">CONTROLLER DEVICE FILTER</div>
                <h2>HidHide</h2>
                <p>{hidhideMessage || "Installiert den offiziellen Nefarius-HidHide-Treiber direkt aus Controller Hub. Er blendet den physischen DualSense für Spiele aus, während Controller Hub weiter auf ihn zugreifen kann. Systemweite Installation mit Windows-Administratorfreigabe."}</p>
              </div>
              <button className="console-primary-button" onClick={() => void installHidHide()} disabled={hidhideBusy || compatibilityRunning}>
                <ShieldCheck size={17}/>{hidhideBusy ? "Installiere …" : "HidHide installieren"}
              </button>
            </section>}
            {XINPUT_ENABLED && <section className="update-console-card driver-console-card">
              <div className="update-console-icon"><ShieldCheck size={30}/></div>
              <div className="update-console-copy">
                <div className="console-eyebrow">VIRTUAL-CONTROLLER-TREIBER</div>
                <h2>HIDMaestro</h2>
                <p>{driverMessage || "Stellt den virtuellen Xbox-Controller für den universellen XInput-Modus bereit. Prüft die installierte Version und installiert, aktualisiert oder behält eine neuere Version. Windows-Administratorrechte sind erforderlich."}</p>
              </div>
              <div className="output-actions">
                <button className="console-primary-button" onClick={() => void installDriver()} disabled={driverBusy || compatibilityRunning}>
                  <ShieldCheck size={17}/>{driverBusy ? "Prüfe / aktualisiere …" : "Treiber prüfen / aktualisieren"}
                </button>
                <button className="test-action" onClick={() => void removeXInputDriver()} disabled={driverBusy || compatibilityRunning}>Treiber entfernen …</button>
              </div>
            </section>}
            <section className="update-channel-card"><div><strong>Development Channel</strong><span>Signierte Entwicklungsversionen und neue Funktionen vor dem öffentlichen Release.</span></div><span className="channel-state">AKTIV</span></section>
          </div>
        ) : active === "info" ? (
          <div className="console-page info-page info-intelligence-v2">
            <div className="info-v2-heading">
              <div className="console-eyebrow">CONTROLLER HUB / <span>SYSTEMSTATUS</span></div>
              <div className="info-v2-title">
                <Info size={43} strokeWidth={1.8} />
                <div><h1>SYSTEM<span>INFORMATIONEN</span></h1><p>Technische Informationen und der aktuelle Zustand deiner Controller-Hub-Installation.</p></div>
              </div>
              <div className="info-v2-controller-art" aria-hidden="true"><Gamepad2 size={190} strokeWidth={1.05} /></div>
            </div>
            <div className="info-section-label">SYSTEMÜBERSICHT</div>
            <div className="settings-list info-list">
              <div className="settings-row info-connection-row"><div><strong>Controller-Verbindung</strong><span>Native DualSense-Erkennung über USB</span></div><b>{connected ? "Verbunden" : "Nicht verbunden"}</b></div>
              <div className="settings-row"><div><strong>Controller-Backend</strong><span>Windows HID Input Engine</span></div><b>{status?.controllerBackend ?? "HID"}</b></div>
              <div className="settings-row"><div><strong>Automatische Updates</strong><span>Signierte Development-Updates</span></div><b>Aktiviert</b></div>
              {FIVEM_ENABLED && <div className="settings-row"><div><strong>FiveM-Telemetrie</strong><span>FiveM wird unabhängig vom universellen Controller-Modus erkannt. Fahrzeug- und Audio-Telemetrie wird separat gestartet und beendet; FiveM steuert den universellen XInput-Modus nicht.</span></div><b>Optional</b></div>}
              <div className="settings-row"><div><strong>Version</strong><span>Installierter Entwicklungsstand</span></div><b>{status?.appVersion ?? "0.1.2"}</b></div>
            </div>
          </div>
        ) : (
          <div className="console-page settings-page-v2">
            <div className="console-page-heading settings-page-heading">
              <div className="console-eyebrow">CONTROLLER HUB / KONFIGURATION</div>
              <h1>Einstellungen</h1>
              <p>Verwalte optionale Funktionen und das Verhalten der Controller-Hub-Systemdienste.</p>
            </div>
            <div className="settings-page-section-label">SYSTEMFUNKTIONEN</div>
            <section className="settings-section-card settings-learning-card">
              <div className="settings-section-heading"><span className="settings-section-icon"><BrainCircuit size={23}/></span><div><strong>Universelle Learning Engine</strong><span>Lokales Lernen und kontrollierte Haptik-Bewertung</span></div><span className="settings-section-tag">OPTIONAL</span></div>
              <div className="settings-learning-main">
                <div className="settings-learning-copy"><strong>Learning Engine</strong><p>Die Engine startet ausschließlich nach deiner Aktivierung. Haptik-Beobachtungen werden erst nach deiner ausdrücklichen Bewertung übernommen. Rohe Game-Payloads werden nicht gespeichert.</p></div>
                <button type="button" className="console-primary-button" disabled={engineLearningBusy || !learningStatus} onClick={() => void toggleLearningEngine()}>{engineLearningBusy ? "Bitte warten …" : learningStatus?.state === "enabled" ? "Deaktivieren" : learningStatus?.state === "paused" ? "Explizit fortsetzen" : "Aktivieren"}</button>
              </div>
              <div className="settings-learning-status">
                <div className="settings-learning-status-copy"><span className="settings-status-label">AKTUELLER STATUS</span><strong>{learningStatus?.state === "enabled" ? "Aktiv" : learningStatus?.state === "paused" ? "Pausiert" : learningStatus?.state === "error" ? "Fehler" : learningStatus ? "Deaktiviert" : "Wird geladen"}</strong><p>{learningStatus?.error || (learningStatus?.state === "paused" ? "Wegen Ressourcenlimit pausiert. Keine automatische Reaktivierung." : learningMessage || (learningStatus?.state === "enabled" ? "Der Worker wartet ereignisbasiert auf neue Lernereignisse." : learningStatus ? "Es läuft derzeit kein Learning-Worker." : "Der Systemstatus wird abgefragt."))}</p></div>
                <span className={"settings-status-indicator " + (learningStatus?.state === "enabled" ? "is-active" : learningStatus?.state === "error" ? "has-error" : "")} />
              </div>
              {learningStatus?.state === "enabled" && pendingHapticFeedback && <div className="settings-feedback-row"><div><strong>Haptik bewerten</strong><span>{pendingHapticFeedback.eventType} · noch {Math.max(1, Math.ceil(pendingHapticFeedback.expiresInMs / 1000))} Sekunden verfügbar</span></div><div className="haptic-feedback-actions"><button type="button" className="console-primary-button" disabled={hapticFeedbackBusy} onClick={() => void submitHapticFeedback("positive")}>Passt</button><button type="button" className="console-primary-button" disabled={hapticFeedbackBusy} onClick={() => void submitHapticFeedback("neutral")}>Neutral</button><button type="button" className="console-primary-button" disabled={hapticFeedbackBusy} onClick={() => void submitHapticFeedback("negative")}>Nicht gut</button></div></div>}
              {hapticFeedbackMessage && <p className="output-feedback">{hapticFeedbackMessage}</p>}
            </section>
          </div>
        )}
        {runtimeError && <div className="runtime-error-banner">{runtimeError}</div>}
      </section>
    </main>
  );

}
