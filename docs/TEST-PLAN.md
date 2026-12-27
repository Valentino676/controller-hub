# Controller Hub – Windows- und FiveM-Validierungsplan

## Was dieser Entwicklungsstand abdecken soll
- Sony DualSense (VID 054c, PID 0ce6) und DualSense Edge (VID 054c, PID 0df2) über USB erkennen.
- USB-Gerät und Live-Eingaben im Dashboard anzeigen.
- Spielprofile bearbeiten und lokal speichern.
- Unterstützte Spiele anhand ihrer Prozessnamen erkennen und das zugehörige Profil als aktiv markieren.
- HIDMaestro-Treiber bei einer ausdrücklich gestarteten Treiberaktion prüfen, versionsabhängig installieren oder aktualisieren.
- FiveM XInput als experimentellen, separaten Entwicklungsmodus bereitstellen.

## Noch nicht als funktionsfähig bestätigt
- Die Eingabebericht-Offsets und Live-Daten müssen auf echter DualSense-Hardware geprüft werden.
- Die Ende-zu-Ende-Latenz der gesamten Kette USB → HID Worker → Named Pipe → HIDMaestro → XInput → FiveM ist nicht durch CI nachgewiesen.
- Rumble und adaptive Trigger sind experimentell; das HID-Ausgabeprotokoll ist noch nicht validiert.
- Bluetooth wird vom FiveM-Bridge-Pfad nicht unterstützt.
- Der Entwicklungshelfer ist nicht Authenticode-signiert. Vor einer öffentlichen Produktionsfreigabe muss er mit einem vertrauenswürdigen Herausgeberzertifikat signiert und die Treiberverteilung sicherheitsgeprüft werden.

## Controller- und Eingabetest
1. Controller Hub ohne angeschlossenen Controller starten. Erwartung: Status „Nicht verbunden“; keine Fehlermeldung.
2. DualSense mit einem USB-C-Datenkabel verbinden. Erwartung: Modell und USB-Verbindung erscheinen.
3. Controller abziehen. Erwartung: Die Anzeige springt nach kurzer Zeit zurück auf „Nicht verbunden“.
4. Live-Sticks und Tasten beobachten. Abweichungen notieren; Werte nicht als korrekt annehmen, bevor die Reports geprüft wurden.
5. Rumble- und Trigger-Test nur einzeln und vorsichtig durchführen. Trigger-Ausgabe kann mit Spiele-Ausgabe kollidieren; während ein Spiel läuft keine Hardwaretests auslösen.
6. Windows-App schließen und erneut starten. Erwartung: Es wird kein Treiber installiert und kein Autostart eingerichtet.

## Profilbearbeitung
1. In **Profile** ein vorhandenes Profil öffnen.
2. Profilname, EXE-Prozessnamen, Eingabestrategie, linke/rechte Deadzone und X-/Y-Invertierung ändern.
3. Speichern, App neu starten und prüfen, ob alle Werte erhalten bleiben.
4. Ungültige Deadzone-Werte außerhalb von 0 bis 0,95 müssen vom Backend abgelehnt werden.
5. Die Profilparameter (linke/rechte Deadzone und X-/Y-Invertierung) werden in eine begrenzte Konfigurationsnachricht für den laufenden XInput-Helper serialisiert. Änderungen werden über eine Ein-Slot-Mailbox auf die neueste Konfiguration zusammengeführt; das vermeidet eine anwachsende Warteschlange veralteter Profiländerungen.
6. Automatisierte Tests prüfen die Serialisierung des vollständigen Profil-Mappings und dass bei schnellen Änderungen nur die letzte Konfiguration übernommen wird. Das belegt die Software-Übergabe, ersetzt aber nicht den manuellen Funktionstest mit realen Stickbewegungen in `joy.cpl`.

## Automatische Spielerkennung
1. Ein Spiel starten, dessen ausführbarer Prozessname in einem gespeicherten Profil hinterlegt ist.
2. In **Spiele** prüfen, ob das passende Profil als aktiv angezeigt und in **Profile** hervorgehoben wird.
3. Ein anderes unterstütztes Spiel starten und prüfen, ob die Erkennung auf dessen Profil wechselt.
4. Steam allein darf kein Spielprofil aktivieren; der Steam-Launcher ist kein Nachweis, dass ein bestimmtes Spiel läuft.
5. Spiel schließen. Erwartung: Nach dem nächsten Erkennungszyklus wird kein aktives Spielprofil angezeigt.
6. Die Prozess-Erkennung verwendet ausführbare Prozessnamen, nicht Steam allein. Mehrdeutige Zuordnungen und widersprüchliche Eingabestrategien werden sicherheitshalber abgelehnt, statt willkürlich ein Profil zu wählen. Profil-Deadzone und Achseninvertierung werden an den XInput-Helper übergeben; native Eingabestrategien bleiben davon getrennt.
7. Das Schließen eines Spiels muss nach dem nächsten vollständigen Prozess-Snapshot den aktiven Profilkontext entfernen. Ein fehlerhafter/partieller Prozess-Snapshot darf nicht als Beweis für beendete Spiele gewertet werden.

## Treiberprüfung und Versionierung
1. In **Updates** ausdrücklich **Treiber prüfen / aktualisieren** auslösen und die Windows-UAC-Abfrage prüfen.
2. Die Rückmeldung muss einen HIDMaestro-Installationsstatus ausweisen. Erwartete SDK-Ergebnisse sind Installed, AlreadyCurrent, Upgraded oder KeptNewer; ein neuerer installierter Treiber darf nicht herabgestuft werden.
3. FiveM-Modus starten, nachdem der Treiber installiert ist. Erwartung: Der Start prüft den Treiberstatus und meldet die tatsächlich aktive Treiberversion; er startet keinen separaten InstallDriver()-Deploy.
4. Controller Hub normal starten. Erwartung: Keine Treiberinstallation im App-Start.

