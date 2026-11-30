# MacPack

MacPack puts Joule, chargelimit, WheelGlide and Fan Control in one macOS menu-bar item. The three interactive utilities start switched off. Click a row to load the utility and click it again to release it.

| Control | Behavior |
| --- | --- |
| Joule | Live wattage appears beside the MacPack backpack icon. **Open Joule panel** is a native submenu with live battery, app, system and device readings. Switching Joule off immediately clears the watts. |
| chargelimit | A read-only row displays the firmware limit and thresholds. **Install chargelimit…** appears separately when the bundled installer is available and no existing setup is detected. |
| WheelGlide | Smooths conventional vertical mouse-wheel events over 150 ms. Trackpads, horizontal scrolling and modified events pass through. **WheelGlide settings** adjusts travel from 0.5× to 4× and toggles inversion. Defaults are 1.4× and inversion on. Settings persist and take effect on the next wheel event. |
| Fan Control | Starts in Default (automatic). Select Turbo for each fan’s maximum or Silent for its minimum under low cooling demand. Silent releases control if macOS reports thermal pressure. Disabling the utility releases its session. |

## Install

Build on macOS with Xcode Command Line Tools and a current Rust toolchain. Run `./scripts/build.sh`. Open `dist/MacPack.pkg` to install MacPack in Applications with the root-owned fan helper. You can also open `dist/MacPack.app` directly for Joule, WheelGlide, charge status and the Default fan preset. Custom presets require the installed helper and macOS administrator approval.

Quit standalone copies before enabling their equivalents in MacPack. When WheelGlide requests Accessibility access, approve the app macOS identifies in **System Settings → Privacy & Security → Accessibility** and enable WheelGlide again. The build uses a local ad-hoc signature. Moving or rebuilding it can require renewed approval.

On a supported Apple silicon MacBook (tested upstream on macOS 15.8), choose **Install chargelimit…** and approve the macOS administrator prompt. The bundled package installs `/usr/local/bin/chargelimit` and the `local.chargelimit` startup job. Use `sudo chargelimit set STOP RESUME` to set your first limit. Check it with `chargelimit status` or turn it off with `sudo chargelimit off`. The startup job reapplies a saved setting at boot. MacPack reads the current firmware setting when you open its menu and every five seconds while it is visible. Enforcement works independently of MacPack.

The bundled CLI is built from [chargelimit at commit 0e989bb](https://github.com/Shadrous/chargelimit/tree/0e989bb2b3e3097b6d68c16a4da4b8af9dc29c50) under the included MIT license.

## Runtime

The resident executable uses Objective-C and AppKit. It sleeps in the native event loop with the menu closed and all switches off. Workers communicate over inherited pipes. A child’s ready message turns on its checkmark. Closing its input requests shutdown and also covers host crashes. They have no independent menu-bar items in managed mode.

Joule reuses its Rust power samplers in a bundled worker with no GPUI dependency. Wattage updates every ten seconds, with readings every two seconds while the native submenu is open. WheelGlide keeps its Quartz tap, Rust motion engine and native animation timer. The timer runs only during scrolling. The Rust fan worker probes the hardware once on activation and exits in Default. A custom preset starts it again. The privileged helper starts only during a custom preset session. Firmware support requires per-fan mode and target keys. After a forcibly killed privileged helper, quit other fan controllers before explicitly restoring automatic control with `sudo /Library/PrivilegedHelperTools/local.fan-control.helper --restore-auto`.

## Verify and measure

Run `cargo test --locked --workspace -- --test-threads=1` for the Rust tests. Run `./scripts/test-menu.sh` after building for the live Joule and fan toggle test on a supported Mac. The bundle script verifies the nested app signatures. The benchmark launches each requested configuration, verifies worker readiness, lets it settle and samples physical footprint, CPU and interrupt wakeups. Run it with the menu closed and standalone utilities quit.

```sh
python3 scripts/benchmark.py off joule wheel fan all
```

See [measured overhead](PERFORMANCE.md) for the release measurements and sampling conditions.
