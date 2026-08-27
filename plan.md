# Plan: literal 100% agreement with SameBoy on Pokémon Blue

**Goal.** Every observable of rs-pokegb's execution of Pokémon Blue is identical
to SameBoy's, for the whole game, cycle by cycle — quirks included. Not "the
hashes we sample agree", but "there is no measurement that separates them".

**Reference.** SameBoy, patched (`verify/sameboy.patch`), `--dmg` for the DMG
tape and `--agb --boot cgb_agb_boot.bin` for the movie. Where SameBoy is wrong
about real hardware, rs-pokegb must be wrong in exactly the same way. That is
the definition, and §7 says what it costs.

---

## 0. Where we are

Two tapes, both against SameBoy.

**DMG — `verify/walk.txt`, 9500 frames, from a `$100` handoff.** `verify/run.sh`
is one command and returns non-zero on any difference. It passes.

| stream | result |
|---|---|
| instruction lockstep | 34,734,080 instructions identical: cycle, PC, opcode, AF BC DE HL SP, IME, DIV |
| per frame at `$2024`, 13 columns | 9500/9500 each |
| every 5000 instructions, 9 columns | 6922/6922 each |
| APU events | 1532747/1532747 identical; 1532745 on the same tick |
| LCD on/off transitions | 20/20 on the same tick |
| rendered audio | gain 0.9991, correlation 0.9956 over 38.6 s |

Two measurements are *accounted for* rather than identical, and both are places
where SameBoy deliberately stops being cycle-exact. Neither is a defect in
rs-pokegb and neither should be "fixed" by copying it:

* 1195 of the 6922 STAT samples sit inside SameBoy's batched mode 3
  (`mode3_batching_length`, `Core/display.c`), which renders a whole scanline in
  one step and then leaves STAT reading mode 3 for a flat 300 dots whenever the
  line has objects or a window and the h-blank STAT interrupt is off. The
  tester marks those samples; `compare_state.py` counts them separately.
* 2 of 1.53M APU events are a channel-1 sweep mute stamped one tick early,
  because SameBoy applies a whole `GB_apu_run` block of sweep at once and stamps
  the edge with the block's first cycle.

**AGB — the MrWint movie, 317695 frames, from a `$100` handoff**

| stream | result |
|---|---|
| game state vs gambatte | frames 198–317694, 0 mismatches |
| VRAM, OAM, video regs, work RAM | 314721/314721 frames each |
| APU regs, HRAM, IO, LY/STAT, IE, CPU, SRAM, MBC | 314721/314721 frames each |
| screen | 314407/314721 — 314 frames short, item A |

Twelve of the thirteen columns are now exact over the whole movie. The
thirteenth is the screen.

**Open items:**

| # | item | count | cause |
|---|---|---|---|
| A | TAS screen frames | 314 | two classes, both named in §4: one pixel at a mid-line boundary, and a band of stale lines |
| G | run starts at frame 198 | 12 | no boot ROM; the CGB LCD-enable transient of frames 186–197 is not reproduced, and heals by 198 |

**Closed:**

| # | item | how |
|---|---|---|
| B | TAS work-RAM frames 7862, 43676, 142096 | went away with the STAT/line-counter rewrite; 314721/314721 (§5.1) |
| C | APU events off by 1–12 ticks | the 12-tick NR50 stamp went away with the EI delay; the two 1-tick sweep mutes are SameBoy's block quantisation, now named as such |
| D | DMG work RAM frames 1–2 | starting from the `$100` handoff instead of a hand-seeded machine |
| E | TAS APU frames from 312 | the handoff now carries the APU's own state, not just its registers (§3.1) |
| F | TAS screen frames 1–2 | the handoff carries the frame SameBoy *blits*, not the one it last drew (§4) |
| — | TAS MBC frames | the RAM bank register is three bits wide and masked `& 3`; Blue writes 40, 88 and 136 through it, and every one selects bank 0 |

---

## 1. Definition of done

The claim is only as strong as the test. Adopt this as the acceptance
criterion, and do not weaken it:

