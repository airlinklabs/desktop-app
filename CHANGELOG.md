# Changes

## [0.9.3]

- Minecraft 1.21.4 no longer crashes when its list of servers opens
- Join on a server now also works while the game is open in another world or server. It leaves that one and connects
- Your own servers in the game are saved without the ones of Airlink, and the game asks the panel less often

## [0.9.2]

- Android: servers with Geyser now offer to join. The app asked the panel for something that its key may not see, and therefore found none

## [0.9.1]

- Minecraft on the computer: sign in with Microsoft in the settings. A right click on a server then starts the right version and joins it, also on servers with online mode
- Android: join a server from its menu. Minecraft opens and connects by itself. This is offered for Bedrock servers and for servers with Geyser, because the Minecraft of a phone cannot join others
- YubiKey for SSH: create a key on it under Keys. Signing in then needs a touch, and its PIN if you want. Keys from `ssh-keygen -t ed25519-sk` can be imported
- YubiKey for the vault: in the settings under Security, next to a master password that still works if the YubiKey is lost

## [0.9.0]

- Minecraft moved into the settings and is much smaller there. The page of its own is gone
- The game no longer stops with "Incompatible mods found". The app loads the version of your server by itself, with the right Java, and with Fabric and the Airlink mod where they fit. It keeps all of this in its own folder and takes the mod out of the folder of the official launcher
- Minecraft is only loaded and started for a Microsoft account that owns the game. The sign-in is built in, but waits for the approval of Microsoft and Mojang. Until then the app does not start Minecraft
- Daybreak: pictures of servers fill their space on the card, and addresses are no longer cut off
- Linux: the sound of the Termius message plays in the AppImage as well

## [0.8.0]

- Themes: besides the default one there is Daybreak now, a white sheet on a warm sunrise with large icons, in light and dark. Choose it in the settings under Appearance

## [0.7.0]

- Drag a server, website, machine or host out of the window onto the desktop. It becomes a shortcut that opens it in the app
- Select several at once by dragging a frame over them, like on a desktop. Ctrl adds more, Ctrl+A takes all. Then open, start, restart, stop, move or delete them together
- A file that you open from the panel appears in the default program for its type, and not always in the text editor. Scripts and programs still open as text and are never run
- Closing the window leaves the app running in the tray, so connections stay open. Settings can turn this off
- The first start offers every way to begin: connect a panel, add a host, import from OpenSSH or enter a code
- The app has an opinion when you open Termius. Settings can silence it
- Minecraft, optional: the app lists your Airlink Minecraft servers and starts the game with a Fabric mod that joins them
- Settings are sorted into sections, with every option in a row of its own
- The window no longer turns black after something is opened with the plus button. An error in one tab now stays in that tab
- Letters in terminals are no longer broken after switching tabs, and a terminal is not black for a moment when many are open
- The check for Termius is gone. It did not work reliably

## [0.6.0]

- The console can be paused. The output holds still while you read, and goes on where it left off when you continue
- On a Minecraft server the console suggests commands while you type and completes them with Tab, with the names of the players who are online and the commands of your plugins
- See and control the screen of an Airlink virtual machine, on the computer and on the phone, from every network that reaches the panel. Machines that were installed from an ISO, such as Windows or a desktop, open with their screen, all others with a terminal. After a change of the network the screen connects again by itself
- On a phone the screen has a keyboard, a row with Ctrl, Alt, Esc, Tab and arrows, and a real size that a finger moves
- Adding a host takes one step now, like in Termius: the plus button opens the host form straight away. The SSH key moved under Advanced
- Connecting a panel, entering a code, and importing from OpenSSH all live in Settings now, so adding a plain host stays quick
- On a fresh install the app offers to bring in the hosts of OpenSSH
- Settings can check whether the data of Termius on this computer is readable. It does not import anything yet
- Put anything into a folder and sort it as you like. A folder can hold SSH hosts and the servers, websites and machines of a panel together, with no fixed separation. Use "Move to folder" on a host or a thing

## [0.5.2]

- Phone: every page fits the screen. Nothing is cut off or has to be moved sideways any more, also with long names
- Phone: QR codes are read much sooner. The app looks only at what is in the frame, in full detail, uses the main camera and zooms in a little, so that the phone can be held further away. Tap the picture to focus again
- Phone: the console of a server has the whole width for commands. The search is in its menu

## [0.5.1]

- Phone: scanning a QR code no longer closes the app. It works without services of Google now
- Phone: what you type appears at once and only once, also with suggestions, corrections and swiping. The cursor is where you type
- Phone: letters in a terminal no longer overlap. A shared terminal stays readable: move it with one finger, make it larger or smaller with two
- Phone: hold a finger on a word or path to select it, and hold an arrow key to repeat it. All keys of the row fit on the screen

## [0.5.0]

- Your devices and the guests of a shared terminal now reach each other in every network: another Wi-Fi, mobile data or on the way. They look for a direct way, and where there is none, a relay passes on the encrypted data
- No more answers to send back. One code is enough
- The list of devices says whether the way is direct
- Devices need 0.5.0 on both sides to find each other

## [0.4.0]

- The app updates itself. Computers load new versions in the background and install them when you close the app. The phone tells you about them and asks.

## [0.3.0]

- Android app
- Pair your devices with a QR code. Hosts, keys, snippets and panels then stay the same on all of them, without a server
- Share a terminal with one person, who only looks or may type
- Share a host with its login as an encrypted code
