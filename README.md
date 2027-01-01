# handset

[![ci](https://github.com/Dolfost/handset/actions/workflows/ci.yml/badge.svg)](https://github.com/Dolfost/handset/actions/workflows/ci.yml)

An Android phone as a webcam and a microphone for Linux, over Wi-Fi or the cable.
handset is a small daemon around [scrcpy](https://github.com/Genymobile/scrcpy): it feeds the phone's camera into a v4l2loopback device and the phone's microphone into a PipeWire source, so both show up in Discord, a browser or OBS like any other camera and microphone.
Nothing is installed on the phone.

```sh
handset camera on           # the phone is now a webcam
handset mic on              # and a microphone
handset set camera.zoom 2   # options change while it runs
handset menu                # or pick them in your launcher
```

## Features

- **Camera** into a v4l2loopback device: any lens the phone has, with the size, frame rate, orientation, mirroring, zoom and torch of your choice.
- **Microphone** as a PipeWire source that stays in place while the microphone is off, so an application that has it selected keeps it selected.
- **Options change while streaming**, from the command line or from a menu in walker, fuzzel, rofi, wofi, tofi, bemenu or dmenu. The menu offers what the phone reports: its cameras, their sizes, frame rates and zoom ranges.
  Changes are remembered across restarts.
- **Recovers on its own**: a stream that ends (the phone's face unlock takes the camera, the Wi-Fi hiccups) is started again, and gives up with the reason and a notification only after several failures in a row.
- **Can be cut off from the phone**: with "Camera access" or "Mic access" switched off in the phone's quick settings the stream stops and shows as blocked, and it starts again when the switch is back on.
- **Turns adb over the network back on** after the phone reboots, as soon as the phone is on the cable.
- **The screen** in a window with `handset screen`, for the apps that only exist on the phone.
- **Status bar modules** for waybar that follow the daemon instead of polling it, and JSON for anything else.
- Works over **Tailscale** or any other network where the phone has a name or an address.

## How it works

```text
phone camera ── scrcpy ──> /dev/videoN (v4l2loopback) ──> Discord, browser, OBS
phone mic ──── scrcpy ──> handset-mic-sink ── pw-loopback ──> "Phone Microphone" source
```

`handset daemon` runs one scrcpy per stream and watches it.
The other commands talk to the daemon over a Unix socket, so a key binding, a bar and a terminal all see and change the same state.
scrcpy reaches the phone through adb, which is why nothing has to be installed there and why the camera works with the phone locked.

## Requirements

- Linux with PipeWire, and the [v4l2loopback](https://github.com/v4l2loopback/v4l2loopback) kernel module for the camera.
- scrcpy and adb on the `PATH`; the Nix package brings both. handset is developed against scrcpy 4.1. Older releases lack some of the options: orientation needs 3.0, zoom and torch a later one still.
- A phone with Android 12 or newer and USB debugging on.

## Install

### Nix

```sh
nix profile install github:Dolfost/handset
```

On NixOS, the module installs the package, runs the daemon as a user service, writes the config file and loads v4l2loopback:

```nix
{
  inputs.handset.url = "github:Dolfost/handset";

  # In the system's modules:
  imports = [ inputs.handset.nixosModules.default ];
  programs.handset = {
    enable = true;
    settings = {
      device.address = "phone";         # leave out for USB
      camera.orientation = "portrait";
    };
  };
}
```

v4l2loopback takes all of its devices on one modprobe line, so if your config already loads it (for OBS, say), set `programs.handset.loopback.enable = false`, add a device there and name it in `settings.camera.sink` or `settings.camera.label`.

### Cargo

Needs Rust 1.88 or newer, and scrcpy, adb and PipeWire's tools installed.

```sh
cargo install --git https://github.com/Dolfost/handset
```

Then the daemon as a user service:

```sh
mkdir -p ~/.config/systemd/user
curl -o ~/.config/systemd/user/handset.service https://raw.githubusercontent.com/Dolfost/handset/main/contrib/handset.service
systemctl --user enable --now handset.service
```

and the loopback device, once per boot or from `/etc/modprobe.d`:

```sh
sudo modprobe v4l2loopback video_nr=11 card_label="Phone Camera" exclusive_caps=1
```

## Setting up the phone

1. Turn on **Developer options** (tap the build number seven times) and **USB debugging** in them.
2. Plug the phone in, run `adb devices` and allow the computer on the phone's screen.

That is all for USB. For Wi-Fi:

3. Put the phone's address or name in the config file:

   ```toml
   [device]
   address = "192.168.1.40"
   ```

4. Turn a stream on while the phone is still on the cable. handset runs `adb tcpip 5555` for you, and from then on the cable is not needed.

The phone forgets `adb tcpip` when it reboots. After a reboot, plug it in and turn a stream on once more.

An address handed out by DHCP changes; give the phone a fixed one on the router, or put it on [Tailscale](https://tailscale.com) and use its name there, which also works away from home.

## Usage

```sh
handset camera [on|off|toggle|restart]   # toggle is the default; `cam` works too
handset mic [on|off|toggle|restart]
handset status                           # what the streams are doing
handset menu                             # streams and options in a launcher
handset screen [SCRCPY ARGS]             # the phone's screen in a window
handset cameras [--sizes]                # the phone's cameras
handset get [KEY]                        # the options and their values
handset set KEY VALUE                    # or several: KEY=VALUE KEY=VALUE
handset reset [KEY]                      # back to the config file's value
```

```console
$ handset status
device  phone:5555
camera  live for 12m: 1080x1920@30
        back, 1920x1080@30, portrait, zoom 2x
mic     off
        mic
video   /dev/video11
```

A stream is `off`, `connecting`, `live`, `retrying` after it ended on its own, `blocked` while the phone has the camera or the microphone switched off, or `failed` once it gave up; `on` or `toggle` tries a failed one again.

### Options

Changing an option restarts its stream, which takes two or three seconds.
Several options in one `set` restart it once.

| Key | Values | |
|---|---|---|
| `camera.facing` | `back`, `front`, `external` | The phone picks the lens. |
| `camera.id` | an id from `handset cameras`, `auto` | One particular lens, such as the wide one; wins over `facing`. |
| `camera.size` | `1920x1080`, ..., `auto` | A size from `handset cameras --sizes`. `auto` is the largest. |
| `camera.fps` | a frame rate, `auto` | |
| `camera.orientation` | `landscape`, `portrait`, `landscape-flipped`, `portrait-flipped` | How the phone is held. |
| `camera.mirror` | `on`, `off` | Flip the picture horizontally. |
| `camera.zoom` | a factor such as `2` or `0.6`, `auto` | Within the lens's range. |
| `camera.torch` | `on`, `off` | |
| `mic.source` | `mic`, `mic-unprocessed`, `mic-camcorder`, `mic-voice-recognition`, `mic-voice-communication` | `mic-unprocessed` skips the phone's noise suppression. |

```console
$ handset cameras
0   back     4096x3072  fps 14,20,24,30        zoom 1-10x
1   front    2592x1944  fps 10,15,20,24,30     zoom 1-10x
3   back     4096x3072  fps 10,15,20,24,30     zoom 0.6-10x
```

The front camera's sensor is usually mounted the other way round: if the picture is upside down after switching to it, pick the flipped orientation.

### The menu

`handset menu` shows the streams and the options in a dmenu-style launcher: choosing a stream toggles it, choosing an option lists its values, and the menu comes back until it is dismissed.
Picking a lens also moves the size, frame rate and zoom to the nearest ones that lens supports.
A value can be typed instead of chosen, where the launcher allows it.

The launcher is the first installed of walker, fuzzel, rofi, wofi, tofi, bemenu and dmenu, or the one in the config file:

```toml
[menu]
command = ["rofi", "-dmenu", "-i"]
prompt-flag = "-p"
```

Bound to a key in Hyprland:

```ini
bind = SUPER, P, exec, handset menu
bind = SUPER SHIFT, P, exec, handset camera toggle
```

### The screen

`handset screen` opens the phone's screen in a window, with the keyboard and the mouse working in it, on the phone from the config file and with adb brought up the same way as for the streams.
It is plain scrcpy from there on, so its options and shortcuts apply, and anything after `screen` is passed to it:

```sh
handset screen --turn-screen-off          # mirror with the phone's display dark
handset screen --new-display --start-app=org.mozilla.firefox   # one app in a window of its own
```

Arguments to give every time go in the config file:

```toml
[screen]
extra-args = ["--turn-screen-off", "--stay-awake"]
```

The menu has an entry for it too, and it runs alongside the camera and the microphone.

### Status bars

[contrib/waybar.jsonc](contrib/waybar.jsonc) and [contrib/waybar.css](contrib/waybar.css) have a camera and a microphone module for waybar: dim when off, amber on the way, green when live, red when blocked or failed; a click toggles the stream and a right click opens the menu.

```jsonc
"custom/handset-camera": {
	"format": "{icon}",
	"format-icons": { "off": "󰗟", "connecting": "󰄀", "retrying": "󰄀", "live": "󰄀", "blocked": "󰗟", "failed": "󰗟", "down": "" },
	"return-type": "json",
	"exec": "handset waybar camera",
	"on-click": "handset camera toggle",
	"on-click-right": "handset menu"
}
```

`handset waybar camera` and `handset waybar mic` keep running and print a line on each change, so the bar is never behind and nothing polls.
For other bars and scripts, `handset status --json` prints the daemon's whole state and `--follow` keeps printing it on every change.

## The config file

`~/.config/handset/config.toml`, or `/etc/handset/config.toml` for the whole machine; the first that exists is read when the daemon starts.
Every key is optional. [contrib/config.toml](contrib/config.toml) lists them all with their defaults.

```toml
[device]
address = "phone"          # leave out for USB

[camera]
orientation = "portrait"
size = "1920x1080"
bit-rate = "16M"
# autostart = true         # on together with the daemon

[mic]
source = "mic-unprocessed"
buffer = 50                # milliseconds; lower is less delay and more glitches
```

What `handset set` and the menu change is kept in `~/.local/state/handset/state.json` and goes on top of the file; `handset reset` drops it.

`HANDSET_CONFIG` names another config file, `HANDSET_SOCKET` another socket than `$XDG_RUNTIME_DIR/handset.sock`, `HANDSET_SCRCPY` another scrcpy and `ADB` another adb.

## Notes

- **The camera stops for a moment when the phone is unlocked by face.** Face unlock takes the camera away from scrcpy; handset starts the stream again within seconds. Unlocking by fingerprint or turning face unlock off avoids the gap.
- **To stop a stream from the phone**, add the "Camera access" and "Mic access" tiles to its quick settings (Android 12 and newer). handset asks the phone every few seconds whether they are off; without asking there is no telling, since a blocked camera sends black frames and a blocked microphone silence.
- **The microphone lags a little**: scrcpy buffers 50 ms, and the network adds its own. `mic.buffer` trades delay for glitches. It is fine for calls and too much for monitoring yourself.
- **Applications see a "Phone Microphone" source and a "Phone Microphone (from the phone)" output.** The output is where scrcpy plays; do not pick it as your speakers.
- **An application shows a frozen or black camera after an option changed.** Some keep the old stream when the size changes under them; turn the camera off and on in the application.
- **adb over the network is not encrypted and lets an authorized computer do anything to the phone.** Use it on networks you trust. The phone only accepts computers you allowed on its screen.
- The daemon's log is in the journal: `journalctl --user -u handset -f`.

## Building

```sh
nix develop         # or bring your own Rust 1.88+
cargo build --release
cargo test
```

## License

[Apache-2.0](LICENSE)
