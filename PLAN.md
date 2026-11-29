# Original MacPack implementation plan

This is the initial design. The shipped fan controls are a native submenu with a headless Rust worker. See [README](README.md) for the implemented behavior.

Ship a single menu-bar item. Clicking it opens four icon rows. MacPack owns the switches. The utility processes own their behavior and release their resources on exit.

| Row | Primary control | While enabled |
| --- | --- | --- |
| Joule | On/off | Show its live wattage beside its icon. Clicking the icon opens its existing GPUI panel, anchored at MacPack. |
| chargelimit | Disabled and visually muted in every state | Show “On · stop 70% · resume below 65%”, “Off”, “Unavailable” or “Not installed”. Keep the numbers readable. |
| WheelGlide | On/off | Show the original mouse icon and the Accessibility permission state. No settings window. |
| Fan Control | On/off | Show Default, Turbo and Silent as a single preset selector. Enabling starts in Default. Disabling closes the fan session and returns owned fans to automatic. |

Keep the Joule icon and switch as separate click targets so opening the monitor never turns it off. Keep its wattage visible on the outer menu-bar label while enabled to preserve at-a-glance monitoring. Fan presets can live in the existing three-button window for the first release. MacPack needs no second copy of that UI.

## What exists today

- Joule (Claude) is a Rust and GPUI app. Its controller installs the status item, anchors the existing panel and subscribes to the monitor. The monitor samples every two seconds with the panel open and every ten seconds with it closed. Preserve the existing device and app views, sampling cadence, theme, detail controls and standalone launch path. [Controller](utilities/joule/src/controller.rs) · [Monitor](utilities/joule/src/monitor.rs) · [Panel](utilities/joule/src/ui/panel.rs)
- chargelimit (Claude) is installed at `/usr/local/bin/chargelimit`. The boot job `local.chargelimit` runs `apply` once and exits. The firmware maintains the limits. On this Mac, unprivileged `chargelimit status` reported “on (stop at 70%, resume below 65%)”. Use that command as the source of truth. Preserve the executable, `status`, `sudo chargelimit set STOP RESUME`, `sudo chargelimit off`, and the boot job. [Upstream](https://github.com/Shadrous/chargelimit)
- WheelGlide (Codex) lives in `utilities/wheelglide` in this repository. The Rust Quartz event tap emits a 150 ms ease-out, reverses vertical wheel travel at 1.4× and enforces a 48-pixel first-step minimum. Continuous, horizontal and modified scroll input passes through. Keep its Objective-C menu, permission alert and animation timer. In managed mode suppress just its independent status item. Preserve its bundle ID, signing identity where available, and Accessibility prompt. Verify permission after moving it into the release bundle.
- Fan Control is the standalone GPUI app in the sibling fanny-pack project. Its Rust helper controls detected fans through AppleSMC and lives only during a custom preset session. [Source and hardware scope](README.md)

## Implementation sequence

1. Build the resident shell as a small accessory app with one AppKit status item and native menu rows. Use Rust bindings or the existing small Objective-C hosts wherever that removes glue. Populate the menu on open. Run chargelimit status asynchronously on open, discard stale replies, time out stalled reads and refresh while the menu is visible so Terminal changes appear. Keep the entire charge row disabled, including keyboard activation. A failed read shows Unavailable.
2. Launch each interactive utility on demand as a separate process. Keep standalone entry points. Give Joule and WheelGlide a managed launch option for suppressing their own menu-bar icons. Use a private inherited pipe or socket pair for readiness, quit and host disconnect. Joule additionally needs panel-open requests with the status-item screen anchor and wattage updates from its existing sampler. WheelGlide must acknowledge that its event tap is installed. Permission denied is a visible state, not an enabled switch.
3. Treat Fan Control’s existing window as the configuration surface. Host disconnect closes the UI and its helper socket. On explicit disable, wait for confirmed automatic mode before showing Off. Surface a restoration failure. Default requires no privileged process. Never request fan privileges to open MacPack or display charge information.
4. Serialize toggle transitions per utility and tie acknowledgements to the child instance. Reap child exits, reset switches after crashes and release the Joule observer, WheelGlide event tap/timer, and fan helper during shutdown. Detect standalone instances by bundle identity and offer to use or quit them before starting a second controller. Scope quit requests to children MacPack launched. Start the first version with all three switches off.
5. Bundle the existing icons and utility executables. Check signing, Accessibility approval and helper installation from the final bundle location. Keep the charge CLI independently installable and independently usable.

## Framework and overhead

Use native AppKit for the resident menu. Joule already demonstrates Rust access to NSStatusItem. The shell needs four controls and no continuously rendered surface. Keep GPUI in Joule and Fan Control, where exiting the utility releases its UI runtime. Reuse WheelGlide’s small Objective-C layer. If the menu later needs a custom window, GPUI is the first candidate because the anchoring and panel code already exist.

Rugkit’s shell has native application menus, event-driven idle behavior and a wgpu/Vello window renderer. Its local M1 hello-world measurements are 7.9 MB and 138.5–145.6 ms to first frame with warm OS caches. They measure a standalone window and do not establish a resident-memory or idle-energy advantage for a menu-bar host. A Rugkit dependency brings little benefit to these four switches. Rugkit local M6 measurements.

## Acceptance checks

- With all utilities off, observe only the shell. Measure idle wakeups, CPU, resident memory and time to first menu open. Repeat with each utility enabled, then disable it and verify its process and timers disappear.
- Exercise direct CLI set/off changes, missing CLI, permission failures and malformed status output. Check the faded row and its spoken accessibility label in every state.
- Compare Joule standalone and hosted side by side for wattage, content, interactions and placement on two displays. Confirm only one sampling process and one menu-bar item.
- Run WheelGlide’s existing motion and Quartz tests, plus a physical mouse/trackpad pass. Revoke Accessibility, regrant it and toggle repeatedly.
- On a supported fan Mac, verify all presets, readback, normal quit, helper errors, host termination, sleep/wake and thermal release. Test a fanless Mac and a multi-fan Mac before claiming broad support. Confirm the original utilities still run independently.
