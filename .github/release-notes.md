## What's new in 0.8.11

- **faderust-send finds Faderust more reliably** and no longer depends on broadcasts alone. It sends what your computer plays (PulseAudio / PipeWire on Linux), has a new window in the Faderust look and remembers your choices.
- **faderust-send for Windows** is new (`faderust-send-windows-x86_64.exe`).
- **Sender updates:** faderust-send on Linux can update itself, also to test versions.
- **Less crackling** with network sound: a 60 ms cushion and drift correction (slightly more delay).
- **Pause / resume over the network**, in both directions. No port has to be opened on the sending computer.
- **Window:** a maximised window opens again on the screen it was maximised on. Move it there once after this update.
- **MSI:** Faderust is also available as `.msi`.

## Installation

Download and run `Faderust_*_x64-setup.exe` (no admin rights needed). SmartScreen warns because the setup is not signed: "More info" → "Run anyway". If you already have Faderust, the update arrives inside the app. The same program is also there as `Faderust_*_x64.msi` (per user, same folder; the in-app updater keeps using the setup).

`faderust-send` needs no unpacking. Windows: download `faderust-send-windows-x86_64.exe` and run it. Linux: download `faderust-send-linux-x86_64`, allow it to run once (`chmod +x faderust-send-linux-x86_64`, or in the file properties) and start it. Update both sides to use pause / resume.

Stream Deck (optional): double-click `com.niklas970.faderust.streamDeckPlugin`, or after the update click "Update plugin" under "Devices" in Faderust.

All features and a guide are in the [README](https://github.com/Niklas970/faderust#readme). Please report bugs as an [issue](https://github.com/Niklas970/faderust/issues).

---

<details>
<summary><b>Deutsch</b> (zum Aufklappen)</summary>

## Neu in 0.8.11

- **faderust-send findet Faderust zuverlässiger** und verlässt sich nicht mehr allein auf Broadcasts. Es sendet, was der Rechner abspielt (unter Linux über PulseAudio / PipeWire), hat ein neues Fenster im Faderust-Look und merkt sich die Auswahl.
- **faderust-send für Windows** ist neu (`faderust-send-windows-x86_64.exe`).
- **Sender-Updates:** faderust-send unter Linux aktualisiert sich selbst, auf Wunsch auch auf Testversionen.
- **Weniger Knacksen** beim Netzwerk-Ton: 60 ms Polster und Driftausgleich (etwas mehr Verzögerung).
- **Pause / Weiter über das Netz**, in beide Richtungen. Auf dem sendenden Rechner muss kein Port geöffnet werden.
- **Fenster:** ein maximiertes Fenster öffnet sich wieder auf dem Bildschirm, auf dem es maximiert war. Nach diesem Update einmal dorthin schieben.
- **MSI:** Faderust gibt es auch als `.msi`.

## Installation (DE)

Das Setup `Faderust_*_x64-setup.exe` herunterladen und starten (keine Admin-Rechte nötig). SmartScreen warnt, weil das Setup nicht signiert ist: „Weitere Informationen“ → „Trotzdem ausführen“. Wer Faderust schon hat, bekommt das Update in der App. Dasselbe Programm gibt es auch als `Faderust_*_x64.msi` (pro Benutzer, gleicher Ordner; die App aktualisiert sich weiter über das Setup).

`faderust-send` muss nicht entpackt werden. Windows: `faderust-send-windows-x86_64.exe` herunterladen und starten. Linux: `faderust-send-linux-x86_64` herunterladen, einmal ausführbar machen (`chmod +x faderust-send-linux-x86_64` oder in den Dateieigenschaften) und starten. Für Pause / Weiter beide Seiten aktualisieren.

Stream Deck (optional): das Plugin `com.niklas970.faderust.streamDeckPlugin` doppelt anklicken, oder nach dem Update unter Geräte „Plugin aktualisieren“ wählen.

Alle Funktionen und eine Anleitung stehen in der [README](https://github.com/Niklas970/faderust/blob/main/README.de.md). Fehler bitte als [Issue](https://github.com/Niklas970/faderust/issues) melden.

</details>
