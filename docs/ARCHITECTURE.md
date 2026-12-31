# How Airlink Desktop is built

| Part      | What it does                                                                                                                                      |
| --------- | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| `core/`   | Everything that matters: vault, SSH, files, transfers, forwards, panels. No window, tested on its own                                             |
| `drop/`   | Links that are dragged over from a browser. `unsafe` code only for the drop targets of Windows                                                    |
| `winkey/` | Security keys on Windows. Next to `drop/` the only crate with `unsafe` code, for the calls into `webauthn.dll`                                    |
| `app/`    | The window (Tauri), and in `app/gen/android` what only a phone has. Makes the core callable and asks the system for files, clipboard and dragging |
| `ui/`     | The interface in React. `ui/src/panel` holds parts, colors and texts that come from the Airlink panel                                             |

The interface only calls the commands in `app/src/lib.rs` and hears the event `core`. Output of terminals goes through a channel; the interface confirms what it has drawn, so a fast program cannot fill the memory.

**Places.** Files exist in three kinds of places behind one trait (`core/src/files`): this computer, SFTP, and servers of a panel. A transfer reads from any and writes to any, six files at once and with 12 in all. Files are written next to the target and take its place in one step. Within one place a move is a rename.

**SSH.** One connection per host carries all its terminals, files and forwards. Jump hosts are connections of their own. Keys that a server shows are remembered; an unknown one is asked about, a changed one stops the connection.

**Security keys.** `core/src/fido` uses a YubiKey, or another key with FIDO2, for two things. For SSH it makes the same keys as `ssh-keygen -t ed25519-sk` (P-256 for older ones). What the vault keeps and shares with the other devices only points to the key and is worth nothing without it. For the vault, the security key turns a stored value into a secret (`hmac-secret`) that wraps the key of the vault, like the master password does. It always asks for the PIN, belongs to one device, and needs a master password next to it, because a lost security key cannot be restored. So the vault is as strong as the weaker of the two. When a security key is removed, the vault gets a new key.

`ctap.rs` speaks CTAP 2. `hid.rs` carries it over USB on Linux and macOS, and `Token.kt` over NFC and USB on Android with the library of Yubico, which only finds YubiKeys. Windows does not let programs near a security key, so `winkey/` calls `webauthn.dll`, and the system shows the windows for touch and PIN. Opening the vault needs version 4 of that interface, which came with Windows 11. The tests use a security key in memory from another project and the server of OpenSSH.

**Panels.** The app asks the panel for a code, and somebody who is signed in agrees in the browser. The key comes back only to the app that knows the secret behind the request. It allows the console, power and files of own servers and reaching own virtual machines, nothing else, and is valid for a year. Consoles and files go directly to the node if it can be reached, and through the panel otherwise. For a virtual machine behind NAT the app uses its forward to port 22 and creates one if there is none.

