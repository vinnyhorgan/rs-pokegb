# Verifying rs-pokegb against SameBoy

rs-pokegb claims to run Pokémon Blue as accurately as SameBoy does. This
directory is the evidence for that claim and the machinery to reproduce it.

```
verify/run.sh /path/to/patched/SameBoy        # ~4 minutes, 8000 frames
```

## What is compared

Two streams, both taken from the same 8000-frame scripted playthrough
(`input.txt`: boot, through the intro and Oak's speech, name entry, out of the
house, into the grass, the first battle, menus, the Pokédex).

**Per-frame machine state.** Both emulators hash themselves at PC `$2024`, the
first instruction of Pokémon's own v-blank handler. That is a point they reach
on the same instruction, which "a frame" is not.

| | |
|---|---|
| `F` | the 160×144 screen, reduced to the four DMG shades |
| `T` | video RAM |
| `O` | OAM, plus SCY/SCX |
| `R` | LCDC SCY SCX BGP OBP0 OBP1 WY WX |
| `W` | work RAM `C000-DFFF` |
| `P` | the APU register file `FF10-FF3F` |

**Cycle-stamped APU events.** Each emulator logs, against the 2 MHz APU clock:
every change to a channel's DAC input (`S`), every CPU write to an APU register
(`W`), every frequency the sweep unit hands channel 1 (`Q`), and the inputs to
NR43's LFSR glitch together with the LFSR (`N`). This is the digital half of the
APU — what the four DACs are fed, and when. It is compared tick for tick.

**The white flashes.** Pokémon turns the LCD off while it builds a map, and a
DMG's panel is blank -- white -- for as long as it stays off. The frame hashes
cannot see any of that: they are taken inside the game's v-blank handler, which
does not run with the LCD off. So `compare_lcd.py` compares the writes that
clear and set LCDC bit 7 instead, on the same 2 MHz clock, which pins both the
start of each flash and how long it lasts.

**Rendered audio.** The event streams say nothing about NR50/NR51 mixing or the
output filter, so `compare_audio.py` renders 40 seconds from both at 48 kHz,
high-passes SameBoy's with the same one-pole filter rs-pokegb uses (the tester
leaves its own off), aligns to the sample, and compares.

The analog half of SameBoy's APU (band-limited resampling, DAC discharge, the
`interference()` noise that calls `rand()`) is deliberately not implemented: it
is a reconstruction of what a console's analog output stage does to the signal,
not emulation of the Game Boy, and a `rand()` cannot be matched. That stage is
the only reason the waveform correlation below is not 1.

## Results

```
F screen       8000/8000 frames identical
T vram         8000/8000 frames identical
O oam          8000/8000 frames identical
R video regs   8000/8000 frames identical
W wram         7998/8000 frames identical   differs at [1, 2]
P apu regs     8000/8000 frames identical

1207631 of the 1207631 overlapping events are identical in kind, channel and value
1207627 of those land on the same APU tick

10 of the 10 LCD on/off transitions land on the same tick, 5 complete off periods
   blank for 11.11 frames  ( 186.0 ms)
   blank for  3.54 frames  (  59.2 ms)
   blank for  4.81 frames  (  80.5 ms)
   blank for  4.99 frames  (  83.5 ms)
   blank for  3.74 frames  (  62.7 ms)

gain ratio rs-pokegb/SameBoy  0.9992
waveform correlation          0.9894      (37.3 s)
```

Every difference, and why:

* **`W` at frames 1 and 2.** `D000-DFFF` before Blue has written it. The game
  clears `C000-CFFF` at boot and leaves the rest alone, so those two hashes
  cover bytes neither emulator has ever defined. From frame 3 on, work RAM is
  identical for the rest of the run.

