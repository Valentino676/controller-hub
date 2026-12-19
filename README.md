# Controller Hub

**Dein DualSense. Dein PC. Eine zentrale Steuerung.**

Controller Hub ist eine Windows-Anwendung für die Nutzung und Verwaltung deines PlayStation-DualSense-Controllers am PC. Verbinde deinen Controller per USB, prüfe Eingaben und Akkustatus und verwalte Spielprofile an einem Ort.

> **Version 0.3.0 Alpha** – Diese Alpha-Version ist für Tests gedacht. Einzelne Funktionen und die Kompatibilität mit Spielen werden laufend verbessert.

## Was Controller Hub kann

### Controller verbinden und überwachen
- Erkennt Sony DualSense und DualSense Edge über USB.
- Zeigt den Verbindungsstatus und verfügbare Controller-Informationen.
- Stellt Tasten, Sticks und Trigger im Controller-Tester dar.
- Liest den vom Controller gemeldeten Akkustatus aus.

### Spielprofile verwalten
- Speichert Profile mit Spielnamen und zugehörigen Programmprozessen.
- Ermöglicht individuelle Deadzones und Achseneinstellungen.
- Erkennt konfigurierte laufende Spiele und hebt das passende Profil hervor.

### Kompatibilität und Zusatzfunktionen
- Enthält eine optionale, getrennte XInput-Kompatibilitätskomponente für die FiveM-Entwicklung.
- Unterstützt experimentelle Controller-Ausgabefunktionen wie Vibration und Adaptive-Trigger-Befehle, soweit vom Gerät unterstützt.
- Die Verfügbarkeit dieser Funktionen hängt vom jeweiligen Build ab. Nicht jede Funktion ist Bestandteil der öffentlichen Alpha.

### Updates
- Prüft direkt im Programm auf neue Versionen.
- Lädt signierte Windows-Updates herunter und installiert sie.
- Zeigt den Installationsfortschritt an.
- Öffentliche Alpha-Updates werden getrennt von internen Entwicklungs-Builds veröffentlicht.

## Systemvoraussetzungen

- Windows 11, 64-Bit
- Sony DualSense oder DualSense Edge
- USB-Verbindung für die derzeit unterstützten Controller-Funktionen

Bluetooth-Unterstützung für den aktuellen FiveM-Kompatibilitätspfad ist nicht enthalten.

## Installation und Updates

Installiere Controller Hub über den Windows-Installer aus den [GitHub Releases](https://github.com/Valentino676/controller-hub/releases). Neue öffentliche Alpha-Versionen können anschließend über **Controller Hub → Updates → Updates prüfen** installiert werden.

Interne Entwicklungs-Builds werden separat bereitgestellt und sind nicht Teil des öffentlichen Alpha-Updatekanals.

## Versionshistorie

Die Änderungen jeder veröffentlichten Version stehen in [CHANGELOG.md](CHANGELOG.md). Dort werden neue Funktionen, Verbesserungen und Fehlerbehebungen pro Update dokumentiert.

## Sicherheit und Hinweise

- Controller Hub deaktiviert weder Secure Boot noch die Windows-Treibersignaturprüfung.
- Systemweite Treiberinstallationen benötigen eine ausdrückliche Bestätigung und Windows-Administratorrechte.
- Updates dürfen keine aktive FiveM-Sitzung unterbrechen.
- Ein erfolgreicher automatisierter Build ersetzt keinen Test auf einem echten Windows-PC mit Controller und den jeweiligen Spielen.

## Fehler melden

Wenn etwas nicht funktioniert, füge bitte diese Informationen bei:
- Controller-Hub-Version und Updatekanal
- Windows-Version
- DualSense- oder DualSense-Edge-Modell
- USB- oder Bluetooth-Verbindung
- Schritte, mit denen sich der Fehler reproduzieren lässt
- Relevante Fehlermeldung oder Diagnoseausgabe (ohne persönliche Daten)

## Projekt

[Quellcode und Releases auf GitHub](https://github.com/Valentino676/controller-hub)
