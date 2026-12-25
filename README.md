<p align="center">
  <img src="crates/ui/assets/brand/ogen-technologies.png" width="84" height="84" alt="">
</p>

<h1 align="center">GenOS</h1>

<p align="center">
  <strong>An open-source operating system written in Rust for touchscreens and desktops.</strong>
</p>

<p align="center">
  🇫🇷 <strong>Made in France</strong> &nbsp;·&nbsp; ARM64 &amp; x86-64 &nbsp;·&nbsp; <a href="LICENSE">GPL-3.0-only</a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> &nbsp;·&nbsp;
  <a href="#architecture">Architecture</a> &nbsp;·&nbsp;
  <a href="#hardware-support">Hardware support</a> &nbsp;·&nbsp;
  <a href="CONTRIBUTING.md">Contribute</a> &nbsp;·&nbsp;
  <a href="README.fr.md" lang="fr">Français</a>
</p>

<p align="center">
  <a href="docs/images/pc-supervision.png"><img src="docs/images/pc-supervision.png" width="73.5%" alt="GenOS desktop with system widgets on the left, quick controls on the right and a dock below"></a>
  <a href="docs/images/mobile-apps.png"><img src="docs/images/mobile-apps.png" width="24.8%" alt="GenOS phone launcher with a touch-friendly app grid, Terminal and Studio"></a>
</p>

GenOS boots its own kernel. On a phone, swipe between apps, widgets and communication tools. On a desktop, open the same apps in resizable windows and switch between them from the dock. Both interfaces share a compositor, an encrypted local vault and the same permission checks.

**GenOS is experimental.** The supported way to try it today is in QEMU on Linux. You can build and run the local system without an account, a cloud service or an AI model.

## Quick start

Use an **x86-64 Linux host** with Python 3.11+, Rust via rustup, a C compiler, Make and QEMU 10.2+. The desktop also needs OVMF. See the [installation guide](docs/installation.md#prerequis) for packages and Rust targets. Most technical guides are in French.

From the repository root, run these commands in Bash or Zsh to start the desktop.

```sh
source scripts/env.sh
cargo fetch --locked
./ogen-qemu doctor pc
./ogen-qemu pc
```

The first launch builds the system and creates a private virtual disk. Set up your unlock pattern and save the recovery key **outside the repository**. You can then continue with a local profile. [First boot and recovery](docs/first-run.md)

### Choose a screen

| Profile | Resolution | Launch command |
| --- | ---: | --- |
| [Desktop](docs/installation.md#bureau-pc) | 1920 × 1080 | `./ogen-qemu pc` |
| Ultrawide desktop | 3440 × 1440 | `./ogen-qemu pc-wide` |
| [Phone](docs/installation.md#mobile-et-tablette) | 1080 × 2340 | `./ogen-qemu mobile` |
| Tablet | 1600 × 2560 | `./ogen-qemu tablet` |

Run `./ogen-qemu doctor mobile` to check the ARM64 prerequisites or `./ogen-qemu list` to see every screen profile. The desktop uses KVM when available. Profiles on the same architecture share a virtual disk. Shut down the guest before switching profiles and keep `state/` private.

### Try it inside GenOS

- **Desktop** — click the logo in the top left to open the widgets and quick controls shown above. Use the dock to launch an app.
- **Phone and tablet** — with the default right-handed layout, swipe left for apps, right for widgets and up for communication. Drag with the mouse to simulate a swipe.
- **Terminal** — after unlocking, open **Applications → Terminal** or press <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>T</kbd>. Try `status`, `display` or `apps | sort`. The [native shell](docs/terminal.md) also supports scripts, redirection and per-command administrative approval.

## Architecture

Hardware-specific code lives in board ports. The UI receives data and sends typed requests to system services, keeping storage, networking and cryptography out of the rendering loop.

| Area | How it works | Explore |
| --- | --- | --- |
| Kernel and drivers | The kernel isolates user applications. Board ports implement shared hardware interfaces. | [Architecture](docs/architecture.md) · [Hardware abstraction](docs/platforms.md) |
| Graphics | The compositor redraws changed regions and uses CPU or GPU rendering according to the target. | [UI](docs/ui.md) · [Desktop](docs/pc-desktop.md) · [CPU](docs/cpu-graphics.md) · [GPU](docs/display.md) |
| Applications | Build native Rust apps or use Studio to create projects on the device. | [App SDK](crates/app-sdk/) · [Signed packages](docs/applications.md) · [Studio](docs/native-studio.md) · [Notifications](docs/global-notifications.md) |
| Permissions and storage | The runtime checks access when a resource is used. Apps can receive a document without gaining access to the rest of the home directory. | [Security model](docs/security.md) · [Local vault](docs/gen-cypher.md) |

The optional [Cloud](server/cloud/README.md) and [Store](server/store/README.md) servers use packages from the private OGEN registry. The [local assistant](docs/assistant-native.md) is experimental and requires a separately provisioned model and compatible hardware.

## Hardware support

The two supported targets are **QEMU virt on ARM64** and **QEMU q35 with UEFI on x86-64**. Phone and tablet presets select display sizes. Physical devices need their own drivers and recovery procedures.

- **Android hardware** — the experimental CRELANDER T40 port has been tested on one specific unit. Start with the [read-only inventory](docs/installation.md#appareil-android-physique) and review the [recovery requirements](docs/device-safety.md) before considering any write.
- **PC hardware** — [Device Lab](tools/device-lab/README.md) can [inventory a Linux PC](docs/installation.md#pc-physique) and prepare a porting plan. Installation to a physical PC disk is unavailable. See the [x86-64 port status](docs/pc-bringup.md).

Run `python3 scripts/device.py list` to check the [board catalogue](devices/README.md). For a new target, follow the [assisted porting guide](docs/portage-assiste.md).

## Contributing

Start with a change you can reproduce in QEMU. The [contributing guide](CONTRIBUTING.md) explains where code belongs and which checks to run. See also the [developer tools](docs/developpement.md), [performance contracts](docs/performance-contracts.md), [repository guidelines](AGENTS.md) and [source release checklist](docs/publication.md).

Please [report security issues privately](SECURITY.md). Keep recovery keys, virtual disks and raw device reports out of public issues.

GenOS is licensed under the [GNU General Public License, version 3 only](LICENSE), without warranty. Third-party components retain their [own licenses and attributions](THIRD_PARTY_NOTICES.md).