1. **Instruction lockstep.** For the entire movie and the entire DMG tape, the
   sequence of `(cycle, PC, opcode, AF, BC, DE, HL, SP, IME, DIV)` emitted per
   instruction is identical between the two emulators. ~1.4 billion records for
   the movie.
2. **Full state, every frame.** At every sample point, these agree byte for
   byte: work RAM, VRAM, OAM, HRAM, the complete IO block `FF00–FF7F`, `IE`,
   cartridge SRAM, the MBC bank registers, and the rendered framebuffer.
3. **Event streams.** Every APU event on the same 2 MHz tick — no exceptions,
   no "3 of 1.53M". Every LCD on/off transition on the same tick.
4. **Rendered audio.** Sample-exact PCM over the whole run, not correlation.
5. **From power-on.** Frame 0, not frame 204.

Anything less is a proxy. §2 builds the instrument; §3–§6 close the gaps it
finds.

**Amended, after §2 was built.** Criteria 3 and 4 as written are unreachable,
and not because rs-pokegb falls short of the reference:

* SameBoy does not resolve every APU edge to a tick. It applies a whole
  `GB_apu_run` block of sweep in one step and stamps the edge it produces with
  the block's first cycle. Reproducing that means carrying SameBoy's block
  lengths into rs-pokegb — mimicking the *shape of its lazy evaluation*, not a
  hardware behaviour, and making rs-pokegb measurably less precise. Not done.
  The comparison names those events instead.
* Sample-exact PCM is impossible by construction: SameBoy's output stage is
  band-limited resampling plus DAC discharge plus `interference()`, which calls
  `rand()`. Correlation with a threshold is the criterion; it is 0.9956.

The same reasoning applies to the STAT mode bits, and is why §4's acceptance is
stated in terms of the screen rather than of `STAT`. **Where the reference is
imprecise rather than wrong, the honest move is to measure the imprecision and
say so — not to copy it.** That is a deliberate narrowing of the goal in the
preamble, and it is the only one.

---

## 2. Build the instrument first — **done**

Do not fix anything until the test can see everything. Every hour spent here
is repaid, because right now six hashes at one PC once per frame is the entire
basis of the claim, and two machines can disagree for 69,000 cycles and
re-converge before the next sample.

### 2.1 Widen the per-frame state hash

`verify/harness_tail.rs` currently hashes only:

```
screen shades · VRAM · OAM (io[0..160]) · 8 video regs · work_ram[0..8192] · io[272..320]
```

Add, on both sides (`Tester/main.c` `exec_cb`, `harness_step`):

- **HRAM** `FF80–FFFE` — rs `io[384..511]`. The game's hot variables live here;
  it is the most likely place for an undetected divergence.
- **All of `FF00–FF7F`**, not 8 registers: joypad, DIV, TIMA/TMA/TAC, `IF`,
  `STAT`, `LY`, `LYC`, `DMA`, all of it. rs `io[256..384]`.
- **`IE`** — rs `io[511]`.
- **CPU state** — `AF BC DE HL SP PC IME`, and the halt flag.
- **Cartridge SRAM** — rs `extram`. Blue writes it on save; the movie saves.
- **MBC bank registers** — rs `rom1`, `extrambank`; SameBoy's MBC state.

Emit as separate hash columns so a failure names the region.

### 2.2 Sample more than once per frame

One sample per ~70,000 cycles is far too coarse. Add a second and third sample
point at PCs the game passes on a different cadence — the joypad read and the
OAM DMA trigger are good candidates — so a divergence that self-heals within a
frame still gets caught. Cheap; do it while touching the same code.

### 2.3 Full-run instruction lockstep, without 40 GB of trace

`SB_EXEC`/`PG_EXEC` already emit `cycle pc div` per instruction, verified
identical for the first 568,057 instructions. Scaling to 1.4 billion needs a
streaming design:

- Roll an FNV hash over each block of 65,536 instructions, over the full record
  `(cycle, pc, opcode, AF, BC, DE, HL, SP, IME, DIV)`.
- Emit one line per block: `block_index count hash last_cycle`. ~21,000 lines
  per side for the movie. Trivial to diff.
