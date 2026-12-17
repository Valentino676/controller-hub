import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { check } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  Activity, Battery, ChevronRight, CircleHelp, Command, Gamepad2,
  Gauge, Layers3, Minus, RefreshCw, Settings2, ShieldCheck, Square, Usb, X, Zap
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
type GameProfile = {
  id: string; displayName: string; executableNames: string[];
  preferredStrategy: string; deadzoneLeft: number; deadzoneRight: number;
  invertX: boolean; invertY: boolean;
};

const UPDATER_ENABLED = import.meta.env.VITE_UPDATER_ENABLED === "true";
const appWindow = getCurrentWindow();

function WindowControls() {
  const [maximized, setMaximized] = useState(false);

  const toggleMaximize = async () => {
    try {
      await appWindow.toggleMaximize();
      setMaximized((value) => !value);
    } catch (error) {
      console.error("Could not toggle window size:", error);
    }
  };

  return (
    <div className="window-controls" aria-label="Fenstersteuerung">
      <button type="button" className="window-control" aria-label="Minimieren" title="Minimieren"
        onMouseDown={(event) => event.stopPropagation()} onClick={() => void appWindow.minimize()}>
        <Minus size={14} />
      </button>
      <button type="button" className="window-control" aria-label={maximized ? "Wiederherstellen" : "Maximieren"}
        title={maximized ? "Wiederherstellen" : "Maximieren"}
        onMouseDown={(event) => event.stopPropagation()} onClick={() => void toggleMaximize()}>
        <Square size={12} />
      </button>
      <button type="button" className="window-control close" aria-label="Schließen" title="Schließen"
        onMouseDown={(event) => event.stopPropagation()} onClick={() => void appWindow.close()}>
        <X size={15} />
      </button>
    </div>
  );
}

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
  const [fivemXinputRunning, setFivemXinputRunning] = useState(false);
  const [fivemXinputBusy, setFivemXinputBusy] = useState(false);
  const [fivemXinputMessage, setFivemXinputMessage] = useState("");
  const [availableUpdate, setAvailableUpdate] = useState<Awaited<ReturnType<typeof check>>>(null);
  const [updateState, setUpdateState] = useState<"idle" | "disabled" | "checking" | "current" | "available" | "installing" | "restarting" | "error">("idle");
  const [updateMessage, setUpdateMessage] = useState("");
  const [updateProgress, setUpdateProgress] = useState(0);

  useEffect(() => {
    let mounted = true;
    const refresh = async () => {
      try {
        const [runtime, found, xinputRunning] = await Promise.all([
          invoke<RuntimeStatus>("get_runtime_status"),
          invoke<Device[]>("get_detected_controllers"),
          invoke<boolean>("get_fivem_xinput_status").catch(() => false),
        ]);
        const live = xinputRunning
          ? null
          : await invoke<ControllerInput | null>("get_controller_input").catch(() => null);
        if (!mounted) return;
        setStatus(runtime);
        setDevices(found);
        setInput(live);
        setFivemXinputRunning(xinputRunning);
        setRuntimeError("");
      } catch (e) {
        if (mounted) setRuntimeError(String(e));
      }
    };
    void refresh();
    const timer = window.setInterval(refresh, 400);
    void invoke<GameProfile[]>("get_game_profiles")
      .then((saved) => { if (mounted) setProfiles(saved); })
      .catch(() => undefined);
    return () => { mounted = false; window.clearInterval(timer); };
  }, []);

  const toggleFiveMXinput = async () => {
    if (fivemXinputBusy) return;
    if (fivemXinputRunning) {
      setFivemXinputBusy(true);
      try {
        await invoke("stop_fivem_xinput");
        setFivemXinputRunning(false);
        setFivemXinputMessage("FiveM-XInput-Modus wurde beendet.");
      } catch (error) {
        setFivemXinputMessage(String(error));
      } finally {
        setFivemXinputBusy(false);
      }
      return;
    }

    if (!connected) {
      setFivemXinputMessage("Bitte verbinde zuerst deinen DualSense per USB.");
      return;
    }

    const accepted = window.confirm(
      "Für den virtuellen Xbox-Controller muss HIDMaestro einen Treiber installieren. Dabei wird ein selbstsigniertes Zertifikat in die lokalen Windows-Zertifikatsspeicher „Trusted Root“ und „Trusted Publishers“ aufgenommen. Das ist eine systemweite Vertrauensänderung und benötigt Administratorrechte (UAC). Secure Boot und die Windows-Treibersignaturprüfung bleiben aktiviert. Möchtest du fortfahren?"
    );
    if (!accepted) return;

    setFivemXinputBusy(true);
    setFivemXinputMessage("XInput-Treiber wird eingerichtet. Bitte die Windows-UAC-Abfrage bestätigen …");
    try {
      await invoke("start_fivem_xinput");
      setFivemXinputRunning(true);
      setFivemXinputMessage("Virtueller Xbox-Controller ist aktiv. FiveM kann jetzt XInput verwenden.");
    } catch (error) {
      setFivemXinputRunning(false);
      setFivemXinputMessage(String(error));
    } finally {
      setFivemXinputBusy(false);
    }
  };

  const removeFiveMDriver = async () => {
    const accepted = window.confirm(
      "Der HIDMaestro-Uninstaller entfernt den virtuellen Controller-Treiber, das zugehörige Zertifikat und virtuelle Geräte systemweit. Andere Programme, die HIDMaestro verwenden, können dadurch ebenfalls betroffen sein. Die Entfernung wird blockiert, solange ein anderes HIDMaestro-Programm aktiv ist. Möchtest du den Uninstaller öffnen?"
    );
    if (!accepted) return;
    setFivemXinputBusy(true);
    try {
      await invoke("remove_fivem_driver");
      setFivemXinputRunning(false);
      setFivemXinputMessage("HIDMaestro-Uninstaller wurde mit Administratorrechten geöffnet. Bitte die dort angezeigte Vorschau prüfen und die Entfernung bestätigen.");
    } catch (error) {
      setFivemXinputMessage(String(error));
    } finally {
      setFivemXinputBusy(false);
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
      <header className="window-titlebar" data-tauri-drag-region>
        <div className="window-brand" data-tauri-drag-region>
          <span className="window-brand-mark"><Gamepad2 size={13} /></span>
          <span data-tauri-drag-region>Controller Hub</span>
        </div>
        <WindowControls />
      </header>
      <div className="app-layout">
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
          <div className="build-label">VERSION 0.1.2 · USB DEV</div>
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
            <button className="help-button" title="Hilfe"><CircleHelp size={17} /></button>
          </div>
        </header>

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
                <svg className="dualsense-art" viewBox="0 0 420 260" role="img" aria-label="DualSense Controller">
                  <defs>
                    <linearGradient id="pad-shell" x1="0" y1="0" x2="1" y2="1">
                      <stop offset="0" stopColor="#f4f6fa" />
                      <stop offset="0.55" stopColor="#cbd2dc" />
                      <stop offset="1" stopColor="#8f9aaa" />
                    </linearGradient>
                    <linearGradient id="pad-touch" x1="0" y1="0" x2="0" y2="1">
                      <stop offset="0" stopColor="#343b47" />
                      <stop offset="1" stopColor="#171c25" />
                    </linearGradient>
                  </defs>
                  <path d="M91 68 C66 70 52 91 43 121 L20 194 C12 222 38 242 62 224 L125 175 C157 191 263 191 295 175 L358 224 C382 242 408 222 400 194 L377 121 C368 91 354 70 329 68 C294 84 255 92 210 92 C165 92 126 84 91 68Z"
                    fill="url(#pad-shell)" stroke="#f4f7fc" strokeWidth="3" />
                  <path d="M151 64 Q210 49 269 64 L260 119 Q210 133 160 119Z" fill="url(#pad-touch)" stroke="#8995a5" strokeWidth="2" />
                  <path d="M182 53 Q210 48 238 53" fill="none" stroke="#f5f7fb" strokeWidth="2" opacity=".8" />
                  <g fill="#202630" stroke="#aab4c2" strokeWidth="2">
                    <circle cx="158" cy="151" r="26" /><circle cx="262" cy="151" r="26" />
                  </g>
                  <g fill="#111722" stroke="#d4dce7" strokeWidth="2">
                    <circle cx="158" cy="151" r="18" /><circle cx="262" cy="151" r="18" />
                  </g>
                  <g stroke="#3b4554" strokeWidth="5" strokeLinecap="round">
                    <path d="M78 122 V158 M60 140 H96" />
                  </g>
                  <g fill="none" strokeWidth="3">
                    <circle cx="337" cy="119" r="9" stroke="#7ab2ff" />
                    <path d="M355 139 l-9 9 9 9 9-9Z" stroke="#f2a0c4" />
                    <rect x="321" y="146" width="17" height="17" rx="3" stroke="#bca7ff" />
                    <path d="M355 99 l10 17 h-20Z" stroke="#83d8c6" />
                  </g>
                  <g fill="#4a5361">
                    <rect x="195" y="139" width="13" height="4" rx="2" /><rect x="212" y="139" width="13" height="4" rx="2" />
                    <circle cx="210" cy="157" r="4" />
                  </g>
                  <path d="M105 75 Q210 111 315 75" fill="none" stroke="#fff" strokeWidth="2" opacity=".55" />
                  <path d="M76 201 Q93 214 110 196 M344 196 Q361 214 378 201" fill="none" stroke="#687485" strokeWidth="2" opacity=".7" />
                </svg>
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
            <section className="live-input-panel output-panel">
              <div className="live-panel-heading">
                <div><div className="overline">FIVEM XINPUT BRIDGE</div><h2>FiveM-Modus</h2></div>
                <span className="live-indicator"><i />{fivemXinputRunning ? "Virtueller Controller aktiv" : "Nicht gestartet"}</span>
              </div>
              <p className="subpage-description">Übersetzt die Eingaben deines per USB verbundenen DualSense in einen virtuellen Xbox-360-Controller (XInput), den FiveM und GTA V erkennen können.</p>
              <div className="output-actions">
                <button className="test-action" onClick={() => void toggleFiveMXinput()} disabled={fivemXinputBusy || (!fivemXinputRunning && !connected)}>
                  {fivemXinputBusy ? "Bitte warten …" : fivemXinputRunning ? "FiveM-Modus stoppen" : "FiveM-Modus starten"}
                </button>
                <button className="test-action" onClick={() => void removeFiveMDriver()} disabled={fivemXinputBusy}>
                  HIDMaestro-Treiber entfernen
                </button>
              </div>
              {fivemXinputMessage && <p className="output-feedback">{fivemXinputMessage}</p>}
              <p className="subpage-description">Beim ersten Start erscheint eine UAC-Abfrage; Windows kann „Unbekannter Herausgeber“ anzeigen, da der Helfer nicht Authenticode-signiert ist. Die Treiberinstallation verändert lokale Windows-Zertifikatsspeicher. Secure Boot und die Treibersignaturprüfung bleiben aktiviert.</p>
            </section>
            <section className="principle-strip"><div className="principle-icon"><ShieldCheck size={19} /></div><div><strong>PlayStation zuerst.</strong><span>Native DualSense-Unterstützung bleibt immer aktiv, wenn ein Spiel sie bietet.</span></div><ChevronRight className="principle-arrow" size={17} /></section>
          </div>
        ) : active === "profiles" ? (
          <div className="page-content subpage">
            <div className="overline">AUTOMATISCHE KONFIGURATION</div><h1>Spielprofile</h1>
            <p className="subpage-description">Vordefinierte Profile als Ausgangspunkt. Native Unterstützung bleibt grundsätzlich die erste Wahl.</p>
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

        <footer className="app-footer"><span>{runtimeError || status?.implementationStage || "Controller Hub · PlayStation first"}</span><span>BUILD 0.1.2 - DEV</span></footer>
      </section>
      </div>
    </main>
  );
}
