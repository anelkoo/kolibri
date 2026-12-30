# Plan: Kolibri als richtige App

Ziel: ein großes, schöneres App-Fenster mit Programmsuche, dazu ein kleines Tray-Fenster für schnelles Umschalten. Kein RGB. Entwurf: [entwurf.png](entwurf.png)

## Entscheidungen

- **Ein Prozess für beide Fenster.** Zwei Programme würden doppelt Handles kosten und sich um die Lüfter streiten. Das große Fenster wird erst beim Öffnen erzeugt und beim Schließen wieder abgebaut.
- **Weiter native Windows-Elemente**, neu gezeichnet: Karten, runde Ecken, geglättete Kanten. Tastatur und Screenreader funktionieren dadurch weiter.
- **GDI+ zum Zeichnen, kein Direct2D.** Ein Testfenster mit Direct2D brauchte beim Zeichnen 170 Handles und 29 MB (Software) oder 233 Handles und 56 MB (Grafiktreiber). Ohne Direct2D waren es 110 Handles und 9 MB. GDI+ ist noch nicht gemessen, das ist Schritt 1.
- **Grenze:** höchstens 200 Handles im Tray und 260 mit offenem App-Fenster. Heute sind es rund 200.

## Schritte

- [x] **1. Neuer Look am bestehenden Fenster** (`main.rs`, neu `ui.rs`)
  Karten und Schalter mit GDI+ zeichnen, Handles messen.
  Fertig, wenn hell, dunkel und hoher Kontrast stimmen und die Grenze hält. Hält sie nicht, bleibt es bei GDI.
- [x] **2. Programmliste: Suche und Alphabet** (`procs.rs`, `main.rs`)
  Suchfeld über der Liste, filtert beim Tippen, Groß- und Kleinschreibung egal. Sortierung von A bis Z. Häkchen bleiben beim Filtern erhalten, die Zahl der angehakten Programme steht darüber. Strg+F springt ins Feld, Esc leert es.
  Fertig, wenn Tests für Sortierung und Filter laufen und ein Häkchen in der gefilterten Liste das richtige Programm trifft.
- [x] **Zwischenstand:** Tests, Bild zeigen, Rückmeldung einholen.
- [x] **3. Großes App-Fenster** (`main.rs`, `ui.rs`, `curve.rs`)
  Links Temperatur, Leistung, Lüfter und Akku, rechts die Programme. Größe änderbar, eigener Eintrag in der Taskleiste. In der Lüfterkurve zeigt eine Linie die aktuelle Temperatur.
  Fertig, wenn alle Funktionen dort laufen und nach 20-mal Öffnen und Schließen keine Handles übrig bleiben.
- [x] **4. Kleines Tray-Fenster** (`main.rs`)
  Leistung, Lüfter, Schlank-Modus und „Kolibri öffnen“. Schließt bei einem Klick daneben.
  Fertig, wenn beide Fenster immer denselben Stand zeigen.
- [x] **5. Startmenü-Eintrag** (`install.ps1`, `main.rs`, Symbol als `.ico`)
  Läuft Kolibri schon, öffnet der Eintrag das große Fenster ohne Admin-Abfrage. Dafür nimmt Kolibri von normalen Programmen genau eine Nachricht an: „Fenster öffnen“.
- [x] **6. Vorschlag: Profil nach dem Start wieder setzen** (`hw.rs`, `main.rs`)
  Nicht ausdrücklich gewünscht. Ohne den Schritt kann das GCC nach der Anmeldung andere Werte setzen.
- [x] **7. Test am Laptop, installieren, README** (RGB-Hinweis entfernen)

- [x] **8. Nachträglich:** Kategorien in der Programmliste, eigene EXE-Dateien und Ordner (`kinds.rs`)

Gemessen: 205 Handles im Tray, 240 mit offenem Fenster.

## Risiken

| Risiko | Umgang |
|---|---|
| Häkchen trifft nach Filtern oder Sortieren das falsche Programm | Zuordnung über den Programmnamen, eigener Test |
| Zwei Fenster zeigen verschiedene Werte | Ein gemeinsamer Zustand, beide lesen nur daraus |
| Zeichenobjekte bleiben beim Schließen übrig | Handles und GDI-Objekte vor und nach 20 Durchgängen zählen |
