# The MrWint world-record run as a test tape

`~/blue/blue_317695.bk2` is MrWint's BizHawk movie of Pokémon Blue: 317,695
frames, 88 minutes 39 seconds, against exactly the ROM in this repo (SHA1
`d7037c83…`). It is a real, complete run -- it ends in the Hall of Fame -- and
this directory replays it.

## What is in the file

A `.bk2` is a zip. `Header.txt` is the part that matters:

```
Author              MrWint
SHA1                D7037C83E1AE5B39BDE3C30787637BA1D4C48CE2   <- our rom.gb
BoardName           MBC3 ROM+RAM+BATTERY
IsCGBMode           1
GBC_Firmware_AGB    FA5287E24B0FA533B3B5EF2B28A81245346C1A0F
CycleCount          11133349926
Core                Gambatte
```

`SyncSettings.json` adds `ConsoleMode: 3` (GBA) and `EnableBIOS: true`. So the
run is **not a DMG run**: it is Pokémon Blue in DMG-compatibility mode on a Game
Boy Advance, booted through the real Nintendo AGB variant of the CGB boot ROM
(`~/blue/cgb_agb_boot.bin`, SHA1 `fa5287e2…`, which matches the header).

There is no SaveRam file in the zip, so it was recorded from a blank cartridge.

## The "200,000 useless frames" claim is wrong

* 26,842 of the 317,695 frames carry a button (8.4%). The other 91.6% are blank.
* **Blank is not idle.** The median blank run is 8 frames -- the gap between two
  A presses while a text box prints. The longest in the whole movie is 1,444.
* Input density is flat to the end. The last frame of the file is an `A` press.

That figure came from a desynced DMG replay, not from the tape.

## The one thing that made it sync

A BizHawk frame with `EqualLengthFrames=false` is **not** "one v-blank". It is
one `runFor()` call capped at one frame of cycles: the call ends at Gambatte's
next *blit*, or after 70224 cycles if no blit lands first. And Gambatte's blit
schedule is not a fixed 70224-cycle cadence -- from `Memory::event` in
libgambatte:

* writing LCDC bit 7 to **0** at `cc` re-arms the blit for `cc + 4*456`, and
  that first one is swallowed (`blanklcd` is still clear), so the frame that
  actually gets cut short is the next one, at `cc + 4*456 + 70224`;
* writing LCDC bit 7 to **1** at `cc` re-anchors the blit to the next mode-1
  IRQ, `cc + 144*456 - 2`;
* otherwise each blit is 70224 cycles after the last.

Pokémon blanks the LCD at every map load and every battle, about 1,400 times
across the run. Counting v-blanks instead loses a frame at each one, and a movie
whose presses are one frame long at a 16-frame cadence cannot survive that: the
first missed press puts the player one step off the route, and from there it
wanders. That is what every earlier attempt was seeing.

Two consequences worth remembering:

* **Frame offsets cannot fix a desync here.** The intro is input-gated at every
  step, so shifting the whole movie shifts the game's response by exactly as
  much; scanning `--offset` is provably useless. It was, over -400..+400.
* **The RNG was never the problem.** `Random_` reads `rDIV` live on every call
  and DIV free-runs from power-on, so the boot ROM decides the stream -- but
  with the real AGB firmware supplied, the stream is right, and what remained
  was purely frame accounting.

## Replaying it under Gambatte

`gbdrv.cpp` drives libgambatte itself -- the `pokemon-speedrunning/gambatte-core`
fork, which is the core BizHawk ships.

```
git clone --depth 1 https://github.com/pokemon-speedrunning/gambatte-core
cd gambatte-core/libgambatte && scons          # builds libgambatte.a
sh build.sh                                     # builds ./gbdrv

./gbdrv --rom ~/blue/pokemon_blue.gb --bios ~/blue/cgb_agb_boot.bin \
        --savedir /tmp/blank --tas wr.txt --length 317695 --trace gb.txt
```

18 seconds for the whole movie. It reports

```
done: 317695 frames, cycles=11133349926
```

which is the header's `CycleCount` **exactly**. That is the proof the replay is
right: 317,695 frames of frame lengths that sum, to the cycle, to what BizHawk
recorded. The run reaches 8 badges and ends in the Hall of Fame.

## Tools

