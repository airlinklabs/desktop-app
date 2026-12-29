# How Airlink Desktop is built

| Part    | What it does                                                                                                   |
| ------- | -------------------------------------------------------------------------------------------------------------- |
| `core/` | Everything that matters: vault, SSH, files, transfers, forwards, panels. No window, tested on its own          |
| `drop/` | Links that are dragged over from a browser. The only crate with `unsafe` code, for the drop targets of Windows |
| `app/`  | The window (Tauri). Makes the core callable and asks the system for files, clipboard and dragging              |
| `ui/`   | The interface in React. `ui/src/panel` holds parts, colors and texts that come from the Airlink panel          |

The interface only calls the commands in `app/src/main.rs` and hears the event `core`. Output of terminals goes through a channel; the interface confirms what it has drawn, so a fast program cannot fill the memory.

**Places.** Files exist in three kinds of places behind one trait (`core/src/files`): this computer, SFTP, and servers of a panel. A transfer reads from any and writes to any, six files at once and with 12 in all. Files are written next to the target and take its place in one step. Within one place a move is a rename.

**SSH.** One connection per host carries all its terminals, files and forwards. Jump hosts are connections of their own. Keys that a server shows are remembered; an unknown one is asked about, a changed one stops the connection.

**Panels.** The app asks the panel for a code, and somebody who is signed in agrees in the browser. The key comes back only to the app that knows the secret behind the request. It allows the console, power and files of own servers and reaching own virtual machines, nothing else, and is valid for a year. Consoles and files go directly to the node if it can be reached, and through the panel otherwise. For a virtual machine behind NAT the app uses its forward to port 22 and creates one if there is none.

## What protects the data

| Risk                                       | Protection                                                                                                                                   |
| ------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------- |
| Somebody copies the files of the app       | The vault is sealed with XChaCha20-Poly1305. Its key lies in the key store of the system, or is wrapped by the master password with Argon2id |
| A server pretends to be another one        | Known host keys. A changed one is never accepted in passing                                                                                  |
| Somebody sends a link to connect their app | The browser shows the code, the device and its address, warns when that is another one, and asks for the password again                      |
| A server sends bad file names              | Names are checked before anything is written here. Links to folders are not followed                                                         |
| Output of a server attacks the window      | Strict content policy without foreign scripts. Links open only after a click and only as http or https                                       |
| The window is taken over                   | It can call only the commands of the app. Private keys and passwords never go to the interface                                               |
| A program opens a downloaded file          | Files that could run something are never opened by the app                                                                                   |

**Panes.** A tab is a tree of panes with dividers (`ui/src/lib/tabs.ts`), and all steps on it are pure functions. `lib/dock.ts` carries something over the window and decides on which side it goes. Files have their own dragging in `lib/drag.ts`, because they are copied and not opened. `lib/things.tsx` lists all hosts, servers, websites and machines with their icons and ways to open them, for every place that shows them.

**Links from the browser.** The web views report files that are dragged in, but not links. `drop/` closes this gap on each system. A link is only compared with the panels that are connected; files in it are then copied with the key of the app, never downloaded from the address. The window cannot navigate anywhere, so a dropped link never replaces the app.

**Links of the panel.** The app opens `airlink://` addresses and so replaces the separate helper for Windows. Any page can open such an address, so `core/src/links.rs` accepts only the exact forms, tickets go only to the panel that is named, a new panel is only connected after a yes, and a file is handed to a text editor (`core/src/editor.rs`), never run.
