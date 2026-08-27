# The MrWint world-record run as a test tape

`~/blue/blue_317695.bk2` is MrWint's BizHawk movie of Pokémon Blue. It is a real,
complete run -- 317,695 frames, 88 minutes 39 seconds -- against exactly the ROM
in this repo (SHA1 `d7037c83…`, verified). This directory is the machinery for
reading it and for replaying it under SameBoy.

## What is actually in the file

A `.bk2` is a zip. `Header.txt` is the part that matters:

```
Author              MrWint
Platform            GB
SHA1                D7037C83E1AE5B39BDE3C30787637BA1D4C48CE2   <- our rom.gb
BoardName           MBC3 ROM+RAM+BATTERY
IsCGBMode           1
GBC_Firmware_AGB    FA5287E24B0FA533B3B5EF2B28A81245346C1A0F
CycleCount          11133349926
Core                Gambatte
```

`SyncSettings.json` adds `ConsoleMode: 3` (= GBA) and `EnableBIOS: true`.

So the run is **not a DMG run**. It is Pokémon Blue in DMG-compatibility mode on
a Game Boy Advance, booted through the real Nintendo AGB variant of the CGB boot
ROM. Every one of those four facts changes the machine the inputs were recorded
against.

## The "200,000 useless frames" claim is wrong

`bk2.py --info` and a histogram of the input log settle it:

* 26,842 of the 317,695 frames carry a button (8.4%). The other 91.6% are blank.
* **Blank is not idle.** The median blank run is 8 frames -- that is the gap
  between two A presses while a text box prints. The longest blank run in the
  entire movie is 1,444 frames (24 s), one cutscene.
* Input density is flat across the whole movie. Per 10,000-frame bucket it never
  drops below 181 pressed frames and the last bucket (310000-317695) has 873.
  The final frame of the file is an `A` press.

There is no dead tail. What the earlier session measured was a *desynced replay*:
the tape was played on DMG hardware, the game immediately stopped following the
route, and the resulting playback wandered around Oak's lab for 190k frames. That
is a property of the replay, not of the tape.

## Tools

| | |
|---|---|
| `bk2.py` | read the movie; `--info` for the header, otherwise emit the sparse input script |
| `wr.txt` | the converted script, 35,217 change-points, frame-indexed from power-on |
| `transcript.py` | turn a `SB_TEXT` log into readable dialogue -- what the run is actually doing |
| `path.py` | score a run against the movie's intended step sequence |
| `stage1.sh`, `offsets.sh` | scan `SB_TAS_OFFSET` |

The SameBoy side is in `../sameboy.patch`:

* `--agb` -- `GB_MODEL_AGB` plus `agb_boot.bin`.
* `SB_TAS=<script>` -- replay a converted movie. Input is applied in the hardware
  v-blank callback, which fires with the LCD off too, so its frame index means the
  same thing a BizHawk frame number does.
* `SB_TAS_OFFSET=<n>` -- shift every movie frame, to absorb a boot-ROM length
  difference.
* `SB_TAS_CLOCK=1` -- pace the movie off a fixed 35112-tick (2 MHz) clock instead
  of off v-blank callbacks.
* `SB_TRACE=<file>` / `SB_TRACE_EVERY=<n>` -- per-frame map, coordinates, party
  size, Pokédex count, badges, money, in-battle flag, read from the addresses in
  `pokered/pokeblue.sym`.
* `SB_TEXT=<file>` / `SB_TEXT_EVERY=<n>` -- dump `wTileMap` (`$C3A0`), the game's
  own 20x18 screen buffer, decoded through the Gen 1 charmap. Read this, not the
  BG tilemap: Gen 1 draws menus and text boxes on the window layer, so a reader
  that walks the BG map sees a blank screen through every menu in the game.
* `SB_PACE=<file>` -- log the APU-tick length of every emitted frame.

```
SB_TAS=wr.txt SB_TRACE=trace.txt SB_TRACE_EVERY=30 \
    sameboy_tester --agb --length 5400 rom.gb
```

## How far it gets, and why it stops there

In `--agb` the tape drives the game correctly through the whole opening: the
title screen, `NEW GAME`, the entirety of Oak's speech, the player name entry and
the rival name entry, down to "…awaits! Let's go!" at the game's 2,283rd v-blank.
`transcript.py` reads it back verbatim. On DMG it never got this far.

It then loses sync during the first map load, and two separate things are known
to be wrong.

**1. The boot ROM.** (Now solved -- `../../cgb_agb_boot.bin` is the real one, SHA1 `fa5287e2...`; pass it with `--boot`.)
BizHawk booted the real AGB firmware, SHA1 `fa5287e2…`. SameBoy ships its own
reimplementation, SHA1 `4ed1d95c…`, and hands off at `hwframe=188`,
`div_counter=0xC014`. Blue's `Random_` is

```
ldh a, [rDIV] / ld b, a / ldh a, [hRandomAdd] / adc b / ldh [hRandomAdd], a
ldh a, [rDIV] / ld b, a / ldh a, [hRandomSub] / sbc b / ldh [hRandomSub], a
```

-- it reads DIV live on **every** call, and DIV free-runs from power-on. So the
DIV phase the boot ROM hands over decides the entire RNG stream of the run. A
different boot ROM is a different stream, and a TAS this long manipulates RNG
constantly. Point `--boot` at the real firmware and this one goes away.

**2. Frame boundaries move, and the movie's own cycle count says by how much.**
Neither emulator's frame is a flat 35112 ticks. Pokemon blanks the LCD at every
map load and every battle, and both emulators cut the frame in progress when the
LCD comes back. `SB_PACE` measures SameBoy's version: 11 short frames in the
first 3586, mean 8564 ticks lost each, about 15700 ticks per LCD on/off pair.

The header's `CycleCount` is the same measurement taken over the whole movie:

```
317695 x 35112                  = 11154906840 ticks if every frame were full
CycleCount                      = 11133349926
deficit                         =    21556914 ticks = 614 frames = 10.3 s
```

At SameBoy's ~15700 ticks per LCD cycle that is about 1370 LCD blanks across the
run, which is the right order for a 100% Blue run. So the two clocks are *not*
obviously in disagreement -- but they only stay together if every LCD blank in
the run starts and ends on the same cycle in both, which is exactly what the boot
ROM difference above already breaks.

Scanning `SB_TAS_OFFSET` over -400..+400 does not recover the run, which is the
expected result while DIV is wrong: the offset can only fix a whole number of
frames, and the boot ROM difference is a cycle-level one.

## What would close it

1. **Supply the real AGB boot ROM** (`--boot`). Nothing else can put DIV in the
   right phase, and without DIV the RNG is wrong from the first battle. This is
   the one hard blocker; it is a 2304-byte Nintendo file and it is not in this
   tree.
2. With it, re-run the `SB_TAS_OFFSET` scan. If the boot ROM is the only
   difference the correct offset should be 0 or very close, and `path.py` should
   report `match=9` on the bedroom route.
3. If it still drifts, instrument the LCD blanks on both sides and compare where
   the frame gets cut -- `SB_PACE` already logs SameBoy's side.

Until then this tape is a good *deterministic* stress tape -- it is dense,
varied, and it exercises the intro, menus and map loads -- but it is not a
playthrough, and it should not be described as one in any result.
