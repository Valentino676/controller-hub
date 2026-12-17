# Controller Hub – erster Windows-Testlauf

## Was dieser Entwicklungsstand abdecken soll
- Sony DualSense (VID 054c, PID 0ce6) und DualSense Edge (VID 054c, PID 0df2) über USB erkennen.
- USB-Gerät im Dashboard anzeigen.
- Erste Eingabeberichte für Sticks, Tasten, Trigger und Akku-Telemetrie auslesen.
- Profile für GTA V / FiveM und Steam als Ausgangspunkt bereitstellen.

## Noch nicht als funktionsfähig bestätigt
- Die Eingabebericht-Offsets und das Auslesen der Live-Daten müssen auf echter Hardware geprüft werden.
- Rumble und adaptive Trigger sind experimentell; das HID-Ausgabeprotokoll ist noch nicht validiert.
- FiveM XInput ist experimentell und muss auf echter Hardware sowie im Spiel geprüft werden.
- Bluetooth, automatische Spielerkennung und automatischer Profilwechsel sind nicht Teil dieses Tests.

## Testablauf
1. Controller Hub ohne angeschlossenen Controller starten. Erwartung: Status „Nicht verbunden“; keine Fehlermeldung.
2. DualSense mit einem USB-C-Datenkabel verbinden. Erwartung: Modell und USB-Verbindung erscheinen, sofern Windows/HIDAPI das Gerät meldet.
3. Controller abziehen. Erwartung: Die Anzeige springt nach kurzer Zeit zurück auf „Nicht verbunden“.
4. Live-Sticks und Tasten beobachten. Abweichungen notieren; Werte nicht als korrekt annehmen, bevor die Reports geprüft wurden.
5. Rumble- und Trigger-Test nur einzeln und vorsichtig durchführen. Trigger-Ausgabe kann mit Spiele-Ausgabe kollidieren; während ein Spiel läuft keine Hardwaretests auslösen.
6. Windows-App schließen und erneut starten. Erwartung: kein Treiber wird installiert und kein Autostart wird eingerichtet.

## Controller-Tester in der App

1. Controller Hub öffnen und den DualSense über ein USB-C-Datenkabel verbinden.
2. In der linken Navigation **Controller** öffnen und den Controller-Tester verwenden. Oben müssen Modell, Transport und Akkustand erscheinen.
3. Linken und rechten Stick nacheinander bewegen. Der jeweilige Punkt muss der Bewegung folgen und nach dem Loslassen ungefähr zur Mitte zurückkehren. X-/Y-Rohwerte beobachten.
4. Jede D-Pad-Richtung einzeln drücken und prüfen, ob das entsprechende Feld hervorgehoben wird.
5. L2 und R2 langsam betätigen. Die Prozentanzeige und der Balken müssen sich stufenlos verändern.
6. Alle Aktionstasten, Schultertasten, Stick-Klicks und Systemtasten einzeln drücken. Nur die jeweils gedrückte Taste soll hervorgehoben werden.
7. Rumble nur kurz testen. Trigger-Presets einzeln ausprobieren und anschließend **Trigger zurücksetzen** wählen. Währenddessen kein Spiel und möglichst kein Steam Input den Controller steuern lassen.

Die Tester-Anzeige macht den aktuellen HID-Eingabebericht sichtbar. Sie bestätigt nicht automatisch, dass jeder Protokollwert oder jedes Hardware-Ausgabeverhalten auf allen Controller-Revisionen korrekt ist.

## FiveM-XInput-Test

1. DualSense per USB-Datenkabel verbinden und sicherstellen, dass Controller Hub ihn erkennt.
2. In **Controller** den Abschnitt **Virtueller Xbox-Controller** öffnen.
3. Vor dem Start den Sicherheitshinweis lesen. Nur fortfahren, wenn die systemweite HIDMaestro-Zertifikats- und Treiberinstallation bewusst erlaubt wird.
4. Die Windows-UAC-Abfrage prüfen. Der Entwicklungshelfer ist nicht Authenticode-signiert und kann als unbekannter Herausgeber angezeigt werden. Nur den Helfer aus dem Controller-Hub-Installationsverzeichnis freigeben.
5. Prüfen, ob ein virtueller Xbox-Controller in `joy.cpl` erscheint.
6. Sticks, Trigger, Gesichtstasten, Schultertasten, D-Pad, Create/Options und Stick-Klicks in `joy.cpl` prüfen.
7. FiveM starten und Eingaben im Spiel testen. Das ist der entscheidende manuelle Nachweis; CI-Selbsttests reichen nicht.
8. Steam Input, DS4Windows und andere Mapper auf doppelte Eingaben prüfen. Keine Anti-Cheat- oder Windows-Sicherheitsfunktionen deaktivieren.
9. FiveM-Modus stoppen und prüfen, ob der virtuelle Controller verschwindet bzw. neutral wird.
10. USB trennen und erneut verbinden; App schließen und neu starten. Fehler und Verhalten protokollieren.
11. Den HIDMaestro-Uninstaller nur bei Bedarf öffnen. Seine Vorschau prüfen; das Entfernen kann andere HIDMaestro-Anwendungen beeinträchtigen.

## FiveM-XInput-Test

1. DualSense per USB-Datenkabel verbinden und sicherstellen, dass Controller Hub ihn erkennt.
2. In **Controller** den Abschnitt **Virtueller Xbox-Controller** öffnen.
3. Vor dem Start den Sicherheitshinweis lesen. Nur fortfahren, wenn die systemweite HIDMaestro-Zertifikats- und Treiberinstallation bewusst erlaubt wird.
4. Die Windows-UAC-Abfrage prüfen. Der Entwicklungshelfer ist nicht Authenticode-signiert und kann als unbekannter Herausgeber angezeigt werden. Nur den Helfer aus dem Controller-Hub-Installationsverzeichnis freigeben.
5. Prüfen, ob ein virtueller Xbox-Controller in `joy.cpl` erscheint.
6. Sticks, Trigger, Gesichtstasten, Schultertasten, D-Pad, Create/Options und Stick-Klicks in `joy.cpl` prüfen.
7. FiveM starten und Eingaben im Spiel testen. Das ist der entscheidende manuelle Nachweis; CI-Selbsttests reichen nicht.
8. Steam Input, DS4Windows und andere Mapper auf doppelte Eingaben prüfen. Keine Anti-Cheat- oder Windows-Sicherheitsfunktionen deaktivieren.
9. FiveM-Modus stoppen und prüfen, ob der virtuelle Controller verschwindet bzw. neutral wird.
10. USB trennen und erneut verbinden; App schließen und neu starten. Fehler und Verhalten protokollieren.
11. Den HIDMaestro-Uninstaller nur bei Bedarf öffnen. Seine Vorschau prüfen; das Entfernen kann andere HIDMaestro-Anwendungen beeinträchtigen.

## Fehlerbericht
Bei Problemen bitte Windows-11-Build, DualSense-Modell, USB-Verbindung, App-Fehlermeldung und laufende Controller-Tools (z. B. Steam Input oder DS4Windows) notieren. Keine Seriennummern oder persönlichen Gerätekennungen veröffentlichen.

## Sicherheit
Die FiveM-Integration installiert einen virtuellen HIDMaestro-Treiber nur nach ausdrücklicher Bestätigung und Windows-UAC. Sie manipuliert keine Spiele oder Anti-Cheat-Komponenten. Secure Boot und Windows-Treibersignaturprüfung bleiben aktiviert.