**Devices.** `core/src/peers.rs` connects devices over QUIC. Every device has a key of its own (Ed25519), and both sides prove theirs, so there are no certificates and no names. The code of a pairing holds the key of the device, its addresses and a secret that works once and for five minutes. In the local network, devices find each other with a small signal and the addresses they had before. Everywhere else [iroh](https://docs.iroh.computer) does it: each device publishes, signed with its key, which relay it can be asked at (`dns.iroh.link`), the relay introduces two devices, and both open a direct way through their routers. If that fails, the relay passes on the encrypted packets. The servers are the public ones of the makers of iroh, with limited speed and no guarantee; `bind` in `peers.rs` is the place to name others.

**In step.** `core/src/sync.rs` gives every host, key, snippet, forward, panel and device a stamp. The newer one wins, and removed things leave a mark, so they do not come back from a device that was away. Settings of the window, known hosts of others and the master password stay on each device.

**Shared terminals.** The app of the owner sends what the terminal shows, first as a picture and then as it comes (`core/src/share.rs`, `ui/src/lib/share.ts`). The guest is connected to that app only, never to the server. Whether input counts is decided in the core of the owner. A code is bound to the first device that uses it, and every visit is asked about.

**Shared hosts.** `core/src/pass.rs` seals a host with a password that the app makes (60 bits, Argon2id, XChaCha20-Poly1305). The code needs no connection and never expires.

**Android.** The core is the same. `phone.rs` and `PhonePlugin.kt` do what needs the system: the key of the vault in the Android Keystore, access to files, sharing a text, and a notice that keeps connections open in the background. There is no local terminal, and files open in other apps.

**Updates.** Apps read `latest.json` of the newest release on GitHub. `scripts/release.ts` writes it and signs every file together with its version, and the app installs nothing without a fitting signature (`app/src/update.rs`, for phones `core/src/update.rs`). Android also checks that the key of the app stays the same. Two keys matter, and neither is in the repository: the update key and the key store of Android. If one is lost, installed apps accept no more updates. The workflow reads both from the secret `SIGNING`: JSON in Base64 with `updateKey`, `updatePassword`, `keystore` (the file in Base64) and `keystorePassword`.

## What protects the data

| Risk                                       | Protection                                                                                                                                   |
| ------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------- |
| Somebody copies the files of the app       | The vault is sealed with XChaCha20-Poly1305. Its key lies in the key store of the system, or is wrapped by the master password with Argon2id |
| Somebody has the computer and the YubiKey  | Opening the vault also needs the PIN of the YubiKey, which blocks itself after eight wrong ones                                              |
| A server pretends to be another one        | Known host keys. A changed one is never accepted in passing                                                                                  |
| Somebody sends a link to connect their app | The browser shows the code, the device and its address, warns when that is another one, and asks for the password again                      |
| A server sends bad file names              | Names are checked before anything is written here. Links to folders are not followed                                                         |
| Output of a server attacks the window      | Strict content policy without foreign scripts. Links open only after a click and only as http or https                                       |
| The window is taken over                   | It can call only the commands of the app. Private keys and passwords never go to the interface                                               |
| Somebody sees a pairing code               | It works once and for five minutes, and shows who was added. It opens everything, so the app says to show it to nobody                       |
| Somebody intercepts a shared host          | Without the password, which is told another way, the code can only be guessed at the price of Argon2id                                       |
| A guest of a terminal sends input          | It is dropped in the core unless the owner allows typing. Closing the pane or one click ends the visit                                       |
| Somebody in the network listens            | They see that two devices talk, not what. The signal in the local network holds no name and changes                                          |
| Somebody offers a false or an old update   | Files and versions are signed. The app holds the public key and only takes newer versions                                                    |
| A program opens a downloaded file          | Files that could run something are never opened by the app                                                                                   |

**Minecraft (optional).** Nothing is loaded and nothing starts before an account is signed in that owns the game; `mc_player` in `core/src/minecraft.rs` checks this for every start. `core/src/microsoft.rs` signs in through the browser with a code, asks Xbox and Mojang, and only keeps an account that has a profile of Minecraft: Java Edition. The tokens stay in the vault of this device and are not shared with the others. Without a network, an account that was confirmed before can still start the game. The sign-in uses the public ID of the official Minecraft launcher, because an own one needs a directory at Microsoft and a review by Mojang. Microsoft has not agreed to this and can end it at any time. The app says so where the person signs in. With an own ID, only `APP`, `SCOPE` and the addresses in this file change.

`core/src/launcher.rs` loads the version that the server runs, with its Java, into `minecraft/` in the data folder, checks each file against the lists of Mojang and Fabric, and builds the command line. The mod (`minecraft-mod/`, embedded as `core/resources/airlink-mod.jar`) is made for 1.21.4, so only this version starts with Fabric, Fabric API and the mod. While somebody is signed in, the app opens a small HTTP bridge on `127.0.0.1` with a new token on each start and writes it to `bridge.json`. The mod reads that file and asks the bridge for servers, console lines, players, commands and power. The panel key stays in the vault.

A phone has none of this, no sign-in and no launcher. It offers to join servers that Bedrock players can reach, which are those with a Bedrock image and those where the panel knows the port of Geyser. `PhonePlugin.kt` then opens the installed Minecraft with the link `minecraft://connect`.

**Themes.** They come with the app and are not loaded from anywhere. `ui/src/lib/theme.ts` names them, and `ui/src/themes.css` sets the tokens of each for dark and light.

**Panes.** A tab is a tree of panes with dividers (`ui/src/lib/tabs.ts`), and all steps on it are pure functions. `lib/dock.ts` carries something over the window and decides on which side it goes. Files have their own dragging in `lib/drag.ts`, because they are copied and not opened. `lib/things.tsx` lists all hosts, servers, websites and machines with their icons and ways to open them, for every place that shows them.

**Links from the browser.** The web views report files that are dragged in, but not links. `drop/` closes this gap on each system. A link is only compared with the panels that are connected; files in it are then copied with the key of the app, never downloaded from the address. The window cannot navigate anywhere, so a dropped link never replaces the app.

**Links of the panel.** The app opens `airlink://` addresses and so replaces the separate helper for Windows. Any page can open such an address, so `core/src/links.rs` accepts only the exact forms, tickets go only to the panel that is named, a new panel is only connected after a yes, and a file is never run: kinds that only show something (`harmless` in `core/src/app.rs`) open in the default program of the system, all others in a text editor (`core/src/editor.rs`).

**Shortcuts.** What is dragged out of the window becomes a small file (`core/src/shortcut.rs`) with `airlink://open/<id>`. It holds no address and nothing secret, and only opens what is already saved in the app on this computer.
