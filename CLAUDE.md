# Airlink Desktop

SSH client with Airlink built in. Rust core (`core/`), Tauri window (`app/`), React interface (`ui/`). Read `docs/ARCHITECTURE.md` first. The panel lives in its own repository; its connection to this app is `apps/api/src/modules/desktop.ts` there.

## Commands

- `pnpm check`: format, lint, types, texts
- `pnpm test`: logic of the interface
- `cargo test && cargo clippy --all-targets -- -D warnings`: the tests in `core/tests` need `/usr/sbin/sshd`
- `pnpm i18n`: collect texts after changing one, then translate the new ones in `ui/locales/de.json`
- `pnpm tauri dev`, `pnpm tauri build`
- `pnpm tauri android build --debug --target x86_64 --apk` for an emulator, `--target aarch64` for phones. Its files in `app/gen/android` are written by hand, except `*/generated` and what `.gitignore` there names

`AIRLINK_PROFILE=name` keeps the data of a test apart from the real one.

## Conventions

- Commits: use the account of the repository owner. No co-author, session link or other mention of an AI tool.
- Work locally. Push and create branches only when asked to.
- The core returns codes, the interface has the words (`ui/src/lib/errors.ts`). Texts go through `t()` or `msg()`.
- Logical CSS properties and design tokens only. No raw colors.
- Treat everything from servers and panels as untrusted.
- No secrets to the interface, no `unsafe` Rust.
