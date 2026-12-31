# Airlink Desktop

SSH, files, port forwarding and the consoles of [Airlink](https://github.com/pika4manu/trashlink) in one window. For Windows, macOS, Linux and Android. Free software under the MIT licence.

![A terminal next to the files of a server and of this computer](docs/screenshot.png)

- **SSH** with keys, passwords, the agent of the system, jump hosts and an import of `~/.ssh/config`
- **Files like on the PC:** select, drag, copy, rename, search, archives and rights, on this computer, over SSH and on Airlink servers
- **Drag files** between all of them, for example from a virtual machine onto a Minecraft server, and out of and into other programs
- **Arrange by dragging:** drag a host, server, folder, tab or pane to any side of another pane. Up to eight per tab, any mix of terminals, consoles, files and editors
- **Port forwarding** to here, to the server, or as a SOCKS5 proxy
- **Airlink:** connect a panel once in the browser. Then the consoles, files and power of servers and websites work without signing in again. Everything stands on one page with your SSH hosts. Drag a server or files from the panel in the browser into the window, and let the panel open files in the editor of your computer. Virtual machines are found by themselves and sign in with your key or password
- **Minecraft (optional):** sign in with a Microsoft account that owns the game, then a right click on a Minecraft server starts the right version and joins it. The app loads the game, Java and Fabric from Mojang and Fabric by itself. For Minecraft 1.21.4 a mod adds your Airlink servers to the server list, with console, commands, power and players inside the game. On Android the installed Minecraft opens instead and joins Bedrock servers and servers with Geyser. The sign-in uses the ID of the official Minecraft launcher, see [Architecture](docs/ARCHITECTURE.md). Airlink is not an official Minecraft product and not approved by Mojang or Microsoft
- **All devices the same:** scan a QR code with the phone, and hosts, keys, snippets and panels stay in step on every device. From device to device, encrypted and without an account
- **Share a terminal:** give somebody a code, and they see your SSH session, local terminal or server console. You decide whether they may type, and end it with one click. They never get your login
- **Share a host:** an encrypted code with a password adds a host with its login to somebody else's app
- **Up to date:** new versions are loaded in the background and installed when you quit the app. A phone asks first
- **Encrypted:** hosts, passwords and keys lie in a vault. Its key is kept by the system, or by a master password
- **YubiKey:** sign in to SSH hosts with a key that never leaves it, and open the vault with a touch and its PIN. Over USB, and on a phone over NFC too. Other security keys with FIDO2 work on computers
- English and German, light and dark

## Install

Take the newest file from the [releases](https://github.com/airlinklabs/desktop-app/releases/latest): `-setup.exe` for Windows, `.dmg` for macOS, `.AppImage`, `.deb` or `.rpm` for Linux, `.apk` for Android 11 and newer. Later versions come by themselves.

## Between devices

Devices and guests find each other in every network: the same Wi-Fi, another one, mobile data. Both open a way through their routers and talk directly. Where no direct way exists, as between some mobile networks, a relay passes on what they send.

Everything is encrypted from device to device. The relays and the directory that finds a device by its key are public servers of the makers of [iroh](https://www.iroh.computer). They see keys and IP addresses of devices, and never the content. They are free, slower than a direct way, and come without a promise that they always run. In the same network, Airlink does not need them.

A device that is removed gets no more changes, but keeps what it has. The same is true for a shared host: only a new login on the server locks somebody out.

## Keys

|                                        | Windows, Linux                     | macOS    |
| -------------------------------------- | ---------------------------------- | -------- |
| Search for hosts, servers and snippets | Ctrl+K, in a terminal Ctrl+Shift+K | ⌘K       |
| Next and previous tab                  | Ctrl+Tab, Ctrl+Shift+Tab           | the same |
| Close the pane                         | Ctrl+W, in a terminal Ctrl+Shift+W | ⌘W       |
| Copy and paste in a terminal           | Ctrl+Shift+C, Ctrl+Shift+V         | ⌘C, ⌘V   |
| Search in a terminal                   | Ctrl+Shift+F                       | ⌘F       |
| Address in the file manager            | Ctrl+L                             | ⌘L       |

While dragging, files move within one server and are copied to another. Ctrl always copies and Shift always moves (macOS: ⌥ and ⌘).

## Build it

Needed: Node 26, pnpm 10, Rust (the version comes from `rust-toolchain.toml`) and [what Tauri needs](https://tauri.app/start/prerequisites/).

```bash
pnpm install
pnpm tauri dev      # with a window that updates itself
pnpm tauri build    # installers in target/release/bundle
```

For Android, install the SDK (platform 36, build tools 36, NDK) and `rustup target add aarch64-linux-android`, then set `ANDROID_HOME` and `NDK_HOME`:

```bash
pnpm tauri android build --target aarch64 --apk
```

Phones only take an update that is signed with the same key. Its place stands in `app/gen/android/keystore.properties` (`storeFile`, `keyAlias`, `password`), which is not part of the repository.

The workflow "Build" on GitHub makes the installers for all systems. Windows and macOS do not know the publisher yet, so they warn at the first start.

For a release, raise the version in `Cargo.toml` and `package.json`, describe it in `CHANGELOG.md` and start the workflow with "release" ticked. Everything is built, signed and published, and installed apps update to it.

[How it is built](docs/ARCHITECTURE.md) explains the parts and what protects the data.
