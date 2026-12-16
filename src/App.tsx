import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { check } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import {
  Activity, Battery, ChevronRight, CircleHelp, Command, Gamepad2,
  Gauge, Layers3, RefreshCw, Settings2, ShieldCheck, Usb, Zap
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
  { id: "overview", label: "Übersicht", Icon: Gamepad2 },
  { id: "profiles", label: "Spielprofile", Icon: Layers3 },
  { id: "mapping", label: "Tastenbelegung", Icon: Settings2 },
  { id: "performance", label: "Performance", Icon: Gauge },
];

export default function App() {
  const [active, setActive] = useState("overview");
  const [status, setStatus] = useState<RuntimeStatus | null>(null);
  const [devices, setDevices] = useState<Device[]>([]);
  const [input, setInput] = useState<ControllerInput | null>(null);
  const [profiles, setProfiles] = useState<GameProfile[]>([]);
  const [runtimeError, setRuntimeError] = useState("");
  const [hardwareMessage, setHardwareMessage] = useState("");
  const [profileError, setProfileError] = useState("");
  const [helpOpen, setHelpOpen] = useState(false);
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
          <div className="brand-symbol"><Command size={19} /></div>
          <div className="brand-name">controller<span>hub</span></div>
        </div>
        <div className="nav-caption">MENÜ</div>
        <nav className="navigation">
          {nav.map(({ id, label, Icon }) => (
            <button key={id} className={`nav-link ${active === id ? "active" : ""}`} onClick={() => setActive(id)}>
              <Icon size={17} strokeWidth={1.8} /><span>{label}</span>
              {active === id && <i className="active-mark" />}
            </button>
          ))}
        </nav>
        <div className="sidebar-footer">
          <div className="sidebar-status"><i className={connected ? "status-dot online" : "status-dot"} />{connected ? "Controller verbunden" : "Kein Controller verbunden"}</div>
          <div className="build-label">VERSION {status?.appVersion ?? "0.1.2"} · USB DEV</div>
        </div>
      </aside>

      <section className="main-area">
        <header className="topbar">
          <div className="breadcrumb"><span>CONTROLLER HUB</span><b>/</b><strong>{title}</strong></div>
          <div className="topbar-right">
            <span className="platform-label">WINDOWS 11</span>
            <button className="update-check-button" onClick={() => void checkForUpdates()} disabled={updateState === "checking" || updateState === "installing" || updateState === "restarting"}>
              <RefreshCw size={14} className={updateState === "checking" ? "spinning" : ""} />
              {updateState === "checking" ? "Prüfe …" : updateState === "current" ? "Auf aktuellem Stand" : updateState === "available" ? "Update verfügbar" : "Updates prüfen"}
            </button>
            <button className="help-button" title="Hilfe" aria-label="Hilfe" aria-expanded={helpOpen} onClick={() => setHelpOpen((open) => !open)}><CircleHelp size={17} /></button>
          </div>
        </header>

        {helpOpen && (
          <section className="help-panel" role="dialog" aria-label="Controller Hub Hilfe">
            <div>
              <strong>Controller verbinden</strong>
              <p>Schließe deinen DualSense oder DualSense Edge mit einem USB-C-Datenkabel an. Bluetooth ist in dieser Entwicklungsstufe noch nicht freigeschaltet.</p>
            </div>
            <div>
              <strong>Hardwaretests</strong>
              <p>Rumble- und Trigger-Tests sind experimentell. Starte sie nicht, während ein Spiel oder Steam Input den Controller aktiv steuert.</p>
            </div>
            <div>
              <strong>Aktueller Entwicklungsstand</strong>
              <p>Controller Hub prüft USB-Eingaben und stellt Testausgaben bereit. Virtuelle XInput-/DS4-Ausgabe und automatische Spielprofile sind noch nicht implementiert.</p>
            </div>
            <button type="button" className="help-close-button" onClick={() => setHelpOpen(false)}>Schließen</button>
          </section>
        )}

        {updateMessage && (
          <section className={`update-banner ${updateState}`} aria-live="polite">
            <div className="update-banner-copy">
              <div className="overline">{updateState === "available" ? "UPDATE VERFÜGBAR" : "SOFTWARE-UPDATE"}</div>
              <strong>{updateState === "available" ? `Controller Hub ${availableUpdate?.version}` : "Update-Status"}</strong>
              <p>{updateMessage}</p>
              {updateState === "installing" && <div className="update-progress"><span style={{ width: `${updateProgress}%` }} /></div>}
            </div>
            {updateState === "available" && (
              <button className="update-install-button" onClick={() => void installAvailableUpdate()}>
                Jetzt installieren
              </button>
            )}
          </section>
        )}

        {active === "overview" ? (
          <div className="page-content">
            <div className="page-intro">
              <div>
                <div className="overline">DEIN GAMING SETUP</div>
                <h1>Alles verbunden.<br /><span>Alles unter Kontrolle.</span></h1>
                <p>Ein Ort für deinen PlayStation-Controller und deine PC-Spiele.</p>
              </div>
              <div className="intro-symbol"><Gamepad2 size={54} strokeWidth={1.1} /></div>
            </div>

            <section className="controller-card">
              <div className="controller-card-main">
                <div className="card-overline">DEIN CONTROLLER</div>
                <div className="controller-name">{device?.model ?? "DualSense"} <span>{device?.name ?? "Warte auf Verbindung"}</span></div>
                <div className="connection-state"><i className={connected ? "status-dot online" : "status-dot"} /> <strong>{connected ? "Verbunden" : "Nicht verbunden"}</strong><span className="state-divider">·</span><span>{device?.transport ?? "USB"}</span></div>
                <div className="connection-methods"><span><Usb size={15} /> USB-C · USB-only preview</span></div>
              </div>
              <div className="controller-visual">
                <div className="visual-ring" />
                <Gamepad2 size={190} strokeWidth={0.9} />
                <div className="symbol-cluster"><b>✕</b><b>○</b><b>□</b><b>△</b></div>
              </div>
              <div className="controller-card-bottom">
                <div className="device-meta"><span>VERBINDUNG</span><strong>{connected ? "Aktiv" : "—"}</strong></div>
                <div className="device-meta"><span>AKKUSTAND</span><strong>{input?.batteryPercent != null ? `${input.batteryPercent}%` : "—"}</strong></div>
                <div className="device-meta"><span>ERKENNUNG</span><strong>Automatisch</strong></div>
              </div>
            </section>

            <section className="live-input-panel">
              <div className="live-panel-heading">
                <div><div className="overline">LIVE INPUT</div><h2>Controller-Eingaben</h2></div>
                <span className="live-indicator"><i />{input ? "Signal empfangen" : "Warte auf Eingaben"}</span>
              </div>
              <div className="live-input-content">
                <div className="stick-readouts">
                  <div className="stick-readout"><span>LINKER STICK</span><strong>{input ? `${input.leftStickX}, ${input.leftStickY}` : "—"}</strong></div>
                  <div className="stick-readout"><span>RECHTER STICK</span><strong>{input ? `${input.rightStickX}, ${input.rightStickY}` : "—"}</strong></div>
                  <div className="stick-readout"><span>TRIGGER L2 / R2</span><strong>{input ? `${input.leftTrigger} / ${input.rightTrigger}` : "—"}</strong></div>
                </div>
                <div className="button-state-row">
                  {["triangle", "circle", "cross", "square", "l1", "r1", "l2Pressed", "r2Pressed", "create", "options", "l3", "r3", "ps", "touchpadClick"].map((key) => (
                    <span key={key} className={`input-chip ${input?.[key as keyof ControllerInput] ? "pressed" : ""}`}>{({ triangle: "△", circle: "○", cross: "✕", square: "□" } as Record<string, string>)[key] ?? key.toUpperCase()}</span>
                  ))}
                </div>
              </div>
            </section>

            <div className="section-title-row"><div><div className="overline">SYSTEM</div><h2>Dein Setup auf einen Blick</h2></div></div>
            <section className="overview-grid">
              <article className="info-card"><div className="info-card-head"><Activity size={17} /><span>INPUT ENGINE</span></div><div className="info-value">{input ? "Aktiv" : connected ? "Verbunden" : "Bereit"}</div><p>{input ? "Controller-Eingaben werden empfangen." : "Warte auf einen vollständigen Eingabebericht."}</p></article>
              <article className="info-card"><div className="info-card-head"><Battery size={17} /><span>AKKUSTAND</span></div><div className="info-value">{input?.batteryPercent ?? "—"}<small>%</small></div><p>{input?.charging ? "Controller wird geladen." : "Warte auf Controller-Telemetrie."}</p></article>
              <article className="info-card"><div className="info-card-head"><Zap size={17} /><span>LATENZ</span></div><div className="info-value">— <small>ms</small></div><p>Noch keine belastbare Messung verfügbar.</p></article>
            </section>

            <section className="live-input-panel output-panel">
              <div className="live-panel-heading"><div><div className="overline">USB HARDWARE TEST</div><h2>DualSense-Ausgabe</h2></div><span className="live-indicator">Nur per USB</span></div>
              <p className="subpage-description">Die folgenden Tests senden echte Ausgabebefehle an den Controller. Trigger-Effekte sind experimentell und nicht hardware-verifiziert.</p>
              <div className="output-actions">
                <button className="test-action" onClick={() => void runHardwareTest("test_controller_rumble")}>Rumble testen</button>
                {["soft", "firm", "weapon", "off"].map((name) => <button key={name} className="test-action" onClick={() => void runHardwareTest("apply_trigger_preset", { name })}>Trigger: {name === "off" ? "Aus" : name[0].toUpperCase() + name.slice(1)}</button>)}
              </div>
              {hardwareMessage && <p className="output-feedback">{hardwareMessage}</p>}
            </section>
            <section className="principle-strip"><div className="principle-icon"><ShieldCheck size={19} /></div><div><strong>PlayStation zuerst.</strong><span>Native DualSense-Unterstützung bleibt immer aktiv, wenn ein Spiel sie bietet.</span></div><ChevronRight className="principle-arrow" size={17} /></section>
          </div>
        ) : active === "profiles" ? (
          <div className="page-content subpage">
            <div className="overline">AUTOMATISCHE KONFIGURATION</div><h1>Spielprofile</h1>
            <p className="subpage-description">Vordefinierte Profile als Ausgangspunkt. Native Unterstützung bleibt grundsätzlich die erste Wahl.</p>
            {profileError && <p className="profile-error">Gespeicherte Profile konnten nicht geladen werden: {profileError}</p>}
            <div className="profile-list">{profiles.map((profile) => <article className="profile-row" key={profile.id}><div className="profile-avatar"><Gamepad2 size={20} /></div><div className="profile-main"><strong>{profile.displayName}</strong><span>{profile.executableNames.join(" · ")}</span></div><div className="profile-meta"><span>DEADZONE</span><strong>{Math.round(profile.deadzoneLeft * 100)}%</strong></div><span className="profile-native">NATIVE FIRST</span></article>)}</div>
            {profiles.length === 0 && <div className="coming-panel"><strong>Keine Profile vorhanden</strong></div>}
          </div>
        ) : (
          <div className="page-content subpage">
            <div className="overline">CONTROLLER HUB</div><h1>{title}</h1>
            <p className="subpage-description">Dieser Bereich ist vorbereitet. Funktionen werden schrittweise ergänzt und erst angezeigt, wenn sie zuverlässig getestet sind.</p>
            <div className="coming-panel"><div className="coming-icon"><Gamepad2 size={25} /></div><div><strong>{title} wird vorbereitet</strong><span>Die Oberfläche bleibt bewusst übersichtlich. Einstellungen erscheinen erst, wenn die zugehörige Funktion verifiziert ist.</span></div></div>
          </div>
        )}

        <footer className="app-footer"><span>{runtimeError || status?.implementationStage || "Controller Hub · PlayStation first"}</span><span>BUILD {status?.appVersion ?? "0.1.2"} - DEV</span></footer>
      </section>
    </main>
  );
}
