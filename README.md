# Smooth — Liquid Glass fork

An unofficial fork of [fursonek/smooth](https://github.com/fursonek/smooth) (source of 0.6.0, December 2026), a shell for Windows 11 with a
floating bar of glass islands. All of the original work is by its author; see the upstream project for the full
feature list and documentation.

![The original Smooth](docs/images/dark.jpg)

*Screenshot from the upstream project; it does not show the changes below.*

## What this fork changes (December 2026)

- **Liquid glass** — a clearer, iPhone-like glass for the bar, with a bright rim. Panels, menus and Settings get a
  darker body so text stays readable.
- **Glass style and colour** — new options under *Settings → Appearance*: Liquid or Classic, and for Liquid a colour
  (clear, pink, blue, purple, green, orange). The existing *Tint* slider sets the strength. Dark theme only; the light
  theme looks like upstream.
- **UniKey indicator** — when [UniKey](https://www.unikey.org/) is running, the status island shows **V** or **E**.
  Click it to switch, right-click for the UniKey menu.

## Install

Requires Windows 11 x64.

1. Download `smooth.exe` from [Releases](../../releases/latest).
2. Try it next to your normal taskbar (changes nothing): `smooth.exe --try`
3. Quit the trial and install: `smooth.exe --quit`, then `smooth.exe --install`

The executable is **not code-signed**. Windows Defender or SmartScreen may warn about it or quarantine it. If you would
rather not run an unsigned binary, build it yourself.

**Updates** inside the app come from this fork's releases, not from the original. A release is only offered when its
tag is a plain version number higher than the installed one (such as `v0.6.1`) and it carries `smooth.exe`.

### If something goes wrong

```powershell
smooth.exe --quit
smooth.exe --restore     # bring the Windows taskbar back
smooth.exe --uninstall
```

After installing, the program lives in `%LOCALAPPDATA%\Programs\Smooth`.

## Build

You need [Rust](https://rustup.rs/) and the Visual Studio C++ Build Tools with a Windows SDK.

```powershell
cargo build --release --locked -p smooth-shell
```

The result is `target\release\smooth.exe`.

## License

[GNU GPL v3](LICENSE), the same as the original. This is a modified version of Smooth.
