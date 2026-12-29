# Airlink Desktop

SSH, files, port forwarding and the consoles of [Airlink](https://github.com/pika4manu/trashlink) in one window. For Windows, macOS, Linux and Android. Free software under the MIT licence.

![A terminal next to the files of a server and of this computer](docs/screenshot.png)

- **SSH** with keys, passwords, the agent of the system, jump hosts and an import of `~/.ssh/config`
- **Files like on the PC:** select, drag, copy, rename, search, archives and rights, on this computer, over SSH and on Airlink servers
- **Drag files** between all of them, for example from a virtual machine onto a Minecraft server, and out of and into other programs
- **Arrange by dragging:** drag a host, server, folder, tab or pane to any side of another pane. Up to eight per tab, any mix of terminals, consoles, files and editors
- **Port forwarding** to here, to the server, or as a SOCKS5 proxy
- **Airlink:** connect a panel once in the browser. Then the consoles, files and power of servers and websites work without signing in again. Everything stands on one page with your SSH hosts. Drag a server or files from the panel in the browser into the window, and let the panel open files in the editor of your computer. Virtual machines are found by themselves and sign in with your key or password
- **All devices the same:** scan a QR code with the phone, and hosts, keys, snippets and panels stay in step on every device. Directly between them, without an account or a server
- **Share a terminal:** give somebody a code, and they see your SSH session, local terminal or server console. You decide whether they may type, and end it with one click. They never get your login
- **Share a host:** an encrypted code with a password adds a host with its login to somebody else's app
- **Up to date:** new versions are loaded in the background and installed when you close the app. A phone asks first
- **Encrypted:** hosts, passwords and keys lie in a vault. Its key is kept by the system, or by a master password
- English and German, light and dark

## Install

Take the newest file from the [releases](https://github.com/airlinklabs/desktop-app/releases/latest): `-setup.exe` for Windows, `.dmg` for macOS, `.AppImage`, `.deb` or `.rpm` for Linux, `.apk` for Android 11 and newer. Later versions come by themselves.

## Devices without a server

Devices and guests connect directly. That decides what works where:

| Where both are                    | Does it work                                                                               |
| --------------------------------- | ------------------------------------------------------------------------------------------ |
| Same Wi-Fi, same network or a VPN | Yes, unless the network keeps its devices apart, as guest Wi-Fi often does                 |
| Over the internet                 | Often: with IPv6 on both sides, or when a router opens a port with UPnP                    |
| Two closed networks, mobile data  | Often not. Devices catch up as soon as they are in the same network and both apps are open |

If a code does not lead to the other side, the app shows an answer to send back. Then both sides try at the same time.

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