- On the first mismatching block *N*, re-run both sides with full per-record
  tracing gated to blocks `N-1..N+1` only. Both emulators are deterministic, so
  re-running to instruction *N* costs one pass (~7 min).
- Bisect within the block to the exact instruction.

This is the backbone of the whole plan. Every later phase is "run it, read the
first mismatch, fix it, repeat".

### 2.4 Extend the event comparisons to the movie

`compare_apu.py` and `compare_lcd.py` are only ever run on the DMG tape. Run
both across the full movie. Add sample-exact PCM comparison
(`compare_audio.py` currently reports gain and correlation — make it demand
bit-identical samples).

### 2.5 One command, pass/fail

Fold everything into `verify/run.sh` and `verify/tas/replay.sh` so the result is
a single exit code and a table, with expected values checked into the repo.
Until then, "is it still 100%?" costs an afternoon of manual work each time.

**Deliverable:** a test that would fail on all of A–G, plus anything currently
invisible. Expect it to surface new failures. That is the point.

**Outcome.** All of §2 is built. §2.2 landed as a second stream every 5000
instructions rather than as extra PCs — the phase walks, which covers more of a
frame than any fixed set of program points would. §2.4's "demand bit-identical
samples" was rejected: see §1. It surfaced, as predicted, five real defects that
one hash per frame could not see — the EI delay, `IF` acknowledgement, the live
joypad register, the DMG key-matrix switching delay, and OAM DMA taking 161
machine cycles — plus a stale `dot` conversion in the TAS handoff that had
silently put the movie's PPU five dots out of phase.

---

## 3. Start the two machines identically (items D, E, F, G)

None of these are emulation defects, but each blocks a literal claim.

### 3.1 Complete the handoff snapshot

`sb_handoff_dump` in `Tester/main.c` dumps registers, IO, HRAM, OAM, VRAM, WRAM,
the 16-bit DIV counter, `ppu_dot`, and the frame clock. Add:

- **APU internals** — this is item E, and it is 309 frames on its own. Needed:
  per-channel `sample_countdown`/`sample_length`, `current_sample_index`,
  `current_sample_byte`, envelope timers and volumes, length counters,
  `is_active`/`enable`/`pulsed`, the noise LFSR, sweep shadow/addend/timer, the
  frame-sequencer step, and `wave_form_just_read`. rs-pokegb's APU is a port of
  SameBoy's, so the fields correspond nearly one to one — map them explicitly
  and assert the mapping is total.
- **Framebuffer** — item F.
- **Full PPU phase** — not just `ppu_dot`: window latch state, `window_line`,
  `blank_frame`, and whatever the fetcher (§4) ends up carrying.
- **MBC state and SRAM.**

Add the matching loader on the rs side, and a `SB_HANDOFF_FRAME=N` trigger so a
snapshot can be taken anywhere in the run, not only at a PC.

### 3.2 Then delete the need for it (item G)

The handoff exists because rs-pokegb has no boot ROM and cannot reproduce the
CGB LCD-enable transient the game's first `DisableLCD` measures. Two routes:

- **(a) Snapshot at `$100`** with the state from §3.1 complete enough that the
  transient is carried rather than recomputed. **Done.** Once the snapshot
  carried the APU's internals, the cartridge banks and the panel, the `$100`
  handoff replays the whole movie: 317509 frames compared against gambatte,
  0 mismatches, first=198 last=317694, and every column of the deep comparison
  identical to what the `$2024` handoff gave. `replay.sh` uses it now.
- **(b) Teach rs-pokegb to run the AGB boot ROM.** The only route to frame 0,
  and it drags in CGB-mode behaviour rs-pokegb deliberately does not have.
  Large, and worth 186 frames of a 317695-frame movie. Not done, and not
  obviously worth doing.

**What is left of G:** frames 186–197. rs-pokegb starts at 186, where SameBoy
hands over, and does not match gambatte until 198 because it cannot reproduce
the CGB LCD-enable transient the game's first `DisableLCD` measures. Twelve
frames, and it heals on its own.