* **One `W 24 77` write, 24 T-cycles early (event 12).** The first NR50 write
  of the first frame. rs-pokegb has no boot ROM, so the harness seeds it with
  the LCD phase SameBoy's boot ROM leaves behind, and that seed is only accurate
  to a scanline. Every v-blank after the first lands on exactly the same cycle:
  measured over 1680 v-blank dispatches, 1679 sit at one fixed offset and one —
  the first — does not. The game toggles the LCD enable bit 10 times during the
  run, and none of those re-syncs costs a cycle either.

* **Three `S 0 0` events, 2 to 6 T-cycles late (out of 1.2 million).** Channel 1
  being silenced by the sweep unit's overflow check. SameBoy resolves that check
  once per `GB_apu_run` block and backdates the resulting edge by the block
  length; rs-pokegb steps one APU tick at a time and resolves it on the tick it
  actually falls on. Nine of the twelve sweep kills in the run land on a block
  boundary and agree exactly; the other three are inside a 2- or 4-tick block.

## Which DMG quirks Blue actually reaches

rs-pokegb must not implement anything Blue does not need, so the hardware
oddities SameBoy models were counted rather than guessed at. Over the same
8000-frame run:

| | |
|---|---|
| NRx2 written while a pulse channel plays ("zombie mode") | 1030 |
| NR42 written while the noise channel plays | 346 |
| noise channel restarted off the counter's alignment (`dmg_delayed_start`) | 188 |
| sweep overflow check silencing channel 1 | 12 |
| length counter clocked by the enable glitch | 2 |
| channel 3 stopped on the cycle it would have read wave RAM | 1 |
| LFSR stepped instantly by a restart (`prepare_noise_start`) | 1 |
| wave RAM corrupted by retriggering channel 3 | 0 |
| channel 3's bugged reads while enabled but not playing | 0 |
| duty step walked back by an NRx4 write | 0 (its outer test is reached twice) |
| NR10 written mid-sweep-calculation | 0 |

Everything with a nonzero count is implemented. The four with a zero count are
not: they are the "feature not required to run Pokémon Blue" case, and leaving
them out costs nothing in accuracy, which is what the 1.2-million-event match
above demonstrates. The counters are `GB_sb_hit[]` in the patch; run the tester
with `SB_HITS=1` to print them.

## Patching SameBoy

`sameboy.patch` applies to SameBoy at commit `213a12c`. It adds no behaviour —
only the logging the comparison reads:

* `Core/timing.c`, `Core/apu.c`: `GB_sb_apu_tick` and `GB_sb_exec`, the 2 MHz
  clock the events are stamped against, plus the `S`/`W`/`Q`/`N` logs and the
  `GB_sb_hit[]` counters.
* `Core/memory.c`: the `SB_LCD` log of every write that flips LCDC bit 7.
* `Tester/main.c`: `SB_HASH` (the per-frame hashes), `SB_APU=<file>` (the event
  log), `SB_LCD=<file>` (the LCD on/off log), `SB_SCRIPT2=<file>` (the input
  tape), `SB_RENDER` (the tester disables rendering by default, which would make
  every screen hash zero), `SB_ZERO_RAM`, `SB_APURESET` (zero the APU at `$100`,
  since rs-pokegb never runs the boot ROM and so never hears the boot ding),
  `SB_WAV`, `SB_HITS`, `SB_SAV=<file>` (start from a battery save) and
  `SB_DUMP=<frames>` (print those screens as shade digits).

```
cd SameBoy && git apply /path/to/rs-pokegb/verify/sameboy.patch && make tester
```

## How the harness is built

`mkharness.py` slices `src/main.rs` — the shipping emulator, unmodified — from
its first constant to the winit `App`, appends the audio section, splices in seven
one-line hooks, and bolts on `harness_tail.rs` in place of the window and the
audio device. `PG_SAV` starts it from a battery save and `PG_DUMP=<frames>`
prints those screens as shade digits, which is how a scenario that is not in
`input.txt` gets scripted in the first place. Every splice asserts that it matched exactly once, so a change to
`main.rs` that moves one of them fails the build instead of quietly verifying
stale code. The comparison therefore runs the real emulator, not a copy of it.