## FiveM-XInput-Test
1. DualSense per USB-Datenkabel verbinden und sicherstellen, dass Controller Hub ihn erkennt.
2. Die explizite Treiberprüfung/Installation ausführen, sofern erforderlich.
3. In **Profile** den FiveM-XInput-Modus starten. Der Helper ist in dieser Entwicklungsversion nicht Authenticode-signiert und kann als unbekannter Herausgeber angezeigt werden. Nur fortfahren, wenn der Pfad eindeutig zur Controller-Hub-Installation gehört.
4. Prüfen, ob ein virtueller Xbox-Controller in `joy.cpl` erscheint.
5. Sticks, Trigger, Gesichtstasten, Schultertasten, D-Pad, Create/Options und Stick-Klicks in `joy.cpl` prüfen.
6. FiveM starten und Eingaben im Spiel testen. Das ist der entscheidende manuelle Nachweis; CI-Selbsttests reichen nicht.
7. Steam Input, DS4Windows und andere Mapper auf doppelte Eingaben prüfen. Keine Anti-Cheat- oder Windows-Sicherheitsfunktionen deaktivieren.
8. FiveM-Modus stoppen und prüfen, ob der virtuelle Controller neutral wird und der Helper sauber beendet ist.
9. USB trennen und erneut verbinden; App schließen und neu starten. Fehler und Verhalten protokollieren.
10. Den HIDMaestro-Uninstaller nur bei Bedarf öffnen. Seine Vorschau prüfen; das Entfernen kann andere HIDMaestro-Anwendungen beeinträchtigen.

## Ende-zu-Ende-Latenz
1. Mit identischem USB-Kabel, Windows-Energieprofil und denselben Hintergrundprogrammen mehrere Durchläufe durchführen.
2. Die Zeit vom physischen Tastendruck bis zur sichtbaren Reaktion im XInput-Test und anschließend in FiveM messen. Für belastbare Werte eine externe Hochgeschwindigkeitskamera oder ein geeignetes Input-Messgerät verwenden.
3. Mindestens 100 einzelne Betätigungen und längere kontinuierliche Stickbewegungen testen; Median, 95. Perzentil und Ausreißer dokumentieren.
4. Tests mit und ohne Steam Input/andere Controller-Mapper vergleichen.
5. Ein CI-Erfolg oder die internen 4-ms-/5-ms-Pollingintervalle gelten nicht als Beweis für die tatsächliche Ende-zu-Ende-Latenz.


## Automatisierte Controller-Core-Regressionen

Der Windows-CI-Lauf prüft vier Rust-Konfigurationen (ohne optionale Features, XInput-Kompatibilität, FiveM-Telemetrie sowie beide Features gemeinsam) und baut den universellen XInput-Helper sowie das Frontend. Die Controller-Service-Regressionen enthalten außerdem:

- Start ohne angeschlossenen Controller: kein Gerät und keine Eingabe werden als verbunden ausgegeben.
- Wiederholtes Erzeugen und Beenden des ControllerService: der Worker wird über seinen tatsächlichen Shutdown-/Join-Pfad beendet.
- Disconnected Snapshot: Eingabe-, Batterie-, Lade- und Fähigkeitszustände eines zuvor verbundenen Controllers werden nicht als aktueller Zustand weitergereicht.
- Profil-Mapping: Deadzones und Achseninvertierung werden in das Helper-Control-Frame geschrieben; schnelle Profiländerungen werden auf den neuesten Wert zusammengeführt.

Diese Tests decken Software-Lifecycle und Zustandsbereinigung ohne Hardware ab. Sie simulieren **keinen** physischen USB-Abzug/Wiederanschluss. Ein echter Disconnect-/Reconnect-Test mit DualSense und DualSense Edge bleibt deshalb Teil des manuellen Windows-11-Hardwaretests.

## Grenzen der Performance-Nachweise

Die internen HID-Metriken erfassen Report-Abstände, Report-Alter und interne Weiterleitungs-/Schreibzeiten. Das sind Teilstreckenmessungen, keine echte Ende-zu-Ende-Latenz vom physischen Tastendruck bis zum Spiel. Es liegt außerdem noch kein belastbarer Langzeit-Benchmark für CPU- und RAM-Verbrauch mit realer Hardware vor. Dafür werden keine Leistungswerte behauptet.

## Fehlerbericht
Bei Problemen bitte Windows-11-Build, DualSense-Modell, USB-Verbindung, App-Fehlermeldung und laufende Controller-Tools (z. B. Steam Input oder DS4Windows) notieren. Keine Seriennummern oder persönlichen Gerätekennungen veröffentlichen.

## Sicherheit und Freigabe
Die FiveM-Integration benötigt eine ausdrückliche Bestätigung und Windows-UAC. Sie manipuliert keine Spiele oder Anti-Cheat-Komponenten. Secure Boot und Windows-Treibersignaturprüfung bleiben aktiviert. Eine öffentliche Produktionsfreigabe ist blockiert, bis der Helper Authenticode-signiert und Treiberinstallation, Aktualisierung, Entfernung sowie reale Windows-/FiveM-Kompatibilität sicherheitsgeprüft sind.