| | |
|---|---|
| `bk2.py` | read the movie; `--info` for the header, otherwise emit the input script |
| `wr.txt` | the converted script, 35,217 change-points, frame-indexed from power-on |
| `gbdrv.cpp`, `build.sh` | the libgambatte driver -- the reference replay |
| `cmp.py` | align a SameBoy trace against a Gambatte trace and report the first mismatch |
| `transcript.py` | turn a text dump into readable dialogue |

`--trace` writes one line per frame: cycle, DIV, map, coordinates, party size,
Pokédex count, badges, money, in-battle flag, `hJoyPressed`, `hJoyHeld`.
`--text`/`--text-every` dump `wTileMap` (`$C3A0`) through the Gen 1 charmap --
read that, not the BG tilemap: Gen 1 draws menus and text boxes on the window
layer, so a reader that walks the BG map sees a blank screen through every menu
in the game.

## Replaying it under SameBoy

`../sameboy.patch` gives the tester the same clock, computed rather than
observed: the blit time is derived from LCDC writes, so blits and the frame cap
can be ordered exactly instead of being raced against a v-blank callback.

```
SB_TAS=wr.txt SB_TRACE=sb.txt SB_TRACE_EVERY=1 \
    sameboy_tester --agb --boot ~/blue/cgb_agb_boot.bin --length 5300 rom.gb
python3 cmp.py gb.txt sb.txt
```

Over the **whole movie**, all 317,695 frames, `cmp.py` reports **zero
mismatches** in 314,781 sampled frames of map, coordinates, party size, Pokédex
count, badges, money, in-battle flag and both joypad bytes. SameBoy ends the run
in the Hall of Fame with 8 badges, exactly where Gambatte does. (`cmp.py` finds
a best offset of -1: SameBoy tags a sample with the frame it is *in*, Gambatte
with the frame it just *finished*. Same instant, different label.)

Other knobs: `SB_PACE` logs every frame boundary, `SB_TEXT`/`SB_TEXT_EVERY` dump
`wTileMap`, `SB_HANDOFF` writes the machine state for rs-pokegb (`SB_HANDOFF_AT`
picks the PC to snapshot at, default `$100`).

## Replaying it under rs-pokegb

rs-pokegb is a DMG emulator with no boot ROM, and this is an AGB movie booted
through Nintendo firmware, so two things have to be handed to it:

* **the machine.** `SB_HANDOFF` dumps registers, IO, HRAM, OAM, VRAM, WRAM, the
  16-bit DIV counter, the PPU's position inside the scanline, and the state of
  the frame clock. The harness starts from that instead of from a blank machine
  at `$100`. DIV is the one that matters most -- `Random_` reads it live.
* **the frame clock**, the same one described above, computed from LCDC writes.

```
sh replay.sh ~/blue/pokemon_blue.gb ~/blue/cgb_agb_boot.bin
```

Snapshotting at `$100` does not work, and the reason is worth recording:
rs-pokegb cannot reproduce the CGB LCD-enable transient that the game's very
first `DisableLCD` measures, which throws the first `Random_` call's carry and
puts `hRandomAdd` permanently off by one. Snapshot at `$2024` -- the top of
Pokémon's own v-blank handler, one frame later -- and that is behind us.

From there rs-pokegb **follows the movie exactly from frame 204 to frame 3,713**:
the whole intro, the naming screens, out of the bedroom, out of the house, into
Pallet Town. Then it misses a press and wanders.

The divergence is pinned, and it is a cycle-timing difference, not a logic bug:

| game v-blank | what happens |
|---|---|
| 1-47 | DIV at the v-blank handler's first instruction is **identical**, cycle for cycle |
| 48 | rs-pokegb starts entering the handler 4 T-cycles (one M-cycle) early |
| 79 | that 4 cycles straddles a DIV boundary in one `Random_` call; `hRandomAdd` is off by one, for good |
| 449 | work RAM diverges |
| 2928 / 3456 | OAM, then video RAM |
| 3714 (hw) | a one-frame press lands on the wrong side of the game's poll, and the route is lost |

Four T-cycles is the size of a single M-cycle of quantisation -- rs-pokegb is in
cycle-lockstep with SameBoy's **DMG**, and the movie was recorded on an **AGB**.
Closing it means modelling CGB-family timing, which is a different project from
this one.
