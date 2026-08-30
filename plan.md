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
| instruction lockstep | 34,734,080 instructions identical: cycle, PC, opcode, AF BC DE HL SP, IME, DIV, LY, STAT mode |
| per frame at `$2024`, 13 columns | 9500/9500 each |
| every 5000 instructions, 9 columns | 6922/6922 each |
| APU events | 1532747/1532747 identical; 1532745 on the same tick |
| LCD on/off transitions | 20/20 on the same tick |
| rendered audio | gain 0.9991, correlation 0.9956 over 38.6 s |

Two measurements are *accounted for* rather than identical, and both are places
where SameBoy deliberately stops being cycle-exact. Neither is a defect in
rs-pokegb and neither should be "fixed" by copying it:

* 1194 of the 6922 STAT samples sit inside SameBoy's batched mode 3
  (`mode3_batching_length`, `Core/display.c`), which renders a whole scanline in
  one step and then leaves STAT reading mode 3 for a flat 300 dots whenever the
  line has objects or a window and the h-blank STAT interrupt is off. The
  tester marks those samples; `compare_state.py` counts them separately.
* 2 of 1.53M APU events are a channel-1 sweep mute stamped one tick early,
  because SameBoy applies a whole `GB_apu_run` block of sweep at once and stamps
  the edge with the block's first cycle.

**AGB — two movies, both from a `$100` handoff.** `MOVIE` picks between them;
each has its own run directory and its own checked-in expected summary. Both
are AGB runs against `cgb_agb_boot.bin` -- their headers name the same
`GBC_Firmware_AGB` hash, which is the thing to check before adding a third.

**MrWint's world record, 317695 frames**

| stream | result |
|---|---|
| game state vs gambatte | frames 198–317694, 0 mismatches |
| VRAM, OAM, video regs, work RAM | 314721/314721 frames each |
| APU regs, HRAM, IO, LY/STAT, IE, CPU, SRAM, MBC | 314721/314721 frames each |
| screen | 314721/314721 frames |
| instruction lockstep | 1,050,214,400 instructions identical, same fields as the DMG tape |

All thirteen columns are exact over the whole movie, screen included, and every
one of the billion instructions under it agrees on all twelve fields: 317,695
frames of Pokémon Blue, played to the credits, with no measurement that
separates the two emulators.

**The Game End Glitch run, 36057 frames**

| stream | result |
|---|---|
| screen, VRAM, OAM, video regs, work RAM | 35792/35792 frames each |
| APU regs, HRAM, IO, LY/STAT, IE, CPU, SRAM, MBC | 35792/35792 frames each |
| instruction lockstep | 201,523,200 instructions identical |

A second tape, and a very different one: it corrupts memory and jumps into it
rather than playing the game, and it ends with an empty party and the starting
money because it never plays. It passed on the first run, with no change to the
emulator at all -- which is the first evidence in this project that the thing
generalises past the one movie it was tuned on.

**SGB — `verify/walk.txt` again, all 9500 frames, from a `$100` handoff.**
`verify/sgb.sh` is one command. It is the only comparison here that can see a
**colour**, and every column of it is now identical. §8.5 has all of it.

| stream | result |
|---|---|
| instruction lockstep | 33,619,968 instructions identical |
| palettes, attribute map, transferred palettes, packet receiver | 9500/9500 each |
| the twelve machine-state columns other than the screen | 9500/9500 each |
| rendered shades | 9500/9500 |
| colour frame, 160×144 of RGB | 9453/9453 |

The 47 frames the colour column does not cover are SameBoy's own SGB intro
animation, which is SNES boot-program output and has no counterpart in an
emulator that starts at `$100`. They are counted and named rather than skipped;
§8.5 says how the gate is derived from SameBoy's own `intro_animation`.

**Open items:**

| # | item | count | cause |
|---|---|---|---|
| G | run starts at frame 198 | 12 | no boot ROM; the CGB LCD-enable transient of frames 186–197 is not reproduced, and heals by 198 |

**Closed:**

| # | item | how |
|---|---|---|
| A | TAS screen frames | the renderer is now SameBoy's fetcher and its two FIFOs, dot by dot, and WX lands three dots later than any other write (§4) |
| B | TAS work-RAM frames 7862, 43676, 142096 | went away with the STAT/line-counter rewrite; 314721/314721 (§5.1) |
| C | APU events off by 1–12 ticks | the 12-tick NR50 stamp went away with the EI delay; the two 1-tick sweep mutes are SameBoy's block quantisation, now named as such |
| D | DMG work RAM frames 1–2 | starting from the `$100` handoff instead of a hand-seeded machine |
| E | TAS APU frames from 312 | the handoff now carries the APU's own state, not just its registers (§3.1) |
| F | TAS screen frames 1–2 | the handoff carries the frame SameBoy *blits*, not the one it last drew (§4) |
| — | TAS MBC frames | the RAM bank register is three bits wide and masked `& 3`; Blue writes 40, 88 and 136 through it, and every one selects bank 0 |
| — | LY and the STAT mode between samples | four faults, §4.2; found by hashing both on every instruction instead of 16422 times a run |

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

