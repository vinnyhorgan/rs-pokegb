# The MrWint world-record run as a test tape

`~/blue/mrwint-pokemonblue.bk2` is MrWint's BizHawk movie of Pokémon Blue: 317,695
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
| `wr.txt` | MrWint's run, 35,217 change-points, frame-indexed from power-on |
| `geg.txt` | the Game End Glitch run, 890 change-points over 36,057 frames |
| `gbdrv.cpp`, `build.sh` | the libgambatte driver -- the reference replay |
| `cmp.py` | align a SameBoy trace against a Gambatte trace and report the first mismatch |
| `transcript.py` | turn a text dump into readable dialogue |
| `deep.sh` | the thirteen-column comparison plus the instruction lockstep over the whole movie, or `--rs-only` |
| `expected-wr.txt`, `expected-geg.txt` | what `deep.sh` must print for each tape, diffed on a full run |
| `gambatte.patch` | optional: logs every blit and every LCDC bit-7 change out of libgambatte |

`gambatte.patch` applies to `gambatte-core` at `5a41a68` and adds no behaviour.
It exposes a `gb_blitlog` FILE the driver can point at, which prints the cycle
of every blit -- with `lcden` and `blanklcd_` -- and of every LCDC bit-7 write.
That is what settled which frame Gambatte actually shows while the LCD is off,
and therefore what the frame indices in `cmp.py` mean. It is not needed to
replay the movie; it is needed the next time three emulators disagree about
what a frame *is*.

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
  16-bit DIV counter, the PPU's position inside the scanline, the cartridge's
  two bank registers, save RAM, the APU's own state (not just its registers --
  the wave position, the LFSR, the envelope and sweep counters, the frame
  sequencer step), the framebuffer, and the state of the frame clock. The
  harness starts from that instead of from a blank machine at `$100`. DIV is
  the one that matters most -- `Random_` reads it live.

  Everything on that list earns its place. Leaving the APU's internals out cost
  309 frames of APU-register mismatch starting at frame 312; leaving the bank
  registers out cost 26,028 frames of MBC mismatch. `GB_apu_run(gb, true)` has
  to run before the dump, or the APU state written is however far behind
  SameBoy's lazy evaluation happened to leave it.
* **the frame clock**, the same one described above, computed from LCDC writes.

```
sh replay.sh ~/blue/pokemon_blue.gb ~/blue/cgb_agb_boot.bin
```

The snapshot is taken at `$100`, where the boot ROM hands over. It used to be
taken at `$2024` -- the top of Pokémon's own v-blank handler, a hundred-odd
frames later -- because rs-pokegb cannot reproduce the CGB LCD-enable transient
that the game's very first `DisableLCD` measures, which throws the first
`Random_` call's carry and puts `hRandomAdd` permanently off by one. Once the
snapshot carried the APU's internals, the cartridge banks and the panel as well
as the registers, `$100` started working: the run picks up gambatte at frame
198 instead of 204, and every column of the deep comparison is exactly what it
was from `$2024`. The transient is still not reproduced -- frames 186 to 197
are wrong and then it heals -- but it is no longer a reason to start late.

From there rs-pokegb replays **the whole movie**:

```
rs-pokegb: follows gambatte from frame 198 to 317694
317694 t=11133349926 div=e054 map=118 y=2 x=4 party=1 dex=5 badges=8 money=85502 battle=0 press=01 held=01
```

Same final cycle count as Gambatte, which is the header's `CycleCount`; 8 badges,
Hall of Fame. The rs-pokegb leg is about six minutes of the twenty-five the
whole script takes -- Gambatte and SameBoy each cost about ten.

## Two tapes

`MOVIE` picks the movie for both `replay.sh` and `deep.sh`, defaulting to `wr`.
Each gets its own `run-<name>/` directory, so two tapes never overwrite each
other's handoff, traces or hashes:

```
verify/tas/replay.sh  ~/blue/pokemon_blue.gb ~/blue/cgb_agb_boot.bin
MOVIE=geg verify/tas/deep.sh --rs-only
```

Both movies here are AGB runs against the same boot ROM -- their headers name
`GBC_Firmware_AGB FA5287E2...`, which is exactly `cgb_agb_boot.bin`. **Check
that hash in a new movie's header before adding it.** A movie recorded against
`GBC_Firmware_World` is a CGB run, not an AGB one, and rs-pokegb has no CGB
model: it would be measured against the wrong machine and the numbers would
mean nothing.

`bk2.py` also emits `P` on a frame that pulls Power, and `gbdrv` and the
SameBoy tester both reset on it. Neither tape here uses it.

---

## The deep comparison

