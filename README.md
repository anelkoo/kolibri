# Kolibri

Kleine Tray-App für Gigabyte-Laptops, als sparsamer Ersatz für das Gigabyte Control Center (GCC). Ein Prozess, rund 240 Handles, eine einzelne EXE mit etwa 350 KB.

Entwickelt und getestet nur auf einem AORUS 15X ASF mit Windows 11. Andere Modelle können auf dieselben Befehle anders reagieren.

## Funktionen

| Bereich | Auswahl |
|---|---|
| Leistung | Leise (CPU-Turbo aus, ruhigere Lüfterkurve, GPU bis 115 W), Normal (115 W), Boost (140 W) |
| Lüfter | Automatik, eigene Kurve mit 15 Punkten, feste Drehzahl von 30 bis 99 %, Maximum |
| Akku | Ladelimit von 60 bis 100 % |
| Schlank | Beendet die angehakten Programme und Dienste, sie dürfen aber wieder starten |
| Ultra | Beendet sie und verhindert jeden neuen Start, bis das Häkchen weg ist |

Beim Ausschalten startet Kolibri die beendeten Programme wieder, ohne Adminrechte.

## Gut zu wissen

- Windows, Treiber, Audio und Defender lassen sich nicht auswählen.
- Programme werden erst normal geschlossen. Bleibt ein Fenster offen, etwa wegen ungespeicherter Arbeit, lässt Kolibri das Programm in Ruhe.
- Die Startsperre im Ultra-Modus prüft jede Sekunde. Ein gesperrtes Programm kann also kurz aufblitzen. Sie wirkt nur, solange Kolibri läuft.
- Hilfsprozesse eines laufenden Programms, etwa `node` unter einem Editor, startet Kolibri nicht selbst neu. Das macht das jeweilige Programm.
- Das GCC startet weiterhin bei der Anmeldung und kann bis zur ersten Änderung in Kolibri eigene Werte setzen.
- Beim Beenden im Profil Leise schaltet Kolibri den CPU-Turbo wieder ein.
- Die Temperaturwache kennt nur die CPU, eine GPU-Temperatur meldet die Schnittstelle nicht.
- Die eigene Kurve liegt in der Firmware und läuft ohne Kolibri weiter. Punkte ziehst du mit der Maus, mit den Pfeiltasten geht es auch. Die Temperaturen sind fest (alle 3 °C von 50 bis 89), einstellbar ist die Drehzahl.
- Ab 80 °C erlaubt die Kurve mindestens 50 %, ab 86 °C mindestens 80 %.
- War die Kurve aktiv, setzt Kolibri sie nach der Anmeldung und nach dem Standby neu.
- Eine feste Drehzahl endet ab 90 °C CPU-Temperatur und beim Beenden der App. Dann regelt wieder die Automatik.
- Sobald du etwas an Leistung, Lüfter oder Akku änderst, beendet Kolibri das GCC. Beim Beenden von Kolibri startet es wieder.

## Bauen und einrichten

```powershell
cargo test
cargo build --release
```

`install.ps1` in einer PowerShell mit Adminrechten kopiert die EXE nach `C:\Program Files\Kolibri` und startet sie künftig bei der Anmeldung:

```powershell
.\install.ps1 -Exe .\target\release\kolibri.exe
```

Der Test mit `cargo test -- --ignored` braucht Adminrechte. Er schließt und startet nur ein eigenes Testprogramm.

Noch offen: Tastaturbeleuchtung.