## 4. The screen (item A) — **closed**

**436 → 314 → 184 → 29 → 0 frames.** The characterisation this section used to carry — "436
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
pixel each" into four separate faults within an hour, and the last of those
into two more once the trace went down to individual dots. All six are fixed,
and the screen is now identical on every one of the 314721 frames compared.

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

### Fixed: the renderer was a loop over pixels, not a fetcher and a FIFO

**314 → 184 frames.** The remaining faults all had the same shape — content on
one line shifted right by one or two pixels — and none of them had a fix inside
a per-pixel renderer, because the thing being modelled is not a pixel counter.
A scanline is a fetcher walking a 7-state machine (`GET_TILE`,
`GET_TILE_DATA_LOWER`, `GET_TILE_DATA_HIGH`, `PUSH`, two dots each) feeding an
eight-pixel FIFO, and a second FIFO for objects overlaid on top. What a
mid-line register write does to the picture depends on which state the fetcher
is in and how full the FIFO is, and neither exists unless you build them.

`src/main.rs` now carries that machine: `pil` (SameBoy's `position_in_line`, a
`u8` that starts at −16), `lcd_x`, `fetch_state`, `bg_fifo`/`bg_size`,
`oam_fifo`, and one `m3_dot` per dot that renders a pixel if it can and then
advances the fetcher — the same order as `render_pixel_if_possible()` followed
by `advance_fetcher_state_machine()`. The 8-pixel junk row at the start of mode
3, the fractional-scroll discard rules for `pil` in [240, 247], the object
fetch's wait-then-six-dots, the window restart that flushes the FIFO and costs a
refill: all of them fall out of the machine rather than being special-cased.

`MODE3_START = 91` is the dot the fetcher and both FIFOs start turning on. It is
measured: 89 leaves 3 frames, 91 leaves none.

### Fixed: WX reaches the LCD three dots after any other register

**29 → 0 frames.** The last 29 frames shared one signature, and a dot-level
trace of frame 40763 line 16 read it out directly. `PG_PXLOG` and `SB_PXLOG`
dump one line per dot of one chosen scanline, from both emulators, in the same
format:

```
sameboy                            rs-pokegb
D 98  pil=0 x=0 fs=2 sz=6 wxr=7    D 100 pil=0 x=0 fs=2 sz=6 wxr=9
D 99  pil=0 x=0 fs=1 sz=0 wxr=7    D 101 pil=1 x=1 fs=3 sz=5 wxr=9
```

(rs-pokegb's dot numbering runs two ahead of SameBoy's; the two traces are the
same instant.) The game writes WX from 7 to 9 in the middle of the line.
SameBoy still sees 7 when `pil` reaches 0, so `WX == pil + 7` holds and the
window takes over there; rs-pokegb had already applied the write, missed the
match, and triggered two pixels later — so its FIFO refill landed two pixels
late and the rest of the line was shifted.

WX is `GB_CONFLICT_WRITE_CPU` in `sm83_cpu.c`'s CGB map — one of the few
registers where the CPU's write wins the cycle outright, and lands later than a
plain write. rs-pokegb runs the PPU to `cycles - 1` for it instead of the usual
`cycles - 4`. The three dots are measured, not derived: `-3` leaves the 29
frames untouched, `-2` leaves one (299538), `-1` leaves none over all 314721.

### 4.1 Ruled out by measurement

Each of these was tried against both tapes and produced no improvement. Do not
re-try them without new evidence.

The first block was measured against the per-pixel renderer §4 replaced; they
are kept because each one is still a plausible-looking idea with a number
against it.

| tried | result |
|---|---|
| latching the map byte and fine `x` per 8-pixel group | **byte-identical** output on both tapes; Blue never moves SCX mid-line across a tile boundary |
| `FIRST_PIXEL` 96, 97, 98, 100 | 99 was uniquely correct on DMG; 98 cost 4 frames, 100 cost 3 |
| `mode3_delay = SCX & 7` instead of `+ 1` | identical on both tapes |
| object alignment term 4 or 6 instead of 5 | each cost 2 frames the 5 did not |
| no OAM scan on the first line after LCD enable | no-op on both tapes |
| gating object *drawing* on `LCDC` bit 1 | no-op; Blue never clears it |
| blitting white without wiping the render target | no-op |
| `FIRST_PIXEL + 1` on AGB only | closed 4015 and 6825, opened 4000, and reopened 2895, 5119 and 5664 that the object penalty had closed: 318 frames against 314 |

Against the fetcher of §4:

| tried | result |
|---|---|
| re-running the WY comparison on every WY or LCDC write | **catastrophic**: 15976 of the first 41583 AGB frames wrong, from frame 450 on. SameBoy's `wy_check` is scheduled to an 8-dot boundary and compares against `ly_for_comparison`; an immediate comparison is not an approximation of it. Measured on DMG only, where it was a no-op, and nearly shipped — always measure both tapes |
| WX at `cycles - 3` (SameBoy's `WRITE_CPU`, translated literally) | leaves all 29 frames; `- 2` leaves one; `- 1` leaves none |
| clearing LY at dot 6 on AGB instead of 8, so that the 153 window is the six dots `display.c`'s two `GB_SLEEP`s read as | **wrong**: block 1 of the movie alone has six instructions where SameBoy still reads 153 and this reads 0. The display state machine has a divisor of 2 and the AGB handoff rotates `ppu_dot` against SameBoy's line counter, so a `GB_SLEEP` count is not a dot count — §10 again. The measured widths are 4 on DMG and 8 on AGB, and the comment at the clear now says so |
| re-running the WY comparison on every WY or LCDC write, **paired with disarming at the 153 wrap** | this one *works*, and is what the code does now — `39995ac`. The catastrophic result above is the unpaired version. Left in the table because the entry above it reads as a prohibition and is not one |

### 4.2 LY and the STAT mode, at instruction resolution

The thirteen-column hash checks LY and STAT once a frame, and the periodic
sample checks them every 5000 instructions: 16,422 looks in a 34.8-million
instruction DMG run, and one look per frame in a 1.05-billion instruction movie.
A register that is wrong only *between* two samples is invisible to that, and LY
is wrong between samples for a living — it changes 154 times a frame and is only
ever read a few of them.

Putting LY and the STAT mode into the per-instruction block record closed that.
It costs two bytes a record and found four faults, none of which any per-frame
measurement could see. Three are AGB-only, which is why the DMG tape had been
clean through all of them.

**STAT read mode 2 during an OAM DMA.** OAM belongs to the DMA while one runs,
so the PPU is not scanning it and the mode-2 flag reads back as 0
(`GB_STAT_update`, `Core/display.c`). rs-pokegb reported a plain mode 2. Blue
starts a DMA from HRAM every frame, so this was live on every frame of both
tapes; it was invisible because the frame sample is taken at `$2024`, and the
DMA has always finished by then. First fault the new hash found, DMG block 2.

**LY reached the register two dots late on AGB.** Only the register: `self.line`
still turns over at `LY_DOT`, so no mode boundary and no pixel moved. Two dots
is nothing to a frame hash and the movie steps through it once a scanline.

**Line 153 held LY for four dots on AGB, where it should hold six.** SameBoy
writes the 0 twice — `GB_SLEEP(display, 14, model > CGB_C ? 2 : 4)` then
`GB_SLEEP(display, 15, model > CGB_C ? 4 : 2)` — and only a DMG takes the early
one. Both models reach the late write at the same dot; the DMG just left
earlier.

**Line 0 read mode 0 on AGB, where a CGB-family part reads mode 1.** Line 0 is
the one line SameBoy does not clear the mode bits on — `if (gb->current_line !=
0) { ... STAT &= ~3; }`, with the DMG handled by the `else if (!GB_is_cgb(gb))`
beside it — so v-blank's mode 1 stands until the OAM scan replaces it with mode
2.

Two lessons worth more than the four fixes. **The dot a register lands on is not
derivable by counting `GB_SLEEP`s**: `cycles_for_line` is reset and adjusted in
about a dozen places, and rs-pokegb's `ppu_dot` is rotated against SameBoy's on
the AGB path by the handoff. Every one of these was settled by sweeping the dot
and reading the block hash, and the two that were *reasoned* to a dot were both
wrong by two. **And a one-dot change can measure as a no-op**: the first attempt
moved the v-blank LY write by one dot and nothing changed, because no
instruction boundary fell inside the one-dot window it opened. That is not
evidence the dot was right.

---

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
bug lived.

The reverse is also true, and it is the one place this project refused the
goal as stated. SameBoy is *knowingly* not cycle-exact in two spots —
`mode3_batching_length`, whose own comment says the 300 dots are "a bit more
than the maximum", and the sweep unit's per-block overflow check. §5.2 was
written to reproduce the second one and that was the wrong call: copying it
would have mimicked the shape of a reference's lazy evaluation rather than any
hardware behaviour, and made rs-pokegb strictly *less* precise about when
channel 1 goes quiet. Both are named by the comparison scripts instead. So on
those two measurements, granting everything else, rs-pokegb is the more accurate
of the two emulators — and the report reads 1195 and 2 short of perfect because
of it. Do not close that gap.

### 7.1 Two things the comparison is structurally blind to

Found by a line-by-line review pass, not by a measurement — which is the point:
no tape can fail on either of these, however long it runs.

**The screen comparison cannot see colour.** Both sides reduce a pixel to one of
four DMG shades before hashing: `shade()` in `verify/harness_tail.rs` classifies
by RGB brightness, and `sb_shade` in the patched tester recovers the palette
index. `PALETTE`'s background half and its sprite half reduce to the same four
shades by construction, so *which of the two ramps a pixel was drawn from is
invisible to the `F` column, and always was*. A real bug lived in exactly that
blind spot: `+ pidx * 4 & 7` folded OBP1 back onto the background ramp, so every
ledge hop, Cut animation and Pokemon Center heal drew its sprites in the
background's colours through all 317,695 frames without moving a single hash.
SameBoy fills `object_palettes_rgb[0..3]` and `[4..7]` with the same four object
colours and indexes `palette * 4 + pixel`; rs-pokegb now does the equivalent.
Anything else that survives the shade reduction would be equally invisible.

**The movie comparison does not cover the APU at all.** `deep.sh` and
`replay.sh` compare thirteen columns, and the one called `P` is the *written
register file* `FF10-FF3F` — not an APU event, not a DAC input, not a rendered
sample. Every APU measurement in this repository comes from the 9500-frame DMG
tape. "Cycle-identical to SameBoy over the whole movie" is true as stated and
reads as though it included the sound; it does not. Worse, the APU is DMG-only
even under `PG_AGB=1`, so over the movie it is emulating a different machine
than the reference — harmless only because Blue never reads back an APU
register, so no APU state can reach the game.

A third was of the same kind and is now closed: the comparison looked at LY and
the STAT mode 16,422 times in a 34.8-million-instruction run, and once a frame
over the movie, so anything wrong only between two samples was structurally
safe. §4.2 has the four faults that were hiding there and what it took to see
them. The lesson generalises past LY: a column that samples is blind in
proportion to how rarely it looks, and the fix is to hash the field on every
instruction rather than to sample it harder.

If the goal is later restated as "match hardware", the additional work is a
different project: Blargg and mooneye-gb test ROMs (most of which rs-pokegb
cannot run, since it has no timer, serial or STAT interrupt), and ideally a
capture from a real AGB.

---

## 8. Order of work

| phase | outcome |
|---|---|
| ~~§2 instrument~~ | **done** — surfaced five real defects and one stale handoff field |
| ~~§5.2 APU quantisation~~ | **done** — one half fixed by the EI delay, the other named rather than copied |
| ~~§5.1 three WRAM frames~~ | **done** — free, as suspected; they were a PPU symptom |
| ~~§3.1 complete handoff~~ | **done** — closed E and F |
| ~~§4 pixel FIFO~~ | **done** — the long pole, and it was the right call. Penalties bolted onto a per-pixel loop reached 314 frames and stopped; the fetcher reached 29 and WX closed the rest |
| ~~§6 lock it in~~ | **done** — `run.sh` diffs its own summary against `expected.txt`; `replay.sh` and `deep.sh` exit non-zero |
| ~~§8.5 the SGB tape~~ | **done** — and it was not a formality. Seven real faults, one of which had every non-grey pixel in the game wrong; see §8.5 |
| ~~§8.5 items H and I~~ | **done** — the LCD's own line counter, the frame it decides is never sent, the WY comparison a register write makes, and a palette blend an SGB does not have |
| §3.2 boot from `$100` | worth 12 frames (item G) and nothing else. Re-evaluate whether it is worth doing at all |

**The lesson §8.5 repeated.** The SGB colour path had been checked against the
disassembly — the transferred bytes really were `PAL_LOGO1` verbatim — and that
was taken for verification. It proved the chain carried the right *palette
entries* and said nothing about what those entries became on a panel, which is
where the fault was. A comparison is worth what its instrument can see, and no
instrument here could see a colour until one was built for it. That is §2's
lesson, arrived at a second time from a different direction.

**What it actually cost:** the instrument two days, the handoff one, the fetcher
about a week, and the last 29 frames an afternoon once `PXLOG` existed. The
ordering held: every phase after §2 was cheaper because §2 came first, and §4
would not have been possible without it — the fault it fixed is invisible to a
frame hash and unmistakable in a dot trace.

---

## 8.5 Super Game Boy colour — verified

Blue is a DMG game (`$0143` = `$00`) with SGB enhancement (`$0146` = `$03` and
the old licensee byte `$33`, which is what arms it). On an SGB it colours itself:
`data/sgb/sgb_palettes.asm` holds 41 palettes, one per town and one per Pokémon
species, and `data/pokemon/palettes.asm` assigns every one of the 151. That is
the only colouring Game Freak chose — a GBC or a GBA instead washes the whole
game in the one palette its boot ROM picks from the title hash, which is what
`PALETTE` holds.

**The tape.** `verify/sgb.sh` is one command, 9500 frames of `walk.txt` replayed
on `sameboy_tester --sgb` against `GB_MODEL_SGB2` and `sgb2_boot.bin`, from a
`$100` handoff that now carries the SGB's own state as well as the machine's.
`verify/expected-sgb.txt` pins the summary. Where it stands:

| stream | result |
|---|---|
| instruction lockstep | 33,619,968 instructions identical, all twelve fields |
| palettes in play, attribute map, transferred palettes | 9500/9500 each |
| packet receiver — ready flags, bit index, partial command, mask, transfer | 9500/9500 |
| the twelve machine-state columns other than the screen | 9500/9500 each |
| rendered shades | 9500/9500 |
| **colour frame, 160×144 of RGB** | **9453/9453** |

`rgb` is the only column in this repository that can see a colour at all.
Every other column of every other tape reduces the panel to four shades, so a
palette could have been wrong in all of them and nothing would have failed —
and one was, for as long as this section said "shipped, not verified".

**What the tape found.** Nine real faults, none of which any other tape can
reach:

* **Every non-grey pixel was the wrong colour.** `sgb_rgb` scaled 15-bit
  channels with `(v << 3) | (v >> 2)` — SameBoy's `scale_channel`, and the
  right function for colour correction *off*. An SGB goes through
  `scale_channel_with_curve_sgb`, and the tester asks for
  `GB_COLOR_CORRECTION_EMULATE_HARDWARE`. The two agree at 0 and 31 and nowhere
  else: 3 is 24 one way and 9 the other. It looked right in every screenshot,
  which is exactly why measuring against the disassembly was not enough.
* **The CPU could write VRAM through mode 3.** rs-pokegb had no VRAM lock at
  all. Blue's DMG path only touches VRAM in v-blank, so 9500 DMG frames and
  317,695 AGB frames never noticed; the SGB path clears tiles with the LCD
  still drawing, and 279 bytes went astray on one frame. The lock start is
  measured (`VRAM_LOCK_DOT`), not derived — see below.
* **The SGB handoff started four dots out of phase.** `dot` is
  `cycles_since_vblank_callback % 456`, and on an SGB that callback fires at
  the line boundary rather than at the v-blank point, so the DMG rotation is
  wrong by `VBLANK_DOT - 1`. The symptom was a perfect CPU trace with VRAM
  quietly wrong wherever mode 3 landed on a write — §10's failure mode exactly.
* **The SGB screen buffer was blanked with the panel.** rs-pokegb zeroed
  `sgb.shade` whenever the DMG panel went white. SameBoy never touches
  `screen_buffer` outside rendering; the `!GB_is_sgb` guard in
  `GB_display_vblank` is about `gb->screen`, the RGB panel, not about it.

* **The LCD has a line counter of its own, and it is not LY.** SameBoy's
  `current_lcd_line` (`Core/display.c`) is a `uint8_t` that counts only drawn
  lines, holds at 144 through the whole of v-blank, and is zeroed at the end of
  line 153 — but *not* by `GB_lcd_off`, which zeroes `current_line`. So an
  LCD-off period leaves the two apart, and the frame that follows draws into
  rows the counter names rather than the ones LY does. On frame 270 of the tape
  it starts at 144, counts up to 255, wraps, and puts lines 112–143 into rows
  0–31 while everything before them is dropped. Its own comment says so: "the
  LCD can go out of sync since the vsync signal is skipped in some cases."
  rs-pokegb now carries `lcd_line` beside `line` and indexes `sgb.shade` by it.
* **And it is what takes the picture.** On an SGB the frame is emitted when
  `current_lcd_line` reaches 144, not when LY does — so the frame that wraps the
  counter round is never sent at all, and the SGB goes on showing the one before
  it. That is the difference between the live buffer and the frozen one: after
  the counter was right, `F screen` matched at frame 271 and `eff` and `rgb`
  still did not, because those three columns read `effective_screen_buffer`,
  which `GB_sgb_render` only refreshes on a `GB_VBLANK_TYPE_NORMAL_FRAME`.
* **A write to LCDC or WY compares WY against the line.** Not just the OAM scan:
  `wy_check_scheduled` is set by both registers' write handlers
  (`Core/memory.c`) and the comparison runs a few dots later. Blue switches the
  LCD back on with LCDC = `$e3`, window enabled, on the line WY names, and then
  clears the window bit — and the armed flag survives, because SameBoy disarms
  it at the end of line 153 and nowhere else. rs-pokegb was disarming at LY 144
  and only ever comparing at the scan, so a frame that draws no window at all
  came out one pixel different. Both halves had to move together: adding the
  write-triggered comparison alone broke 175 frames.
* **The one-pixel palette blend is a DMG behaviour and an SGB does not have it.**
  `GB_CONFLICT_PALETTE_DMG` (`Core/sm83_cpu.c`) performs a BGP/OBP write twice —
  once with the old and new values OR'd, one T-cycle before the real one — so a
  pixel is drawn through a palette that was never written. `sgb_conflict_map`
  makes the same three registers plain `GB_CONFLICT_READ_NEW` writes. rs-pokegb
  did it unconditionally. In Blue's fade, `$90` then `$40` puts a `$d0` pixel on
  a DMG's screen and nothing on an SGB's, and that single pixel is the whole of
  frame 1155. It is worth knowing how nearly this hid: the blend is *needed* on
  the DMG tape (dropping it costs frames 1113 and 3978) and *wrong* on the SGB
  tape, so either tape alone would have argued for the wrong answer.
* **An SGB has no key matrix to rewire, so it has no switching delay.** rs-pokegb
  modelled the DMG's — 12 or 24 T-cycles during which both halves of the matrix
  read as wired, which is why Gen 1 reads `FF00` ten times in a row — and gated
  it off for the AGB only. SameBoy gates it off for the SGB too
  (`!GB_is_cgb(gb) && !GB_is_sgb(gb)` in `Core/memory.c`): an SGB's joypad lines
  come from the console through the ICD2 and are digital, with nothing to settle.
  The cost was fifteen instructions out of 33.6 million, each of them the first
  of Blue's ten reads and each immediately overwritten by the second — which is
  why every one of the nineteen frame-sampled columns was already identical, and
  only the instruction lockstep could see it. **This was found by lengthening the
  tape, not by changing the emulator**: the first 2170 frames never reach the
  program point.

Both of the frames this section used to list as open are closed. The two that
were hardest to see were hidden behind each other: the blanking fix made 271
worse in the `eff` column before it made anything better, and the line counter
fixed the live buffer while leaving the frozen one wrong. That is the trade this
repository always takes — a correct mechanism with a named open fault beats two
bugs that cancel — and it paid twice here.

**Three things to know before touching it.**

*`ready_pulse` starting true was a boot-ROM assumption, and it was right.* It is
no longer an assumption: the handoff carries SameBoy's `ready_for_pulse`, and it
is 1. With it false the very first packet Blue sends — the `MLT_REQ` inside
`CheckSGB` — is dropped, the game concludes it is on a plain DMG, and it stays
grey for the whole run with no error anywhere.

*The first 47 frames of the colour column are not compared.* SameBoy holds the
CPU halted for the first 106 frames of its SGB intro and then paints the
animation over the game until `intro_animation` reaches 200, which is frame 48
by the game's own count. That is SNES boot-program output; rs-pokegb has no boot
ROM, which is the premise of the `$100` handoff every tape here uses. The gate
is read out of SameBoy's own `intro` field rather than hard-coded, and the
skipped frames are counted and named in the summary.

*Turning the SGB on changes what the CPU does.* `wOnSGB` becomes 1 and the game
takes the border and palette transfer path, so this is a different execution
from the DMG tape, not the same one in colour. That is why the tape was worth
building and why it found a VRAM fault two other tapes could not — and why
`sgb.on` is false in the harness unless `PG_SGB` is set, so every other tape
still runs exactly the machine it always ran.

**Still not implemented, and still deliberate.** `data/sgb/sgb_packets.asm`
lists every SGB macro the game has, and it sends exactly eight commands:

| command | here |
|---|---|
| `MLT_REQ` `$11` | answered — `CheckSGB` reads the player index out of `FF00`'s low nibble, and this is the only thing it looks at |
| `PAL_TRN` `$0B`, `PAL_SET` `$0A` | 512 palettes transferred through the *screen*, four put in play |
| `ATTR_BLK` `$04` | rectangles of 8×8 cells, each naming a palette |
| `MASK_EN` `$17` | freeze / black / colour 0 |
| `CHR_TRN` `$13`, `PCT_TRN` `$14` | received, counted down and dropped: the border needs a 256×224 window. The transfer *destination* is now tracked exactly, so the receiver compares field for field |
| `DATA_SND` `$0F` | ignored; it writes SNES RAM and never reaches the screen |

`ATTR_TRN`, `ATTR_CHR`, `ATTR_LIN`, `ATTR_DIV` and the four `PAL01`-style
commands are not implemented at all, because Blue has no macro for them. The
border is out of scope by decision, not by oversight: Blue does ship one
(`data/sgb/sgb_border.asm`), and drawing it needs a 256×224 window.

One divergence in the receiver is real and unreachable: SameBoy caps a command
at one packet when `(command[0] & 0xF1) == 0xF1`, and rs-pokegb does not. That
is command 30, which Blue never sends.
---

## 9. Non-goals

Unchanged: rs-pokegb runs Pokémon Blue and nothing else. No timer, no serial, no
STAT interrupt, no CGB rendering, no 8×16 sprites, no MBC beyond Blue's two bank
registers, no link cable. Blue reaches none of it, and adding any of it to chase
a test ROM is out of scope. The single exception is §3.2(b), and only if §3.2(a)
demonstrably cannot close the gap.

Rather more divergences from SameBoy are real in the source and unreachable in
the game. Each was checked in `pokered`, which is the authority on what Blue
executes; none is worth code, and none should be "found" again. The first five
were known; the rest came out of a full line-by-line audit in August 2026 and are
written down here so the next audit does not have to find them a second time:

| divergence | why Blue cannot see it |
|---|---|
| `FF0F` reads do not OR `0xE0` | Blue only ever *writes* `rIF` — `init.asm` twice, `lcd.asm` once. It never reads it |
| `RST` is silently a NOP | the only `rst $38` in the game is the unused vector padding in `home/header.asm` |
| `0x08` (`LD (a16),SP`) and `0xE8` (`ADD SP,e8`) are NOPs | neither mnemonic appears anywhere in the disassembly |
| `HALT` with `IME=0` would never wake | the game's one `halt` is `DelayFrame` (`home/vblank.asm`), which waits on v-blank with interrupts enabled |
| the MBC RAM-enable register is ignored | SRAM is simply always enabled; the `S` column is identical over both tapes, 9500 and 314721 frames |
| the eleven illegal opcodes are NOPs, and `STOP` does not eat its second byte | none of `D3 DB DD E3 E4 EB EC ED F4 FC FD` and no `stop` appears in the disassembly. On hardware they lock the CPU up; the `_ => {}` arm they share with `RST` has provably never executed, since a single one would have desynced the next instruction's lockstep record |
| the stack writes of `PUSH`, `CALL` and unconditional `RET` land one machine cycle either side of SameBoy's | the totals and the byte order are right, so nothing at an instruction boundary can see it. It would matter only for a stack inside VRAM straddling a mode-3 edge, and Blue's stack is `wStack`, in work RAM |
| a `PUSH` whose low byte lands on `FF0F` cannot cancel an interrupt dispatch | same reason: the stack is in work RAM |
| OAM has no bus lock, and a DMA does not stall the CPU's view of it | Blue's sprites live in `wOAMBuffer` and reach OAM only by DMA; `vOAM` appears nowhere in the disassembly |
| a DMA does not pause while the CPU is halted, and a source byte of `FE`/`FF` reads the wrong thing | Blue's DMA routine burns its 160 cycles in a `dec a / jr nz` loop in HRAM and always writes `$C3` |
| VRAM *reads* are blocked on the same dot as writes; SameBoy unblocks reads four dots earlier on a DMG | Blue reads VRAM only in v-blank |
| STAT reads return the mode bits and nothing else — no LYC flag, no enable bits, no always-set bit 7 | the game's one `ldh a, [rSTAT]` is followed by `and $3` (`engine/battle/animations.asm`) |
| writing `FF04` sets DIV's high byte instead of zeroing the counter, and `FF44` is writable | the only `ldh [rDIV], a` is in the link-cable handler, and `rLY` is only ever read |
| the three DMG-only window-activation cases (`WX == pil + 6`, the `WX == 0` mode-3 stretch, the `WX == 166` tail) | Blue writes `rWX` as 0 with the LCD off, as 7, and stepping down by 8 in the credits — never 166, and never 0 with an armed window |
| five CGB/AGB PPU glitches (`cgb_wx_glitch`, `line_has_fractional_scrolling`, `wy_just_checked`, `object_fetch_aborted`, `tile_sel_glitch`) | measured: the whole 317,695-frame AGB movie is in lockstep without them |
| the wave channel's "enabled but not playing" read glitch, and the wave-RAM corruption a DMG retrigger causes | `SB_HITS` counts both at 0 over `walk.txt` |
| the NRx4 duty step-back on a non-trigger write, and `nr10_write_glitch` | the outer test of the first fires 3 times on `walk.txt` and its inner arm 0; the second is 0. This is the closest call in the APU, and the reason `SB_HITS` exists |
| 8×16 sprites would draw the top half of every object twice | `LCDC_OBJ_16` is defined in `hardware.inc` and referenced by nothing |
| `NR42`'s DAC-off path masks the noise counter where SameBoy, at that one site alone, does not | observable only through `NR43 >> 4 == 14`, which Blue never writes. SameBoy masks at every other increment, so this is very likely a slip in the reference rather than hardware |

The same goes for the write-conflict timings, the AGB `fetcher_y` cache and
`LCD_START_DOT`: they are modelled one way here and another in SameBoy in
places, and the screen, the LCD transitions and now a billion instructions of
lockstep all agree regardless. They are settled, not open.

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
- **SameBoy renders a scanline two different ways, and they do not agree.** The
  batched renderer writes the SGB's `screen_buffer` indexed by `current_line`;
  the per-pixel path indexes it by `current_lcd_line` and drops writes past 144.
  Which one runs depends on whether anything forced the display out of batching
  that line — a mid-line register write does. So a hook on the pixel path sees
  nothing at all on most frames, and the one frame it does see is the
  interesting one. `SB_PXW` fires only there; if it prints nothing, the line was
  batched, and that is information rather than a broken instrument.
- **A conflict map per model.** `Core/sm83_cpu.c` has four of them —
  `dmg_conflict_map`, `sgb_conflict_map`, `cgb_conflict_map`,
  `cgb_double_conflict_map` — and they disagree about registers Blue writes
  every frame. The palette registers are the one that bit: an OR'd double write
  on a DMG, a plain late write on an SGB. Before deciding a register's write
  timing from `dmg_conflict_map`, check whether the SGB map overrides it.
- **`SB_PXLOG`'s frame number is one behind the hash stream's.** The tester
  increments `vblcount` in the v-blank callback, so the frame hashed as N is
  drawn while `vblcount == N - 1`. Gate on `vblcount + 1 == pxlog_frame`.
- **`pkill -f <pattern>` matches the agent's own shell.** Kill by PID, or
  `pkill -9 -x sameboy_tester`.
- **In the player layer, a rate counted per turn of the event loop is wrong by a
  factor of about sixteen.** `about_to_wait` runs roughly a thousand times a
  second and the game runs at 59.7, so anything paced off the loop runs at the
  host's speed rather than the machine's. This file has made that mistake four
  separate times -- a toast that lasted 90 ms instead of a second and a half,
  turbo aliased into noise, fast-forward at eighteen times speed instead of five,
  and rewind emptying twenty seconds of history in a fifth of a second -- and
  nothing in the harness can catch any of them, because mkharness cuts the whole
  layer out. Every rate comes from `App::wall_frames`.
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
- **`LY` is not the LCD's line.** SameBoy keeps `current_lcd_line` beside
  `current_line`: it counts only drawn lines, holds at 144 through v-blank, is
  zeroed at the end of line 153, and — the point — is *not* zeroed by
  `GB_lcd_off`, which does zero `current_line`. It is a `uint8_t` and it is meant
  to wrap. Anything that places a row or decides a frame is over on an SGB reads
  that one, not LY. A model that uses LY agrees with SameBoy on every frame
  except the one after an LCD-off, which is exactly the frame nobody looks at.
- **A comparison can be right about the live buffer and wrong about the
  snapshot.** `F screen` reads `screen_buffer`; `eff` and `rgb` read
  `effective_screen_buffer`, which `GB_sgb_render` only refreshes on a
  `GB_VBLANK_TYPE_NORMAL_FRAME`. Frame 271 matched on the first and not the other
  two for one round of this, which reads like an instrument bug and is a real
  difference about *when* the picture is taken.
- **A colour hash that shifts the same way on both sides compares the packings,
  not the colours.** `sameboy_tester`'s `rgb_encode` packs `r<<24|g<<16|b<<8`;
  rs-pokegb packs `0xFF<<24|r<<16|g<<8|b` — red in the *low* byte. Reading BGR
  against RGB makes every frame differ except the greys, where `r == b`, so the
  number reads as a catastrophic rendering fault and is a shift.
- **An SGB panel is not four shades of grey, so `sb_shade` is meaningless on
  one.** It classifies `bitmap[]` by brightness. Use `sb_shade_i`, which reads
  the SGB's own `screen_buffer`; the rs side goes through `shade_at` for the
  same reason. This is the AGB palette trap above, one model further on — and
  getting it right in the hash and wrong in the dump wastes an afternoon
  chasing a difference that is not in the emulator.
- **The SGB handoff rotates its dot differently.** SameBoy's v-blank callback
  fires at the v-blank point on a DMG and at the line boundary on an SGB, so
  `dot` needs a rotation of 0 rather than `VBLANK_DOT - 1`. Loading the DMG one
  leaves the PPU four dots out of phase, and the symptom is a *perfect*
  instruction trace with VRAM quietly wrong wherever mode 3 lands on a write.
  The rotation was swept against the block hash and holds at the `$100`
  snapshot; the loader asserts the PC so it cannot be reused elsewhere by
  accident.
- **The block lockstep cannot see mode 3.** The STAT mode is hashed only when
  it is 1 or 2, so rs-pokegb and SameBoy can disagree about mode 0 against
  mode 3 for a whole run and the lockstep still reads 100% identical. That is
  the hole the VRAM bus lock hid in: a billion instructions agreed while a
  write landed on one side and was dropped on the other.
- **A build that fails silently reuses the previous binary.** `cargo build |
  grep error || true` returns grep's status, so a bisect over old commits can
  report the same number for every one of them. Check the build's own exit
  code.