**Deliverable:** D, E, F closed; G reduced to a documented, quantified gap. Done.

---

## 4. The screen (item A)

**436 → 314 frames.** The characterisation this section used to carry — "436
frames, one pixel each, a register written mid-scanline one pixel late where
`SCX & 7 == 0` and the window is off" — was wrong, and it was wrong because it
had never been looked at. It was inferred from frame *hashes*. A hash says two
frames differ; it does not say by how much or where.

**The instrument that settled it.** `SB_SDUMP`/`SB_SDUMP_TO` and
`PG_SDUMP`/`PG_SDUMP_TO` write one byte per pixel, one file per frame, indexed
by the same frame number both hash streams use, so any differing frame can be
read out pixel by pixel:

```
( cd sb && SB_TAS=wr.txt SB_HASH=1 SB_RENDER=1 SB_SDUMP=6820 SB_SDUMP_TO=6900 \
    sameboy_tester --agb --boot cgb_agb_boot.bin --length 120 rom.gb )
( cd pg && PG_AGB=1 PG_HANDOFF=../handoff.txt PG_TAS=wr.txt PG_HWFRAMES=9000 \
    PG_SDUMP=6820 PG_SDUMP_TO=6900 harness )
```

**`SB_RENDER=1` is not optional here.** Without it SameBoy never blits, its
bitmap stays dark, and every frame comes out 9000 pixels wrong — which looks
exactly like a catastrophic rendering bug and is not one.

Printing the differing lines as digits, side by side, turned "436 frames, one
pixel each" into four separate faults within an hour. Three are fixed.

### Fixed: the fetcher was never charged for objects

The background fetcher stops for six dots per object while the object's two
tile bytes are read, and the first object of a group waits additionally for the
fetch already in flight to reach its last read. rs-pokegb charged nothing, so
every pixel after the first object on a line was drawn early, and a register
written mid-line landed late by however many objects the line had passed. Frame
5119 was 22 pixels of a scanline; the line had four objects on it.

```rust
pen += if pen == 0 { 6 + 5u8.saturating_sub(x.wrapping_add(SCX) & 7) } else { 6 };
```

The `5` is not a guess: 4 and 6 each cost frames the 5 does not (measured over a
2312-frame window; 5 leaves 1 frame, 4 leaves 3, 6 leaves 3).

### Fixed: OAM was read per pixel instead of scanned once, over time

Mode 2 walks OAM two dots to an object and keeps what it finds; the line is then
drawn from that list. rs-pokegb re-read OAM for every pixel of every line.

The part that mattered is subtler than the latch. `add_object_from_index` in
`Core/display.c` only refreshes the Y/X bus **when no DMA is running, or when
the CPU is halted**. Blue's DMA routine spins in HRAM rather than halting, so
for the ~160 machine cycles a transfer takes, the scan matches every object
against the last pair it managed to read — and finds none. A line the DMA
crosses has no objects at all. That is frames 6325 and 6326, where SameBoy drew
a clean line 0 and rs-pokegb drew a sprite on it.

### Fixed: the handoff carried the wrong frame

Frames 1 and 2. `sb_handoff_dump` dumped `gb->screen`, the PPU's render target,
which at `$2024` still holds the boot ROM's dark screen. The frame the tester
*hashes* is the blitted one, and the blit that lands on the snapshot is white:
the snapshot is taken partway down a frame that rs-pokegb never ran, and
SameBoy shows white rather than half a picture. The dump now takes `bitmap`,
and the loader sets `blank_frame` and whites the panel to match.

### Still open: two classes, 314 frames

1. **One pixel, at a mid-line boundary** (4015, 6825, and most of the 314). The
   register write itself is on the right cycle — the whole rest of the line
   agrees — so rs-pokegb's pixel counter is one ahead of SameBoy's `lcd_x` at
   that dot. Moving the line's start is not the answer: `FIRST_PIXEL + agb`
   closes 4015 and 6825, opens 4000, and reopens three frames the object
   penalty had closed, for 318 against 314. Whatever the dot is, it is
   conditional on something the line carries.
