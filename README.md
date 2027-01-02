<a name="top"></a>

<h1 align="center">Villain-FPV</h1>

<h3 align="center">First person, a 5-layout speedometer with a live settings & colour overlay, proper gated manual shifting, and a living driving camera.<br>One drop-in file, native on Windows and Linux.</h3>

<p align="center">
  <a href="https://github.com/Villain-GH/Villain-FPV/releases/latest"><img src="https://img.shields.io/github/v/release/Villain-GH/Villain-FPV?style=for-the-badge&label=stable&color=b91c1c" alt="Latest stable release"></a>
  <a href="https://github.com/Villain-GH/Villain-FPV/releases"><img src="https://raw.githubusercontent.com/Villain-GH/Villain-FPV/badges/downloads.svg" alt="Downloads"></a>
  <a href="https://github.com/Villain-GH/Villain-FPV/stargazers"><img src="https://img.shields.io/github/stars/Villain-GH/Villain-FPV?style=for-the-badge&color=ffd678" alt="Stars"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-8a5cff?style=for-the-badge" alt="License: GPL-3.0-or-later"></a>
  <a href="https://ko-fi.com/villaininthisgame"><img src="https://img.shields.io/badge/support%20me-1f1f2e?style=for-the-badge&logo=kofi&logoColor=ff5e5b" alt="Support me on Ko-fi"></a>
  <br>
  <img src="https://img.shields.io/badge/game-1.0.2.1-1f1f2e?style=for-the-badge" alt="Game version 1.0.2.1">
  <img src="https://img.shields.io/badge/runs%20on-Windows%20%7C%20Linux-1f1f2e?style=for-the-badge" alt="Runs on Windows and Linux">
</p>

<p align="center"><b>
  <a href="#quick-install">Install</a> ·
  <a href="#what-you-can-do">Features</a> ·
  <a href="#see-it-in-action">Screenshots</a> ·
  <a href="#controls">Controls</a> ·
  <a href="#settings">Settings</a> ·
  <a href="#troubleshooting">Troubleshooting</a> ·
  <a href="https://github.com/Villain-GH/Villain-FPV/issues">Report a bug</a> ·
  <a href="https://github.com/Villain-GH/Villain-Wear">Villain Wear</a>
</b></p>

<p align="center">
  <img src="docs/boost-gauge.gif" alt="Villain-FPV boost gauge: a round turbo gauge with an analog needle and a digital readout sweeping from vacuum at idle to full boost" width="257">
  <img src="docs/speedometers.gif" alt="Villain-FPV speedometer layouts: Classic (dial), Forza (forza), Need for Speed (nfs), Manual 6 (man6), Gear Badge (gear), and Custom Colors, with the rolling odometer" width="440">
</p>

---

**Villain-FPV** adds first person on foot and in vehicles, a speedometer with a live in-game settings & colour overlay, gated manual shifting (ported from `0xAuro/NativeTransmission`), the `fp-drivecam` head and seat dynamics, and a separate field of view for each of the four gameplay cameras. Tune everything live in-game (`F6` or `Hold D-Pad Down + RB`), or in a plain `.ini` that reloads while you play.

