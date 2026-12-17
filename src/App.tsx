import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { check } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import {
  Activity, Battery, ChevronRight, Download, Gamepad2, Home, Layers3,
  RefreshCw, Settings, ShieldCheck, SlidersHorizontal, Usb, Zap
} from "lucide-react";

type Device = {
  name: string;
  model: string;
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
type GameProfile = {
  id: string; displayName: string; executableNames: string[];
  preferredStrategy: string; deadzoneLeft: number; deadzoneRight: number;
  invertX: boolean; invertY: boolean;
};

const UPDATER_ENABLED = import.meta.env.VITE_UPDATER_ENABLED === "true";

const nav = [
  { id: "overview", label: "Übersicht", Icon: Home },
  { id: "controller", label: "Controller", Icon: Gamepad2 },
  { id: "games", label: "Spiele", Icon: Gamepad2 },
  { id: "profiles", label: "Profile", Icon: SlidersHorizontal },
  { id: "updates", label: "Updates", Icon: Download },
  { id: "settings", label: "Einstellungen", Icon: Settings },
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
  return (
    <svg className={className} viewBox="0 0 100 90" aria-hidden="true">
      <path d="M24 5v66l17 5V25l16 5c10 3 16 8 16 15 0 7-7 10-16 7l-8-2v14l10 3c22 5 40-4 40-22 0-14-9-22-27-28L24 5Z" fill="currentColor" />
      <path d="m8 70 21 9 44-15-17-7-30 10-7-3L8 70Z" fill="currentColor" />
      <path d="m55 61 17 7 21-8-18-8-20 9Z" fill="currentColor" />
    </svg>
  );
}

function DualSenseHero() {
  return (
    <svg className="dualsense-hero" viewBox="0 0 820 520" role="img" aria-label="Weißer DualSense Wireless Controller">
      <defs>
        <linearGradient id="shell" x1="0" y1="0" x2="0.9" y2="1">
          <stop offset="0" stopColor="#ffffff" /><stop offset=".34" stopColor="#e9edf5" /><stop offset=".68" stopColor="#cbd2df" /><stop offset="1" stopColor="#8e98aa" />
        </linearGradient>
        <linearGradient id="touchpad" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#f7f9ff" /><stop offset="1" stopColor="#cfd6e2" />
        </linearGradient>
        <linearGradient id="blackCore" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#222936" /><stop offset=".55" stopColor="#070b13" /><stop offset="1" stopColor="#151b27" />
        </linearGradient>
        <radialGradient id="stick" cx=".35" cy=".25" r=".8">
          <stop offset="0" stopColor="#465061" /><stop offset=".42" stopColor="#111722" /><stop offset="1" stopColor="#02050a" />
        </radialGradient>
        <filter id="controllerShadow" x="-25%" y="-25%" width="150%" height="170%">
          <feGaussianBlur in="SourceAlpha" stdDeviation="13" /><feOffset dy="18" />
          <feComponentTransfer><feFuncA type="linear" slope=".54" /></feComponentTransfer>
          <feMerge><feMergeNode /><feMergeNode in="SourceGraphic" /></feMerge>
        </filter>
        <filter id="blueGlow" x="-300%" y="-300%" width="700%" height="700%"><feGaussianBlur stdDeviation="7" /></filter>
      </defs>
      <g filter="url(#controllerShadow)">
        <path d="M139 87 C157 48 203 33 264 42 L353 60 C390 68 430 68 467 60 L556 42 C617 33 663 48 681 87 L758 258 C776 298 767 354 741 402 C724 434 692 448 658 424 L576 363 C558 349 543 343 522 343 H298 C277 343 262 349 244 363 L162 424 C128 448 96 434 79 402 C53 354 44 298 62 258 Z" fill="url(#shell)" stroke="#eff3fb" strokeWidth="2.5" />
        <path d="M280 166 C309 143 347 145 382 158 L410 169 L438 158 C473 145 511 143 540 166 C566 186 578 220 572 259 L554 349 C548 378 529 395 500 395 H320 C291 395 272 378 266 349 L248 259 C242 220 254 186 280 166Z" fill="url(#blackCore)" stroke="#252d3b" strokeWidth="2" />
        <path d="M306 69 C329 59 353 57 381 60 H439 C467 57 491 59 514 69 L497 166 C494 183 482 194 465 194 H355 C338 194 326 183 323 166Z" fill="#172030" stroke="#424b5a" strokeWidth="3" />
        <path d="M313 67 C337 58 358 58 382 61 H438 C462 58 483 58 507 67 L489 159 C486 172 477 180 462 180 H358 C343 180 334 172 331 159Z" fill="url(#touchpad)" stroke="#dce3ee" strokeWidth="1.5" />
        <path d="M302 79 C307 103 313 133 321 166 M518 79 C513 103 507 133 499 166" stroke="#287cff" strokeWidth="7" strokeLinecap="round" />
        <path d="M302 79 C307 103 313 133 321 166 M518 79 C513 103 507 133 499 166" stroke="#4b9bff" strokeWidth="13" strokeLinecap="round" opacity=".55" filter="url(#blueGlow)" />
        <path d="M170 71 Q207 52 244 62 L274 72 Q283 76 280 89 L271 109 Q267 119 255 117 L198 104 Q176 99 170 85Z M650 71 Q613 52 576 62 L546 72 Q537 76 540 89 L549 109 Q553 119 565 117 L622 104 Q644 99 650 85Z" fill="#101722" stroke="#5b6677" strokeWidth="3" />
        <path d="M234 80 Q242 78 248 84 L254 108 Q255 116 247 119 L238 121 Q230 120 229 112 L225 91 Q225 83 234 80Z M586 80 Q578 78 572 84 L566 108 Q565 116 573 119 L582 121 Q590 120 591 112 L595 91 Q595 83 586 80Z" fill="#e1e6ef" stroke="#7f899a" strokeWidth="2" />
        <g fill="#cfd6e2" stroke="#596474" strokeWidth="3">
          <rect x="163" y="160" width="47" height="67" rx="18" /><rect x="111" y="210" width="67" height="47" rx="17" />
          <rect x="163" y="238" width="47" height="67" rx="18" /><rect x="194" y="210" width="67" height="47" rx="17" />
        </g>
        <g fill="#6a7484" opacity=".78">
          <path d="M186 171 l-9 13 h18Z" /><path d="M124 233 l13 -9 v18Z" /><path d="M186 294 l-9 -13 h18Z" /><path d="M248 233 l-13 -9 v18Z" />
        </g>
        <g fill="#e0e5ee" stroke="#687384" strokeWidth="3">
          <circle cx="605" cy="187" r="25" /><circle cx="552" cy="237" r="25" /><circle cx="657" cy="237" r="25" /><circle cx="605" cy="287" r="25" />
        </g>
        <g fill="none" stroke="#586374" strokeWidth="2.3" strokeLinecap="round">
          <path d="M605 174 l-9 17 h18Z" /><circle cx="657" cy="237" r="11" /><rect x="544" y="229" width="16" height="16" rx="1" /><path d="M595 277 l20 20 m0 -20 l-20 20" />
        </g>
        <g>
          <circle cx="320" cy="264" r="54" fill="#03070e" stroke="#313a49" strokeWidth="7" />
          <circle cx="320" cy="264" r="41" fill="url(#stick)" stroke="#0a0f18" strokeWidth="5" />
          <circle cx="500" cy="264" r="54" fill="#03070e" stroke="#313a49" strokeWidth="7" />
          <circle cx="500" cy="264" r="41" fill="url(#stick)" stroke="#0a0f18" strokeWidth="5" />
        </g>
        <g fill="#596271">
          <circle cx="382" cy="211" r="3.8"/><circle cx="398" cy="211" r="3.8"/><circle cx="414" cy="211" r="3.8"/><circle cx="430" cy="211" r="3.8"/>
          <circle cx="390" cy="224" r="3.2"/><circle cx="406" cy="224" r="3.2"/><circle cx="422" cy="224" r="3.2"/>
        </g>
        <path d="M390 245 C398 239 411 239 418 245 L414 262 L406 267 L396 261Z" fill="#d9e0eb" opacity=".92" />
        <path d="M396 248 L403 235 L410 248 L406 252 L406 264 L400 261 L400 252Z" fill="#111a28" />
        <rect x="392" y="286" width="36" height="5" rx="2.5" fill="#2688ff" />
        <rect x="387" y="284" width="46" height="9" rx="4.5" fill="#2485ff" opacity=".5" filter="url(#blueGlow)" />
      </g>
    </svg>
  );
}

export default function App() {
  const [active, setActive] = useState("overview");
  const [status, setStatus] = useState<RuntimeStatus | null>(null);
  const [devices, setDevices] = useState<Device[]>([]);
  const [input, setInput] = useState<ControllerInput | null>(null);
  const [profiles, setProfiles] = useState<GameProfile[]>([]);
  const [runtimeError, setRuntimeError] = useState("");
  const [hardwareMessage, setHardwareMessage] = useState("");
  const [profileError, setProfileError] = useState("");
  const [availableUpdate, setAvailableUpdate] = useState<Awaited<ReturnType<typeof check>>>(null);
  const [updateState, setUpdateState] = useState<"idle" | "disabled" | "checking" | "current" | "available" | "installing" | "restarting" | "error">("idle");
  const [updateMessage, setUpdateMessage] = useState("");
  const [updateProgress, setUpdateProgress] = useState(0);

  useEffect(() => {
    let mounted = true;
    let refreshing = false;

    // Runtime metadata does not change while the app is running.
    void invoke<RuntimeStatus>("get_runtime_status")
      .then((runtime) => { if (mounted) setStatus(runtime); })
      .catch((e) => { if (mounted) setRuntimeError(String(e)); });

    const refresh = async () => {
      // State reads are served from the central HID worker's cache. The guard
      // still prevents IPC requests from stacking if the app is under load.
      if (refreshing) return;
      refreshing = true;

      try {
        const state = await invoke<ControllerState>("get_controller_state");
        if (!mounted) return;
        setDevices(state.devices);
        setInput(state.input);
        setRuntimeError(state.lastError ?? "");
      } catch (e) {
        if (mounted) setRuntimeError(String(e));
      } finally {
        refreshing = false;
      }
    };

    void refresh();
    // The HID worker samples the physical device continuously; this only
    // refreshes the UI from its in-memory state cache.
    const timer = window.setInterval(() => { void refresh(); }, 100);

    void invoke<GameProfile[]>("get_game_profiles")
      .then((saved) => {
        if (mounted) {
          setProfiles(saved);
          setProfileError("");
        }
      })
      .catch((e) => {
        if (mounted) setProfileError(String(e));
      });

    return () => { mounted = false; window.clearInterval(timer); };
  }, []);

  const runHardwareTest = async (command: string, args?: Record<string, unknown>) => {
    try {
      await invoke(command, args);
      setHardwareMessage("Befehl gesendet. Hardware-Verhalten muss noch am Controller geprüft werden.");
    } catch (e) {
      setHardwareMessage(String(e));
    }
  };

  const checkForUpdates = async () => {
    if (!UPDATER_ENABLED) {
      setUpdateState("disabled");
      setUpdateMessage("Der signierte Update-Dienst wird vor der ersten Release-Version aktiviert.");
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

  const installAvailableUpdate = async () => {
    if (!availableUpdate) return;
    setUpdateState("installing");
    setUpdateProgress(0);
    setUpdateMessage("Update wird sicher heruntergeladen …");
    let downloaded = 0;
    let total = 0;
    try {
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


  return (
    <main className="app-shell">
      <aside className="sidebar">
        <div className="brand">
          <div className="brand-mark"><PlaystationMark /></div>
          <div className="brand-name">Controller Hub</div>
        </div>
        <nav className="navigation" aria-label="Hauptnavigation">
          {nav.map(({ id, label, Icon }) => (
            <button key={id} className={"nav-link " + (active === id ? "active" : "")} onClick={() => setActive(id)} aria-current={active === id ? "page" : undefined}>
              <Icon size={29} strokeWidth={1.7} /><span>{label}</span>
            </button>
          ))}
        </nav>
        <div className="sidebar-footer">
          <span className={"sidebar-connection-dot " + (connected ? "online" : "")} />
          <span>{connected ? "Controller verbunden" : "Controller getrennt"}</span>
          <small>VERSION {status?.appVersion ?? "0.1.2"}</small>
        </div>
      </aside>

      <section className="main-area">
        {active === "overview" ? (
          <div className="overview-stage">
            <div className="hero-light-line" aria-hidden="true" />
            <div className="hero-controller-wrap"><DualSenseHero /></div>
            <div className="hero-controller-title"><strong>{device?.model ?? "DualSense"}™</strong> Wireless Controller</div>
            <div className="hero-status-row">
              <div className="hero-status-item"><i className={"hero-status-dot " + (connected ? "online" : "")} /><span>{connected ? "Verbunden (" + (device?.transport ?? "USB") + ")" : "Nicht verbunden"}</span></div>
              <span className="hero-status-divider" />
              <div className="hero-status-item"><Battery size={35} strokeWidth={1.8} /><span>{input?.batteryPercent != null ? input.batteryPercent + " %" : "— %"}</span></div>
            </div>
            <button className="native-mode-card" onClick={() => setActive("controller")}>
              <div className="native-mode-mark"><PlaystationMark /></div>
              <div className="native-mode-copy"><strong>PlayStation-Modus (Nativ)</strong><span>Volle Unterstützung – keine Emulation aktiv</span></div>
              <ChevronRight className="native-mode-arrow" size={32} strokeWidth={1.5} />
            </button>
            <div className="page-indicators" aria-label="Seite 1 von 3"><span className="current" /><span /><span /></div>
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
        ) : active === "profiles" ? (
          <div className="console-page">
            <div className="console-page-heading"><div className="console-eyebrow">CONTROLLER HUB / PROFILE</div><h1>Profile</h1><p>Deine gespeicherten Controller-Konfigurationen.</p></div>
            {profileError && <p className="profile-error">{profileError}</p>}
            <div className="profile-list">
              {profiles.map((profile) => (
                <article className="profile-row" key={profile.id}>
                  <div className="profile-avatar"><Gamepad2 size={22} /></div>
                  <div className="profile-main"><strong>{profile.displayName}</strong><span>{profile.executableNames.join(" · ")}</span></div>
                  <div className="profile-meta"><span>DEADZONE</span><strong>{Math.round(profile.deadzoneLeft * 100)}%</strong></div>
                  <span className="profile-native">NATIVE FIRST</span>
                </article>
              ))}
            </div>
            {profiles.length === 0 && <div className="console-empty-card"><Layers3 size={28}/><strong>Noch keine Profile</strong><span>Gespeicherte Spielprofile werden hier angezeigt.</span></div>}
          </div>
        ) : active === "games" ? (
          <div className="console-page">
            <div className="console-page-heading"><div className="console-eyebrow">CONTROLLER HUB / SPIELE</div><h1>Spiele</h1><p>Controller Hub erkennt später automatisch, welches Spiel du gerade spielst.</p></div>
            <div className="games-feature-card">
              <div className="games-feature-icon"><Gamepad2 size={42}/></div>
              <div><div className="console-eyebrow">AUTOMATISCHE SPIELERKENNUNG</div><h2>Deine Spiele. Dein Controller.</h2><p>Die automatische Erkennung und ereignisabhängige Trigger-Unterstützung werden schrittweise ergänzt.</p></div>
              <span className="coming-label">IN VORBEREITUNG</span>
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
            <section className="update-channel-card"><div><strong>Development Channel</strong><span>Signierte Entwicklungsversionen und neue Funktionen vor dem öffentlichen Release.</span></div><span className="channel-state">AKTIV</span></section>
          </div>
        ) : (
          <div className="console-page">
            <div className="console-page-heading"><div className="console-eyebrow">CONTROLLER HUB / SYSTEM</div><h1>Einstellungen</h1><p>Systeminformationen und Controller-Hub-Konfiguration.</p></div>
            <div className="settings-list">
              <div className="settings-row"><div><strong>Controller-Verbindung</strong><span>Native DualSense-Erkennung über USB</span></div><b>{connected ? "Verbunden" : "Nicht verbunden"}</b></div>
              <div className="settings-row"><div><strong>Controller-Backend</strong><span>Windows HID Input Engine</span></div><b>{status?.controllerBackend ?? "HID"}</b></div>
              <div className="settings-row"><div><strong>Automatische Updates</strong><span>Signierte Development-Updates</span></div><b>Aktiviert</b></div>
              <div className="settings-row"><div><strong>Version</strong><span>Installierter Entwicklungsstand</span></div><b>{status?.appVersion ?? "0.1.2"}</b></div>
            </div>
          </div>
        )}
        {runtimeError && <div className="runtime-error-banner">{runtimeError}</div>}
      </section>
    </main>
  );

}
