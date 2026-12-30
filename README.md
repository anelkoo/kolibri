# Kolibri

Kleine App für Gigabyte-Laptops, als sparsamer Ersatz für das Gigabyte Control Center (GCC). Ein Prozess, rund 205 Handles im Tray und 240 mit offenem Fenster, eine einzelne EXE mit etwa 450 KB.

Ein Klick auf das Symbol neben der Uhr öffnet ein kleines Fenster zum schnellen Umschalten. Das große Fenster öffnest du von dort oder über das Startmenü.

Entwickelt und getestet nur auf einem AORUS 15X ASF mit Windows 11. Andere Modelle können auf dieselben Befehle anders reagieren.

## Funktionen

| Bereich | Auswahl |
|---|---|
| Leistung | Leise (CPU-Turbo aus, ruhigere Lüfterkurve, GPU bis 115 W), Normal (115 W), Boost (140 W) |
| Lüfter | Automatik, eigene Kurve mit 15 Punkten, feste Drehzahl von 30 bis 99 %, Maximum |
| Akku | Ladelimit von 60 bis 100 % |
| Schlank | Beendet die angehakten Programme und Dienste, sie dürfen aber wieder starten |
| Ultra | Beendet sie und verhindert jeden neuen Start, bis das Häkchen weg ist |
| Spiele | Läuft ein Spiel aus deiner Liste, schaltet Kolibri auf Boost und den Schlank-Modus ein. Danach stellt es alles zurück |
| Netzteil | Ohne Netzteil schaltet Kolibri auf Leise, mit Netzteil zurück auf dein Profil. Abschaltbar |
| Autostart | Zeigt, was mit Windows startet, und schaltet es ab, genau wie der Task-Manager |

Die Programmliste hat eine Suche (Strg+F) und ist nach Kategorien und von A bis Z sortiert:

| Kategorie | Was darin steht |
|---|---|
| Eigene | EXE-Dateien und ganze Ordner, die du selbst hinzugefügt hast |
| Unbedenklich | Starter, Updater, Statistik |
| Mit Vorsicht | normale Programme, vorher Arbeit speichern |
| Nicht empfohlen | Dienste, Sicherheit, VPN und Ähnliches, kann Funktionen stören |

Ein Klick auf eine Kategorie klappt sie zu oder auf, mit der Tastatur geht es mit den Pfeilen links und rechts oder der Leertaste. Eine Suche zeigt auch Treffer in zugeklappten Kategorien.

Beim Ausschalten startet Kolibri die beendeten Programme wieder, ohne Adminrechte.

## Gut zu wissen

- Windows, Treiber, Audio und Defender lassen sich nicht auswählen.
- Die Kategorie ist eine Einschätzung nach Namen und Art. Unbekannte Programme stehen unter „Mit Vorsicht“, unbekannte Dienste unter „Nicht empfohlen“.
- Ein eigener Ordner gilt für alles darin, auch für Unterordner. Zu große Ordner wie `C:\` oder `C:\Program Files` nimmt Kolibri nicht an.
- Spiele fügst du als EXE oder Ordner hinzu, zum Beispiel `steamapps\common`. Starter, Updater und Wallpaper Engine zählen in Ordnern nicht als Spiel. Den Launcher eines laufenden Spiels beendet der Spielmodus nicht.
- Kolibri schaut alle 2 Sekunden nach Spielen, aber nur, wenn eines in der Liste angehakt ist. Ein Spiel hat Vorrang vor dem Akkubetrieb.
- Die Autostart-Liste zeigt Registry und Autostart-Ordner. Dienste, geplante Aufgaben und Store-Apps stehen nicht darin.
- Programme werden erst normal geschlossen. Bleibt ein Fenster offen, etwa wegen ungespeicherter Arbeit, lässt Kolibri das Programm in Ruhe.
- Die Startsperre im Ultra-Modus prüft jede Sekunde. Ein gesperrtes Programm kann also kurz aufblitzen. Sie wirkt nur, solange Kolibri läuft.
- Hilfsprozesse eines laufenden Programms, etwa `node` unter einem Editor, startet Kolibri nicht selbst neu. Das macht das jeweilige Programm.
- Dein zuletzt gewähltes Profil setzt Kolibri nach der Anmeldung und nach dem Standby neu, 60 Sekunden nach der Anmeldung noch einmal. Dabei beendet es das GCC.
- Beim Beenden im Profil Leise schaltet Kolibri den CPU-Turbo wieder ein.
- Die Temperaturwache kennt nur die CPU, eine GPU-Temperatur meldet die Schnittstelle nicht.
- Die eigene Kurve liegt in der Firmware und läuft ohne Kolibri weiter. Punkte ziehst du mit der Maus, mit den Pfeiltasten geht es auch. Die Temperaturen sind fest (alle 3 °C von 50 bis 89), einstellbar ist die Drehzahl.
- Ab 80 °C erlaubt die Kurve mindestens 50 %, ab 86 °C mindestens 80 %.
- War die Kurve aktiv, setzt Kolibri sie nach der Anmeldung und nach dem Standby neu.
- Eine feste Drehzahl endet ab 90 °C CPU-Temperatur und beim Beenden der App. Dann regelt wieder die Automatik.
- Sobald du etwas an Leistung, Lüfter oder Akku änderst, beendet Kolibri das GCC. Beim Beenden von Kolibri startet es wieder.

## Einrichten

`Kolibri-Setup-<Version>.exe` starten. Das Setup installiert nach `C:\Program Files\Kolibri`, legt einen Eintrag im Startmenü an und startet Kolibri auf Wunsch bei der Anmeldung im Tray. Eine neue Version installierst du einfach darüber.

Entfernen kannst du es in den Windows-Einstellungen unter „Installierte Apps“. Dabei stellt Kolibri die Standardkurve, die Lüfterautomatik und das Profil Normal wieder ein und startet, was der Schlank-Modus beendet hat.

## Selbst bauen

```powershell
cargo test
.\installer\bauen.ps1
```

Das Setup liegt danach in `dist`. Dafür brauchst du Rust und [Inno Setup 6](https://jrsoftware.org/isinfo.php).

Der Test mit `cargo test -- --ignored` braucht Adminrechte. Er schließt und startet nur ein eigenes Testprogramm.