Matching Gambatte's game state says the movie plays; it says nothing about what
the machine looked like while it did. `deep.sh` runs SameBoy and rs-pokegb
side by side over the whole movie with the full thirteen-column frame hash of
`verify/compare_state.py`, and with the per-instruction block hash of
`verify/compare_exec.py` underneath it:

```
verify/tas/deep.sh ~/blue/pokemon_blue.gb ~/blue/cgb_agb_boot.bin   # ~16 min
verify/tas/deep.sh --rs-only 42000                                  # ~70 s
```

`--rs-only` reuses the hash SameBoy already produced, which is the loop to
iterate in -- SameBoy's side does not change unless the patch or the movie
does. With a frame count it is fast enough to sweep a constant against.


```
-- per frame, at 0x2024: 314721 samples in common
   F screen       T vram       O oam          R video regs   W wram
   P apu regs     H hram       I io regs      L ly/stat      E ie
   C cpu          S sram       M mbc         all 314721/314721 identical
```

```
-- instruction lockstep
identical over 16025 full blocks (1050214400 instructions)
```

All thirteen are exact over the whole run, screen included, and so is every one
of the billion instructions under them -- cycle, PC, opcode, AF BC DE HL SP,
IME, DIV, LY and the STAT mode. The screen was the last of the frame columns to
fall: 436 frames, then 314, then 184, then 29, then none. `plan.md` §4 has all
six faults, and what each one cost.

The frame hash looks once a frame, so a register wrong only *between* two looks
was structurally safe from it; the lockstep is what closed that, and it found
three AGB-only PPU faults on its first run. `plan.md` §4.2 has them.

**Reading a differing frame.** `SB_SDUMP`/`SB_SDUMP_TO` and
`PG_SDUMP`/`PG_SDUMP_TO` write one byte per pixel per frame, indexed by the same
frame number the hashes use, so a differing frame can be printed as digits side
by side. `SB_RENDER=1` has to be set with it -- without it SameBoy never blits,
its bitmap stays dark, and every frame reads as nine thousand pixels wrong.

**Reading a differing line, dot by dot.** `SB_PXLOG=frame:line:path` and
`PG_PXLOG=frame:line:path` dump one line per dot of mode 3 for one chosen
scanline -- the fetcher state, the FIFO depth, `position_in_line`, `lcd_x` and
the window registers -- plus one line per object fetch and one per pixel put on
the panel. Pasted side by side they show the exact dot two renderers stop
agreeing on. That is what closed the last 29 frames.

### The one thing that was wrong

It used to die at frame 3,714. `SB_EXEC`/`PG_EXEC` dump one line per instruction
(`cycle pc div`) from the handoff, and diffing them named it in a single pass:
556,757 instructions cycle-identical, then

```
sameboy  17462732 20b3 76 75d4     <- 0x76 = HALT, in DelayFrame
sameboy  17482024 0040 c3 c130
rs       17482020 0040    c12c     <- 4 T-cycles early
```

A CGB/AGB samples the interrupt flags and *then* finishes the halted machine
cycle before dispatching; a DMG does not. See `GB_cpu_run` in SameBoy's
`Core/sm83_cpu.c`, where the halted advance is `GB_is_cgb(gb) ? 4 : 2` around
the `interrupt_queue` read. rs-pokegb dispatched the instant it saw the flag.

Four T-cycles is nothing until it lands on a DIV boundary inside a `Random_`
call -- `Random_` reads `rDIV` live on every call, so the carry flips and
`hRandomAdd` is wrong for the rest of the run.

The fix is one `self.tick()`, behind `Gb::agb` (set by the handoff loader),
because it is genuinely model-specific: running it unconditionally takes the DMG
lockstep on `walk.txt` from 9498/9500 work-RAM frames down to 1397/9500. With
the flag off, DMG is unchanged.

### The other thing that was wrong

It died at frame 3,714 a second time, for a completely different reason, and
looked exactly the same. `SB_HANDOFF` stamps the snapshot with
`cycles_since_vblank_callback % 456` -- dots since SameBoy's v-blank callback,
not dots into the scanline. rs-pokegb's own dot counter used to start seven dots
before SameBoy's line boundary and now starts on it, which moves where that
number lands by five. Loading it unconverted leaves the PPU five dots out of
phase for the whole run: LY moves five dots late, the joypad read in the v-blank
handler falls on the wrong side of a frame boundary once in four thousand
frames, and the movie wanders off from there. The loader converts it now:

    gb.ppu_dot = (dot + VBLANK_DOT - 1) % 456 + 1;

Two different faults, one frame number. If the movie desyncs at 3,714, check
`PG_AGB=1` first and the dot conversion second.

Still open on DMG, and unrelated to the movie: nothing -- `verify/run.sh` passes.

