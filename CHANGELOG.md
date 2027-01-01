# Changelog

## 0.3.0 - 2027-01-01

- A stream whose sensor is switched off on the phone (the "Camera access" and "Mic access" quick settings) is shown as `blocked` instead of live, with a notification, and starts by itself when the switch is back on. That makes the tiles an off switch on the phone's side.

## 0.2.0 - 2027-01-01

- `handset screen` opens the phone's screen in a window through scrcpy, on the configured phone and with adb brought up like for the streams; arguments after it go to scrcpy, and `[screen] extra-args` in the config file holds the ones to give every time.
- The menu has a "Screen" entry.

## 0.1.0 - 2027-01-01

The first release.

- `handset daemon` streams the phone's camera into a v4l2loopback device and its microphone into a PipeWire source, each through its own scrcpy.
- A stream that ends on its own is started again, and gives up with the reason and a desktop notification after several failures in a row.
- adb over the network is turned back on through the cable when the phone does not answer.
- Options for the lens, size, frame rate, orientation, mirroring, zoom, torch and microphone source, changed while streaming with `handset set` and remembered across restarts.
- `handset menu` for walker, fuzzel, rofi, wofi, tofi, bemenu and dmenu, offering the cameras, sizes, frame rates and zoom ranges the phone reports.
- `handset waybar` modules that follow the daemon, and `handset status --json --follow` for anything else.
- A NixOS module, a systemd user unit and an example config file.
