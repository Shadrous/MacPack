# Release measurements

These measurements are from the release that bundled Joule’s GPUI panel, before it was replaced by the AppKit submenu.

MacBook Pro (MacBookPro17,1), Apple M1, 16 GB, macOS 15.8.3. The benchmark launches with the menu and Joule panel closed and Fan Control in Default. It does not open either surface or generate scroll events. chargelimit was already enforcing 70% / 65% in firmware. Its status process runs briefly when the menu is open.

Each row starts a fresh release app with Launch Services. After a 12-second settling period and a readiness check, the script samples each live MacPack process once per second for 45 seconds. Memory is median combined physical footprint (MiB). CPU is the change in user and system time, including reaped subprocess CPU time, expressed as a percentage of one core. Interrupt wakeups are kernel interrupt wakeup counts per second. System-wide services such as WindowServer are outside the process totals.

The resident shell executable is 90,736 bytes. The complete installer is about 5.3 MiB. Joule’s GPUI executable and the other workers are bundled on disk and start on demand. Actual measurements depend on hardware, event traffic, attached devices, sampler timing and window visibility. The Default benchmark leaves cooling under firmware control. Turbo and Silent also run the privileged fan helper and its authorization process.

| Enabled utilities | Resident processes | Physical footprint | CPU, one core | Interrupt wakeups/s |
| --- | ---: | ---: | ---: | ---: |
| All off, two runs | 1 | 9.02–13.00 MiB | 0.076–0.106% | 0.33–7.98 |
| Fan Control, Default | 1 | 8.83 MiB | 0.010% | 0.11 |
| WheelGlide | 2 | 15.52 MiB | 0.079% | 5.90 |
| Joule | 2 | 18.42 MiB | 0.521% | 9.47 |
| All enabled, first run | 3 | 62.54 MiB | 6.255% | 34.42 |
| All enabled, repeat | 3 | 24.04 MiB | 0.150% | 0.61 |

The instrumented repeat attributed 0.044% CPU to MacPack, 0.104% to Joule and 0.002% to WheelGlide. Their respective physical footprints at the final sample were 9.80, 8.11 and 6.17 MiB. The first run had higher activity. Its per-process breakdown and user input were not recorded, so the cause of that difference is unknown.

Default and all-off have the same resident process set. The variation between runs includes normal AppKit and WindowServer activity on a live desktop. The benchmark issues no synthetic input.

## Reproduce

Build the release, quit standalone copies and MacPack, and grant the scroll permission to the finished build. Run the command below from the repo root.

```sh
python3 scripts/benchmark.py off fan joule wheel all
```
