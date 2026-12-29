# Airlink Desktop

SSH, files, port forwarding and the consoles of [Airlink](https://github.com/pika4manu/trashlink) in one window. For Windows, macOS and Linux. Free software under the MIT licence.

![A terminal next to the files of a server and of this computer](docs/screenshot.png)

- **SSH** with keys, passwords, the agent of the system, jump hosts and an import of `~/.ssh/config`
- **Files like on the PC:** select, drag, copy, rename, search, archives and rights, on this computer, over SSH and on Airlink servers
- **Drag files** between all of them, for example from a virtual machine onto a Minecraft server, and out of and into other programs
- **Arrange by dragging:** drag a host, server, folder, tab or pane to any side of another pane. Up to eight per tab, any mix of terminals, consoles, files and editors
- **Port forwarding** to here, to the server, or as a SOCKS5 proxy
- **Airlink:** connect a panel once in the browser. Then the consoles, files and power of servers and websites work without signing in again. Everything stands on one page with your SSH hosts. Drag a server or files from the panel in the browser into the window, and let the panel open files in the editor of your computer. Virtual machines are found by themselves and sign in with your key or password
- **Encrypted:** hosts, passwords and keys lie in a vault. Its key is kept by the system, or by a master password
- English and German, light and dark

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

The workflow "Build" on GitHub makes installers for all three systems. It is started by hand. The installers are not signed yet, so Windows and macOS warn at the first start.

[How it is built](docs/ARCHITECTURE.md) explains the parts and what protects the data.
