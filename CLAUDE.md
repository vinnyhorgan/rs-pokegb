# rs-pokegb — working notes for Claude Code

A single-file Rust Game Boy emulator (`src/main.rs`, ~5200 lines, a third of
them comments) that runs Pokémon Blue and nothing else. It is **cycle-identical to SameBoy** on every
observable the harness can name, over a 9500-frame DMG tape and all 317,695
frames of MrWint's world-record TAS. `plan.md` §0 has the numbers.

That property is the entire value of this repository. It took weeks to reach and
one careless commit to lose. Everything below exists to protect it.

There is a third tape: `verify/sgb.sh` runs the game as a Super Game Boy, and it
is the only thing here that can see a **colour**. It runs the same 9500-frame
walk as the DMG tape, and every column of it is identical too — 9500/9500 on the
palettes, the attribute map, the packet receiver and the rendered shades, and
9453/9453 on the colour frame. `plan.md` §8.5 is
worth reading for what it found: for months every pixel that was not black or
white was the wrong colour, and no other tape could have noticed, because they
all reduce the panel to four shades.

## The invariant

**Never commit a change without measuring both tapes.** Not one. Both.

The most expensive mistake of the whole project was an AGB-gated change measured
only on the DMG tape, where it was a no-op. It was correct-looking, mechanically
motivated by SameBoy's source, and wrong: 15,976 of the first 41,583 AGB frames.
It nearly shipped. `plan.md` §4.1 records it with the number attached.

The reference is SameBoy, patched with `verify/sameboy.patch`. Where SameBoy is
wrong about hardware, rs-pokegb must be wrong in exactly the same way — with two
named exceptions in `plan.md` §0 where SameBoy knowingly is not cycle-exact and
this emulator deliberately is not bug-compatible. **Do not "fix" those two to
make a number read 100%.** It would make the emulator less accurate to make the
report prettier, and the comparison scripts already account for them.

## The loops

```
verify/build.sh                                     regenerate + build harness
verify/quick.sh                                     DMG, rs side only     ~20 s
verify/sgb.sh --rs-only                             SGB colour, rs side   ~20 s
verify/sgb.sh ~/blue/SameBoy                        SGB colour, both      ~50 s
verify/run.sh ~/blue/SameBoy                        DMG, everything       ~60 s
verify/tas/deep.sh --rs-only 42000                  AGB, 13 cols + lockstep  ~50 s
verify/tas/deep.sh --rs-only                        AGB, whole movie   ~6.5 min
verify/tas/deep.sh ~/blue/pokemon_blue.gb ~/blue/cgb_agb_boot.bin   ~13 min
verify/tas/replay.sh ~/blue/pokemon_blue.gb ~/blue/cgb_agb_boot.bin  ~25 min
```

Iterate on `quick.sh` + `deep.sh --rs-only 42000` — between them, about seventy
seconds covers the first instance of every fault class found so far. Add
`sgb.sh --rs-only` if the change is anywhere near the PPU's buses or the
palettes: it is the only tape that reaches a VRAM access outside v-blank, and
the only one that can tell a wrong colour from a right one. Run the
full `run.sh` and `replay.sh` before believing any final number: `run.sh` also
checks the APU event stream, the LCD flashes, the rendered audio, and diffs its
own summary against the checked-in `verify/expected.txt`. Both exit non-zero on
any difference, so they are safe to trust in a script.