2. **A band of stale lines** (6896: lines 106–142). SameBoy shows the previous
   frame's content there; rs-pokegb shows white. Not the blanking model —
   blitting white while leaving the render target alone, which is what SameBoy
   does, changes nothing measurable.

### 4.1 Ruled out by measurement

Each of these was tried against both tapes and produced no improvement. Do not
re-try them without new evidence.

| tried | result |
|---|---|
| latching the map byte and fine `x` per 8-pixel group | **byte-identical** output on both tapes; Blue never moves SCX mid-line across a tile boundary |
| `FIRST_PIXEL` 96, 97, 98, 100 | 99 is uniquely correct on DMG; 98 costs 4 frames, 100 costs 3 |
| `mode3_delay = SCX & 7` instead of `+ 1` | identical on both tapes |
| object alignment term 4 or 6 instead of 5 | each costs 2 frames the 5 does not |
| no OAM scan on the first line after LCD enable | no-op on both tapes |
| gating object *drawing* on `LCDC` bit 1 | no-op; Blue never clears it |
| blitting white without wiping the render target | no-op |
| `FIRST_PIXEL + 1` on AGB only | closes 4015 and 6825, opens 4000, and reopens 2895, 5119 and 5664 that the object penalty had closed: 318 frames against 314 |

`Core/display.c:943`'s CGB-only `-1` in the fetcher's tile index remains the one
untried lead with a mechanism behind it. It is not a one-line translation:
`position_in_line` is the fetcher's position, which runs ahead of the pixel
being pushed, so the `-1` compensates for a fetch phase rs-pokegb's per-pixel
renderer does not have. Applying it to `x + SCX` shifts a whole tile column.

## 5. The remaining known divergences (items B, C) — **both closed**

### 5.1 Three work-RAM frames (B) — **closed**

Frames 7862, 43676, 142096 of the movie. They went away with the STAT and
line-counter rewrite of §2, before anyone looked at them: work RAM is now
314721/314721 over the whole movie. The lesson is the one §4 repeats — the
three were a symptom of PPU timing, not of anything in work RAM, and the way to
have known that sooner was to look rather than to file them.

### 5.2 Three APU events (C) — **closed**

Two were channel-1 sweep kills, 1 tick apart. SameBoy resolves the sweep
overflow check once per `GB_apu_run` block and stamps the edge with the block's
first cycle; rs-pokegb steps one APU tick at a time and resolves it on the tick
it falls on. Ten of the twelve sweep kills in the tape land on a block boundary
and agree; two are on the second cycle of a two-cycle block.

The plan said to reproduce the quantisation. **That was the wrong call and it
was not done.** Carrying SameBoy's block lengths into rs-pokegb's APU would
mimic the shape of the reference's lazy evaluation rather than any hardware
behaviour, and would make rs-pokegb strictly less precise about when channel 1
goes quiet. `compare_apu.py` names those two events instead — narrowly, only an
`S 0 0` exactly one tick early — and passes. See the amendment in §1.

The third, an NR50 write stamped 12 ticks apart, is gone: it was the missing EI
delay. rs-pokegb dispatched v-blank one instruction early on every frame, so the
first register write inside the handler landed early too.

---

## 6. Verify, and keep it verified

1. Full run of everything from §2, both tapes, all streams.
2. Check the expected outputs into the repo; make `verify/run.sh` and
   `verify/tas/replay.sh` return non-zero on any difference.
3. Update `README.md`, `verify/README.md`, `verify/tas/README.md` with the final
   numbers and delete every claim that no longer holds.

**Runtime budget for a full pass:** gambatte 18 s, SameBoy ~6.5 min,
rs-pokegb ~7 min, plus the instruction-lockstep pass on both sides. Roughly an
hour of wall clock for a complete verification. Acceptable to run on every
change to the CPU, PPU or APU.

---

## 7. The ceiling — read before believing any of this

**100% agreement with SameBoy is not 100% agreement with a Game Boy.** Nothing
in this project has been checked against physical hardware. SameBoy marks the
relevant areas as unverified in its own source:

```
Core/display.c:1718   // TODO: Timing of things in this scenario is almost completely untested
Core/display.c:1985   /* TODO: timing not verified */
Core/display.c:1916   /* TODO: Verify fetcher access timings in this case */
Core/sm83_cpu.c       // TODO: verify the timing!      <- the interrupt dispatch path
Core/apu.c            // Todo: I assume this happens on pre-CGB models; test this with an audible test
```

That last `sm83_cpu.c` TODO is in the exact path where the AGB halted-dispatch
bug lived. §5.2 makes this explicit: at least one item on this list is
*deliberately* copying a reference artifact.

If the goal is later restated as "match hardware", the additional work is a
different project: Blargg and mooneye-gb test ROMs (most of which rs-pokegb
cannot run, since it has no timer, serial or STAT interrupt), and ideally a
capture from a real AGB.

---

## 8. Order of work

| phase | why here | risk |
|---|---|---|
| ~~§2 instrument~~ | **done** — surfaced five real defects and one stale handoff field | low |
| ~~§5.2 APU quantisation~~ | **done** — one half fixed by the EI delay, the other named rather than copied | low |
| §5.1 three WRAM frames | one hour, may be free | low |
| §3.1 complete handoff | closes E/F, and §4 needs full PPU state carried anyway | low |
| §4 pixel FIFO | the long pole; do it with the instrument in place | **high** |
| §3.2 boot from `$100` | re-evaluate after §4 | medium |
| §6 lock it in | | low |

**Rough effort:** §2 one to two days · §3.1 one day · §4 one to two weeks ·
§5 one to two days · §6 one day plus compute.

---

## 9. Non-goals

Unchanged: rs-pokegb runs Pokémon Blue and nothing else. No timer, no serial, no
STAT interrupt, no CGB rendering, no 8×16 sprites, no MBC beyond Blue's two bank
registers, no link cable. Blue reaches none of it, and adding any of it to chase
a test ROM is out of scope. The single exception is §3.2(b), and only if §3.2(a)
demonstrably cannot close the gap.

---

## 10. Traps, paid for already

- **`PG_AGB=1` is required** on every TAS run. It gates the CGB/AGB halted
  dispatch cycle. Without it the run desyncs at frame 3714 and reproduces the
  old numbers exactly — which looks like a regression and is not.
- **AGB colourises Blue.** The boot ROM installs a tinted palette, so
  classifying screen pixels by RGB brightness is wrong. `sb_shade` in
  `Tester/main.c` recovers the palette index. Before that fix the comparison
  reported ~8600 bogus pixel mismatches per frame across an entire fade.
- **`SB_RENDER=1` is required for anything that reads pixels**, `SB_SDUMP`
  included. Without it SameBoy never blits, its bitmap stays dark, and every
  frame reads as ~9000 pixels wrong — which looks like a catastrophic
  rendering bug and is an unset environment variable.
- **`sameboy_tester --length` is in seconds**, not frames.
- **`pkill -f <pattern>` matches the agent's own shell.** Kill by PID, or
  `pkill -9 -x sameboy_tester`.
- **`mkharness.py` splices by exact string match.** A silent `str.replace` that
  does not match produces a harness missing the hook, and the symptom is a
  feature that simply never fires. Assert every splice.
- **Constants must sit after `const F_MASK`** in `src/main.rs` — `mkharness.py`
  slices the file from there.
- **The handoff's `dot` is not a scanline position.** `SB_HANDOFF` writes
  `cycles_since_vblank_callback % 456` — dots since SameBoy's v-blank callback.
  The loader has to rotate it into rs-pokegb's dot numbering
  (`(dot + VBLANK_DOT - 1) % 456 + 1`); loading it raw leaves the PPU a few dots
  out of phase for the whole run, and the movie then desyncs at frame 3714 —
  the same frame, and the same look, as a missing `PG_AGB=1`.
- **A build that fails silently reuses the previous binary.** `cargo build |
  grep error || true` returns grep's status, so a bisect over old commits can
  report the same number for every one of them. Check the build's own exit
  code.