**[Download the latest release](https://github.com/Villain-GH/Villain-FPV/releases/latest)**

| System | File | Goes in |
|---|---|---|
| Windows | `Villain-FPV-v<version>-windows-x64.zip` (or the bare `villain_fpv.dll`) | `mods\` |
| Linux | `Villain-FPV-v<version>-linux-x64.tar.gz` (or the bare `villain_fpv.so`) | `mods/` |

**Author:** Villain ([Villain-GH](https://github.com/Villain-GH)) · **License:** GNU General Public License v3.0 or later (`GPL-3.0-or-later`)

## Quick install

**Windows**
1. Extract the zip and copy **`villain_fpv.dll`** into your **`mods\`** folder. Do **not** replace any `.exe`.
2. **Turn off any other first-person setting or mod**, including one built into your launcher. Left on, it forces first person and you can't switch back through the Camera Menu.
3. Start the game. On the first run `villain_fpv.ini` and `villain_fpv.log` appear in `mods\`.

Running the Windows version under Proton on Linux? The same `villain_fpv.dll` works there.

**Linux**
1. Close the title.
2. Extract the archive and copy **`villain_fpv.so`** into your **`mods/`** folder.
3. Start the title. `villain_fpv.ini` appears beside the mod on the first run.

<details>
<summary><b>Updating, and coming from an older version</b></summary>

**Updating:** drop the new `villain_fpv.dll` / `villain_fpv.so` into `mods/`. Villain-FPV automatically cleans up any leftover `villain_fps.dll` / `villain_fps.so`, migrates `villain_fps.ini` to `villain_fpv.ini`, and keeps your `B` up / `X` down shift defaults intact.

**Coming from v1.4.7 or older?** On the first launch the mod moves `fp-drivecam.ini` and `mirrors.ini` into `villain_fpv.ini`, then shortens that file to the settings you changed. Your old files stay beside it with `.old` at the end. To go back to an older version, delete the new `villain_fpv.ini` and remove `.old` from the old names.

</details>

## See it in action

<p align="center">
  <img src="docs/mirrors-aim-mode.gif" alt="Live power-mirror aiming with Left Stick / WASD while looking around with Right Stick / Mouse" width="49%">
  <img src="docs/sunvisor.gif" alt="Smooth flip-down driver and passenger sunvisors" width="49%">
</p>

<p align="center">
  <img src="docs/fov-slider.gif" alt="Live in-game F6 overlay sweeping 1P Vehicle FOV from 60 to 130 degrees" width="49%">
  <img src="docs/minimap-zoom.gif" alt="Live in-game F6 HUD tab sweeping Minimap Zoom smoothly from stock 1.00x out to 0.20x" width="49%">
</p>

## What you can do

### Live settings & colour overlay (`F6` / `Hold D-Pad Down + RB`)
- **No text editing.** Every option has instant preview and saves to the `.ini` automatically, across 10 grouped tabs: **CAMERA**, **VEHICLE**, **MIRRORS**, **SHIFTING**, **WHEEL**, **HUD**, **STYLES**, **GPS**, **COLORS** and **CONTROLS**.

<details>
<summary><b>What is in each tab</b></summary>

- **CAMERA:** first person, **First Person Driving Only**, vehicle entry forward fix, **On-Foot Remember ADS (Experimental)**, phone focus fix, 1P Base & Speed Exposure (EV), DriveCam toggles, **Camera Motion**, **Look Over Crests & Dips**, shift head jolt, speed/brake FOV, **Gameplay FOV Override**, **Distant LOD Fix (High FOV)**, and all 4 camera FOVs.
- **VEHICLE:** quick actions (**Repair Current Vehicle**, **Clear Wanted & Heat**, **Fill Fuel** / **Charge Battery**, **Hazard Lights**, **All Windows**, **Register Vehicle**, **Remove All Trackers**), **Adjust This Vehicle's Camera** (live, saved per model), **Camera Position From** (`This Vehicle` / `Class`), per-class seat defaults (`car`, `bike`, `quad`, `boat`, `aircraft`), live **Traffic Density** & **Parked Vehicle Density** (`0.0x`–`3.0x`), and **Fair Races** (on by default, `fair_races`): removes the race catch-up, so opponents behind you get no speed boost and leaders are not held back.
- **MIRRORS:** live power-mirror aiming for Left, Right, and Rearview mirrors (saved per vehicle) plus animated Driver & Passenger flip-down sunvisors and flip angle.
- **SHIFTING:** manual/auto toggle, input mode, hold-brake-to-reverse, **Launch Control (2-Step)**, **Exhaust Pops**, **Jake Brake**, opt-in physics-rate **ABS / TCS / ESP / Viscous LSD / Adaptive AWD**, **Physics-Rate Throttle Hook**, **Keyboard & Gamepad Soft Throttle**, idle creep & strength, upshift throttle cut, armed auto-clutch, over-rev guard, smarter per-car engine wear & scale, and opt-in engine stall.
- **WHEEL:** cross-platform steering wheel, pedals, H-shifter, and Force Feedback (Linux `evdev`/`EV_FF` + Windows DirectInput8), 1:1 direct steering hook, 1:1 cabin wheel animation sync, **Real GTA VI Tyre-Model FFB (`ikt` SAT)** with live lateral force (`0x4ea9610`), slip/grip/load, FL/FR kerb kicks, per-wheel surface material texture (`Asphalt`/`Kerb`/`Gravel`/`Dirt`/`Grass`/`Sand`/`Snow`), **Soft-Lock Endstop Wall**, **Highway Wobble Viscous Damper**, **Engine-Off Heavy Steering**, **Boat Water FFB**, custom **`.lut`** curve support, **SimHub Codemasters UDP Telemetry (`20777`)**, live device/surface/tyre-temp monitor, and press/move-to-bind for axes, buttons, and H-shifter gates (`R`, `1–6`).
- **HUD:** speedometer layout, units (`mph`/`kmh`/`off`), **Boat Speed in Knots**, **Indicator Lamps** (headlights, check engine, wheel slip, turn signals, boat anchor and glow, landing gear, nitrous), **Boost Gauge** (a small round turbo gauge with a needle and a digital readout beside the dial speedometers, read live from the engine, shown only for cars with a turbo), **Avoid HUD Popups** (the speedometer moves out of the way of phone cards and prompts), scale, opacity, demo preview on foot, **Odometer** on/off, **Odometer Counts** (all vehicles or per vehicle), **Realistic Mileage**, **Minimap Zoom (Driving & On Foot)**, and Windows HDR paper-white nits.
- **Settings for each car:** on the **SHIFTING**, **CAMERA** and **HUD** tabs set **Edit Settings For** to **This Car** and what you change next is kept for the car you are in only, and goes over your other settings whenever you are in that model: driving assists (ABS, TCS, ESP, LSD, AWD, throttle hook), exhaust pops, jake brake, launch control, soft throttle, idle creep, clutch and shift cut, engine wear and stall, manual or automatic, vehicle FOV and exposure, and the lamps and boost gauge. Anything that is not a per-car setting (keys, wheel, colours, GPS) still changes for every car. **Reset This Car's Settings** gives a car the global ones again, and the choice goes back to All Cars when the menu closes. They are saved as `car.<model hash>.<setting>` lines in `villain_fpv.ini`.
- **STYLES:** the default speedometer style, the style for motorcycles, boats and aircraft, and the style for the vehicle you are in (remembered by model), plus a button that clears every vehicle's own style.
- **GPS:** x3GPS waypoint routing presets (`Stock`, `Smart`, `Shortest`, `Legal`, `Custom`), **Route in HUD** turn-by-turn banner, and opt-in **Route in World** 3D turn arrows.
- **COLORS:** a **Theme** row that loads a whole set of colours (Stock, Night Blue, Amber Retro, Red Sport, Green Terminal), then a visual swatch picker (20 vivid presets + expandable fine R/G/B sliders) for each of the 10 zones: `low`, `mid`, `redline`, `needle`, `gear`, `nos`, `fuel`, plus `panel`, `trim` and `text`. Colours are shared by every style and vehicle.
- **CONTROLS:** grouped **Keyboard** and **Gamepad** sections, press-to-bind for shifting, clutch, Park (`P`), turn signals, cruise control, manual/auto, speedometer, overlay, repair, fill fuel, sunvisor, hazards and windows, plus reset.

</details>

### Speedometer & cycle HUD
- **Twelve looks + Off:** `dial` (classic round dial with eased needle, gear ring, `MAN`/`AUTO`, NOS and fuel/charge bars), `forza` (sweeping tach arc and gear badge), `nfs` (segmented neon RPM blocks with a shift light), then ones made for a kind of vehicle: for motorcycles `sport` (sport bike TFT with a segmented tach bar, big gear box and big digital speed), `retro` (twin round clocks on chrome bezels) and `cruiser` (one big chrome-bezel clock); for trucks and buses `truck` (big speedometer between a tachometer and a fuel gauge); for boats `marine` (white-on-navy gauge in knots with the speed in digits); for planes `aviation` (an airspeed indicator with its white, green and yellow arcs and red line, on a scale three times the speedometer's) and `tape` (a slim glass cockpit speed tape); and `man6` (compact digital box), `gear` (minimal gear-only badge with RPM strip) and `off`.
- **A style for each vehicle:** the **STYLES** tab sets the default style, a style for motorcycles, boats and aircraft (`speedometer_layout_bike`, `_boat`, `_air`) and a style for the vehicle you are in, remembered by model (`speedo_layout_<model hash>`). A vehicle's own style beats the one for its type, which beats the default. The cycle key changes whichever one applies. The vehicle-made panels are drawn compact.
- **Cycle anytime:** hold `D-Pad Down` + press `B` (or press `0` on keyboard) in a vehicle to cycle `dial -> forza -> nfs -> sport -> retro -> cruiser -> truck -> marine -> aviation -> tape -> man6 -> gear -> off`.
- **Boost gauge:** a small round turbo gauge with a needle and a digital readout, beside every layout except `man6` and `gear`. It reads the engine's live turbo level and shows only for cars with a turbo. Turn it off with **Boost Gauge** in the **HUD** tab or `speedometer_boost = false`. If a turbo car shows none, turn on **Boost Gauge On All Cars** (`speedometer_boost_all = true`).
- **Rolling odometer:** one running total across every vehicle, or each vehicle's own distance (**Odometer Counts**, `speedometer_odometer_per_vehicle`), in miles or km to match your speed units. It shows on every layout except `gear` and keeps counting while hidden. Turn it off in the **HUD** tab or with `speedometer_odometer = false`.
- **Realistic mileage (optional):** with per-vehicle counting, every vehicle starts with a random mileage: newer and nicer vehicles tend to have few miles, older and rougher ones many (**Realistic Mileage**, `speedometer_odometer_realism = true`). Vehicles are told apart by model and plate, so ones without a plate share a distance per model.

  <img src="docs/odometer.gif" alt="Close-up of the odometer wheels rolling from 9999.9 to 10000.0 miles" width="420">

- **Out of the way:** hidden on foot (unless Demo or Overlay is open), in the pause menu and map, in mod shops / Pay 'n' Spray, during cutscenes and in Photo Studio.

### First person, camera and FOV
- **First person as View's 4th step:** press View / `V` (or the Camera Menu `1 / 2 / 3 / 4`) to cycle into first person on foot and in vehicles.
- **First Person Driving Only (off by default, `first_person_driving_only`):** the camera glides into first person as you climb into a vehicle and back to third person as you climb out. View still works, so you can leave first person in a vehicle that is hard to see out of; it stays that way until you next get in.
- **Driving camera (`fp-drivecam`):** per-class seat eye offsets and head dynamics for braking, acceleration, cornering, bumps, impacts, gear-shift head nods, horizon levelling, wheelie side-peek and speed FOV.
- **On-foot remember ADS (experimental, off by default, `on_foot_auto_ads`):** in first person on foot with a weapon in hand, an aim starts down the sights (one added `R3` click after a moment) if your last aim ended there, and at the hip if it ended there. Your own `R3` clicks while aiming are what it remembers; the first aim after a launch goes down the sights. Gamepad only. `aim_probe = true` writes the aim and reticle state to `villain_fpv.log` for bug reports (it changes nothing).
- **Perfect focus:** whenever the game pulls focus close (collectible cards, books, magazines, text, the phone, speaker calls, also while driving) the world stays sharp instead of blurring. The rest of the time the game's own depth of field stays. `perfect_focus = close` (default) | `always` (no depth of field anywhere) | `off`. Cycles in the menu. The blur-ramp method comes from the Villain Wear studio camera autofocus.
- **Sharp phone calls & exposure ramp:** the world stays sharp during first-person calls (`phone_focus`), and exterior overexposure dims smoothly as speed rises (`fp_vehicle_exposure_ev` / `fp_vehicle_speed_exposure_ev`).
- **Move your seat while you look:** pick **Adjust This Vehicle's Camera** in the `VEHICLE` tab. The menu collapses to a small bar, then **Left Stick** or **WASD / Arrows** moves the camera left/right and up/down, and `LT`/`RT` or `Q`/`E` moves it back/forward. **Right Stick** and **Mouse Look** stay free. Saved per vehicle model, up to 25 cm each way. `X`/`Backspace` returns to the default for that vehicle type. Works with DriveCam motion on or off.
- **One FOV per camera:** third person on foot, third person in vehicles, first person on foot and first person in vehicles (`60` to `130` horizontal degrees at 16:9, or `default`). Aiming, scopes, sprint and the drivecam speed FOV all scale with it. While the phone is out in first person a wide FOV eases down to the game's own so you can read the screen, then eases back. Getting in and out eases between your on-foot and vehicle FOV.

### Mirrors & flip-down sunvisors
- **Live power-mirror aiming:** pick **Adjust Left / Right / Rearview Mirror** in the `MIRRORS` tab. The menu collapses to a compact bottom bar and you aim the mirror with **Left Stick** or **WASD / Arrows** while **Right Stick** and **Mouse Look** stay free, so you can look straight at the mirror as you adjust it. Switch mirrors with `LB`/`RB` or `Q`/`E`, reset with `X`/`Backspace`, save with `Enter`/`A`/`B`.
- **Per-vehicle memory:** every vehicle model remembers its own Left, Right and Rearview angles and re-applies them whenever you get back in.
- **Driver & passenger sunvisors:** flip down the driver (`sunvisor_l`) or passenger (`sunvisor_r`) visor from the `MIRRORS` tab or with your own sunvisor hotkey (**CONTROLS** tab, off by default). The hotkey detects whether you are in the driver or front passenger seat and flips your own visor.
- > **Important: full-resolution reflections required.** Rotating a mirror steers its real-time ray-traced reflection directly, **but crisp mirror reflections need full-resolution reflections**. On stock/half-resolution reflection setups, reflections still angle with the mirror but stay low-resolution and blurry.
- **Safe with game menus, HDR and Framegen:** renders through the same HDR-aware compositor as the speedometer (no extra window/ImGui hook), auto-closes whenever Pause, Map, Mod Shop, Cutscene or Photo Studio opens, and only clears dirty pixels.

### Gated manual shifting (NativeTransmission core, with v0.9.1 fixes)
- **Dedicated pedals & true Reverse (`P` / `R` / `1–N`):** `RT` accelerates in forward and reverse gears; `LT` brakes in all gears without accidentally shifting into reverse.
- **Hold brake to reverse (off by default, `manual_brake_reverses`):** keep holding `LT` once stopped and the car selects `R` and backs up on `LT`, as in automatic. `RT` then brakes, and puts it back in `1st` once stopped.
- **Park (`P`):** in Manual mode, hold Shift Down (`X` / `]`, ~1.2s) while stopped (entering a turned-off car starts in `P` automatically). Park disconnects the drivetrain and locks the handbrake, so the car stays planted on hills and you can **rev freely in place**. Tap **Shift Up** (`B` / `[`) for `1st`, or **Shift Down** (`X` / `]`) for `R`.
- **Idle creep & clutch coast:** smooth creep in 1st, 2nd (weaker) and Reverse off the brakes and clutch. Holding the clutch off gas and brake releases standstill auto-brake so cars roll freely on slopes.
- **Upshift throttle cut & armed auto-clutch:** crisp rev drops on upshifts (`120 ms`), and `LB` returns to the game for drive-by aiming and shooting when armed.
- **Engine wear & opt-in stalling:** wear from sustained redlining (`>2.5s`), bad downshifts and moving `1st -> R` slams (clamped at 10% health, so the engine smokes without exploding), plus opt-in lugging stalls in 2nd+ gear.
- **Gamepad & keyboard together (`manual_input = auto`):** Xbox, PlayStation, Switch Pro and keyboard (`[`, `]`, `-`, `=`, `0`). Boats and aircraft are excluded, the shop-menu and anti-gear-fight safeguards stay, and the shift and clutch buttons go back to the game while the phone is out (from NativeTransmission v0.4.1).

## Controls

<p align="center">
  <img src="docs/controls.png" alt="Villain-FPV Controls Reference" width="100%">
</p>

<details>
<summary><b>Full controls table</b></summary>

| Action | Gamepad (default) | Keyboard (default) |
| --- | --- | --- |
| Open Live Settings Overlay | Hold `D-Pad Down` + `RB` | `F6` (customizable) |
| Repair Current Vehicle | Hold `D-Pad Down` + `repair_button` (off) | `repair_key` (press-to-bind in overlay / INI) |
| Fill Fuel / Charge Battery | Hold `D-Pad Down` + `fuel_button` (off) | `fuel_key` (press-to-bind in overlay / INI) |
| Flip Sunvisor (Your Seat) | Hold `D-Pad Down` + `visor_button` (off) | `visor_key` (press-to-bind in overlay / INI) |
| Hazard Lights On / Off | Hold `D-Pad Down` + `hazards_button` (off) | `hazards_key` (press-to-bind in overlay / INI) |
| Roll All Windows Down / Up | Hold `D-Pad Down` + `windows_button` (off) | `windows_key` (press-to-bind in overlay / INI) |
| Aim Selected Mirror (`MIRRORS` tab) | `Left Stick` aim · `Right Stick` look · `Y` Left<->Right · `LB`/`RB` cycle · `X` reset · `A`/`B` done | `WASD`/Arrows aim · Mouse look · `R` Left<->Right · `Q`/`E` cycle · `Backspace` reset · `Enter`/`Esc` done |
| Adjust Camera Position (`VEHICLE` tab) | `Left Stick` left/right/up/down · `LT`/`RT` back/forward · `Right Stick` look · D-Pad fine step · `X` reset · `A`/`B` done | `WASD`/Arrows left/right/up/down · `Q`/`E` back/forward · Mouse look · `Backspace` reset · `Enter`/`Esc` done |
| Cycle Speedometer HUD | Hold `D-Pad Down` + `B` (in car) | `0` (in car) |
| Toggle Manual / Automatic | `B` + `X` together (in car) | `=` |
| Shift Up / Down (`1st <-> R`) | `B` / `X` | `[` / `]` |
| Park (`P`) — handbrake + free rev (while stopped) | Hold `X` (~1.2s) · `B` for `1st` / `X` for `R` | `P` (toggle) or hold `]` (~1.2s) |
| Left / Right Turn Signals (native auto-cancel) | Hold `D-Pad Down` + `signal_*_button` (off) | `,` / `.` |
| Cruise Control (toggle / speed +/-) | Auto: `B` x2 · Manual: `LS` (L3) x2 (or custom combo) | `K` / `NUM+` / `NUM-` |
| Clutch (hold, manual) | `LB` | `-` |
| Accelerate (fwd & reverse) | `RT` | -- |
| Brake (all gears) | `LT` | -- |
| First Person | `View` / Camera Menu | `V` |
| DriveCam On / Off (1P in car) | Hold `View` (0.5s) | Hold `V` (0.5s) |

</details>

**Changing hotkeys.** In-game: open the overlay (`F6` or `Hold D-Pad Down + RB`), go to the **CONTROLS** tab, select a row under **Keyboard** or **Gamepad**, click or press `Enter` / `A`, then press your new key or button. `Esc` sets it to `off`; `View` / `Back` / `Select` cancels. If something else already used that key, the two swap. In `villain_fpv.ini`: set `menu_key = F7` (or `F8`, `HOME`, `INSERT`, `off`, etc.), `menu_button`, `repair_key` / `repair_button`, `fuel_key` / `fuel_button`, `visor_key` / `visor_button`, or `manual_*` / `manual_key_*`. Changes reload live within about two seconds of saving.

<details>
<summary><b>Every rebindable key name</b></summary>

`manual_up`, `manual_down`, `manual_clutch`, `manual_hands_off`, `manual_hud_cycle`, `manual_key_*`, `menu_key`, `menu_button`, `repair_key`, `repair_button`, `fuel_key`, `fuel_button`, `visor_key`, `visor_button`, `hazards_key`, `hazards_button`, `windows_key`, `windows_button`.

</details>

## Settings

Edit everything live in the overlay (`F6` / `Hold D-Pad Down + RB`), or edit `villain_fpv.ini` directly. It reloads live within about two seconds of saving, except `[mirrors]`, which loads at launch. All your settings are in that one file. It lists only what you changed; [`all-settings.ini`](all-settings.ini) shows every setting with its default, so to change one that is not in your file, add its line.

On Linux the four FOV rows start at `default`, so any FOV sliders in the Pause Menu keep working until you set a number.

<details>
<summary><b>What is in <code>villain_fpv.ini</code></b></summary>

- **Main settings:** speedometer (`speedometer`, `speedometer_layout`, `speedometer_layout_bike` / `_boat` / `_air`, `speedo_layout_<model hash>`, `speedometer_scale`, `speedometer_opacity`, `speedometer_x` / `speedometer_y`, `speedometer_strip`, `speedometer_odometer`, `speedometer_odometer_per_vehicle`, `speedometer_odometer_realism`, `speedometer_boost`, `speedometer_boost_all`, `dial_color_*`, `hdr_paper_white_nits`), gated shifting (`manual_*`), overlay and vehicle keys (`menu_key`, `menu_button`, `repair_key`, `repair_button`, `fuel_key`, `fuel_button`, `visor_key`, `visor_button`, `hazards_key`, `hazards_button`, `windows_key`, `windows_button`), first person & exposure (`first_person`, `first_person_driving_only`, `phone_focus`, `perfect_focus`, `fp_vehicle_exposure_ev`, `fp_vehicle_speed_exposure_ev`), `drivecam_enabled` and the four FOV rows.
- **`[camera]`:** every drivecam setting, including `motion_scale`, `vertical_look_enabled`, `vertical_look_scale` and the per-class eye offsets (`car_eye_up_m`, `car_eye_fwd_m` and the bike, quad, boat and aircraft pairs), plus the camera position you saved for each vehicle. Camera positions apply with DriveCam motion on or off.
- **`[mirrors]`:** Left, Right and Rearview mirror angles and sunvisor flip angle for each vehicle (added when you first adjust a vehicle's mirrors). Mirrors that fold when the vehicle is locked swing open to your angles in half a second when you get in.

</details>

<details>
<summary><b>Moving PCs, mileage, and resetting to defaults</b></summary>

- **Moving to another PC or mod folder:** copy `villain_fpv.ini` beside the mod before the first launch there.
- **Your mileage** is in its own file, `odometer.ini`, because it is saved every few seconds while you drive. Edit or copy it only with the game closed.
- **On Linux**, the mod's own folder in the hidden data folder inside `mods/` holds `odometer.ini` and a backup of `villain_fpv.ini`. If an update replaces the mod's folder, your mileage is still there and your settings are restored at the next launch. To reset to defaults, delete both copies of `villain_fpv.ini` with the game closed. On Windows both files stay beside the DLL.

</details>

### Suggested FOV values (horizontal degrees at 16:9)

| Feel | Third person | First person |
| --- | --- | --- |
| Game default | `default` (~79) | `default` (~84) |
| Comfortable | `85` to `95` | `90` to `105` |
| Wide / PC feel | `95` to `105` | `100` to `115` |
| Ultrawide / max | `110` to `130` | `110` to `130` |

## Troubleshooting
- **Stuck in first person, or the Camera Menu won't leave it:** turn off your launcher's own first-person setting (see Quick install), or set `first_person = false` to keep only the launcher's.
- **Windows Defender or SmartScreen blocks the DLL:** a few scanners flag game hooks as suspicious. Add your `mods\` folder to the Windows Security exclusions, and before extracting right-click the zip, choose **Properties** and tick **Unblock**. You can check every file against `SHA256SUMS.txt` on the release.
- **Something doesn't work:** post your log with the bug report: `villain_fpv.log` in `mods\` on Windows, or the mod's log on Linux. Lines start with the part they come from, such as `transmission:`, `overlay:`, `fp-drivecam:` or `speedometer:`.
- **Linux:** close the title before replacing `villain_fpv.so`; copying over it while the game runs can crash it.

<details>
<summary><b>Building from source</b></summary>

```bash
# Linux (native .so)
cargo build --release
cp target/release/libvillain_fpv.so target/release/villain_fpv.so

