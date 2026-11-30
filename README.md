<h1 align="center">MacPack</h1>

<p align="center"><strong>Four Mac utilities in one menu bar item.</strong></p>

<p align="center">
  See where your power goes, check your charge limit, smooth mouse-wheel scrolling, and control your fans.
</p>

<p align="center">
  <a href="#build-and-install">Build and install</a> ·
  <a href="#whats-in-the-pack">What’s in the pack</a> ·
  <a href="#how-it-runs">How it runs</a>
</p>

<table>
  <tr>
    <td align="center" valign="top"><strong>MacPack menu</strong></td>
    <td align="center" valign="top"><strong>Joule readings</strong></td>
  </tr>
  <tr>
    <td align="center" valign="top"><img src="docs/images/macpack-menu.png" width="402" alt="MacPack's native menu with Joule at 8.4 watts, charge thresholds, WheelGlide, and Fan Control"></td>
    <td align="center" valign="top"><img src="docs/images/joule-readings.png" width="234" alt="Joule's native submenu showing battery, app, system, and USB-C power readings, including MacPack below 0.01 watts"></td>
  </tr>
</table>

<p align="center"><sub>Native macOS menus shown with example readings.</sub></p>

## What’s in the pack

| Utility | What you can do |
| --- | --- |
| **Joule** | See live wattage beside the backpack. Open **Open Joule panel** for battery, app, system, and device readings. MacPack has its own row even below the app cutoff. |
| **chargelimit** | See the firmware’s stop and resume thresholds. On supported Apple silicon MacBooks, **Install chargelimit…** installs the CLI and its startup job when there’s no existing setup. |
| **WheelGlide** | Smooth a conventional mouse wheel, tune travel from **0.5× to 4×**, and choose scroll direction. Trackpads, horizontal scrolling, and modified scroll events pass through. |
| **Fan Control** | Choose **Default** for automatic cooling, **Turbo** for maximum fan speed, or **Silent** for minimum fan speed under low thermal demand. Silent hands control back to macOS when thermal pressure rises. |

## Build and install

The menu app targets **macOS 12 or later**. Hardware controls vary by model. The charge-limit installer targets supported Apple silicon MacBooks on macOS 15.8 or later. Custom fan presets require the relevant firmware controls.

With the Xcode Command Line Tools and a current Rust toolchain installed, clone and build the app.

```sh
git clone https://github.com/Shadrous/MacPack.git
cd MacPack
./scripts/build.sh
```

| Build output | Use it for |
| --- | --- |
| `dist/MacPack.app` | Open directly for Joule, WheelGlide, charge status, and the Default fan preset. |
| `dist/MacPack.pkg` | Install to Applications with the root-owned helper required by custom fan presets. |

Open the backpack in the menu bar. Joule, WheelGlide, and Fan Control start off. Click a utility’s row to turn it on or off. Quit any standalone copy before enabling its MacPack counterpart.

WheelGlide needs **Accessibility** access. Approve the app macOS identifies in **System Settings → Privacy & Security → Accessibility**, then enable WheelGlide again. Local builds are ad-hoc signed, so moving or rebuilding the app can require renewed approval.

### Set a charge limit

An existing chargelimit installation supplies the menu’s read-only status. On a supported Mac without it, choose **Install chargelimit…** and approve the administrator prompt. The menu installer puts the CLI and its startup job in place. Choose your own thresholds in Terminal.

```sh
sudo chargelimit set 80 70
chargelimit status
sudo chargelimit off
```

The example stops charging at 80% and resumes below 70%. The firmware enforces the active limit, and a one-shot startup job reapplies saved thresholds after boot. MacPack can stay closed. The CLI is built from the pinned upstream revision under the included MIT license. [chargelimit source](https://github.com/Shadrous/chargelimit/tree/0e989bb2b3e3097b6d68c16a4da4b8af9dc29c50) · [Bundled license](vendor/chargelimit/LICENSE)

## How it runs

MacPack uses an AppKit status item and native menus. The host waits in the event loop when all utilities are off and the menu is closed. Its Rust workers start on demand and exit when disabled.

- **Joule** samples summary wattage every ten seconds and refreshes readings every two seconds while its submenu is open.
- **chargelimit** runs a read-only status command when the menu opens and every five seconds while it stays visible.
- **WheelGlide** runs its animation timer during scrolling.
- **Fan Control** leaves firmware in charge in Default. The privileged helper runs only during a custom preset session.

See the [benchmark methodology and baseline measurements](PERFORMANCE.md) for memory, CPU, and wakeup figures.

## Verify a build

```sh
cargo test --locked --workspace -- --test-threads=1
./scripts/test-menu.sh
python3 scripts/benchmark.py off joule wheel fan all
```

Run the desktop smoke test after building. Before benchmarking, quit standalone copies and MacPack, and grant WheelGlide Accessibility access. If the privileged fan helper was forcibly killed, quit other fan controllers before explicitly restoring automatic mode with `sudo /Library/PrivilegedHelperTools/local.fan-control.helper --restore-auto`.