`run.sh` must be run once before `quick.sh` (it lays down SameBoy's side), and
`replay.sh` once before `deep.sh` (it writes `run/handoff.txt`).

## Rules that cost real time to learn

- **Never `git checkout`, `git restore` or `git reset --hard` a file** to undo an
  experiment. Copy it aside first. The user has stopped this once already.
- **Never commit in the SameBoy tree.** Its changes belong in
  `verify/sameboy.patch`, regenerated with `git diff 213a12c` from
  `~/blue/SameBoy`. Generating it from the uncommitted diff alone silently drops
  anything that was committed there, and the patch then applies but is missing
  hooks — a defect that was live in this repo for weeks.
- **`cd` persists between Bash calls.** Several measurements in this project were
  invalid because a command block ran in a stale directory — including a
  four-variant sweep that measured an unmodified binary and looked conclusive.
  Prefix with `cd /home/dvh/blue/rs-pokegb &&` or use absolute paths.
- **A failed build silently reuses the last binary.** `verify/build.sh` exists
  because `cargo build | grep error || true` returns grep's status. If a sweep
  reports the same number for every variant, suspect this first.
- **Cap parallelism, and never `pkill -f <pattern>`** — it matches the agent's own
  shell. Kill by PID, or `pkill -9 -x sameboy_tester`. Two full runs at once is
  the limit; the user has been bitten by a fleet of testers eating the machine.
- **New constants must sit after `const F_MASK`** in `src/main.rs` —
  `verify/mkharness.py` slices the file from there to build the harness.
- **Never open a section with a `// =====` rule followed by `// Audio.`.**
  mkharness cuts from `struct App {` to the audio banner, and finds that banner
  by matching the rule *and* the `// Audio.` line under it — an earlier match
  would splice the window code straight back into the harness. It asserts the
  match is unique, so the trap now fails loudly rather than silently; a bare
  `// =====` rule elsewhere is harmless, and the SGB section still uses dashes
  from when it was not.
- **The window, the input handling and the frame loop are measured by nothing.**
  mkharness drops them, so no tape can fail on them. `verify/build.sh` at least
  compiles them now; that is the whole of their coverage, and a behaviour change
  there has to be checked by running the emulator by hand. The one exception is
  `PG_STATETEST`, which checks the property save states and rewind rest on --
  that `Gb: Clone` copies the whole machine.
- **The emulator keeps its own time, in `about_to_wait`, not in the redraw
  handler.** winit's event loop stops going round entirely when the window stops
  receiving frame callbacks -- measured at two iterations per two seconds
  against nine thousand -- so anything paced off redraws runs at the monitor's
  refresh rate at best and stops at worst. Do not move emulation back into
  `RedrawRequested`.
- **Every rate in the player layer comes from `App::wall_frames`, never from the
  number of times round the loop.** `about_to_wait` runs about a thousand times a
  second and the game runs at sixty. This file has made that mistake four times:
  a toast that lasted 90 ms instead of a second and a half, turbo aliased into
  noise, fast-forward running at whatever multiple the host CPU managed instead
  of five, and rewind emptying twenty seconds of history in a fifth of a second.
  Nothing in the harness can catch it -- add a rate here and check it by hand.
- **Running the emulator from an agent shell will not show you the play
  experience.** The window opens but never becomes visible, so the loop stalls
  after about two seconds and the game runs at a couple of frames a second.
  Screenshots of the overlay can be got by rendering into a buffer and writing a
  PNG from `about_to_wait`; the feel of the thing cannot, and has to be checked
  by a human running it.
- **`mkharness.py` splices by exact string match.** A `str.replace` that does not
  match produces a harness missing the hook, and the symptom is an instrument
  that simply never fires. Every splice asserts; keep it that way.
- `plan.md` §10 has the rest — `PG_AGB=1`, `SB_RENDER=1`, `--length` in seconds,
  the handoff dot rotation. Read it before debugging anything that looks
  impossible.

## Where the knowledge is

| file | what it holds |
|---|---|
| `plan.md` | the goal, the acceptance criterion, every fault found and how, §4.1 what was tried and did nothing, §10 the traps |
| `verify/README.md` | what the DMG comparison measures, what each difference is, which DMG quirks Blue actually reaches |
| `verify/tas/README.md` | the movie, how it was made to sync, the three-emulator replay, the deep comparison |
| `README.md` | the short version, for a reader who has not been here |

`plan.md` §4.1 is the most valuable page in the repository: it is a list of
plausible, well-motivated changes that were measured and produced nothing.
**Add to it rather than rediscovering it.** Every negative result in it cost
between twenty minutes and a day.

## Instruments

`SB_*` variables go to the patched `sameboy_tester`, `PG_*` to the harness built
from `src/main.rs`; the pairs write the same format so their outputs diff.

| pair | dumps |
|---|---|
| `SB_EXEC` / `PG_EXEC` | one line per instruction: `cycle pc op af bc de hl sp ime div ly mode` |
| `SB_BLOCK` / `PG_BLOCK` | the same record, hashed per 65536 instructions — the cheap full-run lockstep |
| `SB_HASH` / `PG_HWFRAMES` | the thirteen-column frame hash |
| `SB_SDUMP` / `PG_SDUMP` | one byte per pixel, one file per frame |
| `PG_CDUMP_TO`, `PG_SDUMP_TO`, `SB_CDUMP_TO` | the last frame of a dump range |
| `PG_SGB`, `PG_SGB_GBC` | make the machine an SGB; draw it with the GBC palette instead. `sameboy_tester --sgb` is the other side, and `verify/sgb.sh` drives the pair |
| `SB_CDUMP` / `PG_CDUMP` | the frame as a PPM, in the colours the panel would show. **Mind the channel order**: the tester packs `r<<24\|g<<16\|b<<8` and rs-pokegb packs `0xFF<<24\|r<<16\|g<<8\|b`, so a hash that shifts the same way on both sides compares the two packings and agrees only on greys |
| `SB_VDUMP` / `PG_VDUMP` | the whole of VRAM at one frame |
| `SB_VLOG` / `PG_VLOG` | every VRAM byte that changed since the last frame, with the frame it changed on — how the mode-3 bus lock was found |
| `SB_VBLOG` / `PG_VBLOG` | one line per v-blank: SameBoy's type (normal, LCD-off, artificial) against rs-pokegb's `present()` |
| `SB_LLOG` / `PG_LLOG` | one line per scanline: LY, the LCD's own line counter, LCDC, WY and whether the window is armed. The instrument that found `current_lcd_line` |
| `SB_PXW=lo:hi` / `PG_PXW` | every pixel the panel is offered — where the line counter put it and what landed there. The tester's side also prints BGP and both object palettes, which is how the one-pixel palette blend was pinned down. rs-pokegb's side only fires while its two line counters disagree, which is the window that matters |
| `PG_STATETEST` | not a pair. Runs the machine in, takes both a clone and a state file, runs 240 frames recording each, then restores each back into the machine that ran on and runs 240 more. Catches a field missing from `Gb`'s `Clone` (which is rewind) and a field left off a `pack_struct!` list (which is a save state on disk); the restore happens *after* the machine has moved on, so a forgotten field cannot accidentally still be right. Each frame's record is the machine *and the audio it rendered*, so an APU field — whose state reaches nothing the CPU or the panel can see — is covered too. The only check on either, since the window layer they serve is cut out of the harness |
| `SB_PXLOG` / `PG_PXLOG` | `frame:line:path` — one line per **dot** of one scanline: fetcher state, FIFO depth, `position_in_line`, `lcd_x`, window registers |

The block record carries LY and the STAT mode, so a PPU register that is right
at every frame sample and wrong between them fails the lockstep instead of
passing silently — which is how the four faults in `plan.md` §4.2 were found.
The mode is hashed only when it is 1 or 2: SameBoy batches a whole rendered line
and holds STAT at mode 3 for all of it, so mode 0 against mode 3 inside a drawn
line is noise, not a difference.

**The dot a PPU register lands on is not derivable by reading SameBoy's
`GB_SLEEP`s.** `cycles_for_line` is reset in about a dozen places and the AGB
handoff rotates `ppu_dot` against it. Sweep the dot and read the block hash.
Note that a one-dot move can measure as a no-op, because no instruction boundary
need fall in the one-dot window it opens; that is not evidence the dot was
right.

Pixel-level faults are invisible to hashes and obvious in a `PXLOG` diff. The
last 29 wrong frames in the movie were closed by pasting two of them side by
side and reading off the dot they stopped agreeing on. Reach for the instrument
before reaching for a theory — this project's history is mostly a record of
plausible theories being wrong and one trace settling it in minutes.

## Scope

`plan.md` §9: this runs Pokémon Blue. No timer, no serial, no link cable, no
STAT interrupt, no 8×16 sprites, no MBC beyond Blue's two bank registers. Blue
reaches none of it. Adding any of it to chase a test ROM is out of scope, and
adding it would risk the invariant for nothing.

## Commits

Per the user's global instruction: one commit per unit of work, however small;
subject line only, under 80 characters, all lowercase, no trailing period.