# Windows (drop-in .dll, cross-compiled on Linux with mingw-w64)
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
# output: target/x86_64-pc-windows-gnu/release/villain_fpv.dll
```

Every release is built by GitHub Actions from its tag; `SHA256SUMS.txt` on the release lists the checksums.

</details>

## Credits
> **NativeTransmission by 0xAuro.** The manual gearbox, its pedal and creep logic, engine wear and the HUD gear display come from [0xAuro/NativeTransmission](https://github.com/0xAuro/NativeTransmission) (GPL-3.0-or-later), which builds on MonolithBI's and jackonick's work below. From `v0.9.1` we took the over-rev wear limit (122% of redline), the 35% throttle needed for sustained-redline wear, the handbrake cancelling idle creep, passing the face buttons to the game while D-Pad Up is held, and dropping the game's phantom downshift request under hard braking. Thank you, 0xAuro.

- **First person, speedometer, live settings & colour overlay, gameplay FOV, exposure, phone focus and packaging:** Villain ([Villain-GH](https://github.com/Villain-GH)), GPL-3.0-or-later.
- **Gated manual transmission (ported from `v0.2.1`, with fixes from up to `v0.9.1`):** 0xAuro ([0xAuro/NativeTransmission](https://github.com/0xAuro/NativeTransmission)), who also offered newer code for this port, MonolithBI ([MonolithBI/Eq-Transmission-control](https://github.com/MonolithBI/Eq-Transmission-control)), and jackonick ([jackonick/Manual-6](https://github.com/jackonick/Manual-6), `b81bb19`), GPL-3.0-or-later.
- **First-person driving camera (`fp-drivecam` v0.6.3):** Stygia ([reqlay/fp-drivecam](https://github.com/reqlay/fp-drivecam)), MIT (`src/drivecam/LICENSE-fp-drivecam`).
- **Steering wheel 1:1 hooks, cabin wheel animation, tyre telemetry, & FFB design references:** kipavy ([kipavy/gta6-wheel](https://github.com/kipavy/gta6-wheel), GPL-3.0-or-later) and benzobak83 ([benzobak83/GTA6Wheel](https://github.com/benzobak83/GTA6Wheel), MIT).
- **GPS waypoint routing (`x3GPS`):** Alexr03 ([Alexr03/x3GPS](https://github.com/Alexr03/x3GPS)), MIT.
- **Vehicle indicator lamps & dynamic HUD popup dodge (`YetAnotherSimpleSpeedo`):** Vinxai ([Vinxai/YetAnotherSimpleSpeedo](https://github.com/Vinxai/YetAnotherSimpleSpeedo)), MIT.
- **GPS route turn-by-turn HUD (`DriveHUD`):** evaildev ([evaildev/DriveHUD](https://github.com/evaildev/DriveHUD)), GPL-3.0-or-later.
- **Fair Races (race catch-up removal):** the catch-up layers were cross-checked against `race-rubberbanding-fix` from the PengVIn community mods (GPL-3.0-or-later), the pace-percent call site against whysosergious's `blue-shells` (GPL-3.0-or-later) and the idea against utachiwana's `gta6-honest-races` and viper-mods' `mod-no-rubberbanding`. The code here is written fresh from the verified 1.0.2.1 layout.

<p align="right"><a href="#top">Back to top</a></p>
