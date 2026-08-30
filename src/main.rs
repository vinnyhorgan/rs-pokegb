// rs-pokegb -- a Game Boy that runs Pokemon Blue, and only Pokemon Blue.
//
// It is one file on purpose.  The whole machine is here: processor, video,
// sound, cartridge, buttons.  Nothing is abstracted behind a trait, nothing is
// configurable, and there is no support for any other game.  What that buys is
// that every line you read is a line that runs, and you can hold the lot in
// your head.
//
// It is also, as far as anything has been able to measure, exact.  Every
// instruction, every register and every pixel is identical to SameBoy -- the
// most accurate Game Boy emulator there is -- across a 9500-frame scripted
// playthrough, a 317,695-frame tool-assisted speedrun that finishes the game,
// and a Super Game Boy run that checks the colours; and every audio event is
// identical across the first of those three, which is the only one that
// measures sound at all (`plan.md` 7.1).  When
// this file disagrees with the hardware documentation you have read, it is
// usually because the documentation is simplified.  The comments try to say
// which is which.
//
//
// THE MACHINE, IN ONE PAGE
//
// A Game Boy is a 4.194304 MHz processor sharing a bus with a video chip.
// Almost everything interesting comes from the two of them contending for that
// bus, so it helps to know the units:
//
//   T-cycle    one tick of the master clock, 1/4194304 of a second.  The unit
//              this file counts in, called a "cycle" or a "dot" throughout.
//   M-cycle    four T-cycles.  One memory access.  Instruction timings in every
//              reference you will find are in M-cycles; this file is in
//              T-cycles because that is the resolution the video chip works at.
//   dot        one T-cycle, seen from the video chip's side.  It draws at most
//              one pixel per dot.
//   line       456 dots.  154 lines make a frame, so a frame is 70224 dots and
//              the screen refreshes about 59.7 times a second.
//
// The screen is 160x144, but the video chip walks 154 lines, not 144.  Lines
// 144 to 153 are v-blank: nothing is drawn, the video chip lets go of the bus,
// and the game gets ~4560 dots to change everything it wants changed before the
// next frame starts.  Every Game Boy game is built around that window.
//
// A drawn line has three phases, called modes:
//
//   mode 2  dots   4.. 84   scan the 40 sprites, keep the (up to) 10 on this line
//   mode 3  dots  84..~250  draw pixels.  The video chip owns video memory here
//   mode 0  the rest        h-blank.  The bus is free again
//
// Mode 3 has no fixed length.  It stretches when a line has sprites on it, or a
// window, or a fine horizontal scroll -- which is why so much of this file is
// about counting dots rather than counting instructions.
//
// A pixel is two bits: four shades, and which four is a palette register the
// game rewrites constantly.  There is no colour.  (Section "Super Game Boy"
// below is how Blue gets colour anyway, and it is stranger than you expect.)
//
//
// HOW THIS FILE IS LAID OUT
//
//   constants               dot numbers, palettes, register addresses
//   struct Gb               the entire machine state, one flat struct
//   Gb::new                 where the machine starts, near a boot ROM's exit
//   memory                  mem8 is the bus: every read and write goes through it
//   CPU odds and ends       flags, the stack, the condition codes
//   the PPU                 the tile fetcher, the pixel FIFOs, the dot loop
//   the CPU                 fetch/decode/execute, one giant match on the opcode
//   Super Game Boy          the packet receiver and the colouriser
//   save states             one field list, read and written by one macro
//   window and input        winit and pixels; the only part no tape measures
//   audio                   the four sound channels, at the bottom
//
// If you are reading this to learn how a Game Boy works, read in this order:
// `struct Gb` to see what state exists at all, then `ppu_run` (the dot loop
// that drives everything), then `step` (the processor), then `mem8` (where the
// two collide).  The audio is independent of all of it and can wait.
//
//
// A WARNING ABOUT CHANGING ANYTHING
//
// The exactness above is measured, not asserted, and it is fragile in a
// specific way: a change can be plainly correct by the documentation, look
// right on screen, and still be wrong by a dot.  `verify/` holds the tapes that
// catch that.  Run them.  `CLAUDE.md` and `plan.md` in the repository root say
// how, and `plan.md` section 4.1 is a list of changes that were obviously right
// and measurably did nothing.

use pixels::{Pixels, SurfaceTexture};
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::sync::Arc;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

// The four conditional jumps -- NZ, Z, NC, C -- test two flags in register F:
// zero (bit 7) and carry (bit 4).  The opcode's condition field is two bits:
// the high bit picks the flag, the low bit picks whether it is being tested set
// or clear.  Indexing this by the whole field gives the mask, and `cond()`
// below flips the answer on the low bit.  See `cond`.
const F_MASK: [u8; 4] = [128, 128, 16, 16];

// ---------------------------------------------------------------------------
// Where things happen inside a scanline.
//
// A line is 456 dots long and `ppu_dot` counts 1..=456 through it.  These name
// the dots that matter.  They look arbitrary because they are: each one was
// found by running this emulator and SameBoy side by side and sweeping the
// number until a billion instructions of execution agreed.  Do not derive them
// from a hardware document -- several of them disagree with the documents, and
// the documents lose.  `plan.md` section 10 says why, at length.
//
// The line, laid out:
//
//   dot   3   LY becomes this line's number
//   dot   4   the sprite scan (mode 2) starts
//   dot   5   on line 144 only, the v-blank interrupt flag goes up
//   dot  83   the video chip takes the video-memory bus
//   dot  84   the status register starts reporting mode 3
//   dot  91   the tile fetcher and the pixel FIFOs actually start turning
//   ...       roughly 160 dots of drawing, longer if the line has work on it
//   dot 456   end of line; the counter wraps and LY moves again at dot 3

// LY -- the "which line am I on" register the game polls -- updates three dots
// into the line, not at the line boundary.  Games that time writes against LY
// can see the difference.
const LY_DOT: u16 = 3;
// Two dots after that, on line 144, the v-blank interrupt fires.  This is the
// single most important moment on the machine: it is when Blue does all of its
// work.
const VBLANK_DOT: u16 = 5;
// Mode 2, the sprite scan: the chip walks all 40 sprite entries, two dots each,
// and keeps the first ten that touch this line.  It matters that this takes
// time -- a game that moves a sprite mid-scan changes only the entries the scan
// has not reached yet, and Blue does exactly that.
const MODE2_DOT: u16 = 4;
// Mode 3, drawing, as far as the *status register* is concerned.
const MODE3_DOT: u16 = 84;
// ...but the fetcher does not actually start turning until seven dots later.
// The gap is real hardware, not slack: the chip spends it discarding pixels for
// the fine part of the horizontal scroll.
const MODE3_START: u16 = 91;
// The dot the video chip takes the video-memory bus, one *before* the status
// register admits to being in mode 3.  While it holds the bus the processor
// reads 0xFF from video memory and its writes are dropped on the floor.  This
// is not a nicety: it is the difference between a tile being cleared and not.
//
// Measured, not derived.  With the lock starting at MODE3_DOT the Super Game
// Boy tape leaves twelve bytes of a tile clear in the wrong state; one dot
// earlier closes all twelve.  There is no derivation to offer: the video arm of
// `mem8` is the one arm that does *not* pull the video chip forward before
// testing the lock, so `vram_locked` reads `ppu_dot` as the last catch-up left
// it -- the end of the previous instruction -- which is eight to twelve cycles
// behind the write it is deciding about, by an amount that depends on the
// opcode.  This constant absorbs that lag.  It was fitted, not derived.
//
// Honest about its own precision: the tape cannot tell this apart from
// MODE3_DOT - 2 or - 3, because no write in it lands in the dots between.  The
// edge is pinned to within two dots and no further.
const VRAM_LOCK_DOT: u16 = MODE3_DOT - 1;
// Where the dot counter restarts when the LCD is switched back on.  A game that
// turns the screen off does it to get unrestricted access to video memory, and
// turning it back on does not resume mid-line -- the chip restarts seven dots
// *into* a line, past LY_DOT, so the first LY move lands a full line later.
const LCD_START_DOT: u16 = 7;

// The four shades, as actual colours, twice: background first then sprites.
//
// A Game Boy pixel is two bits, and those two bits mean "shade 0..3", not a
// colour.  What the shades *look like* is the screen's business, so every
// emulator picks.  These are the colours a Game Boy Color's boot ROM installs
// when it recognises Pokemon Blue by the hash of its title -- white, light
// blue, blue, black for the background and white, salmon, dark red, black for
// sprites, which is palette 28 and palette 4 of `BootROMs/cgb_boot.asm`.  That
// is why Blue looks like this rather than green-grey.
//
// No comparison in this repository can see any of it.  Both sides reduce a
// pixel to one of four shade indices before hashing it (`plan.md` 7.1), and the
// two halves below reduce to the same four by construction.  This is the look,
// not part of the claim; the SGB tape is the only thing here that checks a
// colour, and it checks the colours the *game* sends, not these.
//
// Packed 0xAABBGGRR: alpha, blue, green, red, little-endian, which is the byte
// order the window wants.  Note red is in the *low* byte -- getting this
// backwards silently compares blue against red and agrees only on greys.
const PALETTE: [u32; 8] = [
    0xffffffff, 0xffffa563, 0xffff0000, 0xff000000,
    0xffffffff, 0xff8484ff, 0xff3a3a94, 0xff000000,
];

// The processor's eight-bit registers, in a deliberately scrambled order.
//
// The Game Boy pairs its registers -- BC, DE, HL, AF -- and treats each pair as
// one sixteen-bit value, with the *second* letter as the low byte.  Storing
// them as C B E D L H F A means a pair is two adjacent bytes in little-endian
// order, so reading BC as a u16 is just a two-byte read (see `r16`).
//
// The cost is that the opcode's three-bit register field, which numbers them
// B C D E H L (HL) A, no longer indexes the array directly.  This table maps
// one to the other.  Index 6 is the odd one out: in the opcode it means "the
// byte HL points at", not a register at all -- `reg8_access` handles that.
const REG8_GROUP: [usize; 8] = [1, 0, 3, 2, 5, 4, 6, 7];
// Indices into reg8 for the two halves of AF: the flags and the accumulator.
const F: usize = 6;
const A: usize = 7;

// ---------------------------------------------------------------------------
// Hardware registers.
//
// The top of the address space is not memory, it is the machine's control
// panel: writing 0xFF40 turns the screen on, reading 0xFF00 tells you which
// buttons are down.  `io` is one flat array covering 0xFE00..=0xFFFF, so an
// index here is simply the address minus 0xFE00.  The names below are the ones
// every Game Boy document uses, so they are worth learning.

// 0xFF00.  Buttons.  Reads as four bits, and which four depends on two select
// bits you write first -- see `update_joyp`.  On a Super Game Boy the same
// register doubles as a serial port to the console; see `sgb_write`.
const JOYP: usize = 256;
// 0xFF03/0xFF04.  A free-running sixteen-bit counter, incremented once per
// T-cycle, that cannot be stopped.  On hardware a write to 0xFF04 zeroes the
// whole thing; here there is no handler for it, so a write lands in the high
// byte like any other register -- Blue's only `ldh [rDIV], a` is in the link
// cable handler it never reaches (`home/serial.asm`).  The game only sees the
// top byte at 0xFF04; the low byte lives at 0xFF03, which the hardware does not
// expose and which a write here would reach, for the same reason.  Blue uses it as its only source of
// randomness, which is why a tool-assisted speedrun has to control the exact
// cycle it presses a button on.
const DIV16: usize = 259;
// 0xFF0F.  Interrupt *requests*: a bit goes up when something wants attention.
// Blue only ever writes this register, never reads it.
const IF: usize = 271;
// 0xFF40.  The screen's master control.  Bit 7 turns the whole display on and
// off; the rest choose where the background and window read their tiles and
// maps from, and whether sprites and the window are drawn at all.
const LCDC: usize = 320;
// 0xFF42/0xFF43.  Scroll.  The background is a 256x256 canvas and the screen is
// a 160x144 window onto it that wraps at the edges.  Writing SCX mid-line is
// how games get a wavy-water effect, and this emulator has to place that write
// to the dot.
const SCY: usize = 322;
const SCX: usize = 323;
// 0xFF44.  The line being drawn, 0..=153.  Read-only on hardware -- SameBoy
// drops writes to it and this does not, which Blue cannot tell, because it only
// ever reads it.  Polled constantly.
const LY: usize = 324;
// 0xFF47.  The background palette: four two-bit fields saying which shade each
// of the four pixel values means.  OBP0 and OBP1, the two sprite palettes,
// follow at BGP + 1 and BGP + 2.  Rewriting these mid-frame is how Blue fades
// the screen to white without touching a single pixel of video memory.
const BGP: usize = 327;
// 0xFF4A/0xFF4B.  The window: a second, non-scrolling layer that slides in from
// the top-left corner at (WX - 7, WY).  Blue's text boxes are the window.
const WY: usize = 330;
const WX: usize = 331;
// 0xFFFF.  Interrupt *enables*, the other half of IF: an interrupt only fires
// if the same bit is up in both.
const IE: usize = 511;

// ---------------------------------------------------------------------------
// The machine.
//
// Everything the Game Boy is, in one struct.  No sub-objects, no indirection:
// if it is not in here it does not exist.  Reading this top to bottom is the
// fastest way to understand the scope of the thing -- and to notice what is
// deliberately absent (no timer, no serial port, no link cable; Blue uses
// none of them).
// ---------------------------------------------------------------------------

// The whole machine, and nothing but the machine.  It is `Clone` on purpose:
// a save state is a clone of this, and rewind is a ring of them.  That works
// only because every field is plain data -- the ROM is shared rather than
// copied, and the audio ring producer lives in the window layer, not here.
#[derive(Clone)]
struct Gb {
    // --- the cartridge ----------------------------------------------------
    // Blue is 1 MB, mapped in two halves.  The first 16 KB is always bank 0;
    // the second 16 KB is whichever bank the game last selected, and `rom1` is
    // the byte offset of that bank inside `rom`.
    rom: Arc<[u8]>,
    rom1: usize,
    // Save memory, 32 KB in four banks, living on the cartridge behind a
    // battery.  The emulator only ever touches the bytes; getting them to and
    // from `rom.sav` is the window layer's job, and `sram_dirty` is how it is
    // told there is something to write.
    extram: Vec<u8>,
    extrambank: usize,
    sram_dirty: bool,

    // --- memory -----------------------------------------------------------
    // The hardware registers, 0xFE00..=0xFFFF flattened: sprite table, control
    // panel, and the 127 bytes of fast scratch memory games keep their hottest
    // variables in.  See the register constants at the top of the file.
    io: [u8; 512],
    // Video memory: tile pixels and the two 32x32 maps that arrange them.
    // Unreachable by the processor while the video chip is drawing.
    video_ram: [u8; 8192],
    // Plain work memory.  Blue's entire game state -- your party, your bag,
    // where you are standing -- is somewhere in here.
    work_ram: [u8; 8192],

    // --- the processor ----------------------------------------------------
    // Eight-bit registers in the scrambled order REG8_GROUP explains: C B E D
    // L H F A, so that each pair reads as a little-endian u16.
    reg8: [u8; 8],
    pc: u16,
    sp: u16,
    // The master interrupt switch.  Note there is no "which interrupt" here --
    // that is IF and IE in `io`.  This is just on or off.
    ime: bool,
    // EI does not take effect until after the instruction that follows it, so
    // an interrupt pending at that moment still gets one more instruction in
    // first.  Pokemon's v-blank handler ends in EI/RET, so this lands on every
    // frame of the game.
    ei_delay: bool,
    // HALT stops the processor until an interrupt arrives.  Blue's frame loop
    // is a HALT: it does its work, then sleeps until v-blank wakes it.
    halt: bool,
    // Which machine this is pretending to be.  A Game Boy Color or Advance
    // finishes the halted machine cycle before dispatching an interrupt and a
    // original Game Boy does not -- one cycle, and it is enough to desync a
    // speedrun at frame 3714.  Only the verification harness ever sets this;
    // the window always runs as a Super Game Boy.
    agb: bool,

    // --- the video chip ---------------------------------------------------
    // The first frame after the screen is switched back on is thrown away and
    // shown as white.  Real hardware does this, and games rely on it to hide
    // whatever they were doing while the screen was off.
    blank_frame: bool,
    // Dots since the last time a frame was handed to the window.  Only used to
    // keep the refresh going at the right pace while the screen is *off*.
    since_present: u32,
    // Where we are in the current scanline, 1..=456.  This is the clock the
    // whole video chip runs on.
    ppu_dot: u16,
    // The line the chip is on, 0..=153 -- which is not always what the game
    // reads from LY.  Line 153 reports its own number for a few dots and then
    // reads as line 0 for the rest of it, a quirk real games do notice.  How
    // few depends on the model: four dots on a DMG and eight on an AGB, both
    // measured -- see the clear in `ppu_run`.
    line: u8,
    // "The window is allowed to appear this frame."  Set when the current line
    // equals WY, and then held for the rest of the frame even if the game moves
    // WY or switches the window off -- which it does, and which costs a pixel
    // if you get it wrong.  See the write handler in `mem8` and the disarm at
    // the end of line 153.
    wy_trig: bool,
    // The sprites on this line, found by the mode 2 scan: at most ten, each
    // stored as [y, x, index].  Every one of them stalls the fetcher when the
    // drawing reaches it, which is what makes mode 3 variable-length.
    n_objs: u8,
    objs: [[u8; 3]; 10],
    // The Y and X bytes the sprite scan last pulled off the bus.  Both are read
    // on the same dot; what this is for is the dot the scan *cannot* read on,
    // because a DMA has the bus.  The scan does not wait for it -- it goes on
    // matching every remaining object against the last pair it managed to get.
    bus2: [u8; 2],
    // The dot mode 3 finished on, once it has.  Zero means "still drawing".
    mode3_end: u16,
    // The line the PPU starts on when the LCD is switched back on skips the OAM
    // scan: it reports mode 0 where every other line reports mode 2.
    lcd_first: bool,
    // The LCD's own line counter, which is not `line`.  `line` is restarted from
    // 0 every tick the LCD is dark, so on a re-enable it begins a fresh frame;
    // this one keeps counting and is zeroed only when a frame ends of its own
    // accord.  After an LCD-off period the two are apart, and SameBoy drives the
    // SGB off this one -- it indexes screen_buffer by it, drops writes once it
    // reaches 144, and takes the SGB's picture when it gets there rather than at
    // LY 144 (`current_lcd_line`, Core/display.c).
    lcd_line: u8,
    // --- the pixel pipeline -----------------------------------------------
    //
    // This is the heart of the video chip and the part worth understanding.
    // Drawing a line is not "read the map, write 160 pixels".  It is two
    // things running at once:
    //
    //   the fetcher   walks the tile map, and every eight dots produces eight
    //                 pixels, which it pushes into a queue
    //   the shifter   takes one pixel off the front of that queue per dot and
    //                 puts it on the screen
    //
    // When the queue runs dry the shifter stalls and the line takes longer.
    // That is why sprites, the window and fine scrolling all lengthen mode 3:
    // each one makes the fetcher throw work away and start again.
    //
    // `pil` is the fetcher's position along the line and starts at -16 (as a
    // wrapping u8, so 240) -- those first pixels are discarded for the fine
    // part of SCX.  `lcd_x` is the pixel actually being written.  The two only
    // agree once the discard is done.
    m3: bool,
    pil: u8,
    lcd_x: u8,
    // The fetcher is a six-step state machine, two dots per step: work out the
    // map address, read the tile number, work out the pixel address, read the
    // low byte, read the high byte, then push.  Each of those is here.
    fetch_state: u8,
    cur_tile: u8,
    tile_addr: u16,
    data_addr: u16,
    tile_data: [u8; 2],
    // The background queue: eight two-bit pixels packed into a u16, head first.
    bg_fifo: u16,
    bg_size: u8,
    // The sprite queue, overlaid on top: eight four-bit items, each a colour,
    // a palette bit and a "behind the background" priority bit.
    oam_fifo: u32,
    // The window has taken over this line.  Once WX matches, whatever was in
    // the background queue is thrown away and the fetcher restarts against the
    // window map, counting its own tiles and its own lines from then on.
    wx_trig: bool,
    window_tile_x: u8,
    win_fetching: bool,
    insert_bg: bool,
    // A sprite stops the fetcher for six dots, plus however long the fetch
    // already in flight has left to run -- so the cost of a sprite depends on
    // exactly when in the fetcher's six steps it lands.  `obj_phase` tracks
    // where in that stall we are.
    in_obj: bool,
    obj_phase: u8,
    obj_tile: u8,
    obj_flags: u8,
    obj_data: [u8; 2],
    // A DMG takes a few cycles to wire up the other half of the key matrix, and
    // during that window both halves are wired at once -- though the register
    // still reads back the selection that was just written.  Gen 1 reads FF00
    // six to ten times in a row for exactly this reason.  A CGB switches at
    // once, so the movie's AGB run never sees it -- and neither does the
    // shipping player, which is an SGB: an SGB has no key matrix to rewire, and
    // the guard in `mem8` gates out both models, as SameBoy's does.  See
    // `plan.md` 8.5.
    joyp_delay: u8,
    joyp_switch: u8,
    // OAM DMA copies one byte per machine cycle rather than all 160 at once, so
    // for the 161 cycles it runs the sprite table is half old and half new --
    // which is why the routine that starts it is copied into HRAM and spins
    // there until it is done.
    dma_dest: u8,
    dma_src: u16,
    dma_acc: u8,
    // Which line of the window is next.  The window has its own counter because
    // it only advances on lines the window was actually drawn on -- hide it for
    // ten lines and it carries on where it left off.
    window_line: u8,

    // --- the clock --------------------------------------------------------
    // `cycles` is the processor's clock and `prev_cycles` is how far the video
    // chip and the sound chip have caught up to it.  The processor runs ahead,
    // and everything else is pulled forward to meet it on demand -- see
    // `ppu_run`.  Both are u16 and wrap; only their difference is ever used.
    prev_cycles: u16,
    cycles: u16,

    // --- the screen -------------------------------------------------------
    // What the video chip is drawing right now, and what the window is showing.
    // They are separate because a frame is only handed over when it is
    // finished; a half-drawn frame is never displayed.
    frame_buffer: [u32; 23040],
    screen: [u32; 23040],
    presented: bool,

    // down up left right start select b a
    keys: [bool; 8],

    apu: Apu,
    sgb: Sgb,
}

// ---------------------------------------------------------------------------
// Power-on, and the smallest helpers.
// ---------------------------------------------------------------------------

impl Gb {
    // Close enough to the state a real Game Boy is in when the boot ROM hands
    // control to the cartridge for Blue to start from.  This emulator has no
    // boot ROM -- it starts at 0x0100 with the machine already set up, which is
    // exactly where the boot ROM jumps.
    //
    // Two values here are load-bearing.  `pc: 256` is 0x0100, the cartridge
    // entry point.  `sp: 65534` is 0xFFFE, the top of the fast scratch memory,
    // where the boot ROM leaves the stack.  Everything else is zero, and a real
    // boot ROM does not leave it that way -- AF is 0x01B0, LCDC is 0x91, the
    // Nintendo logo is sitting in video memory.  It does not matter: Blue's
    // `init.asm` writes every register it reads, and every tape here replaces
    // the whole machine with a handoff taken out of SameBoy at this exact
    // instruction, so nothing measured ever runs from these values.
    // The cartridge comes in behind an `Into` so that a reset can hand back
    // the `Arc` it already has rather than copying a megabyte twice to build an
    // identical one.
    fn new(rom: impl Into<Arc<[u8]>>, extram: Vec<u8>) -> Gb {
        let mut rom: Arc<[u8]> = rom.into();
        // The bank register masks the bank number with `rom.len() - 1`, and
        // every read past that indexes without checking, so the cartridge has
        // to be a power of two of at least two banks or the mask is not a mask.
        // A real cartridge always is.  A file that is not a cartridge at all is
        // not, and that used to be an index-out-of-bounds panic on the first
        // instruction rather than a machine quietly running nonsense.  Pad with
        // 0xFF, which is what an unpopulated ROM chip reads as.
        if rom.len() < 0x8000 || !rom.len().is_power_of_two() {
            let mut padded = vec![0xFF; rom.len().next_power_of_two().max(0x8000)];
            padded[..rom.len()].copy_from_slice(&rom);
            rom = padded.into();
        }
        Gb {
            rom,
            rom1: 0,
            extram,
            extrambank: 0,
            sram_dirty: false,
            io: [0; 512],
            video_ram: [0; 8192],
            work_ram: [0; 8192],
            reg8: [0; 8],
            pc: 256,
            sp: 65534,
            ime: false,
            ei_delay: false,
            halt: false,
            agb: false,
            blank_frame: false,
            since_present: 0,
            ppu_dot: LCD_START_DOT,
            line: 0,
            wy_trig: false,
            n_objs: 0,
            objs: [[0; 3]; 10],
            bus2: [0; 2],
            mode3_end: 0,
            lcd_first: false,
            lcd_line: 0,
            m3: false,
            pil: 240,
            lcd_x: 0,
            fetch_state: 0,
            cur_tile: 0,
            tile_addr: 0,
            data_addr: 0,
            tile_data: [0; 2],
            bg_fifo: 0,
            bg_size: 0,
            oam_fifo: 0,
            wx_trig: false,
            window_tile_x: 0,
            win_fetching: false,
            insert_bg: false,
            in_obj: false,
            obj_phase: 0,
            obj_tile: 0,
            obj_flags: 0,
            obj_data: [0; 2],
            joyp_delay: 0,
            joyp_switch: 0,
            dma_dest: 0xA1,
            dma_src: 0,
            dma_acc: 0,
            window_line: 255,
            prev_cycles: 0,
            cycles: 0,
            frame_buffer: [0; 23040],
            screen: [0; 23040],
            presented: false,
            keys: [false; 8],
            apu: Apu::default(),
            sgb: Sgb::new(),
        }
    }

    // One memory cycle: four ticks of the master clock.  Every instruction is
    // built out of these, and calling it is how the processor spends time.
    // Note that nothing else advances here -- the video and sound chips are
    // pulled forward later, when someone needs them to be current.
    fn tick(&mut self) {
        self.cycles = self.cycles.wrapping_add(4);
    }

    // DIV, the free-running counter, is sixteen bits spread over two bytes of
    // `io`; the game can only see the top one.  These two get at the whole
    // thing, which the sound chip needs -- its timing is driven by a bit
    // *inside* DIV, so writing DIV can make a note tick early.
    fn div(&self) -> u16 {
        u16::from_le_bytes([self.io[DIV16], self.io[DIV16 + 1]])
    }

    fn set_div(&mut self, v: u16) {
        [self.io[DIV16], self.io[DIV16 + 1]] = v.to_le_bytes();
    }

    // A read with no side effects at all -- no clock, no PPU catch-up.  OAM DMA
    // reads this way because it runs beside the CPU rather than through it.
    fn peek(&self, addr: u16) -> u8 {
        let a = addr as usize;
        match addr >> 13 {
            0 | 1 => self.rom[a],
            2 | 3 => self.rom[self.rom1 + (a & 16383)],
            4 => self.video_ram[a & 8191],
            5 => self.extram[self.extrambank + (a & 8191)],
            7 if addr >= 0xFE00 => self.io[a & 511],
            _ => self.work_ram[a & 8191],
        }
    }

    // What the status register's two mode bits read right now.
    //
    // In the clean version of the story a line goes mode 2, mode 3, mode 0, and
    // v-blank lines are mode 1.  In reality every one of those boundaries has an
    // exception, and this function is almost entirely exceptions.  Blue polls
    // this register in a tight loop to find h-blank -- that is how the wavy
    // water effect knows when it is safe to write SCX -- so every one of them
    // is reachable.
    fn stat_mode(&self) -> u8 {
        if self.io[LCDC] & 128 == 0 {
            // A dark panel reports mode 0, whatever the counters say
            0
        } else if self.line > 144 || (self.line == 144 && self.ppu_dot >= VBLANK_DOT) {
            1
        } else if self.agb && self.line == 0 && self.ppu_dot < MODE2_DOT {
            // Line 0 is the one line a CGB-family part does not clear the mode
            // bits on, so v-blank's mode 1 stands until the OAM scan replaces it
            // with mode 2.  A DMG clears them and reads 0 here.
            1
        } else if self.ppu_dot < MODE2_DOT
            || self.line > 143
            // The line the LCD came back on has no OAM scan: it reports mode 0
            // where every other line reports mode 2, and holds it one dot into
            // the slot mode 3 would have taken.
            || (self.lcd_first && self.ppu_dot <= MODE3_DOT)
        {
            0
        } else if self.ppu_dot < MODE3_DOT {
            // OAM belongs to the DMA while one is running, so the PPU is not
            // scanning it and the mode-2 flag reads back as 0.  Only mode 2 is
            // masked: modes 1 and 3 read normally through a DMA.  Blue starts a
            // DMA every frame from HRAM, so this is live on every one.
            if self.dma_dest != 0xA1 { 0 } else { 2 }
        } else if self.mode3_end == 0 || self.ppu_dot < self.mode3_end {
            3
        } else {
            0
        }
    }

    // Whether the PPU is holding the VRAM bus against the CPU.  Close to
    // stat_mode() == 3 and deliberately not written in terms of it: STAT is a
    // register with its own quirks -- it reads 0 through an OAM DMA and on the
    // line the LCD came back on -- while this is about who owns the bus, and
    // the two only happen to coincide.
    fn vram_locked(&self) -> bool {
        self.io[LCDC] & 128 != 0
            && self.line <= 143
            && self.ppu_dot >= VRAM_LOCK_DOT
            && (self.mode3_end == 0 || self.ppu_dot < self.mode3_end)
    }

    // The buttons.
    //
    // There are eight, and only four bits to read them through, so they are
    // wired as a two-by-four matrix: you write two select bits to say which
    // half you want, then read the four buttons of that half.  Note the sense
    // is inverted -- a *zero* bit means pressed.
    //
    // The subtlety is that the low nibble is not computed when the processor
    // reads it.  The matrix is wired to the register continuously, so a bit
    // falling from 1 to 0 -- a key going down, or a line becoming selected over
    // a key already held -- raises the joypad interrupt at that instant.  Blue
    // never enables that interrupt, but the flag still goes up, and the flag is
    // compared against SameBoy, so it has to be right anyway.
    fn update_joyp(&mut self) {
        let prev = self.io[JOYP] & 15;
        let k = self.keys.map(|k| k as u8);
        let mut v = self.io[JOYP] & 0xF0;
        match (self.io[JOYP] >> 4) & 3 {
            // Neither line is wired: everything reads as released -- except
            // on an SGB that has been asked for more than one controller, where
            // the low nibble carries the player index instead.  That is the only
            // thing CheckSGB looks at.
            3 => v |= if self.sgb.players > 1 { 0x0F - self.sgb.player } else { 0x0F },
            2 => {
                for i in 0..4 {
                    v |= (1 - k[3 - i]) << i;
                }
                // Two opposing directions cannot be closed at once on real
                // hardware, and games break when they are.
                if v & 1 == 0 {
                    v |= 2;
                }
                if v & 4 == 0 {
                    v |= 8;
                }
            }
            1 => {
                for i in 0..4 {
                    v |= (1 - k[7 - i]) << i;
                }
            }
            _ => {
                for i in 0..4 {
                    v |= (1 - (k[3 - i] | k[7 - i])) << i;
                }
            }
        }
        if prev & !(v & 15) != 0 {
            self.io[IF] |= 0x10;
        }
        self.io[JOYP] = v | 0xC0;
    }

    fn set_keys(&mut self, keys: [bool; 8]) {
        self.keys = keys;
        self.update_joyp();
    }

    // Read a register pair as one sixteen-bit value.  This is the whole payoff
    // of the scrambled REG8_GROUP layout: because the pairs are stored in
    // little-endian order, "read BC" is a two-byte read at a fixed offset, not
    // a shift-and-or.  i is 0=BC 1=DE 2=HL 3=AF.
    fn r16(&self, i: usize) -> u16 {
        u16::from_le_bytes([self.reg8[2 * i], self.reg8[2 * i + 1]])
    }

    fn set_r16(&mut self, i: usize, v: u16) {
        [self.reg8[2 * i], self.reg8[2 * i + 1]] = v.to_le_bytes();
    }

    fn hl(&self) -> u16 {
        self.r16(2)
    }

    fn set_hl(&mut self, v: u16) {
        self.set_r16(2, v)
    }

    // Instructions that take a sixteen-bit register name encode it in two bits,
    // but two different families of instruction decode those bits differently.
    // Arithmetic and loads mean BC DE HL SP; push and pop mean BC DE HL AF.
    // These two functions are those two decodings, and having them named keeps
    // the giant opcode match in `step` readable.

    // BC DE HL SP
    fn group1(&self, i: usize) -> u16 {
        if i == 3 { self.sp } else { self.r16(i) }
    }

    fn set_group1(&mut self, i: usize, v: u16) {
        if i == 3 { self.sp = v } else { self.set_r16(i, v) }
    }

    // BC DE HL HL -- used by the load-and-increment/decrement family, where the
    // two high encodings both mean HL (one post-increments, one post-decrements).
    fn group2(&self, i: usize) -> u16 {
        self.r16(if i == 3 { 2 } else { i })
    }

    // Hand a finished frame to the screen.
    //
    // `incomplete` marks a refresh that is not a drawn frame: the one that keeps
    // the cadence going while the screen is off, and the one forced out when it
    // comes back on after a long gap.  Both are real refreshes as far as the
    // display is concerned -- the screen still has to be fed -- but neither
    // carries new picture, and the Super Game Boy uses that distinction to
    // decide whether to take a new snapshot.  SameBoy draws the same line, with
    // the same consequence, under the names GB_VBLANK_TYPE_LCD_OFF and
    // _ARTIFICIAL.
    fn present(&mut self, incomplete: bool) {
        // PG_VBLOG, the other half of the tester's SB_VBLOG: one line per
        // refresh, so the two emulators' ideas of what a frame is can be laid
        // side by side.  They still do not agree one for one -- SameBoy emits a
        // v-blank callback for periods this does not present in at all -- but
        // the ones that carry a picture do, which is what plan.md 8.5's frame
        // 271 turned on.
        static VBLOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if Self::traced("PG_VBLOG", &VBLOG) {
            eprintln!("VB line={} dot={} lcdc={:02x} blank={} incomplete={}",
                self.line, self.ppu_dot, self.io[LCDC], self.blank_frame as u8,
                incomplete as u8);
        }
        // A DMG's panel is only driven while the LCD is on, and the PPU throws
        // the first frame away after it is switched back on.  Both show as a
        // blank white screen rather than as whatever was drawn last.
        if self.blank_frame || self.io[LCDC] & 128 == 0 {
            self.frame_buffer = [0xffffffff; 23040];
            // The SGB's own screen is deliberately not blanked with it.  A DMG
            // panel goes white because nothing is driving it; the SGB is a
            // separate framebuffer on the other side of the link, and it holds
            // whatever the PPU last handed over.  SameBoy guards this whole
            // branch with !GB_is_sgb for the same reason.
        }
        self.screen = self.frame_buffer;
        if self.sgb.on {
            self.sgb_present(incomplete);
        }
        self.presented = true;
        self.since_present = 0;
    }
}

// ---------------------------------------------------------------------------
// The bus.
//
// One function for every read and every write the processor makes.  Reads and
// writes share it because on this machine they are the same operation with a
// direction bit -- and because much of the interesting behaviour (the video
// chip holding the bus, a register that reads back differently from what was
// written) applies to both.
//
// The memory map, by the top three bits of the address:
//
//   0x0000  cartridge bank 0        fixed
//   0x2000  cartridge bank 0        writes here pick the bank for 0x4000
//   0x4000  cartridge bank N        switchable; writes pick the save-RAM bank
//   0x6000  cartridge bank N        switchable; writes here are ignored
//   0x8000  video memory            unreachable while the chip is drawing
//   0xA000  save memory             on the cartridge, battery-backed
//   0xC000  work memory
//   0xE000  work memory again       a mirror, and games do use it
//   0xFE00  sprite table, registers, fast scratch
//
// Note the cartridge's "write" ranges are not writable memory at all -- the
// cartridge has no RAM there.  Writing to them is how you talk to the chip on
// the cartridge that does the bank switching.  Two of the four registers an
// MBC3 has are not implemented: 0x0000 enables and disables the save RAM, which
// is simply always enabled here, and 0x6000 latches the real-time clock, which
// this cartridge has and Blue never reads.  Both are in `plan.md` 9.
// ---------------------------------------------------------------------------

impl Gb {
    fn mem8(&mut self, addr: u16, val: u8, write: bool) -> u8 {
        // Every access costs one memory cycle, and it is spent first, before the
        // access is decoded.  Note what this does *not* do: `tick` moves the
        // clock, not the video chip.  Only the 0xFE00-and-up arm below pulls the
        // chip forward, so a video-memory access is decided against the dot the
        // last catch-up left -- the end of the previous instruction.  That lag
        // is what `VRAM_LOCK_DOT` was fitted around; see the constant.
        self.tick();
        let a = addr as usize;
        match addr >> 13 {
            0 | 1 => {
                if write && addr >> 13 == 1 {
                    // MBC3 keeps seven bits of bank number and remaps only 0 to
                    // 1.  Blue's board has 64 banks, so the top line is not
                    // wired and a write of 64 selects bank 0 rather than
                    // running off the end of the cartridge.  Normal play never
                    // writes above 63; the game's own arbitrary-code glitches
                    // do, and on hardware they wrap.
                    let bank = (if val & 0x7F != 0 { val & 0x7F } else { 1 }) as usize;
                    self.rom1 = (bank & ((self.rom.len() - 1) >> 14)) << 14;
                }
                self.rom[a]
            }

            2 | 3 => {
                // Blue's 32K of save RAM is four banks, so only two of the bank
                // register's lines are wired to it.  The game writes values like
                // 40 and 136 through this range on its way past, and every one of
                // them selects bank 0, exactly as it does on the cartridge.
                if write && addr >> 13 == 2 {
                    self.extrambank = (val as usize & 3) << 13;
                }
                self.rom[self.rom1 + (a & 16383)]
            }

            4 => {
                let a = a & 8191;
                // Mode 3 belongs to the PPU: it holds the VRAM bus for the whole
                // of it, so a write from the CPU is dropped and a read comes
                // back as 0xFF.  Blue's DMG path only ever touches VRAM in
                // v-blank, which is why no tape here needed this for so long;
                // the SGB path clears tiles with the LCD still drawing.
                //
                // Only the CPU is blocked.  The fetcher reads through vram()
                // and the OAM DMA through peek(), and neither is on this bus.
                if self.vram_locked() {
                    0xFF
                } else {
                    if write {
                        self.video_ram[a] = val;
                    }
                    self.video_ram[a]
                }
            }

            5 => {
                let a = self.extrambank + (a & 8191);
                if write {
                    self.extram[a] = val;
                    self.sram_dirty = true;
                }
                self.extram[a]
            }

            // 0xFE00 and up: the sprite table, the control panel, and the fast
            // scratch memory.  This is where an access stops being memory and
            // starts being a conversation with the hardware, so it is by far the
            // longest arm of the match.
            7 if addr >= 0xFE00 => {
                // The access lands on *this* memory cycle, so drag the video
                // chip up to just before it.  A read then sees exactly that
                // moment, and the remaining three cycles run with whatever the
                // write left behind.  Getting this catch-up wrong by one dot is
                // the single most common way to break this emulator.
                self.ppu_run(self.cycles.wrapping_sub(4));

                // The sound chip owns 0xFF10..=0xFF3F outright.
                if (0xFF10..=0xFF3F).contains(&addr) {
                    if write {
                        self.apu_write(addr, val);
                    }
                    return self.apu_read(addr);
                }

                if write {
                    // 0xFF46 starts a sprite-table DMA: 160 bytes copied from
                    // anywhere in memory into the sprite table.  It is not
                    // instant -- one idle cycle, then a byte per memory cycle,
                    // 161 in all -- and while it runs the processor cannot
                    // usefully touch most of memory.  That is why every Game Boy
                    // game copies a tiny wait loop into fast scratch memory and
                    // spins there.  0xA1 in dma_dest means "not running".
                    if addr == 0xFF46 {
                        self.dma_dest = 0xFF;
                        self.dma_src = (val as u16) << 8;
                        self.dma_acc = 0;
                    }
                    if addr == 0xFF40 && val & 128 != 0 && self.io[LCDC] & 128 == 0 {
                        // Switching the LCD back on: the panel stays blank for the
                        // first frame the PPU draws.  If the off period ran past a
                        // frame boundary the screen owes one blank frame first.
                        if self.since_present > 10 * 456 {
                            self.present(true);
                        }
                        self.blank_frame = true;
                        self.lcd_first = true;
                    }
                    if (0xFF47..=0xFF49).contains(&addr) && !self.agb {
                        // A DMG performs a palette write twice: once with the old
                        // and new values OR'd together, and a dot later with the
                        // new value alone.  One pixel is therefore drawn through a
                        // palette that was never written, and in Blue's fades that
                        // pixel is visible: 0x90 then 0x40 puts a 0xd0 pixel on the
                        // screen.  An SGB does not do it -- its three palette
                        // registers are plain late writes -- and a CGB writes once,
                        // a dot earlier.  (`dmg_conflict_map` against
                        // `sgb_conflict_map`, Core/sm83_cpu.c.)
                        if !self.sgb.on {
                            self.io[a & 511] |= val;
                        }
                        self.ppu_run(self.cycles.wrapping_sub(3));
                    }
                    // Writing the button register does two jobs at once.  On a
                    // Super Game Boy the two select bits are also the serial
                    // line to the console, so every write is a bit of a packet
                    // -- that is `sgb_write`.  And on a real Game Boy the matrix
                    // takes a few cycles to rewire when the selection changes,
                    // during which *both* halves are wired at once and a read
                    // sees buttons from both.  Gen 1 reads this register six to
                    // ten times in a row precisely because of that.
                    if addr == 0xFF00 {
                        if self.sgb.on {
                            self.sgb_write(val);
                        }
                        if (self.io[JOYP] ^ val) & 0x30 != 0 {
                            // Only a DMG has the matrix to rewire.  A Game Boy
                            // Color switches instantly, so the speedrun's AGB
                            // run never sees any of this -- and on a Super Game
                            // Boy the lines are not a matrix at all: the console
                            // drives them digitally through the ICD2, so there
                            // is nothing to settle.  SameBoy gates the same two
                            // models out (`!GB_is_cgb && !GB_is_sgb` in
                            // `Core/memory.c`), and until this matched it, the
                            // first of Blue's ten reads of FF00 came back with
                            // both halves of the matrix wired together on an SGB
                            // where SameBoy had already settled -- fifteen
                            // instructions out of 33.6 million, every one of
                            // them a value the game reads again and throws away,
                            // and invisible to every frame hash.
                            if !self.agb && !self.sgb.on {
                                if self.joyp_delay != 0 {
                                    self.io[JOYP] = (self.joyp_switch & 0xF0) | (self.io[JOYP] & 0x0F);
                                }
                                self.joyp_switch = val;
                                let i = ((self.io[JOYP] >> 4) & 3) | ((val >> 4) & 3) << 2;
                                // measured on hardware: how long depends on
                                // which line is being left and which taken
                                let d = match i {
                                    4 | 6 | 12 | 14 => 24,
                                    8 | 9 | 13 => 12,
                                    _ => 0,
                                };
                                self.joyp_delay = self.joyp_delay.max(d);
                            }
                            let v = if self.joyp_delay != 0 { val & self.io[JOYP] } else { val };
                            self.io[JOYP] = (v & 0xF0) | (self.io[JOYP] & 0x0F);
                            self.update_joyp();
                        }
                        return self.io[JOYP];
                    }
                    // WX is one of the registers the CPU wins outright when it
                    // writes into a cycle the LCD is reading: the CPU's value
                    // lands, and it lands three dots later than any other write.
                    if addr == 0xFF4B && self.agb {
                        self.ppu_run(self.cycles.wrapping_sub(1));
                    }
                    self.io[a & 511] = val;
                    // A write to LCDC or WY makes the LCD compare WY against the
                    // line again, on top of the comparison every line makes at
                    // its OAM scan.  It is how the window can be armed by a line
                    // the scan has already passed -- and, because the flag then
                    // survives the window being switched off, how a frame that
                    // draws no window at all can still be changed by one.
                    if (addr == 0xFF40 || addr == 0xFF4A)
                        && self.io[LCDC] & 128 != 0
                        && self.io[LCDC] & 32 != 0
                        && self.line == self.io[WY]
                    {
                        self.wy_trig = true;
                    }
                }

                if addr == 0xFF00 {
                    // Mid-switch the matrix reads as if both lines were wired,
                    // but the two select bits already read back as written.
                    if self.joyp_delay != 0 {
                        return (self.io[JOYP] & !0x30) | (self.joyp_switch & 0x30);
                    }
                    return self.io[JOYP];
                }
                // 0xFF41 is the status register, and only its mode bits come
                // back: the coincidence flag, the four interrupt enables and
                // the always-set bit 7 are not modelled and read as zero.  The
                // game's one read of it is `ldh a, [rSTAT] / and $3`.
                if addr == 0xFF41 {
                    return self.stat_mode();
                }
                self.io[a & 511]
            }

            _ => {
                // E000-FDFF is wired to the same 8K as C000-DFFF; the top
                // address line is not connected.
                let a = a & 8191;
                if write {
                    self.work_ram[a] = val;
                }
                self.work_ram[a]
            }
        }
    }

    // -------------------------------------------------------------------------
    // CPU odds and ends.  Everything here is in service of `step`, the big
    // opcode match further down.
    // -------------------------------------------------------------------------

    // F holds four flags in its top four bits and always-zero in its low four:
    //
    //     bit 7  Z  the result was zero
    //     bit 6  N  the last operation was a subtraction
    //     bit 5  H  a carry happened out of bit 3 (the "half" carry)
    //     bit 4  C  a carry happened out of bit 7
    //
    // `mask` says which of the old flags to keep -- an instruction that only
    // touches Z passes a mask with the other three bits set.  `nz` is inverted
    // (it is "not zero") because that is how every caller already has it.
    fn set_flags(&mut self, mask: u8, nz: bool, n: bool, h: bool, c: bool) {
        self.reg8[F] = self.reg8[F] & mask
            | (!nz as u8) << 7
            | (n as u8) << 6
            | (h as u8) << 5
            | (c as u8) << 4;
    }

    // The Game Boy is little-endian and has an 8-bit bus, so a 16-bit read is
    // two 8-bit reads, low byte first.  Each one costs a machine cycle -- that
    // is `mem8`'s job, not ours.
    fn read16(&mut self, addr: u16) -> u16 {
        let lo = self.mem8(addr, 0, false);
        let hi = self.mem8(addr.wrapping_add(1), 0, false);
        (hi as u16) << 8 | lo as u16
    }

    // Read the byte under PC and step past it.  Opcodes and their immediate
    // operands all come through here.
    fn fetch8(&mut self) -> u8 {
        let v = self.mem8(self.pc, 0, false);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn fetch16(&mut self) -> u16 {
        let v = self.read16(self.pc);
        self.pc = self.pc.wrapping_add(2);
        v
    }

    // The stack grows downwards, so a pop reads then adds.
    fn pop16(&mut self) -> u16 {
        let v = self.read16(self.sp);
        self.sp = self.sp.wrapping_add(2);
        v
    }

    // ...and a push subtracts then writes, high byte first.  The extra `tick`
    // is real: a push takes four machine cycles, one more than its two writes
    // and its opcode fetch account for.
    fn push(&mut self, val: u16) {
        self.sp = self.sp.wrapping_sub(1);
        self.mem8(self.sp, (val >> 8) as u8, true);
        self.sp = self.sp.wrapping_sub(1);
        self.mem8(self.sp, val as u8, true);
        self.tick();
    }

    // Most opcodes encode their operand register in three bits, in the order
    // B C D E H L (HL) A -- where slot 6 is not a register at all but "the byte
    // that HL points at".  This routes those three bits to a register or to
    // memory, for a read or a write, so the opcode table does not have to.
    fn reg8_access(&mut self, val: u8, write: bool, o: u8) -> u8 {
        let o = (o & 7) as usize;
        if o == 6 {
            self.mem8(self.hl(), val, write)
        } else if write {
            self.reg8[REG8_GROUP[o]] = val;
            val
        } else {
            self.reg8[REG8_GROUP[o]]
        }
    }

    // condition field of a jump: NZ Z NC C, or unconditional for `always`
    fn cond(&self, opcode: u8, always: u8) -> bool {
        let r = ((opcode >> 3) & 3) as usize;
        opcode == always || (self.reg8[F] & F_MASK[r] == 0) ^ (r & 1 == 1)
    }


    // -------------------------------------------------------------------------
    // The picture processing unit.
    //
    // The PPU draws one pixel per dot, left to right, and it does not have a
    // frame buffer to draw from -- it builds each line as it goes, out of two
    // parallel machines:
    //
    //   the *fetcher*, which walks the background/window tile map eight pixels
    //   at a time.  Six steps, two dots each: work out the tile map address,
    //   read the tile number, work out the low bitplane's address, read it, the
    //   same for the high bitplane, then push all eight pixels into a queue.
    //   If the queue is not empty the push simply retries next dot -- that is
    //   the whole of the fetcher's flow control.
    //
    //   the *queue* (the FIFO), which the panel drains one pixel per dot.  When
    //   an object overlaps the current pixel the fetcher is *interrupted*:
    //   whatever it was doing is abandoned, the object's row is fetched, its
    //   pixels are painted underneath the ones already queued, and only then
    //   does the background fetch start again.  Every one of those interruptions
    //   costs dots, which is why a line is not a fixed length and why mode 3
    //   ends at a different dot on almost every line.
    //
    // Two things routinely surprise people reading this the first time:
    //
    //   the first `SCX & 7` pixels of every line are fetched and then thrown
    //   away, which is how fine horizontal scrolling works at all; and
    //
    //   the window is not drawn over the background, it *replaces* it -- the
    //   fetcher is reset and restarted at the window's tile map, and the
    //   background does not come back for the rest of the line.
    // -------------------------------------------------------------------------

    // The 8 KiB of video RAM, addressed from its own base rather than from
    // 0x8000.  Everything the PPU fetches for itself comes through here, and
    // none of it is ever blocked -- only the CPU's accesses are, in `mem8`.
    fn vram(&self, a: u16) -> u8 {
        self.video_ram[a as usize & 8191]
    }

    // The row the fetcher is on: the window keeps its own line counter, which
    // only moves on the lines the window actually took over.
    fn fetcher_y(&self) -> u8 {
        if self.wx_trig { self.window_line } else { self.line.wrapping_add(self.io[SCY]) }
    }

    // Tiles live in one of two overlapping windows of VRAM, chosen by LCDC bit
    // 4: either 0x0000 upwards with an unsigned tile number, or 0x1000 with a
    // signed one, so the two halves of the middle block are shared.
    fn tile_base(&self) -> u16 {
        if self.io[LCDC] & 16 != 0 {
            self.cur_tile as u16 * 16
        } else {
            (self.cur_tile as i8 as i32 * 16 + 0x1000) as u16
        }
    }

    // One dot of the background fetcher.  Six of them make a tile: three pairs
    // of address-then-read, for the tile number and the two bitplanes of its
    // row.  Then a seventh state that waits, however many dots it takes, for
    // the queue to drain before it can hand over the eight pixels.
    fn fetch_step(&mut self) {
        match self.fetch_state {
            // Step 0: where in the tile map does this tile live?
            0 => {
                let lcdc = self.io[LCDC];
                // Turning the window off mid-line un-arms it immediately.
                if lcdc & 32 == 0 {
                    self.wx_trig = false;
                }
                let map: u16 = if (lcdc & 8 != 0 && !self.wx_trig)
                    || (lcdc & 64 != 0 && self.wx_trig) { 0x1C00 } else { 0x1800 };
                let y = self.fetcher_y();
                let x = if self.wx_trig {
                    self.window_tile_x
                // The very first fetch of a line -- the one whose pixels are
                // about to be discarded -- uses SCX directly.
                } else if self.pil.wrapping_add(16) < 8 {
                    self.io[SCX] >> 3
                } else {
                    // A CGB reads the tile one pixel earlier than a DMG does,
                    // except while an object fetch has the bus.
                    let back = (self.agb && !self.in_obj) as u16;
                    (((self.io[SCX] as u16 + self.pil as u16 + 8 - back) / 8) & 31) as u8
                };
                self.tile_addr = map + x as u16 + (y as u16 / 8) * 32;
                self.fetch_state = 1;
            }
            // Step 1: read the tile number.
            1 => {
                self.cur_tile = self.vram(self.tile_addr);
                self.fetch_state = 2;
            }
            // Steps 2-5: address and read the two bitplanes of that tile's row.
            // A tile is 8x8 two-bit pixels stored as two bytes per row, one bit
            // of each pixel in each byte.
            2 => {
                let y = self.fetcher_y();
                self.data_addr = self.tile_base() + (y & 7) as u16 * 2;
                self.fetch_state = 3;
            }
            3 => {
                self.tile_data[0] = self.vram(self.data_addr);
                self.fetch_state = 4;
            }
            4 => {
                let y = self.fetcher_y();
                self.data_addr = self.tile_base() + (y & 7) as u16 * 2 + 1;
                self.fetch_state = 5;
            }
            5 => {
                self.tile_data[1] = self.vram(self.data_addr);
                if self.wx_trig {
                    self.window_tile_x = (self.window_tile_x + 1) & 31;
                }
                self.fetch_push();
            }
            _ => self.fetch_push(),
        }
    }

    // Hand the eight fetched pixels to the queue -- but only if it is empty.
    // If it is not, the fetcher parks in state 6 and tries again next dot.
    fn fetch_push(&mut self) {
        self.fetch_state = 6;
        if self.bg_size != 0 {
            return;
        }
        // A DMG that has armed the window and then switched it off again pushes
        // one blank pixel instead of the row, once, where the window would have
        // started.  A CGB does not.
        if !self.agb && self.wy_trig && self.io[LCDC] & 32 == 0 {
            let mut logical = self.pil.wrapping_add(7);
            if logical > 167 {
                logical = 0;
            }
            if self.io[WX] == logical {
                self.bg_fifo = 0;
                self.bg_size = 1;
                return;
            }
        }
        // Interleave the two bitplanes into eight 2-bit pixels, leftmost in the
        // high bits, so draining the queue is a shift.
        let (lo, hi) = (self.tile_data[0] as u16, self.tile_data[1] as u16);
        let mut f = 0u16;
        for k in 0..8 {
            let px = (lo >> (7 - k)) & 1 | ((hi >> (7 - k)) & 1) << 1;
            f |= px << (14 - 2 * k);
        }
        self.bg_fifo = f;
        self.bg_size = 8;
        self.fetch_state = 0;
    }

    // Where along the line an object has to sit to be fetched now.  Everything
    // still inside the discarded pixels counts as x = 0.
    fn x_match(&self) -> u8 {
        let r = self.pil.wrapping_add(8);
        if r > 0xF0 { 0 } else { r }
    }

    // Which row of the object's tile this scanline wants, accounting for a
    // vertical flip.  Objects here are always 8x8 -- Blue never uses 8x16.
    fn obj_line_addr(&self) -> u16 {
        let mut ty = self.line.wrapping_sub(self.objs[self.n_objs as usize - 1][0]) & 7;
        if self.obj_flags & 64 != 0 {
            ty ^= 7;
        }
        self.obj_tile as u16 * 16 + ty as u16 * 2
    }

    // The object's eight pixels go under whatever is already in the FIFO: the
    // first object fetched on a given pixel wins it, which on a DMG is the one
    // with the lowest X and then the lowest OAM index.
    fn overlay_object(&mut self) {
        let flip = self.obj_flags & 32 != 0;
        let pal = (self.obj_flags >> 4) & 1;
        let prio = (self.obj_flags >> 7) & 1;
        for k in 0..8u32 {
            let b = if flip { k } else { 7 - k };
            let px = (self.obj_data[0] >> b) & 1 | ((self.obj_data[1] >> b) & 1) << 1;
            if px == 0 {
                continue;
            }
            let sh = 28 - 4 * k;
            if (self.oam_fifo >> sh) & 3 == 0 {
                self.oam_fifo = (self.oam_fifo & !(0xF << sh))
                    | ((px | pal << 2 | prio << 3) as u32) << sh;
            }
        }
    }

    // One dot's worth of panel: take a pixel off the background queue, take one
    // off the object queue, decide which of them wins, run it through a palette
    // and put it on the screen.  Called once per dot of mode 3; it can also
    // decline to do anything, which is how mode 3 stretches.
    fn render_pixel(&mut self) {
        let lcdc = self.io[LCDC];
        // Nothing moves at all while an object at x = 0 is still pending.
        if self.n_objs != 0 && (lcdc & 2 != 0 || self.agb)
            && self.objs[self.n_objs as usize - 1][1] == 0 {
            return;
        }
        // An empty background queue stalls the panel too -- the fetcher gets the
        // dot instead.
        if self.bg_size == 0 {
            return;
        }
        let bg = if self.insert_bg {
            self.insert_bg = false;
            0
        } else {
            let p = (self.bg_fifo >> 14) as u8 & 3;
            self.bg_fifo <<= 2;
            self.bg_size -= 1;
            p
        };
        // The object queue is four bits per pixel: two of colour, one of palette
        // and one of "background wins over me".
        let it = (self.oam_fifo >> 28) as u8;
        self.oam_fifo <<= 4;
        let mut draw_obj = false;
        let mut bg_prio = false;
        if it & 3 != 0 && lcdc & 2 != 0 {
            draw_obj = true;
            bg_prio = it & 8 != 0;
        }

        // The pixels the fractional scroll throws away.  Which of them goes is
        // decided here rather than by a counter, because the window restarting
        // mid-line can move where the boundary falls.
        // This runs only for pil in 240..=247 -- the eight discardable pixels.
        if self.pil.wrapping_add(16) < 8 {
            if self.pil & 7 == self.io[SCX] & 7
                || (self.win_fetching && self.pil & 7 == 6 && self.io[SCX] & 7 == 7)
            {
                self.pil = 248;
            } else if self.pil == 247 {
                self.pil = 240;
                return;
            }
        }
        self.win_fetching = false;
        if self.pil >= 160 {
            self.pil = self.pil.wrapping_add(1);
            return;
        }

        // LCDC bit 0 blanks the background entirely (Blue uses this for menus
        // and transitions), and an object marked low-priority loses to any
        // background pixel that is not colour 0.
        let mut colour = if lcdc & 1 != 0 { bg } else { 0 };
        if colour != 0 && bg_prio {
            draw_obj = false;
        }
        let pidx = if draw_obj { 1 + ((it >> 2) & 1) as usize } else { 0 };
        if draw_obj {
            colour = it & 3;
        }
        // `pidx` picks the register -- BGP, OBP0 or OBP1 -- but only two ramps
        // exist, and both object palettes take the sprite one.  SameBoy fills
        // object_palettes_rgb[0..3] and [4..7] with the same four object
        // colours and indexes palette * 4 + pixel; folding OBP1 back onto the
        // background ramp, as `+ pidx * 4 & 7` did, drew every ledge, Cut and
        // heal sprite in the background's colours.
        let shade = (self.io[BGP + pidx] >> (2 * colour)) as usize % 4;
        let i = self.line as usize * 160 + self.lcd_x as usize;
        self.frame_buffer[i] = PALETTE[shade + if pidx == 0 { 0 } else { 4 }];
        // The SGB colours by the shade the DMG palette resolved to, not by the
        // raw pixel, and it does not care which of the two ramps drew it.  It
        // is placed by the LCD's line rather than by LY, and a line past the
        // hundred and forty-fourth is simply not sent.
        if self.sgb.on && self.lcd_line < 144 {
            self.sgb.shade[self.lcd_line as usize * 160 + self.lcd_x as usize] = shade as u8;
        }
        static PXW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if self.sgb.on && self.line != self.lcd_line && Self::traced("PG_PXW", &PXW) {
            eprintln!("X line={} lcdline={} x={} v={}", self.line, self.lcd_line, self.lcd_x,
                if self.lcd_line < 144 { shade as i32 } else { -1 });
        }
        self.pil = self.pil.wrapping_add(1);
        self.lcd_x += 1;
    }

    // Mode 3 begins: reset both queues and the fetcher and start drawing.
    fn m3_start(&mut self) {
        // -16 as a u8: the fetcher starts two tiles before the first pixel.
        // m3_end leaves it here already, but a line the LCD was switched off
        // in the middle of never reached m3_end.
        self.pil = 240;
        self.bg_fifo = 0;
        self.oam_fifo = 0;
        self.bg_size = 8;
        self.lcd_x = 0;
        self.fetch_state = 0;
        self.obj_phase = 0;
        self.in_obj = false;
        self.insert_bg = false;
        self.m3 = true;
    }

    // One dot of the object fetch: it holds the bus for six dots, and before
    // those it waits for the background fetch already in flight to reach its
    // last read.
    fn obj_dot(&mut self) {
        if self.obj_phase == 1 {
            if self.fetch_state < 5 || self.bg_size == 0 {
                self.fetch_step();
                return;
            }
            self.obj_phase = 2;
        }
        match self.obj_phase {
            2 => {
                self.fetch_step();
                self.obj_phase = 3;
            }
            3 => {
                self.fetch_step();
                let i = self.objs[self.n_objs as usize - 1][2] as usize;
                self.obj_tile = self.io[i + 2];
                self.obj_flags = self.io[i + 3];
                self.obj_phase = 4;
            }
            4 => self.obj_phase = 5,
            5 => {
                let a = self.obj_line_addr();
                self.obj_data[0] = self.vram(a);
                self.obj_phase = 6;
            }
            6 => self.obj_phase = 7,
            _ => {
                self.in_obj = false;
                let a = self.obj_line_addr();
                self.obj_data[1] = self.vram(a + 1);
                self.overlay_object();
                self.n_objs -= 1;
                let xm = self.x_match();
                self.obj_phase = if self.n_objs != 0
                    && (self.io[LCDC] & 2 != 0 || self.agb)
                    && self.objs[self.n_objs as usize - 1][1] == xm
                {
                    self.in_obj = true;
                    1
                } else {
                    0
                };
            }
        }
    }

    // Instruments are switched on by environment variable and asked about on
    // paths that run per dot or per line, so the answer is looked up once and
    // remembered in the caller's cell.  A `std::env::var` per pixel costs more
    // than the whole emulator does.
    fn traced(k: &str, cell: &std::sync::OnceLock<bool>) -> bool {
        *cell.get_or_init(|| std::env::var(k).is_ok())
    }

    // One dot of mode 3, and the busiest function in the file.  In order: an
    // object fetch already in flight takes the dot and nothing else happens.
    // Otherwise the window may take the line over here -- which restarts the
    // fetcher but does not consume the dot -- and then an object may start
    // here, which does.  If no object starts, the dot draws a pixel and steps
    // the fetcher.
    fn m3_dot(&mut self) {
        if self.obj_phase != 0 {
            self.obj_dot();
            return;
        }
        let lcdc = self.io[LCDC];
        let wx = self.io[WX];
        // The window takes over the moment WX names the pixel after this one.
        // What is in the FIFO is thrown away and the fetcher restarts.
        if !self.wx_trig && self.wy_trig && lcdc & 32 != 0 {
            let go = if wx == 0 {
                self.pil == 249
                    || (self.pil == 240 && self.io[SCX] & 7 != 0)
                    || (241..=248).contains(&self.pil)
            } else if wx < 166 + self.agb as u8 {
                wx == self.pil.wrapping_add(7)
            } else {
                false
            };
            if go {
                self.window_line = self.window_line.wrapping_add(1);
                self.window_tile_x = 0;
                self.bg_fifo = 0;
                self.bg_size = 0;
                self.wx_trig = true;
                self.fetch_state = 0;
                self.win_fetching = true;
            }
        }
        if wx == self.pil.wrapping_add(7) && (!self.agb || wx == 0) && self.wx_trig
            && !self.win_fetching && self.fetch_state == 0 && self.bg_size == 8 {
            self.insert_bg = true;
        }
        // `objs` was filled during mode 2 and is sorted so the next one to draw
        // is on the end.  Anything the panel has already passed is dropped.
        // Objects can share an X, and all of them are fetched: `obj_dot` comes
        // straight back here for the next one, and `overlay_object` gives each
        // pixel to whichever got there first.
        let xm = self.x_match();
        while self.n_objs != 0 && self.objs[self.n_objs as usize - 1][1] < xm {
            self.n_objs -= 1;
        }
        if self.n_objs != 0 && (lcdc & 2 != 0 || self.agb)
            && self.objs[self.n_objs as usize - 1][1] == xm {
            self.in_obj = true;
            self.obj_phase = 1;
            self.obj_dot();
            return;
        }
        self.render_pixel();
        self.fetch_step();
    }

    // Mode 3 is over -- h-blank starts.  The caller gets here on the dot the
    // hundred and sixtieth pixel was pushed, so `lcd_x` is 160 and the line is
    // whole: `pil` and `lcd_x` are stepped together by `render_pixel` and
    // nothing else moves either of them once the discards are done.  There used
    // to be a loop here filling a short line with its last colour; it was
    // measured across all three tapes and ran zero times.
    fn m3_end(&mut self) {
        self.m3 = false;
        self.pil = 240;
        // The window's own line counter restarts each frame.  255 rather than 0
        // because the first line the window appears on increments it first.
        if self.line == 143 {
            self.window_line = 255;
        }
        self.wx_trig = false;
    }

    // Catch the PPU (and, first, the APU and the divider) up to `target`, one
    // dot at a time.  Everything else in the emulator runs ahead in whole
    // machine cycles and then calls this to settle the picture; the CPU asks for
    // a target three cycles behind itself whenever it is about to look at, or
    // disturb, something the PPU owns.
    fn ppu_run(&mut self, target: u16) {
        self.apu_run(target);
        let div = self.div().wrapping_add(target.wrapping_sub(self.prev_cycles));
        self.set_div(div);
        while self.prev_cycles != target {
            if self.io[LCDC] & 128 != 0 {
                // A write to a video register only affects the pixels drawn after it --
                // the wavy screen effect writes SCX during h-blank, which moves the
                // line after the one being drawn.
                if self.ppu_dot == 456 {
                    self.ppu_dot = 0;
                }
                self.ppu_dot += 1;
                // LY reaches the CPU two dots earlier on AGB than on DMG.  Only
                // the register moves: self.line still turns over at LY_DOT, so
                // every mode boundary and every pixel stays where it was.  Two
                // dots is far too little for a frame hash to see, and the movie
                // steps through it once a line.
                let sh = if self.agb { 2 } else { 0 };
                let dot = |d: u16| if d > sh { d - sh } else { d + 456 - sh };
                // The last line puts its own number in LY for a few dots and then
                // reads as line 0 for the rest of it.
                if self.ppu_dot == dot(2) && self.line == 152 {
                    self.io[LY] = 153;
                }
                if self.ppu_dot == dot(LY_DOT) {
                    let next = (self.line + 1) % 154;
                    if next != 153 {
                        self.io[LY] = next;
                    }
                }
                if self.ppu_dot == LY_DOT {
                    self.line = (self.line + 1) % 154;
                    // Only the drawn lines advance it, so it reaches 144 at the
                    // end of line 143 and holds there for the whole of v-blank.
                    // Zeroed at the 153 wrap and nowhere else: the LCD-off branch
                    // below resets `line` without resetting this, which is the
                    // whole point of keeping the two apart.  It is a u8 and it is
                    // meant to wrap -- after an LCD-off it can be anywhere, and
                    // the lines it lands past 143 are simply not drawn.
                    if self.line == 0 {
                        self.lcd_line = 0;
                        // The armed window is disarmed here, at the end of line
                        // 153 -- not at v-blank.  A write that arms it during
                        // v-blank is therefore forgotten before the next frame
                        // starts, and one on line 143 still holds to the end.
                        self.wy_trig = false;
                    } else if self.line <= 144 {
                        self.lcd_line = self.lcd_line.wrapping_add(1);
                        // And this is where the SGB's picture is taken: when the
                        // LCD's own counter reaches 144, not when LY does.  In the
                        // frame that wraps the counter round it is never reached,
                        // and that frame is never sent -- the SGB goes on showing
                        // the one before it.
                        if self.sgb.on && self.lcd_line == 144 {
                            self.present(false);
                        }
                    }
                    static LLOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
                    if Self::traced("PG_LLOG", &LLOG) {
                        eprintln!("L line={} lcdline={} lcdc={:02x} wy={} wyt={}",
                            self.line, self.lcd_line, self.io[LCDC], self.io[WY], self.wy_trig as u8);
                    }
                    self.lcd_first = false;
                    self.mode3_end = 0;
                }
                // Not shifted, and the one place the two models genuinely
                // differ in width.  LY reads 153 for four dots on a DMG (set at
                // dot 2, cleared here at 6) and for eight on an AGB (set at dot
                // 456 by the shift above, cleared here at 8).
                //
                // Both numbers are measured, and only the DMG one agrees with a
                // reading of SameBoy's source.  `display.c`'s line-153 block
                // writes the 0 twice -- `GB_SLEEP(14, model > CGB_C ? 2 : 4)`,
                // an early clear only a DMG takes, then `GB_SLEEP(15, model >
                // CGB_C ? 4 : 2)` and a clear both take -- which reads as four
                // dots on a DMG and six on an AGB, and six is wrong here.  It
                // was tried: clearing at 6 puts LY at 0 where SameBoy still has
                // 153, on six instructions inside block 1 of the movie alone.
                // The display state machine runs on a divisor of 2 and the AGB
                // handoff rotates this counter against SameBoy's, so its sleeps
                // do not convert to dots by inspection -- which is the whole of
                // `plan.md` 10's warning about deriving a dot from a `GB_SLEEP`.
                // Do not "simplify" the eight back to a six.
                if self.ppu_dot == (if self.agb { 8 } else { 6 }) && self.line == 153 {
                    self.io[LY] = 0;
                }
                let ly = self.line;
                // WY is compared once a line, at the top of the OAM scan, and only
                // on the lines that are drawn.  The answer holds for the rest of
                // the frame: lowering WY mid-frame does nothing until the line it
                // names comes round again.
                if self.ppu_dot == MODE2_DOT && ly < 144 && self.io[LCDC] & 32 != 0
                    && ly == self.io[WY]
                {
                    self.wy_trig = true;
                }
                // V-blank: the interrupt the game waits for, once a frame.  On
                // a plain Game Boy this is also where the finished picture is
                // handed to the panel; on an SGB it is not -- see the LCD line
                // counter above.
                if self.ppu_dot == VBLANK_DOT && ly == 144 {
                    self.io[IF] |= 1;
                    if !self.sgb.on {
                        self.present(false);
                    }
                    self.blank_frame = false;
                    self.window_line = 255;
                }
                // Mode 2 walks OAM two dots to an object and keeps what it
                // finds; the rest of the line draws from that list, not from
                // OAM.  It matters that the walk takes time: the game moves
                // sprites while it is running, and the entries the scan has
                // already passed keep the position they had when it passed
                // them.  A CGB reads the entry on the first of its two dots, a
                // DMG on the second.
                if ly < 144 {
                    let base = MODE2_DOT + 2 * !self.agb as u16;
                    if self.ppu_dot == MODE2_DOT {
                        self.n_objs = 0;
                    }
                    if self.ppu_dot >= base && self.ppu_dot < base + 80
                        && (self.ppu_dot - base).is_multiple_of(2) {
                        let s = ((self.ppu_dot - base) / 2) as usize * 4;
                        // A DMA holds the bus the scan reads its Y and X over,
                        // and the scan does not wait: it matches every object
                        // against whatever pair it last managed to read.  That
                        // is why a whole line comes out empty when a DMA runs
                        // across it -- and it only happens while the CPU is
                        // awake to keep the transfer going.
                        if self.dma_dest == 0xA1 || self.halt {
                            self.bus2 = [self.io[s], self.io[s + 1]];
                        }
                        if self.n_objs < 10
                            && ly.wrapping_sub(self.bus2[0]).wrapping_add(16) < 8 {
                            // The scan keeps its ten in descending X, and among
                            // equal X in descending OAM order, so that walking
                            // it backwards during mode 3 hands the fetcher the
                            // leftmost object first and, for a tie, the one the
                            // scan found first.  That is the DMG's priority.
                            let mut j = 0;
                            while j < self.n_objs as usize && self.objs[j][1] > self.bus2[1] {
                                j += 1;
                            }
                            let mut k = self.n_objs as usize;
                            while k > j {
                                self.objs[k] = self.objs[k - 1];
                                k -= 1;
                            }
                            self.objs[j] = [self.bus2[0], self.bus2[1], s as u8];
                            self.n_objs += 1;
                        }
                    }
                }
                if self.ppu_dot == MODE3_START && ly < 144 {
                    self.m3_start();
                }
                if self.m3 {
                    self.m3_dot();
                    // Mode 3 is over when the fetcher has pushed the hundred and
                    // sixtieth pixel past the end of the line, and not before.
                    if self.pil == 160 {
                        self.mode3_end = self.ppu_dot;
                        self.m3_end();
                    }
                }

            // LCDC bit 7 clear: the panel is off.  Everything about the frame
            // resets, LY reads 0, and the screen shows white.  Blue switches the
            // LCD off for map loads and for most of its transitions.
            } else {
                self.io[LY] = 0;
                self.line = 0;
                self.wy_trig = false;
                self.ppu_dot = LCD_START_DOT;
                self.m3 = false;
                self.wx_trig = false;
                self.window_line = 255;
                // Mode 3's end goes with it.  `vram_locked` reads this on every
                // access and it is only rewritten at LY_DOT, which the first
                // line after an enable does not reach -- `ppu_dot` restarts at
                // 7, past dot 3 -- so the whole of that line unlocked the VRAM
                // bus at the mode-3 end of whatever line was being drawn when
                // the panel went dark.
                self.mode3_end = 0;
                // The line the LCD comes back on has no OAM scan, so nothing
                // would otherwise clear the list the scan left behind before
                // the panel went dark.
                self.n_objs = 0;
                // The blank panel is still refreshed on the same cadence a drawn
                // frame would be, so the window keeps its pace with the LCD off.
                if self.since_present >= 70224 {
                    self.present(true);
                }
            }
            // The OAM DMA copies 160 bytes at one byte per machine cycle,
            // independently of the CPU, and this is where it advances.  0xA1 is
            // the idle marker, 0xFF the warm-up cycle before the first byte
            // moves and 0xA0 the trailing one after the last; the `>= 0xA0`
            // branch below serves both of those, which is why it reads as one
            // thing and is two.
            if self.dma_dest != 0xA1 {
                self.dma_acc += 1;
                if self.dma_acc == 4 {
                    self.dma_acc = 0;
                    if self.dma_dest >= 0xA0 {
                        self.dma_dest = self.dma_dest.wrapping_add(1);
                    } else {
                        self.io[self.dma_dest as usize] = self.peek(self.dma_src);
                        self.dma_dest += 1;
                        self.dma_src = self.dma_src.wrapping_add(1);
                    }
                }
            }
            // ...and this is the button matrix finishing its rewiring, a few
            // cycles after the write that started it.
            if self.joyp_delay != 0 {
                self.joyp_delay -= 1;
                if self.joyp_delay == 0 {
                    self.io[JOYP] = (self.joyp_switch & 0xF0) | (self.io[JOYP] & 0x0F);
                    self.update_joyp();
                }
            }
            self.since_present += 1;
            self.prev_cycles = self.prev_cycles.wrapping_add(1);
        }
    }

    // RLC/RRC/RL/RR/SLA/SRA/SWAP/SRL/BIT/RES/SET; the four rotate-A opcodes
    // (07 0F 17 1F) come through here too, with `neg` set to leave Z clear.
    fn rotate(&mut self, opcode: u8, neg: bool) {
        let tmp8 = self.reg8_access(0, false, opcode);
        let fc = self.reg8[F] & 16 != 0;
        let bit = (opcode >> 3) & 7;
        match opcode {
            0x00..=0x3F => {
                let (r, carry) = match opcode & 0x38 {
                    0x00 | 0x10 | 0x20 => {
                        // RLC / RL / SLA
                        let carry = tmp8 >> 7 != 0;
                        let low = if opcode & 16 != 0 { fc } else if opcode & 32 != 0 { false } else { carry };
                        (tmp8.wrapping_add(tmp8).wrapping_add(low as u8), carry)
                    }
                    0x30 => (tmp8.rotate_left(4), false), // SWAP
                    _ => {
                        // RRC / RR / SRA / SRL
                        let carry = tmp8 & 1 != 0;
                        let r = if opcode & 48 == 32 {
                            ((tmp8 as i8) >> 1) as u8
                        } else {
                            tmp8 / 2
                                + if opcode & 32 != 0 { 0 } else if opcode & 16 != 0 { (fc as u8) << 7 } else { (carry as u8) << 7 }
                        };
                        (r, carry)
                    }
                };
                self.reg8_access(r, true, opcode);
                self.set_flags(0, neg || r != 0, false, false, carry);
            }

            0x40..=0x7F => self.set_flags(16, tmp8 & 1 << bit != 0, false, true, false), // BIT

            0x80..=0xBF => {
                self.reg8_access(tmp8 & !(1 << bit), true, opcode); // RES
            }

            _ => {
                self.reg8_access(tmp8 | 1 << bit, true, opcode); // SET
            }
        }
    }

    // One instruction -- or one interrupt dispatch, or one idle cycle of HALT.
    // This is the whole CPU.
    //
    // The opcode table is not a table: the Sharp SM83's encoding is regular
    // enough that a match on bit patterns is both shorter and easier to check
    // against the manual than 256 arms would be.  `opcode & 0xC6 == 0x04` is
    // "every INC/DEC of an 8-bit operand", and so on.  Where an arm lists
    // literal opcodes it is because the pattern is not worth the puzzle.
    //
    // Timing is not written down here either.  Every memory access goes through
    // `mem8`, which spends the machine cycle it costs, so an instruction takes
    // exactly as long as the accesses it makes -- plus an explicit `tick` for
    // the cycles that are pure internal work.
    fn step(&mut self) {
        let ime = self.ime;
        // EI takes effect after the *next* instruction, not this one -- which is
        // why `ime` above is a snapshot of the flag as it stood before this.
        // Blue relies on it: `ei; halt` must not take the interrupt before HALT.
        if self.ei_delay {
            self.ime = true;
            self.ei_delay = false;
        }
        // V-blank is the only interrupt this emulator has, because it is the
        // only one Blue enables.  Dispatch pushes PC and jumps to 0x40.
        if ime && self.io[IF] & self.io[IE] & 1 != 0 {
            // A CGB spends one extra cycle waking out of HALT to dispatch.
            if self.halt && self.agb {
                self.tick();
            }
            self.io[IF] &= !1;
            self.halt = false;
            self.ime = false;
            self.cycles = self.cycles.wrapping_add(8);
            self.push(self.pc);
            self.pc = 64;
        // HALT: burn cycles until IF and IE agree on a bit.  That is the wake
        // condition, and it does not involve IME at all: with interrupts
        // disabled the processor still comes out of HALT, it simply carries on
        // at the instruction after it instead of dispatching.  Blue only ever
        // halts with IME set, so the branch above always fires first and this
        // one has never run on any tape here -- but a romhack that halts with
        // interrupts off would wedge the emulator for good, which is what
        // `halt` costing a machine cycle and clearing on nothing else meant.
        // Not modelled: the HALT bug, where halting with IME clear and a wake
        // already pending fails to advance PC past the next opcode.
        } else if self.halt && self.io[IF] & self.io[IE] & 0x1F == 0 {
            self.tick();
        } else {
            self.halt = false;
            let opcode = self.fetch8();
            match opcode {
                0x01 | 0x11 | 0x21 | 0x31 => {
                    // LD r16, u16
                    let v = self.fetch16();
                    self.set_group1((opcode >> 4) as usize, v);
                }

                0x00 => {} // NOP

                0x02 | 0x12 | 0x22 | 0x32 | 0x0A | 0x1A | 0x2A | 0x3A => {
                    // LD (r16), A / LD A, (r16)
                    let r = (opcode >> 4) as usize;
                    let load = opcode & 8 != 0;
                    let v = self.mem8(self.group2(r), self.reg8[A], !load);
                    if load {
                        self.reg8[A] = v;
                    }
                    let hl = self.hl();
                    self.set_hl(match r {
                        2 => hl.wrapping_add(1),
                        3 => hl.wrapping_sub(1),
                        _ => hl,
                    });
                }

                0x03 | 0x13 | 0x23 | 0x33 | 0x0B | 0x1B | 0x2B | 0x3B => {
                    // INC r16 / DEC r16
                    let r = (opcode >> 4) as usize;
                    let v = self.group1(r);
                    self.set_group1(r, if opcode & 8 != 0 { v.wrapping_sub(1) } else { v.wrapping_add(1) });
                    self.tick();
                }

                _ if opcode & 0xC6 == 0x04 => {
                    // INC r8 / INC (HL) / DEC r8 / DEC (HL)
                    let neg = opcode & 1;
                    let tmp8 = self.reg8_access(0, false, opcode >> 3).wrapping_add(1).wrapping_sub(2 * neg);
                    self.reg8_access(tmp8, true, opcode >> 3);
                    self.set_flags(16, tmp8 != 0, neg != 0, tmp8.wrapping_add(neg) & 15 == 0, false);
                }

                _ if opcode & 0xC7 == 0x06 => {
                    // LD r8, u8 / LD (HL), u8
                    let v = self.fetch8();
                    self.reg8_access(v, true, opcode >> 3);
                }

                0x09 | 0x19 | 0x29 | 0x39 => {
                    // ADD HL, r16
                    let tmp = self.group1((opcode >> 4) as usize);
                    let hl = self.hl();
                    self.set_flags(128, true, false, hl % 4096 + tmp % 4096 > 4095, hl as u32 + tmp as u32 > 65535);
                    self.set_hl(hl.wrapping_add(tmp));
                    self.tick();
                }

                0x07 | 0x0F | 0x17 | 0x1F => self.rotate(opcode, true), // RLCA / RRCA / RLA / RRA

                0x18 | 0x20 | 0x28 | 0x30 | 0x38 => {
                    // JR i8 / JR <condition>, i8
                    let carry = self.cond(opcode, 0x18);
                    let tmp8 = self.fetch8();
                    if carry {
                        self.pc = self.pc.wrapping_add(tmp8 as i8 as u16);
                        self.tick();
                    }
                }

                0x27 => {
                    // DAA -- "decimal adjust A".  The Game Boy has no decimal
                    // arithmetic, so after a normal ADD or SUB of two numbers
                    // that were meant to be read as pairs of decimal digits,
                    // this fixes the result up by adding or subtracting 6 to
                    // whichever nibble overflowed 9.  Pokemon uses it for money
                    // and for damage counters, which are stored as digits.
                    let (f, a) = (self.reg8[F], self.reg8[A]);
                    let mut tmp8 = 0;
                    let mut carry = false;
                    if f & 32 != 0 || f & 64 == 0 && a % 16 > 9 {
                        tmp8 = 6;
                    }
                    if f & 16 != 0 || f & 64 == 0 && a > 153 {
                        tmp8 |= 96;
                        carry = true;
                    }
                    let a = if f & 64 != 0 { a.wrapping_sub(tmp8) } else { a.wrapping_add(tmp8) };
                    self.reg8[A] = a;
                    self.set_flags(64, a != 0, false, false, carry);
                }

                0x2F => {
                    // CPL -- flip every bit of A.
                    self.reg8[A] = !self.reg8[A];
                    self.set_flags(144, true, true, true, false);
                }

                0x37 | 0x3F => {
                    // SCF sets the carry flag; CCF flips it.
                    let c = if opcode & 8 != 0 { self.reg8[F] & 16 == 0 } else { true };
                    self.set_flags(128, true, false, false, c);
                }

                0x40..=0x7F => {
                    // LD r8, r8 / LD r8, (HL) / LD (HL), r8 / HALT
                    // The source is read for every opcode in the range; HALT reads
                    // nothing and takes a single cycle, so give that read's cycle back.
                    let tmp8 = self.reg8_access(0, false, opcode);
                    if opcode == 0x76 {
                        self.halt = true;
                        self.cycles = self.cycles.wrapping_sub(4);
                    } else {
                        self.reg8_access(tmp8, true, opcode >> 3);
                    }
                }

                0x80..=0xBF | 0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => {
                    // ADD / ADC / SUB / SBC / AND / XOR / OR / CP with r8, (HL) or u8
                    let operand = if opcode & 64 != 0 { self.fetch8() } else { self.reg8_access(0, false, opcode) };
                    let (a, fc) = (self.reg8[A], self.reg8[F] & 16 != 0);
                    let op = (opcode >> 3) & 7;
                    match op {
                        4 => {
                            self.reg8[A] &= operand;
                            self.set_flags(0, self.reg8[A] != 0, false, true, false);
                        }
                        5 => {
                            self.reg8[A] ^= operand;
                            self.set_flags(0, self.reg8[A] != 0, false, false, false);
                        }
                        6 => {
                            self.reg8[A] |= operand;
                            self.set_flags(0, self.reg8[A] != 0, false, false, false);
                        }
                        _ => {
                            // ADD, ADC, SUB, SBC and CP are all one adder.
                            // Subtraction is the addition of the complement
                            // with a carry in, and the half-carry and carry
                            // flags come out inverted, hence the two `^ neg`
                            // below.  CP is a SUB whose result is discarded.
                            let (neg, carry, operand) = match op {
                                0 => (false, false, operand),  // ADD
                                1 => (false, fc, operand),     // ADC
                                3 => (true, !fc, !operand),    // SBC
                                _ => (true, true, !operand),   // SUB / CP
                            };
                            let sum = a as u32 + operand as u32 + carry as u32;
                            let tmp8 = sum as u8;
                            self.set_flags(
                                0,
                                tmp8 != 0,
                                neg,
                                ((a & 15) as u32 + (operand & 15) as u32 + carry as u32 > 15) ^ neg,
                                (sum > 255) ^ neg,
                            );
                            if op != 7 {
                                self.reg8[A] = tmp8;
                            }
                        }
                    }
                }

                0xC9 | 0xD9 | 0xC0 | 0xC8 | 0xD0 | 0xD8 => {
                    // RET / RETI / RET <condition>
                    let carry = if opcode == 0xD9 {
                        self.ime = true;
                        true
                    } else {
                        self.cond(opcode, 0xC9)
                    };
                    // The condition is tested a cycle before anything else
                    // happens, and a conditional RET costs one cycle more than
                    // an unconditional one even when it is taken.
                    self.tick();
                    if carry {
                        self.pc = self.pop16();
                        if opcode & 1 == 0 {
                            self.cycles = self.cycles.wrapping_add(4);
                        }
                    }
                }

                0xC1 | 0xD1 | 0xE1 | 0xF1 => {
                    // POP r16.  F's low four bits are not wired to anything, so
                    // POP AF drops them -- Blue only ever pops an F it pushed,
                    // which already has them clear, but SameBoy masks here and
                    // the CPU hash compares AF.
                    let r = ((opcode >> 4) & 3) as usize;
                    let v = self.pop16();
                    self.set_r16(r, if r == 3 { v & 0xFFF0 } else { v });
                }

                0xC3 | 0xC2 | 0xCA | 0xD2 | 0xDA | 0xCD | 0xC4 | 0xCC | 0xD4 | 0xDC => {
                    // JP u16 / JP <condition>, u16 / CALL u16 / CALL <condition>, u16
                    let carry = self.cond(opcode, if opcode & 4 != 0 { 0xCD } else { 0xC3 });
                    let tmp = self.fetch16();
                    if carry {
                        if opcode & 4 != 0 {
                            self.push(self.pc);
                        } else {
                            self.tick();
                        }
                        self.pc = tmp;
                    }
                }

                0xC5 | 0xD5 | 0xE5 | 0xF5 => {
                    // PUSH r16
                    self.push(self.r16(((opcode >> 4) & 3) as usize));
                }

                // 0xCB is a prefix: the byte after it selects one of 256 bit
                // and shift instructions, all of which live in `rotate`.
                0xCB => {
                    let op = self.fetch8();
                    self.rotate(op, false);
                }

                0xE0 | 0xE2 | 0xEA | 0xF0 | 0xF2 | 0xFA => {
                    // LD A, (FF00 + u8) / LD A, (FF00 + C) / LD A, (u16)
                    // LD (FF00 + u8), A / LD (FF00 + C), A / LD (u16), A
                    let load = opcode & 16 != 0;
                    let addr = if opcode & 8 != 0 {
                        self.fetch16()
                    } else if opcode & 2 != 0 {
                        0xFF00 + self.reg8[0] as u16
                    } else {
                        0xFF00 + self.fetch8() as u16
                    };
                    let v = self.mem8(addr, self.reg8[A], !load);
                    if load {
                        self.reg8[A] = v;
                    }
                }

                0xE9 => self.pc = self.hl(), // JP HL

                // DI takes effect at once; EI only after the next instruction
                0xF3 => self.ime = false,
                0xFB => self.ei_delay = !self.ime,

                0xF8 => {
                    // LD HL, SP + i8.  The flags come from the *low byte's*
                    // arithmetic, not the 16-bit result -- an oddity, but a
                    // consistent one.
                    let tmp8 = self.fetch8();
                    let sp = self.sp;
                    self.set_hl(sp.wrapping_add(tmp8 as i8 as u16));
                    self.set_flags(0, true, false, sp % 16 + tmp8 as u16 % 16 > 15, sp % 256 + tmp8 as u16 > 255);
                    self.tick();
                }

                0xF9 => {
                    // LD SP, HL
                    self.sp = self.hl();
                    self.tick();
                }

                0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF => {
                    // RST n -- a one-byte CALL to one of eight fixed addresses
                    // in the first 64 bytes of the cartridge.  Stock Blue never
                    // executes one: its eight vectors are `rst $38` padding and
                    // nothing reaches them.  Romhacks built on the same
                    // disassembly do, and heavily -- pureRGB puts Bankswitch,
                    // Predef, DelayFrame, CopyData, PrintText and PlaySound
                    // behind them and calls them three thousand times -- so the
                    // cost of leaving this a NOP is a game that runs and does
                    // nothing.  Sixteen cycles: four for the opcode, twelve in
                    // `push`, which is what makes it a CALL without an operand.
                    self.push(self.pc);
                    self.pc = (opcode & 0x38) as u16;
                }

                // Everything left over is either an opcode the hardware has no
                // meaning for, or one Blue never executes -- ADD SP, i8,
                // LD (u16), SP, STOP.  Falling through as a NOP is deliberate:
                // see the scope note in plan.md.
                _ => {}
            }
        }

        // The instruction is done and `cycles` has moved forward by exactly its
        // length; let the picture and the sound catch up to it.
        self.ppu_run(self.cycles);
    }

    // Run the machine until a whole frame has been handed to the panel.  This is
    // the emulator's outer loop, and everything the window does hangs off it.
    fn run_until_present(&mut self) {
        self.presented = false;
        while !self.presented {
            self.step();
        }
    }
}

// -----------------------------------------------------------------------------
// Super Game Boy.  Blue is an SGB-enhanced DMG game -- $0146 is $03 and the old
// licensee byte is $33, which is what enables the SGB functions -- so on an SGB
// it sends its own palettes and colours the screen itself: one per town, one per
// Pokemon species, out of the 41 in the disassembly's `SuperPalettes`.  It is
// the only mode whose colour Game Freak chose.  A GBC or a GBA instead washes
// the whole game in the single palette its boot ROM picked from the title, which
// is what `PALETTE` above holds.
//
// This is the palette half of the SGB and nothing else.  The border transfers
// (CHR_TRN, PCT_TRN) are received and thrown away, because drawing a border
// needs a 256x224 window.  ATTR_TRN, ATTR_CHR, ATTR_LIN, ATTR_DIV and the four
// PAL01-style commands are not here at all: `data/sgb/sgb_packets.asm` lists
// every macro the game has, and Blue sends none of them.
//
// The rule above is dashes rather than equals on purpose: verify/mkharness.py
// splits the file at the first `// =====`, and that has to stay the audio
// banner or the harness swallows the window code.
// -----------------------------------------------------------------------------

#[derive(Clone)]
struct Sgb {
    // Whether the machine answers as an SGB at all.  Off in the harness, so
    // every verification tape runs exactly the machine it always ran.
    on: bool,
    // Whether to draw with the SGB palettes rather than with PALETTE.
    show: bool,
    // Seven 16-byte packets, filled a bit at a time by the pulses on FF00.
    cmd: [u8; 112],
    bits: u16,
    ready_pulse: bool,
    ready_write: bool,
    ready_stop: bool,
    // MLT_REQ.  Blue asks for two players purely to find out whether anything
    // answers -- CheckSGB reads the player index back out of FF00's low nibble.
    players: u8,
    player: u8,
    // One palette index per 8x8 screen cell, 20 by 18.
    attr: [u8; 360],
    // 512 palettes of four 15-bit colours, delivered by PAL_TRN through the
    // screen rather than through the packets.
    ram_pal: [u16; 2048],
    // The four palettes PAL_SET put in play, four colours each.
    pal: [u16; 16],
    // 0 none, 1 freeze, 2 black, 3 colour 0.
    mask: u8,
    // Frames left until a VRAM transfer completes, and what it is for.
    // `dest` is SameBoy's transfer_dest_t: 0 low tiles, 1 high tiles, 2 border
    // data, 3 palettes, 4 attributes.  Only 3 is acted on here -- the border is
    // out of scope -- but the field is tracked exactly rather than reduced to a
    // bool, so the receiver's state can be compared to SameBoy's field for
    // field instead of through a lossy summary of it.
    xfer: u8,
    dest: u8,
    // The screen as palette indices -- what the SGB actually sees, and what a
    // transfer reads back.  `frozen` is what MASK_FREEZE holds up.
    shade: [u8; 23040],
    frozen: [u8; 23040],
}

impl Sgb {
    fn new() -> Sgb {
        Sgb {
            on: false,
            show: true,
            cmd: [0; 112],
            bits: 0,
            // True, not false: the receiver only opens a packet if it has
            // already seen the two lines idle high, and on a real SGB the boot
            // program leaves them that way long before the cartridge runs.
            // There is no boot ROM here, so start where it would have left off
            // -- the same assumption the cold register values make.  With this
            // false, the first packet Blue ever sends is its MLT_REQ, it is
            // dropped, CheckSGB says no, and the game stays grey forever.
            ready_pulse: true,
            ready_write: false,
            ready_stop: false,
            players: 1,
            player: 0,
            attr: [0; 360],
            ram_pal: [0; 2048],
            // A real SGB has its palettes set by the SNES boot program before
            // the cartridge runs.  There is no boot ROM here, so start on the
            // grey ramp: without it the first frames -- the copyright screen,
            // before LoadSGB has sent anything -- would come up solid black.
            pal: [
                0x7FFF, 0x56B5, 0x294A, 0x0000, 0x7FFF, 0x56B5, 0x294A, 0x0000,
                0x7FFF, 0x56B5, 0x294A, 0x0000, 0x7FFF, 0x56B5, 0x294A, 0x0000,
            ],
            mask: 0,
            xfer: 0,
            dest: 0,
            shade: [0; 23040],
            frozen: [0; 23040],
        }
    }
}

impl Gb {
    // A packet is 128 bits, sent one at a time as pulses on FF00's two select
    // lines: both low opens it, P15 low is a 1, P14 low is a 0, both high is the
    // gap between bits.  SameBoy's Core/sgb.c state machine, branch for branch.
    // The SGB has no extra pins.  The cartridge talks to the console over the
    // two button-select lines of FF00, one bit at a time:
    //
    //     both low     start of a packet (reset)
    //     P15 low      a 1 bit
    //     P14 low      a 0 bit, and after 128 of them, the stop bit
    //     both high    the gap that must separate any two of the above
    //
    // A packet is 128 bits -- sixteen bytes, the first of which carries the
    // command in its top five bits and, in its low three, how many packets the
    // command spans.  Blue sends its palettes this way in `SendSGBPackets`.
    fn sgb_write(&mut self, val: u8) {
        // The low three bits of the first byte are the packet count; zero there
        // means one packet.
        let size = (self.sgb.cmd[0] & 7).max(1) as u16 * 128;
        // Releasing the buttons line steps to the next player, which is how
        // CheckSGB gets a changing value back out of a machine that answers.
        if val & 0x20 != 0 && self.io[JOYP] & 0x20 == 0 && self.sgb.players & 1 == 0 {
            self.sgb.player = (self.sgb.player + 1) & (self.sgb.players - 1);
        }
        match (val >> 4) & 3 {
            // both lines high: the gap that has to sit between two pulses
            3 => self.sgb.ready_pulse = true,
            // P14 low: a zero bit, or the stop bit that ends a packet
            2 => {
                if !self.sgb.ready_pulse || !self.sgb.ready_write {
                    return;
                }
                if self.sgb.ready_stop {
                    if self.sgb.bits == size {
                        self.sgb_command();
                        self.sgb.bits = 0;
                        self.sgb.cmd = [0; 112];
                    }
                    self.sgb.ready_pulse = false;
                    self.sgb.ready_write = false;
                    self.sgb.ready_stop = false;
                } else if self.sgb.bits < 112 * 8 {
                    self.sgb.bits += 1;
                    self.sgb.ready_pulse = false;
                    if self.sgb.bits.is_multiple_of(128) {
                        self.sgb.ready_stop = true;
                    }
                }
            }
            // P15 low: a one bit.  One where the stop bit belongs is a corrupt
            // packet, and the whole thing is dropped.
            1 => {
                if !self.sgb.ready_pulse || !self.sgb.ready_write {
                    return;
                }
                if self.sgb.ready_stop {
                    self.sgb.ready_pulse = false;
                    self.sgb.ready_write = false;
                    self.sgb.bits = 0;
                    self.sgb.cmd = [0; 112];
                } else if self.sgb.bits < 112 * 8 {
                    self.sgb.cmd[self.sgb.bits as usize / 8] |= 1 << (self.sgb.bits & 7);
                    self.sgb.bits += 1;
                    self.sgb.ready_pulse = false;
                    if self.sgb.bits.is_multiple_of(128) {
                        self.sgb.ready_stop = true;
                    }
                }
            }
            // both lines low: the reset that opens a packet
            _ => {
                if !self.sgb.ready_pulse {
                    return;
                }
                self.sgb.ready_write = true;
                self.sgb.ready_pulse = false;
                if !self.sgb.bits.is_multiple_of(128) || self.sgb.bits == 0 || self.sgb.ready_stop {
                    self.sgb.bits = 0;
                    self.sgb.cmd = [0; 112];
                    self.sgb.ready_stop = false;
                }
            }
        }
    }

    // A complete packet has arrived.  The top five bits of its first byte say
    // which of the SGB's commands it is.  Seven are implemented -- the ones
    // Blue sends that change what the panel shows, plus the two border
    // transfers, which are ignored but still have to be counted down.  Every
    // other command falls through the catch-all at the bottom.
    fn sgb_command(&mut self) {
        // A zero packet count is a malformed command.
        if self.sgb.cmd[0] & 7 == 0 {
            return;
        }
        let c = self.sgb.cmd;
        match c[0] >> 3 {
            // ATTR_BLK: rectangles of cells, each naming a palette for what is
            // inside it, on its edge, and outside it.
            0x04 => {
                let n = c[1] as usize;
                if n > 0x12 {
                    return;
                }
                for i in 0..n {
                    let d = &c[2 + i * 6..8 + i * 6];
                    let inside = d[0] & 1 != 0;
                    let mut middle = d[0] & 2 != 0;
                    let outside = d[0] & 4 != 0;
                    let ip = d[1] & 3;
                    let mut mp = (d[1] >> 2) & 3;
                    let op = (d[1] >> 4) & 3;
                    // A block that names only one of the three regions colours
                    // its edge to match, rather than leaving it as it was.
                    if inside && !middle && !outside {
                        middle = true;
                        mp = ip;
                    } else if outside && !middle && !inside {
                        middle = true;
                        mp = op;
                    }
                    let (l, t, r, b) = (d[2] & 31, d[3] & 31, d[4] & 31, d[5] & 31);
                    for y in 0..18u8 {
                        for x in 0..20u8 {
                            let cell = x as usize + 20 * y as usize;
                            if x < l || x > r || y < t || y > b {
                                if outside {
                                    self.sgb.attr[cell] = op;
                                }
                            } else if x > l && x < r && y > t && y < b {
                                if inside {
                                    self.sgb.attr[cell] = ip;
                                }
                            } else if middle {
                                self.sgb.attr[cell] = mp;
                            }
                        }
                    }
                }
            }
            // PAL_SET: put four of the 512 transferred palettes in play.
            0x0A => {
                for i in 0..4 {
                    let idx = c[1 + i * 2] as usize + (c[2 + i * 2] as usize & 1) * 0x100;
                    let (d, s) = (i * 4, idx * 4);
                    self.sgb.pal[d..d + 4].copy_from_slice(&self.sgb.ram_pal[s..s + 4]);
                }
                // Colour 0 is one colour for the whole screen: all four palettes
                // show the first one's.
                for i in 1..4 {
                    self.sgb.pal[i * 4] = self.sgb.pal[0];
                }
                // Bit 6 of the last byte cancels the mask MASK_EN put up; bit
                // 7 would load an attribute file along with the palettes, which
                // is not implemented.  Blue's PAL_SET macro pads the byte with
                // zeros, so it sets neither.
                if c[9] & 0x40 != 0 {
                    self.sgb.mask = 0;
                }
            }
            // PAL_TRN: 4KB of palette data, read off the screen three frames on.
            0x0B => {
                self.sgb.xfer = 3;
                self.sgb.dest = 3;
            }
            // MLT_REQ: how many controllers to report.  Three is not a count.
            0x11 => {
                self.sgb.players = (c[1] & 3) + 1;
                if self.sgb.players == 3 {
                    self.sgb.players = 4;
                }
                self.sgb.player &= self.sgb.players - 1;
            }
            // CHR_TRN and PCT_TRN: the border.  The transfer still has to be
            // counted down and consumed, or the next PAL_TRN reads a screen the
            // game had already moved on from.
            0x13 => {
                self.sgb.xfer = 3;
                self.sgb.dest = c[1] & 1;
            }
            0x14 => {
                self.sgb.xfer = 3;
                self.sgb.dest = 2;
            }
            // MASK_EN: hold the screen still, black it out, or flatten it to
            // colour 0 while the game sets up a transfer.
            0x17 => self.sgb.mask = c[1] & 3,
            // Everything else: DATA_SND and DATA_TRN write SNES RAM, the sound
            // commands drive the SNES APU, and the rest configure a console
            // this emulator does not have.  None of them reaches the panel.
            _ => {}
        }
    }

    // Once a frame, after the PPU has finished drawing it.
    fn sgb_present(&mut self, incomplete: bool) {
        if self.sgb.xfer != 0 {
            self.sgb.xfer -= 1;
            if self.sgb.xfer == 0 && self.sgb.dest == 3 {
                // The SGB reads the transfer off the screen, not out of the
                // packet: 0x100 cells of 8x8 at two bits a pixel is 4KB, and
                // that 4KB is 512 palettes of four 15-bit colours.
                for tile in 0..0x100usize {
                    let (tx, ty) = ((tile % 20) * 8, (tile / 20) * 8);
                    for y in 0..8 {
                        let mut w = 0u16;
                        for x in 0..8 {
                            let s = (self.sgb.shade[tx + x + (ty + y) * 160] & 3) as u16;
                            w |= (((s & 1) << 7) | ((s & 2) << 14)) >> x;
                        }
                        self.sgb.ram_pal[tile * 8 + y] = w;
                    }
                }
            }
        }
        // MASK_FREEZE is the only mode that stops the screen being taken -- and
        // a frame that was never drawn, which is not a picture to take.
        if self.sgb.mask != 1 && !incomplete {
            self.sgb.frozen = self.sgb.shade;
        }
        if !self.sgb.show {
            return;
        }
        let rgb = self.sgb.pal.map(sgb_rgb);
        match self.sgb.mask {
            2 => self.screen = [sgb_rgb(0); 23040],
            3 => self.screen = [rgb[0]; 23040],
            _ => {
                for y in 0..144 {
                    for x in 0..160 {
                        let p = (self.sgb.attr[x / 8 + y / 8 * 20] & 3) as usize;
                        let s = (self.sgb.frozen[y * 160 + x] & 3) as usize;
                        self.screen[y * 160 + x] = rgb[p * 4 + s];
                    }
                }
            }
        }
    }
}

// 15-bit BGR to the same 0xAABBGGRR word PALETTE holds.
//
// Not `(v << 3) | (v >> 2)`.  That is SameBoy's scale_channel, which it uses
// only with colour correction switched off; an SGB goes through
// scale_channel_with_curve_sgb instead, and its tester asks for
// GB_COLOR_CORRECTION_EMULATE_HARDWARE.  The two agree at 0 and at 31 and
// nowhere else -- 3 is 24 one way and 9 the other -- so the naive version looks
// right in every screenshot and is wrong in every pixel that is not black or
// white.  This is the table from Core/display.c, verbatim.
const SGB_CURVE: [u8; 32] = [
    0, 2, 5, 9, 15, 20, 27, 34, 42, 50, 58, 67, 76, 85, 94, 104,
    114, 123, 133, 143, 153, 163, 173, 182, 192, 202, 211, 220, 229, 238, 247, 255,
];

// Five bits per channel, blue highest, through the curve above.
fn sgb_rgb(c: u16) -> u32 {
    let ch = |v: u16| SGB_CURVE[(v & 31) as usize] as u32;
    0xFF000000 | (ch(c >> 10) << 16) | (ch(c >> 5) << 8) | ch(c)
}

// -----------------------------------------------------------------------------
// Save states on disk.
//
// The machine is plain data, so writing one out is a matter of visiting every
// field exactly once.  The lists at the bottom of this section are the only
// place that visit is written down, and the macro builds the write and the read
// from the same list -- so the two cannot drift apart, which is the failure this
// kind of code usually has.  A field left off a list altogether would still be a
// bug, and that is what `PG_STATETEST` is for: it round-trips a state through
// bytes and then runs 240 frames from the original and from the copy, which a
// forgotten field diverges.
//
// Two fields are deliberately not written.  The ROM is the cartridge, which is
// already loaded and is the same one either way.  The APU's staging buffer holds
// at most one frame of sound on its way to the sound card, and is empty at every
// point a state can be taken.
// -----------------------------------------------------------------------------

const STATE_MAGIC: &[u8; 8] = b"RSPOKEGB";
const STATE_VERSION: u32 = 2;

trait Pack {
    fn pack(&self, out: &mut Vec<u8>);
    // Reading stops short rather than panicking on a truncated file: whatever is
    // left keeps the value it had, and the length check in `load_state` is what
    // actually rejects the file.
    fn unpack(&mut self, input: &mut &[u8]);
}

macro_rules! pack_number {
    ($($t:ty),*) => { $(
        impl Pack for $t {
            fn pack(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(&self.to_le_bytes());
            }
            fn unpack(&mut self, input: &mut &[u8]) {
                const N: usize = size_of::<$t>();
                if input.len() >= N {
                    let (head, rest) = input.split_at(N);
                    *self = <$t>::from_le_bytes(head.try_into().unwrap());
                    *input = rest;
                }
            }
        }
    )* };
}
pack_number!(u8, u16, u32, f32);

// Written as eight bytes rather than as a native word, so a state file does not
// depend on how wide a pointer is on the machine that wrote it.
impl Pack for usize {
    fn pack(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&(*self as u64).to_le_bytes());
    }
    fn unpack(&mut self, input: &mut &[u8]) {
        // All eight bytes or none: reading a partial word would leave a value
        // that was never written and, worse, leave the cursor mid-field so that
        // every field after it came back shifted.
        if input.len() >= 8 {
            let (head, rest) = input.split_at(8);
            *self = u64::from_le_bytes(head.try_into().unwrap()) as usize;
            *input = rest;
        }
    }
}

impl Pack for bool {
    fn pack(&self, out: &mut Vec<u8>) {
        out.push(*self as u8);
    }
    fn unpack(&mut self, input: &mut &[u8]) {
        let mut b = 0u8;
        b.unpack(input);
        *self = b != 0;
    }
}

impl<T: Pack, const N: usize> Pack for [T; N] {
    fn pack(&self, out: &mut Vec<u8>) {
        for v in self {
            v.pack(out);
        }
    }
    fn unpack(&mut self, input: &mut &[u8]) {
        for v in self {
            v.unpack(input);
        }
    }
}

// Only the cartridge's save RAM is a Vec, and it is always 32 KB; the length
// goes in front of it anyway so that a state file is self-describing.
//
// The length that comes back has to be the length that is already there, not
// merely a length the file can supply.  A bigger one would swallow the whole
// rest of the file into the save RAM: every later field would silently keep the
// running machine's value, the file would still account for exactly its own
// bytes, and the load would report success while handing back a machine that is
// half of one save and half of another.
impl Pack for Vec<u8> {
    fn pack(&self, out: &mut Vec<u8>) {
        self.len().pack(out);
        out.extend_from_slice(self);
    }
    fn unpack(&mut self, input: &mut &[u8]) {
        let mut n = 0usize;
        n.unpack(input);
        if n == self.len() && input.len() >= n {
            let (head, rest) = input.split_at(n);
            self.clear();
            self.extend_from_slice(head);
            *input = rest;
        }
    }
}

macro_rules! pack_struct {
    ($t:ident { $($f:ident),* $(,)? }) => {
        impl Pack for $t {
            fn pack(&self, out: &mut Vec<u8>) { $(self.$f.pack(out);)* }
            fn unpack(&mut self, input: &mut &[u8]) { $(self.$f.unpack(input);)* }
        }
    };
}

// Every field of the machine, in one list per struct, and both the reader and
// the writer are generated from it -- so a field can be forgotten but the two
// halves cannot disagree about one.  `PG_STATETEST` catches a forgotten field
// by running the machine on and restoring over it, which leaves exactly two
// deliberate omissions to name here:
//
//   Gb::rom    the cartridge.  It is an `Arc<[u8]>` shared with the loader and
//              never written; putting it in would multiply the size of every
//              state file by sixteen to carry a byte-for-byte copy of a file
//              the player already has on disk.
//   Apu::out   the samples staged for the sound card.  Host-side, not machine
//              state, and `reattach` clears it after every restore so that a
//              state does not replay a fortieth of a second of old audio.
pack_struct!(Gb {
    rom1, extram, extrambank, sram_dirty, io, video_ram, work_ram, reg8, pc,
    sp, ime, ei_delay, halt, agb, blank_frame, since_present, ppu_dot, line,
    wy_trig, n_objs, objs, bus2, mode3_end, lcd_first, lcd_line, m3, pil,
    lcd_x, fetch_state, cur_tile, tile_addr, data_addr, tile_data, bg_fifo,
    bg_size, oam_fifo, wx_trig, window_tile_x, win_fetching, insert_bg,
    in_obj, obj_phase, obj_tile, obj_flags, obj_data, joyp_delay, joyp_switch,
    dma_dest, dma_src, dma_acc, window_line, prev_cycles, cycles,
    frame_buffer, screen, presented, keys, apu, sgb
});

pack_struct!(Apu {
    enabled, prev_cycles, odd, lf_div, divider, skip_div, samples, active,
    square, wave, noise, sweep_countdown, sweep_calc_countdown,
    sweep_calc_reload, sweep_addend, sweep_shadow, sweep_completed_addend,
    unshifted_sweep, sweep_instant_done, restart_hold, noise_counting,
    noise_background_counting, noise_started_dac_off, sample_rate,
    sample_cycles, sum, sum_count, highpass, highpass_rate
});

pack_struct!(Sgb {
    on, show, cmd, bits, ready_pulse, ready_write, ready_stop, players,
    player, attr, ram_pal, pal, mask, xfer, dest, shade, frozen
});

pack_struct!(Envelope {
    locked, clock, should_lock
});

pack_struct!(Square {
    pulse_length, length_enabled, volume, volume_countdown, env, sample_index,
    surpressed, frequency, countdown, just_reloaded
});

pack_struct!(Wave {
    enable, pulse_length, length_enabled, shift, frequency, countdown, index,
    byte, just_read
});

pack_struct!(Noise {
    pulse_length, length_enabled, volume, volume_countdown, env, lfsr, narrow,
    lfsr_sample, counter, counter_countdown, countdown_reloaded,
    did_step_counter, alignment, delayed_start
});

// Why a state file was turned down: what to put in the corner of the screen,
// which has room for about twenty characters, and what to put on stderr, which
// has room for the truth.
type Rejected = (&'static str, &'static str);

// FNV-1a over the whole file but its last four bytes, which are this.  A state
// file is otherwise nothing but raw fields with no redundancy in it at all, so
// nothing in the bytes says whether they are still the bytes that were written
// -- and every field comes back without a range check, several of them straight
// into an array index.  One flipped bit was an index out of bounds, from a file
// on the player's own disk.  Thirty-two bits makes it a rejection instead.
fn state_hash(bytes: &[u8]) -> u32 {
    let mut h = 2166136261u32;
    for b in bytes {
        h = (h ^ *b as u32).wrapping_mul(16777619);
    }
    h
}

impl Gb {
    fn to_state(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(STATE_MAGIC);
        STATE_VERSION.pack(&mut out);
        self.pack(&mut out);
        state_hash(&out).pack(&mut out);
        out
    }

    // Refuses anything that is not a state file this build wrote, and says
    // which of the two it is: a file that was never a state at all, or one from
    // a build whose `Gb` was a different shape.  The second is the one that
    // happens in practice -- adding a field to the machine changes the length of
    // every state file -- and telling the player it is "unreadable" when it is
    // merely from yesterday's binary sends them looking for a corrupt disk.
    //
    // None of the three checks can tell one game's state from another's --
    // there is only one game -- and none of them is what keeps `unpack` inside
    // the buffer.  `unpack` does that itself: every field is all-or-nothing
    // against what is left, and the `is_empty` below catches a file that had
    // fewer bytes than the machine has fields.
    fn load_state(&mut self, bytes: &[u8]) -> Result<(), Rejected> {
        const CORRUPT: Rejected = ("IS CORRUPT", "is not a state file this emulator wrote");
        const OLD: Rejected =
            ("IS OLD BUILD", "was written by a build whose machine was a different shape");
        if bytes.len() < 16 || &bytes[..8] != STATE_MAGIC {
            return Err(CORRUPT);
        }
        // Damaged before different.  A file whose own checksum does not cover
        // it was truncated or rotted, whatever its length claims; a file that
        // checksums and is still the wrong length or version is intact and
        // simply not ours.  Deciding that in this order is the difference
        // between sending someone to look at their disk and sending them to
        // look for yesterday's binary.  It is also the cheaper order: the
        // length comparison has to build a whole state to have something to
        // compare against.
        let (body, sum) = bytes.split_at(bytes.len() - 4);
        let mut want = 0u32;
        want.unpack(&mut &sum[..]);
        if want != state_hash(body) {
            return Err(CORRUPT);
        }
        let mut version = 0u32;
        version.unpack(&mut &bytes[8..12]);
        if version != STATE_VERSION || bytes.len() != self.to_state().len() {
            return Err(OLD);
        }
        let mut input = &body[12..];
        self.unpack(&mut input);
        if !input.is_empty() {
            return Err(OLD);
        }
        // Intact is not the same as sane: a file this build wrote against a
        // different cartridge would restore bank registers that point past the
        // end of this one, and both are used as offsets with no further check.
        // Mask them the way the bus masks them on a write.
        self.rom1 &= (self.rom.len() - 1) & !0x3FFF;
        self.extrambank &= (self.extram.len().max(1) - 1) & !0x1FFF;
        // And the handful of fields the renderer indexes arrays with.  These
        // cannot be wrong in a file that passed the hash, so this is not a
        // check on corruption -- it is a check on a file someone made by hand.
        if self.line > 153
            || self.ppu_dot > 456
            || self.n_objs > 10
            || self.lcd_x > 160
            || !matches!(self.sgb.players, 1 | 2 | 4)
            || self.sgb.player >= self.sgb.players
        {
            return Err(CORRUPT);
        }
        Ok(())
    }
}

// -----------------------------------------------------------------------------
// The window.  Everything from here to the audio banner is the player's side of
// the emulator -- keyboard, sound device, save states, the overlay -- and none
// of it is emulation.
//
// It is also the one part of this file that no tape measures: verify/mkharness.py
// cuts the file from `struct App` to the audio banner, so the harness never sees
// it.  It compiles, and that is the whole of its coverage.  A change here has to
// be checked by running the emulator and looking at it.
//
// The design rule for everything below: it should be good with no configuration
// at all.  There is no settings menu, no config file and no key rebinding.  The
// pause screen lists every key there is, which is the whole of the manual.
// -----------------------------------------------------------------------------

// How much sound to keep queued ahead of the sound card.  This is the audio
// latency, and -- because the emulator produces a frame's picture and a frame's
// sound in the same breath, then shows the picture at once -- it is also how far
// ahead of the sound the picture runs.  It used to be the size of the whole ring
// buffer, a measured 92 ms, which is enough to hear a menu blip land after the
// cursor has already moved.  Two frames is under the threshold where anyone can
// tell, and the ring holds two and a half times this, so a late frame still
// costs nothing.
const AUDIO_LATENCY_MS: usize = 40;

// How long the sound device is allowed to ask for nothing before the loop stops
// believing it.  The emulator's speed is the sound card's crystal, which is a
// good clock right up until the device stops running -- and then it is not a
// slow clock, it is a stopped one, and the game stops with it.  A quarter of a
// second is far longer than the ring can legitimately stay full and far shorter
// than anyone would sit looking at a frozen picture.
const AUDIO_DEAD_FRAMES: u32 = 15;

// The most real time the loop will ever try to make up in one go.  Anything
// longer than this is a stall rather than a hiccup, and `wall_frames` throws it
// away instead.
const MAX_CATCHUP: usize = 4;

// Left shift runs this many frames of the game per frame of real time.  The emulator itself manages
// about fifteen times real time on one core, so this is comfortable rather than
// ambitious -- fast enough to skip a route, slow enough not to overshoot a menu.
const FAST_FORWARD: usize = 5;

// Rewind keeps a snapshot every sixth frame and plays them back one per drawn
// frame, so holding Q runs the game backwards at six times speed and lands on a
// tenth of a second.  A snapshot is the whole machine -- measured at 286 KB, two
// thirds of which is the two screen-sized pixel buffers -- so the count is what
// sets the memory: 200 of them is twenty seconds of history for 57 MB, against a
// 131 MB floor that the GPU stack costs before any of this.  Twenty seconds is
// enough to take back any single mistake, which is all rewind is for.
const REWIND_EVERY: u32 = 6;
const REWIND_STATES: usize = 200;

// Toasts sit in the corner for a second and a half.
const TOAST_FRAMES: u32 = 90;

// Volume is eleven steps of a squared taper: linear gain sounds like almost
// nothing happens until the last two steps, and squaring puts the halfway
// position at a plausible -12 dB.  Step zero is silence, and is the mute.
const VOLUME_STEPS: i32 = 10;

// The sound device, and the lock-free ring the emulator feeds it through.
struct Audio {
    _stream: cpal::Stream,
    ring: rtrb::Producer<f32>,
    rate: u32,
    // How many samples fit in the ring, kept here rather than recomputed at the
    // point of use: the pacing subtracts the free slots from it, so a capacity
    // that disagreed with the real one would quietly bias the whole frame rate.
    cap: usize,
}

struct App {
    gb: Gb,
    rom: Arc<[u8]>,
    window: Option<Arc<Window>>,
    pixels: Option<Pixels<'static>>,
    audio: Option<Audio>,
    // Real frames that have gone by with the sound device asking for nothing,
    // and whether that has gone on long enough to give up on it and go back to
    // pacing the game on the wall clock.
    starved: u32,
    deaf: bool,
    // What the .sav on disk currently holds, so that the only writes to it are
    // the ones that would change it.
    saved: Vec<u8>,
    // Where the ROM is, so that save states can sit beside it like the .sav
    // does, and where the .sav itself went.
    rom_path: std::path::PathBuf,
    sav_path: std::path::PathBuf,
    // The neighbour every battery save is written to before it is renamed over
    // `sav_path`.  Kept as a field so the rename cannot ever be handed a path
    // built differently from the one the file was written to.
    tmp_path: std::path::PathBuf,
    // The composed 160x144 picture: the game, plus anything the overlay put on
    // top of it, in the RGBA bytes the surface wants.
    frame: Vec<u8>,

    // Modifier state, and the buttons the keyboard is actually holding down.
    // What the keyboard is holding, which is not what the machine sees: turbo
    // adds presses on top of this, so `apply_keys` recomputes the machine's
    // eight buttons from here every frame rather than editing them in place.
    alt: bool,
    ctrl: bool,
    held: [bool; 8],
    turbo: [bool; 2], // A (U), B (I)
    phase: u32,

    fast: bool,
    rewinding: bool,
    // Zero to VOLUME_STEPS.  Not saved anywhere: there is no config file, and a
    // volume that comes back at whatever it was three days ago is a worse
    // default than one that comes back at full.
    volume: i32,
    // Which palettes C is currently showing.  This lives here and not in the
    // machine because it is a preference of the person watching, not a fact
    // about the Game Boy: `sgb.show` is where the renderer reads it, but
    // `sgb.show` is cloned by every rewind snapshot and packed into every state
    // file, so left to itself it silently reverts to whatever it was when the
    // snapshot was taken.  `reattach` puts this back over it.
    colour: bool,
    paused: bool,

    slots: [Option<Box<Gb>>; 4],
    rewind: VecDeque<Box<Gb>>,
    since_snapshot: u32,

    // When the next frame is due with no sound device to pace against, and when
    // the picture may next be redrawn.
    next_frame: Instant,
    next_present: Instant,

    // Whether the last redraw's failure has already been said out loud.
    complained: bool,

    toast: String,
    toast_left: u32,
    shots: u32,
}

// monogram, by datagoblin -- https://datagoblin.itch.io/monogram, CC0.  The
// source is monogram-bitmap.json in the repository root; this is the printable
// ASCII of it, five columns wide and nine rows tall, one bit per pixel with the
// low bit leftmost.  It is inlined rather than loaded so that the emulator stays
// one file and one binary with nothing to install beside it.
const FONT: [[u8; 9]; 95] = [
    [0,0,0,0,0,0,0,0,0],[4,4,4,4,4,0,4,0,0],[10,10,10,0,0,0,0,0,0],[0,10,31,10,10,31,10,0,0],[4,30,5,14,20,15,4,0,0],
    [17,17,8,4,2,17,17,0,0],[6,9,9,30,9,9,22,0,0],[4,4,4,0,0,0,0,0,0],[8,4,4,4,4,4,8,0,0],[2,4,4,4,4,4,2,0,0],
    [0,4,21,14,21,4,0,0,0],[0,4,4,31,4,4,0,0,0],[0,0,0,0,0,4,4,2,0],[0,0,0,31,0,0,0,0,0],[0,0,0,0,0,4,4,0,0],
    [16,16,8,4,2,1,1,0,0],[14,17,25,21,19,17,14,0,0],[4,6,4,4,4,4,31,0,0],[14,17,16,8,4,2,31,0,0],[14,17,16,12,16,17,14,0,0],
    [18,18,17,31,16,16,16,0,0],[31,1,15,16,16,17,14,0,0],[14,1,1,15,17,17,14,0,0],[31,16,16,8,4,4,4,0,0],[14,17,17,14,17,17,14,0,0],
    [14,17,17,30,16,17,14,0,0],[0,4,4,0,0,4,4,0,0],[0,4,4,0,0,4,4,2,0],[0,24,6,1,6,24,0,0,0],[0,0,31,0,31,0,0,0,0],
    [0,3,12,16,12,3,0,0,0],[14,17,16,8,4,0,4,0,0],[14,25,21,21,25,1,14,0,0],[14,17,17,17,31,17,17,0,0],[15,17,17,15,17,17,15,0,0],
    [14,17,1,1,1,17,14,0,0],[15,17,17,17,17,17,15,0,0],[31,1,1,15,1,1,31,0,0],[31,1,1,15,1,1,1,0,0],[14,17,1,29,17,17,14,0,0],
    [17,17,17,31,17,17,17,0,0],[31,4,4,4,4,4,31,0,0],[16,16,16,16,17,17,14,0,0],[17,9,5,3,5,9,17,0,0],[1,1,1,1,1,1,31,0,0],
    [17,27,21,17,17,17,17,0,0],[17,17,19,21,25,17,17,0,0],[14,17,17,17,17,17,14,0,0],[15,17,17,15,1,1,1,0,0],[14,17,17,17,17,17,14,24,0],
    [15,17,17,15,17,17,17,0,0],[14,17,1,14,16,17,14,0,0],[31,4,4,4,4,4,4,0,0],[17,17,17,17,17,17,14,0,0],[17,17,17,17,10,10,4,0,0],
    [17,17,17,17,21,27,17,0,0],[17,17,10,4,10,17,17,0,0],[17,17,10,4,4,4,4,0,0],[31,16,8,4,2,1,31,0,0],[12,4,4,4,4,4,12,0,0],
    [1,1,2,4,8,16,16,0,0],[6,4,4,4,4,4,6,0,0],[4,10,17,0,0,0,0,0,0],[0,0,0,0,0,0,31,0,0],[2,4,0,0,0,0,0,0,0],
    [0,0,30,17,17,17,30,0,0],[1,1,15,17,17,17,15,0,0],[0,0,14,17,1,17,14,0,0],[16,16,30,17,17,17,30,0,0],[0,0,14,17,31,1,14,0,0],
    [12,18,2,15,2,2,2,0,0],[0,0,30,17,17,17,30,16,14],[1,1,15,17,17,17,17,0,0],[4,0,6,4,4,4,31,0,0],[16,0,24,16,16,16,16,17,14],
    [1,1,17,9,7,9,17,0,0],[3,2,2,2,2,2,28,0,0],[0,0,15,21,21,21,21,0,0],[0,0,15,17,17,17,17,0,0],[0,0,14,17,17,17,14,0,0],
    [0,0,15,17,17,17,15,1,1],[0,0,30,17,17,17,30,16,16],[0,0,13,19,1,1,1,0,0],[0,0,30,1,14,16,15,0,0],[2,2,15,2,2,2,28,0,0],
    [0,0,17,17,17,17,30,0,0],[0,0,17,17,17,10,4,0,0],[0,0,17,17,21,21,10,0,0],[0,0,17,10,4,10,17,0,0],[0,0,17,17,17,17,30,16,14],
    [0,0,31,8,4,2,31,0,0],[8,4,4,2,4,4,8,0,0],[4,4,4,4,4,4,4,0,0],[2,4,4,8,4,4,2,0,0],[0,0,18,13,0,0,0,0,0],
];

// Five columns and nine rows of ink, one blank column between characters and
// one blank row between lines.  That is 26 characters across the panel and 14
// lines down it, which is what the pause screen is laid out for.
const GLYPH_W: i32 = 5;
const GLYPH_H: i32 = 9;
const ADVANCE: i32 = 6;
const LINE: i32 = 9;
// Dark around the ink inside a label, and clear of the panel edge outside it.
const PAD: i32 = 3;
const MARGIN: i32 = 3;
const PANEL: [u8; 3] = [16, 16, 16];
const INK: [u8; 3] = [255, 255, 255];
const KEYCAP: [u8; 3] = [255, 214, 92];

impl App {
    // --- drawing ----------------------------------------------------------
    // Everything the overlay draws goes straight into the 160x144 buffer the
    // game drew, before it is scaled up.  That is the point: the text is made of
    // the same pixels as the game and is magnified by the same integer factor,
    // so it stays crisp and looks like it belongs to the machine rather than to
    // the desktop.

    fn dot(buf: &mut [u8], x: i32, y: i32, c: [u8; 3]) {
        if (0..160).contains(&x) && (0..144).contains(&y) {
            let i = (y as usize * 160 + x as usize) * 4;
            buf[i..i + 3].copy_from_slice(&c);
        }
    }

    fn box_fill(buf: &mut [u8], x: i32, y: i32, w: i32, h: i32, c: [u8; 3]) {
        for yy in y..y + h {
            for xx in x..x + w {
                Self::dot(buf, xx, yy, c);
            }
        }
    }

    fn glyphs(buf: &mut [u8], x: i32, y: i32, s: &str, c: [u8; 3]) {
        for (i, ch) in s.bytes().enumerate() {
            let g = FONT[(ch.clamp(32, 126) - 32) as usize];
            for (row, bits) in g.iter().enumerate() {
                for col in 0..GLYPH_W {
                    if bits >> col & 1 != 0 {
                        Self::dot(buf, x + i as i32 * ADVANCE + col, y + row as i32, c);
                    }
                }
            }
        }
    }

    // Text with a one-pixel drop shadow, so it stays legible over both a dark
    // cave and a white menu without anything having to know which it is over.
    // Inside a label there is nothing to stay legible against -- the panel is
    // already almost black -- so `label` draws the glyphs alone.  It has to: a
    // shadow that cannot be seen still takes up a pixel, and reserving room for
    // it is what pushed every label one pixel up and to the left.
    fn text(buf: &mut [u8], x: i32, y: i32, s: &str, c: [u8; 3]) {
        Self::glyphs(buf, x + 1, y + 1, s, [0, 0, 0]);
        Self::glyphs(buf, x, y, s, c);
    }

    fn text_w(s: &str) -> i32 {
        s.len() as i32 * ADVANCE - 1
    }

    // Which rows of the glyph cell a string actually puts ink on.
    //
    // Every glyph reserves nine rows so that descenders have somewhere to go,
    // but a line of capitals only marks the top seven, and `>` only marks the
    // middle five.  A box drawn around the reserved cell therefore looks
    // top-heavy on capitals and badly off-centre on symbols, which is exactly
    // what the first version of the toast and the speed marker did.  Measure the
    // ink and put the box round that instead.
    fn ink_rows(s: &str) -> (i32, i32) {
        let (mut top, mut bot) = (GLYPH_H, -1);
        for ch in s.bytes() {
            for (r, bits) in FONT[(ch.clamp(32, 126) - 32) as usize].iter().enumerate() {
                if *bits != 0 {
                    top = top.min(r as i32);
                    bot = bot.max(r as i32);
                }
            }
        }
        if bot < 0 { (0, 0) } else { (top, bot) }
    }

    // How big the box round a label is: exactly the ink, with PAD on each side.
    fn label_size(s: &str) -> (i32, i32) {
        let (top, bot) = Self::ink_rows(s);
        (Self::text_w(s) + 2 * PAD, bot - top + 1 + 2 * PAD)
    }

    // A label in a box, positioned by the box's top-left corner.  The text is
    // shifted up by however many rows of the glyph cell it does not use, so that
    // the gap comes out as exactly PAD on all four sides whatever the string is
    // -- capitals, which never touch the descender rows, and `>` and `<`, which
    // only touch the middle five.
    fn label(buf: &mut [u8], x: i32, y: i32, s: &str, c: [u8; 3]) {
        let (w, h) = Self::label_size(s);
        let (top, _) = Self::ink_rows(s);
        Self::box_fill(buf, x, y, w, h, PANEL);
        Self::glyphs(buf, x + PAD, y + PAD - top, s, c);
    }

    fn say(&mut self, msg: impl Into<String>) {
        self.toast = msg.into();
        self.toast_left = TOAST_FRAMES;
    }

    // The pause screen, which is also the manual.  Anything the emulator can do
    // is on it; there is nowhere else to look.
    fn draw_pause(buf: &mut [u8]) {
        // Hard enough that the game underneath cannot compete with the text.
        // A fifth was not: Blue's menus are mostly white, and white over five is
        // still brighter than the panel this draws on.
        for px in buf.as_chunks_mut::<4>().0 {
            for ch in &mut px[..3] {
                *ch /= 8;
            }
        }
        const KEYS: [(&str, &str); 14] = [
            ("WASD", "MOVE"),
            ("J  K", "A  B"),
            ("ENTER", "START"),
            ("BKSPACE", "SELECT"),
            ("SHIFT", "FAST FORWARD"),
            ("U  I", "TURBO A  B"),
            ("Q", "REWIND"),
            ("F1-F4", "SAVE STATE"),
            ("1-4", "LOAD STATE"),
            ("-  =", "VOLUME"),
            ("C", "COLOUR MODE"),
            ("F12", "SCREENSHOT"),
            ("ALT+ENT", "FULLSCREEN"),
            ("CTRL+R", "RESET"),
        ];
        // Lay the whole thing out from what it actually contains, and centre
        // that, rather than from numbers picked by eye.  The columns were hard
        // coded before, which left the block against the left edge with a
        // three-character gap on the right, and one pixel of margin above it
        // against eight below.
        //
        // Every string here is capitals and digits, so all of them ink from the
        // top row of the cell; the rows are drawn on a fixed baseline rather
        // than shifted per string, which is what keeps them level when one of
        // them is a Q and drops below the line.
        // Nine rather than eight so that the block comes to an even width and
        // the two side margins land on the same number; a pixel of gutter is
        // free and an off-centre panel is not.
        const GUTTER: i32 = 9;
        const TITLE_GAP: i32 = 5;
        // The way out is the one thing on here that has to be found without
        // reading, so it is the heading rather than the fourteenth row.
        const TITLE: &str = "PAUSED - ESC RESUMES";

        let keys_w = KEYS.iter().map(|(k, _)| Self::text_w(k)).max().unwrap();
        let what_w = KEYS.iter().map(|(_, w)| Self::text_w(w)).max().unwrap();
        // One more than the ink each way, for the drop shadow, which over the
        // dimmed game is visible and so counts towards the block.
        let block_w = keys_w + GUTTER + what_w + 1;
        let x = (160 - block_w) / 2;

        let (title_top, title_bot) = Self::ink_rows(TITLE);
        let title_h = title_bot - title_top + 2;
        let last = KEYS[KEYS.len() - 1];
        let last_bot = Self::ink_rows(last.0).1.max(Self::ink_rows(last.1).1);
        let rows_h = (KEYS.len() as i32 - 1) * LINE + last_bot + 2;
        let y = (144 - (title_h + TITLE_GAP + rows_h)) / 2;

        Self::text(buf, (160 - (Self::text_w(TITLE) + 1)) / 2, y - title_top, TITLE, INK);
        for (i, (key, what)) in KEYS.iter().enumerate() {
            let row = y + title_h + TITLE_GAP + i as i32 * LINE;
            Self::text(buf, x, row, key, KEYCAP);
            Self::text(buf, x + keys_w + GUTTER, row, what, [230, 230, 230]);
        }
    }

    fn draw_overlay(&mut self, buf: &mut [u8]) {
        if self.paused {
            Self::draw_pause(buf);
        } else {
            // A corner marker while a speed key is held, so it is never a
            // mystery why the game is behaving strangely.
            let mark = if self.rewinding {
                Some("<<")
            } else if self.fast {
                Some(">>")
            } else {
                None
            };
            if let Some(m) = mark {
                let (w, _) = Self::label_size(m);
                Self::label(buf, 160 - MARGIN - w, MARGIN, m, KEYCAP);
            }
        }
        // Top left, not bottom left.  The bottom third of a Game Boy screen is
        // where Blue puts its dialogue box, and that is the one thing on screen
        // being actively read; the top is scenery.  Messages are kept short
        // enough that the widest of them cannot reach the speed marker.
        //
        // Drawn last and over everything, the pause screen included.  Half the
        // keys that produce one work while paused -- save state, load state,
        // volume, colour, reset -- and every one of them used to be answered
        // with nothing at all, which reads as the key not working.
        if self.toast_left > 0 {
            Self::label(buf, MARGIN, MARGIN, &self.toast, INK);
        }
    }
}

impl App {
    // --- the things the keys do ------------------------------------------

    fn state_path(&self, slot: usize) -> std::path::PathBuf {
        self.rom_path.with_extension(format!("state{}", slot + 1))
    }

    // Kept in memory *and* written beside the ROM.  The copy in memory is what
    // makes loading instant; the file is what makes a state outlive the window.
    fn save_state(&mut self, slot: usize) {
        self.slots[slot] = Some(Box::new(self.gb.clone()));
        let path = self.state_path(slot);
        match fs::write(&path, self.gb.to_state()) {
            Ok(()) => self.say(format!("SAVED STATE {}", slot + 1)),
            Err(_) => self.say(format!("STATE {} WRITE FAILED", slot + 1)),
        }
    }

    fn load_state(&mut self, slot: usize) {
        // Nothing in memory means either an empty slot or a state written by an
        // earlier run, so the file is worth a look before giving up.
        if self.slots[slot].is_none()
            && let Ok(bytes) = fs::read(self.state_path(slot))
        {
            let mut gb = self.gb.clone();
            match gb.load_state(&bytes) {
                Ok(()) => self.slots[slot] = Some(Box::new(gb)),
                Err((short, long)) => {
                    eprintln!("{}: {long}", self.state_path(slot).display());
                    self.say(format!("STATE {} {short}", slot + 1));
                    return;
                }
            }
        }
        match &self.slots[slot] {
            Some(state) => {
                self.gb.clone_from(state);
                self.reattach();
                // The state carries its own cartridge RAM, so the file on disk
                // is now out of date with the machine.  Say so and it is written
                // back at the end of this frame.
                self.gb.sram_dirty = true;
                self.rewind.clear();
                self.say(format!("LOADED STATE {}", slot + 1));
            }
            None => self.say(format!("STATE {} IS EMPTY", slot + 1)),
        }
    }

    // Everything about the machine that does not belong to the machine, put
    // back after something replaced it wholesale -- a reset, a state load, a
    // rewind.  The sound card did not change when the machine did, and neither
    // did the person watching: a state file carries the sample rate and the
    // colour mode of the machine that wrote it, a rewind snapshot carries the
    // ones from twenty seconds ago, and a brand new `Gb` carries neither.
    fn reattach(&mut self) {
        apu_tune(&mut self.gb.apu, self.audio.as_ref().map_or(0, |a| a.rate));
        // With no sound device nothing drains `apu.out`, and a state file
        // written on a machine that had one carries its sample rate: the APU
        // would come back rendering into a buffer no one ever empties, a third
        // of a megabyte a second, copied again into every rewind snapshot.
        // Handing it a rate of zero is what stops it rendering at all, so the
        // `None` case has to be said out loud rather than skipped.
        self.gb.apu.out.clear();
        self.gb.sgb.show = self.colour;
    }

    fn reset(&mut self) {
        let extram = std::mem::take(&mut self.gb.extram);
        self.gb = Gb::new(self.rom.clone(), extram);
        self.gb.sgb.on = true;
        // `Gb::new` starts a machine that has not touched its cartridge RAM, so
        // a write the game had made but that had not yet reached the disk would
        // have been forgotten here.  Ask for one comparison; it costs a memcmp.
        self.gb.sram_dirty = true;
        self.reattach();
        self.rewind.clear();
        self.say("RESET");
    }

    // Beside the ROM, like the battery save and the save states, and not in
    // whatever directory the emulator happened to be started from -- which for
    // anything launched from a desktop is the home directory or `/`.
    fn screenshot(&mut self) {
        let (name, path) = loop {
            self.shots += 1;
            let name = format!("shot-{:03}.png", self.shots);
            let path = self.rom_path.with_file_name(&name);
            if !path.exists() {
                break (name, path);
            }
        };
        match write_png(&path, &self.gb.screen) {
            Ok(()) => self.say(format!("SAVED {name}")),
            Err(e) => {
                eprintln!("could not write {}: {e}", path.display());
                self.say("SCREENSHOT FAILED");
            }
        }
    }

    // Buttons the machine should see this frame: what the keyboard is holding,
    // plus whatever turbo is pulsing.  Two frames on and two off is about
    // fifteen presses a second, which is faster than anyone mashes and slow
    // enough that Blue's text engine registers every one of them.
    fn apply_keys(&mut self) {
        let mut k = self.held;
        let on = self.phase % 4 < 2;
        for (i, key) in [(0usize, 7usize), (1, 6)] {
            if self.turbo[i] && on {
                k[key] = true;
            }
        }
        self.gb.set_keys(k);
    }
}

impl ApplicationHandler for App {
    // The window is created here rather than in `main` because winit only hands
    // out a display connection once the event loop is running.
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("pokegb")
            // Five times the Game Boy's panel, which is a good size on a 1080p
            // desktop.  Resizable, but never below one-to-one -- `pixels` scales
            // by whole numbers only, so every size in between letterboxes to the
            // largest whole multiple that fits and the pixels stay square.
            .with_inner_size(PhysicalSize::new(800, 720))
            .with_min_inner_size(PhysicalSize::new(160, 144));
        let window = Arc::new(
            event_loop.create_window(attrs).unwrap_or_else(|e| die("could not open a window", e)),
        );
        let size = window.inner_size();
        let surface = SurfaceTexture::new(size.width, size.height, window.clone());
        // Nothing sensible to do about a machine with no GPU this can run on,
        // but a sentence about it beats a backtrace.
        let pixels = Pixels::new(160, 144, surface)
            .unwrap_or_else(|e| die("could not get a drawing surface", e));
        self.pixels = Some(pixels);
        self.window = Some(window);
    }

    // Everything the window has to say: closing, resizing, the modifier keys,
    // and -- the bulk of it -- every key this emulator binds.
    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),

            WindowEvent::Resized(size) => {
                // Minimising sends Resized(0, 0) on some platforms, which is not
                // a size a surface can take.
                if let (Some(pixels), 1.., 1..) = (&mut self.pixels, size.width, size.height) {
                    // Not fatal.  A surface that cannot be resized is a bad
                    // frame, and taking the whole emulator down over one -- in
                    // the middle of a game, with a save state the player has not
                    // taken -- is the wrong trade.
                    if let Err(e) = pixels.resize_surface(size.width, size.height) {
                        eprintln!("resize: {e}");
                    }
                }
            }

            WindowEvent::ModifiersChanged(modifiers) => {
                self.alt = modifiers.state().alt_key();
                self.ctrl = modifiers.state().control_key();
            }

            // A key released while the window is unfocused never reaches us, so
            // anything held down has to be let go of here or it stays down.
            //
            // The game is deliberately *not* paused.  It used to be, because a
            // window manager stops asking a hidden window for frames and winit's
            // event loop then stops going round at all -- measured here at two
            // iterations every two seconds against nine thousand -- so a
            // backgrounded emulator cannot keep time however it is written.  But
            // that stall needs no help: `wall_frames` throws away anything more
            // than a quarter of a second of missed time rather than sprinting
            // through it, and the sound ring drains to silence on its own.
            // Pausing on top of that bought nothing, and under a
            // focus-follows-mouse window manager it stopped the game every time
            // the pointer crossed the window.
            WindowEvent::Focused(false) => {
                self.held = [false; 8];
                self.turbo = [false; 2];
                self.alt = false;
                self.ctrl = false;
                self.fast = false;
                self.rewinding = false;
            }

            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                let tap = down && !event.repeat;
                if let PhysicalKey::Code(code) = event.physical_key {
                    // Only the press is swallowed.  Swallowing the release too
                    // leaves Start held down when alt is taken after Enter.
                    if code == KeyCode::Enter && self.alt && down {
                        if tap && let Some(window) = &self.window {
                            let full = window.fullscreen().is_none();
                            window.set_fullscreen(full.then_some(Fullscreen::Borderless(None)));
                        }
                        return;
                    }
                    if code == KeyCode::KeyR && self.ctrl {
                        if tap {
                            self.reset();
                        }
                        return;
                    }
                    match code {
                        KeyCode::Escape => {
                            if tap {
                                self.paused = !self.paused;
                            }
                            return;
                        }
                        KeyCode::ShiftLeft | KeyCode::ShiftRight => {
                            self.fast = down;
                            return;
                        }
                        KeyCode::KeyQ => {
                            self.rewinding = down;
                            return;
                        }
                        KeyCode::KeyU => {
                            self.turbo[0] = down;
                            return;
                        }
                        KeyCode::KeyI => {
                            self.turbo[1] = down;
                            return;
                        }
                        // C switches between the colours the game sent over the
                        // SGB link and the single palette a GBC or GBA boot ROM
                        // picks from the title.  The machine is an SGB either
                        // way, so the game has already sent its palettes and the
                        // switch is nothing but which of the two gets drawn.
                        KeyCode::KeyC => {
                            if tap {
                                self.colour = !self.colour;
                                self.gb.sgb.show = self.colour;
                                let m = if self.colour { "SUPER GAME BOY" } else { "GAME BOY COLOR" };
                                self.say(m);
                            }
                            return;
                        }
                        // Minus and equals, which are the same two keys whether
                        // they are labelled with a plus or not.  Repeats count,
                        // so holding one runs the volume down or up.
                        KeyCode::Minus | KeyCode::Equal => {
                            if down {
                                let step = if code == KeyCode::Minus { -1 } else { 1 };
                                self.volume = (self.volume + step).clamp(0, VOLUME_STEPS);
                                let pct = self.volume * 100 / VOLUME_STEPS;
                                let m = if self.volume == 0 {
                                    "MUTED".to_string()
                                } else {
                                    format!("VOLUME {pct}%")
                                };
                                self.say(m);
                            }
                            return;
                        }
                        KeyCode::F12 => {
                            if tap {
                                self.screenshot();
                            }
                            return;
                        }
                        _ => {}
                    }
                    // F1 to F4 write a save state, 1 to 4 read one back.  Both
                    // go through a file beside the ROM, so a state outlives the
                    // window; the copy kept in memory is only what makes loading
                    // one instant.
                    let fkeys = [KeyCode::F1, KeyCode::F2, KeyCode::F3, KeyCode::F4];
                    let nkeys = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4];
                    if let Some(i) = fkeys.iter().position(|k| *k == code) {
                        if tap {
                            self.save_state(i);
                        }
                        return;
                    }
                    if let Some(i) = nkeys.iter().position(|k| *k == code) {
                        if tap {
                            self.load_state(i);
                        }
                        return;
                    }
                    // The order is the one `update_joyp` reads the array in,
                    // which is the order the movie files write it: down, up,
                    // left, right, start, select, B, A.  B before A -- so the
                    // left-hand key of each pair, J and U, is the *A* button,
                    // which is index 7.  The pause screen and the README both
                    // had that pair round the wrong way for a while; the tapes
                    // drive `set_keys` directly and never see this table, so
                    // nothing here could have caught it.
                    let key = match code {
                        KeyCode::KeyS => 0,
                        KeyCode::KeyW => 1,
                        KeyCode::KeyA => 2,
                        KeyCode::KeyD => 3,
                        KeyCode::Enter => 4,
                        KeyCode::Backspace => 5,
                        KeyCode::KeyJ => 7,
                        KeyCode::KeyK => 6,
                        _ => return,
                    };
                    self.held[key] = down;
                }
            }

            WindowEvent::RedrawRequested => {
                self.present();
            }

            _ => {}
        }
    }

    // winit calls this every time round the loop, which -- with the control flow
    // set to wake a millisecond from now -- is a thousand times a second.  That
    // is the emulator's heartbeat: `advance` decides how much of it is actually
    // due, and the picture is asked for separately, at most sixty times a
    // second, because nothing is gained by drawing the same frame twice.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let changed = self.advance(now);
        if changed && now >= self.next_present {
            self.next_present = (self.next_present + Duration::from_micros(16_667)).max(now);
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(now + Duration::from_millis(1)));
    }
}

impl App {
    // --- the frame loop ---------------------------------------------------

    // How much real time has gone by since the last turn of this loop, counted
    // in Game Boy frames.  A frame is 70224 cycles of a 4.194304 MHz clock,
    // which is 16.742 ms -- 59.727 Hz, and emphatically not 60.
    //
    // **Every rate in the player layer is derived from this and never from the
    // number of times round the loop.** `about_to_wait` runs about a thousand
    // times a second and the game runs at sixty, and confusing the two is the
    // one mistake this file keeps making: it has already made a toast last 90
    // milliseconds instead of a second and a half, turned turbo from a clean
    // two-on two-off into aliasing noise, run fast-forward at whatever multiple
    // the host CPU happened to manage rather than five, and emptied twenty
    // seconds of rewind history in a fifth of a second.
    fn wall_frames(&mut self, now: Instant) -> usize {
        const PERIOD: Duration = Duration::from_nanos(70224 * 1_000_000_000 / CLOCK as u64);
        let mut real = 0;
        while now >= self.next_frame && real < MAX_CATCHUP {
            self.next_frame += PERIOD;
            real += 1;
        }
        // Coming back from a stall -- a window manager stops asking a hidden
        // window for frames, and winit's loop then stops going round at all --
        // give up on the frames that were missed rather than sprinting through
        // them.  This is why losing focus needs no special handling.
        if now > self.next_frame + Duration::from_millis(250) {
            self.next_frame = now;
        }
        real
    }

    // How many frames of the game to emulate this turn, given that many frames
    // of real time have passed.  Paused: none.  Rewinding: none, because the
    // picture comes out of the history instead.  Fast-forwarding: that multiple
    // of real time.  Otherwise: however many it takes to top the sound back up
    // to AUDIO_LATENCY_MS, which is what keeps the emulator running at exactly
    // the speed of the sound card's crystal rather than the speed of the
    // monitor -- and, with no sound device to follow, real time.
    fn frames_due(&self, real: usize) -> usize {
        if self.paused || self.rewinding {
            return 0;
        }
        if self.fast {
            return real * FAST_FORWARD;
        }
        if let Some(audio) = &self.audio
            && !self.deaf
        {
            let target = audio.rate as usize * AUDIO_LATENCY_MS / 1000 * 2;
            let queued = audio.cap - audio.ring.slots();
            // Whole frames only; the remainder is picked up next time.  The cap
            // never binds in normal running -- a whole ring's deficit is under
            // three frames and the loop turns a thousand times a second -- but
            // it is what stops a sound card that has stopped taking samples from
            // reading as "starving" and being answered with everything the CPU
            // can produce.  Anything the sound device says beyond real time is
            // wrong; only fast-forward is allowed to outrun the clock.
            let want = target.saturating_sub(queued) * CLOCK as usize
                / (70224 * 2 * audio.rate as usize);
            return want.min(MAX_CATCHUP);
        }
        real
    }

    // Run the machine forward by whatever is due, hand the sound over, and save
    // the cartridge if it asked.  This is called from `about_to_wait` -- not
    // from the redraw handler -- so that the game keeps its own time whatever
    // the display is doing.  Emulating inside the redraw handler tied the speed
    // of the game to the compositor: on a 144 Hz monitor with no sound device it
    // ran at 144 frames a second, and behind another window, where a compositor
    // stops asking for frames at all, it slowed to a crawl with the music still
    // playing.
    fn advance(&mut self, now: Instant) -> bool {
        let real = self.wall_frames(now);

        // A toast belongs to the player, not to the game, so it fades on real
        // time -- the same second and a half whether the game underneath is
        // paused, rewinding, or running at five times speed.
        self.toast_left = self.toast_left.saturating_sub(real as u32);

        // Rewind plays the history back one snapshot per real frame, and one was
        // taken every REWIND_EVERY frames, so holding Q runs the game backwards
        // at exactly that multiple.  Popping once per turn of the loop instead
        // ran it back at a thousand frames a second and emptied the whole
        // twenty-second history in a fifth of a second.
        // Not while paused: `frames_due` already refuses to run the game
        // forward on the pause screen, and running it *backwards* there --
        // invisibly, under the panel, draining the history as it went -- was
        // the one direction that was still allowed.
        if self.rewinding && !self.paused {
            for _ in 0..real {
                let Some(state) = self.rewind.pop_back() else { break };
                self.gb.clone_from(&state);
                // The snapshot carries its own cartridge RAM, so the file on
                // disk may now be ahead of the machine.
                self.gb.sram_dirty = true;
            }
            // The snapshot came out of the machine, so it carries the machine's
            // copy of the things that are not the machine's to keep.
            self.reattach();
        }

        // `phase` counts *frames of the game*: turbo is an input to the machine
        // and has to pulse on the machine's clock, not the host's.
        let due = self.frames_due(real);
        // A sound device that stops taking samples never asks for another frame,
        // and the game stops dead with it: no picture, no sound, and nothing to
        // do but restart.  Unplugging a USB headset is enough.  So watch the
        // wall clock alongside the ring, and when the two disagree for long
        // enough, believe the wall clock.  Nothing needs undoing if the device
        // comes back -- real time is what the no-sound-card path runs on anyway.
        if !self.deaf && !self.paused && !self.rewinding && self.audio.is_some() {
            self.starved = if due > 0 { 0 } else { self.starved + real as u32 };
            if self.starved >= AUDIO_DEAD_FRAMES {
                self.deaf = true;
                self.say("SOUND STOPPED");
            }
        }
        for _ in 0..due {
            self.phase = self.phase.wrapping_add(1);
            self.apply_keys();
            self.gb.run_until_present();
            self.since_snapshot += 1;
            if self.since_snapshot >= REWIND_EVERY {
                self.since_snapshot = 0;
                if self.rewind.len() == REWIND_STATES {
                    // Reuse the oldest snapshot's allocations rather than
                    // freeing and allocating a quarter of a megabyte per frame.
                    let mut old = self.rewind.pop_front().unwrap();
                    (*old).clone_from(&self.gb);
                    self.rewind.push_back(old);
                } else {
                    self.rewind.push_back(Box::new(self.gb.clone()));
                }
            }
        }

        // Fast-forwarding and rewinding produce sound at the wrong speed, which
        // is unpleasant rather than informative, so it is thrown away and the
        // ring runs dry into silence.  Pausing does the same by producing none.
        if self.fast || self.rewinding {
            self.gb.apu.out.clear();
        } else if let Some(audio) = &mut self.audio {
            // Volume is applied here, on the way out, and not inside the APU:
            // the emulator's own samples stay exactly what the tapes compare.
            let g = self.volume as f32 / VOLUME_STEPS as f32;
            let gain = g * g;
            // Left and right have to move together: the callback pops them in
            // pairs, so dropping one of a pair would swap the speakers for the
            // rest of the run.  There is always room, because `frames_due` only
            // ever asks for what fits.
            for pair in self.gb.apu.out.as_chunks::<2>().0 {
                if audio.ring.slots() < 2 {
                    break;
                }
                let _ = audio.ring.push(pair[0] * gain);
                let _ = audio.ring.push(pair[1] * gain);
            }
            self.gb.apu.out.clear();
        }

        // `sram_dirty` only says the machine touched cartridge RAM.  Blue sets
        // it a few times per save and never otherwise, but rewinding and loading
        // a state set it too, sixty times a second, with bytes that are usually
        // the ones already on disk.  Comparing 32 KB is some thousands of times
        // cheaper than writing it, and without the comparison a held Q puts two
        // megabytes a second through the file for nothing.
        if self.gb.sram_dirty {
            self.gb.sram_dirty = false;
            if self.saved != self.gb.extram {
                // Written to a neighbour, flushed to the disk itself, and
                // then renamed over the real file, because a rename is the one
                // write a filesystem promises to do all at once.  Writing in
                // place risked the save that matters most: lose power partway
                // through and the file is half of one game and half of another,
                // Blue's checksum rejects it, and the player loses everything
                // rather than the last minute.
                let ok = (|| -> std::io::Result<()> {
                    let mut f = File::create(&self.tmp_path)?;
                    f.write_all(&self.gb.extram)?;
                    f.sync_all()?;
                    fs::rename(&self.tmp_path, &self.sav_path)
                })()
                .is_ok();
                // `saved` is what is known to be on disk, so it may only be
                // moved forward by a write that worked.  Recording it first
                // meant a single failure -- a full disk, a mount that went
                // away -- was permanent: the comparison above never fired
                // again, nothing was ever retried, and the player was told
                // once and then left with a file frozen at that moment.
                if ok {
                    self.saved.copy_from_slice(&self.gb.extram);
                } else {
                    // The player has to be told.  A battery save that silently
                    // did not happen is the worst thing this program could do
                    // to someone.
                    self.say("SAVE FAILED");
                    eprintln!("could not write {}", self.sav_path.display());
                }
            }
        }
        due > 0 || self.paused || self.rewinding || self.toast_left > 0
    }

    fn present(&mut self) {
        // Compose into our own buffer rather than straight into the surface:
        // the overlay reads the emulator's state while it draws, and the
        // surface's buffer is borrowed out of `self.pixels`.  Taking the frame
        // out of `self` for the duration is what lets both happen at once.
        let mut frame = std::mem::take(&mut self.frame);
        for (dst, src) in frame.as_chunks_mut::<4>().0.iter_mut().zip(&self.gb.screen) {
            dst.copy_from_slice(&src.to_le_bytes());
        }
        self.draw_overlay(&mut frame);
        self.frame = frame;

        if let Some(pixels) = &mut self.pixels {
            pixels.frame_mut().copy_from_slice(&self.frame);
            match pixels.render() {
                // Once per run of failures.  A surface that has gone away --
                // which a minimised window is, on some compositors -- fails on
                // every redraw, and sixty copies a second of the same sentence
                // bury whatever else stderr had to say.
                Err(e) if !self.complained => {
                    self.complained = true;
                    eprintln!("render: {e}");
                }
                Ok(()) => self.complained = false,
                Err(_) => {}
            }
        }
    }
}

// -----------------------------------------------------------------------------
// Screenshots.
//
// A PNG, written by hand.  It would be one more dependency and about forty
// crates to do this with an image library, for a file format whose uncompressed
// form is this short: a signature, three chunks, and a zlib stream that is
// allowed to consist entirely of stored -- literally, uncompressed -- blocks.
// The result is a perfectly ordinary PNG that every viewer reads; it is simply
// bigger than it needs to be, which for one screenshot nobody notices.
//
// The image is written at four times the Game Boy's size, by whole pixels, so it
// looks right pasted anywhere without being blurry and can still be scaled back
// down to the exact original.
// -----------------------------------------------------------------------------

const SHOT_SCALE: usize = 4;

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB88320 & (!(crc & 1)).wrapping_add(1));
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    b << 16 | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    let mut with_kind = kind.to_vec();
    with_kind.extend_from_slice(body);
    out.extend_from_slice(&with_kind);
    out.extend_from_slice(&crc32(&with_kind).to_be_bytes());
}

fn write_png(path: &std::path::Path, screen: &[u32; 23040]) -> std::io::Result<()> {
    let (w, h) = (160 * SHOT_SCALE, 144 * SHOT_SCALE);

    // Scanlines, each introduced by a filter byte -- 0, meaning "stored as is".
    let mut raw = Vec::with_capacity(h * (w * 3 + 1));
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            let px = screen[y / SHOT_SCALE * 160 + x / SHOT_SCALE];
            raw.extend_from_slice(&[px as u8, (px >> 8) as u8, (px >> 16) as u8]);
        }
    }

    // A zlib stream of stored deflate blocks: two header bytes, then for each
    // block a final-flag byte and the length twice, once inverted.
    let mut z = vec![0x78, 0x01];
    for (i, block) in raw.chunks(65535).enumerate() {
        let last = (i + 1) * 65535 >= raw.len();
        z.push(last as u8);
        z.extend_from_slice(&(block.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        z.extend_from_slice(block);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8 bits a channel, truecolour
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &z);
    chunk(&mut png, b"IEND", &[]);
    fs::write(path, png)
}

// Every way the player layer can fail to start goes through here.  A panic
// would say the same thing with a backtrace over it, and none of these are
// bugs: they are a machine that has no display, or a path that is not a file.
fn die(what: &str, e: impl std::fmt::Display) -> ! {
    eprintln!("rs-pokegb: {what}: {e}");
    std::process::exit(1);
}

fn main() {
    // The ROM to play, and beside it the save file for it.  With no argument it
    // is purergb.gb in the working directory: PureRGB is what this emulator is
    // for now, and stock Blue is the thing it was built against.  `verify/`
    // still reaches for rom.gb by name, so the two live side by side and
    // neither shadows the other.
    // `args_os`, not `args`: a path is bytes on this platform and `args` panics
    // during iteration on any argument that is not valid Unicode, which is a
    // perfectly legal filename.
    let path = std::path::PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(|| "purergb.gb".into()));
    let rom = fs::read(&path).unwrap_or_else(|e| {
        eprintln!("rs-pokegb: could not read {}: {e}", path.display());
        eprintln!("usage: rs-pokegb [path to a Pokemon Blue ROM]   (default: purergb.gb)");
        std::process::exit(1);
    });
    // Not an identity check -- this emulator will happily try to run anything
    // and show you what it gets.  It is only that a file too small to hold a
    // cartridge header is far more likely to be a typo than a cartridge, and
    // saying so beats a black window.
    if rom.len() < 0x8000 {
        eprintln!("rs-pokegb: {} is {} bytes; the smallest cartridge is 32768", path.display(), rom.len());
        std::process::exit(1);
    }
    let rom_path = path;
    let sav_path = rom_path.with_extension("sav");

    // Everything this emulator writes is the ROM's name with the extension
    // changed, so a ROM *called* `blue.sav` or `blue.state1` would have the file
    // it was loaded from opened for writing and truncated to 32 KB the first
    // time the game saved.  Nobody will do this on purpose and it destroys the
    // cartridge if they do, so it is checked rather than trusted.
    let mine: Vec<std::path::PathBuf> = std::iter::once(sav_path.clone())
        .chain((1..=4).map(|n| rom_path.with_extension(format!("state{n}"))))
        .collect();
    if mine.contains(&rom_path) {
        eprintln!("rs-pokegb: {} is the name of a file this emulator writes.", rom_path.display());
        eprintln!("rename the ROM -- loading it would overwrite it.");
        std::process::exit(1);
    }

    // The cartridge's battery-backed RAM.  A file that does not exist yet, or is
    // the wrong length, is padded with zeros -- Blue's own checksum then fails
    // and it offers a new game.
    // Opened and closed again: the emulator writes the save through a
    // temporary file and a rename, so it holds no handle on this one.  The open
    // is still worth doing here, at the start, because it is what turns "this
    // directory is read-only" into a message before the game has been played
    // for an hour rather than after.
    OpenOptions::new()
        .read(true).write(true).create(true).truncate(false)
        .open(&sav_path)
        .unwrap_or_else(|e| die(&format!("could not open {}", sav_path.display()), e));
    // Not `unwrap_or_default`: a save that cannot be read would come back as
    // zeros, Blue would offer a new game over the top of it, and the first
    // thing the player did would write that over the file.
    let mut extram = fs::read(&sav_path)
        .unwrap_or_else(|e| die(&format!("could not read {}", sav_path.display()), e));
    extram.resize(32768, 0);
    // What is on disk right now, so the first thing the game writes is compared
    // against the truth rather than against zeros.
    let saved = extram.clone();

    let event_loop = EventLoop::new().unwrap_or_else(|e| die("could not reach a display", e));
    // No boot ROM: `Gb::new` starts the machine in the state a real one is in
    // by the time the logo has scrolled and control reaches 0x100.
    let mut gb = Gb::new(rom, extram);
    // Blue asks whether it is on an SGB once, during its own init, and colours
    // the whole run on the answer -- so this is set here rather than behind the
    // toggle, and C only picks which palettes get drawn.
    gb.sgb.on = true;
    let audio = audio_start(&mut gb.apu);
    let rom = gb.rom.clone();
    let mut app = App {
        gb,
        rom,
        window: None,
        pixels: None,
        audio,
        starved: 0,
        deaf: false,
        saved,
        rom_path,
        sav_path: sav_path.clone(),
        tmp_path: sav_path.with_extension("sav.tmp"),
        frame: vec![0; 160 * 144 * 4],
        alt: false,
        ctrl: false,
        held: [false; 8],
        turbo: [false; 2],
        phase: 0,
        fast: false,
        rewinding: false,
        volume: VOLUME_STEPS,
        colour: true,
        paused: false,
        slots: [const { None }; 4],
        rewind: VecDeque::with_capacity(REWIND_STATES),
        since_snapshot: 0,
        next_frame: Instant::now(),
        next_present: Instant::now(),
        complained: false,
        toast: String::new(),
        toast_left: 0,
        shots: 0,
    };
    event_loop.run_app(&mut app).unwrap_or_else(|e| die("the event loop stopped", e));
}

// =============================================================================
// Audio.  The DMG half of SameBoy's Core/apu.c: a 2 MHz clock, the frame
// sequencer driven by DIV bit 12, two pulse channels with sweep and envelope,
// the wave channel, the noise channel, and NR50/NR51 mixing.  The hardware
// quirks Pokémon's sound engine actually reaches are kept -- the NRx2 "zombie"
// write, the noise channel's delayed start and its NR43 glitch step, the
// length-enable glitch, the skipped first sequencer step after power-on, the
// sweep overflow check.  Everything SameBoy models only for the CGB, and the
// DMG glitches Blue never manages to hit, are left out; verify/README.md lists
// them and the measurement that says so.  The machine above this line reaches
// the sound hardware through apu_run, apu_read and apu_write and nothing else;
// the player layer also calls apu_tune, and drains apu.out into the ring.
// =============================================================================

// -----------------------------------------------------------------------------
// THE SOUND HARDWARE, IN ONE PAGE
//
// Four channels, each producing a number from 0 to 15, mixed and sent to the
// two speakers.  There is no PCM: everything below is a counter.
//
//   1  a square wave with a *sweep* -- a frequency that slides on its own
//   2  the same square wave without the sweep
//   3  a wave that plays 32 four-bit samples the game wrote into FF30-FF3F
//   4  noise, from a shift register that feeds its own bottom bit back
//
// Each square channel counts down from its period; when the counter runs out it
// steps to the next of eight *duty* positions, and the duty pattern decides
// whether this position outputs the channel's volume or zero.  Change the
// period and you change the pitch; change the duty and you change the timbre.
//
// Three things are clocked not by the channels but by a *frame sequencer*, which
// is just bit 12 of DIV -- the same divider the CPU can read -- giving 512 Hz:
//
//   256 Hz   the length counters, which switch a channel off after a set time
//   128 Hz   the sweep
//    64 Hz   the envelopes, which walk a channel's volume up or down
//
// Everything in this section that looks strange is a real hardware behaviour
// that Pokemon's sound engine reaches.  The one worth naming is the "zombie"
// write: writing NRx2 while a channel is playing does not simply set the volume,
// it nudges it, by an amount that depends on both the old and the new value.
// Blue's engine writes NRx2 constantly, so getting this wrong is audible.
// -----------------------------------------------------------------------------

// io indices of FF10-FF3F
const NR10: usize = 272;
const NR11: usize = 273;
const NR12: usize = 274;
const NR13: usize = 275;
const NR14: usize = 276;
const NR21: usize = 278;
const NR22: usize = 279;
const NR23: usize = 280;
const NR24: usize = 281;
const NR30: usize = 282;
const NR31: usize = 283;
const NR32: usize = 284;
const NR33: usize = 285;
const NR34: usize = 286;
const NR41: usize = 288;
const NR42: usize = 289;
const NR43: usize = 290;
const NR44: usize = 291;
const NR50: usize = 292;
const NR51: usize = 293;
const NR52: usize = 294;
const WAVE: usize = 304;

// The four duty cycles a square channel can be set to: 12.5%, 25%, 50%, 75%.
const DUTIES: [[u8; 8]; 4] = [
    [0, 0, 0, 0, 0, 0, 0, 1],
    [1, 0, 0, 0, 0, 0, 0, 1],
    [1, 0, 0, 0, 0, 1, 1, 1],
    [0, 1, 1, 1, 1, 1, 1, 0],
];

// Bits the CPU always reads back as 1, NR10 through NR52.
const READ_MASK: [u8; 23] = [
    0x80, 0x3F, 0x00, 0xFF, 0xBF, 0xFF, 0x3F, 0x00, 0xFF, 0xBF, 0x7F, 0xFF,
    0x9F, 0xFF, 0xBF, 0xFF, 0xFF, 0x00, 0x00, 0xBF, 0x00, 0x00, 0x70,
];

// T-cycles per second.  Everything in this file that talks about time is
// counted in these.
const CLOCK: u32 = 4194304;

// The envelope's step is clocked by a latch armed on one frame-sequencer edge
// and fired on the next, which locks itself once the volume has run into an end.
#[derive(Default, Clone, Copy)]
struct Envelope {
    locked: bool,
    clock: bool,
    should_lock: bool,
}

impl Envelope {
    // Arm on the rising edge, act on the falling one.  If the volume was already
    // at whichever end it is walking towards, the envelope locks and stops.
    fn set(&mut self, value: bool, up: bool, volume: u8) {
        if self.clock == value {
            return;
        }
        if value {
            self.clock = true;
            self.should_lock = (volume == 0xF && up) || (volume == 0 && !up);
        } else {
            self.clock = false;
            self.locked |= self.should_lock;
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Square {
    pulse_length: u16, // remaining 256 Hz ticks
    length_enabled: bool,
    volume: u8,
    volume_countdown: u8,
    env: Envelope,
    sample_index: u8,
    surpressed: bool,
    frequency: u16, // 11 bits, from NRx3/NRx4
    countdown: u16, // 2 MHz ticks until the next duty step
    just_reloaded: bool,
}

#[derive(Default, Clone)]
struct Wave {
    enable: bool, // NR30
    pulse_length: u16,
    length_enabled: bool,
    shift: u8,
    frequency: u16,
    countdown: u16,
    index: u8,
    byte: u8,
    just_read: bool,
}

#[derive(Default, Clone)]
struct Noise {
    pulse_length: u16,
    length_enabled: bool,
    volume: u8,
    volume_countdown: u8,
    env: Envelope,
    lfsr: u16,
    narrow: bool,
    lfsr_sample: bool,
    counter: u16, // 14 bits; one of its bits clocks the LFSR
    counter_countdown: u8,
    countdown_reloaded: bool,
    did_step_counter: bool,
    alignment: u8,
    delayed_start: u8,
}

#[derive(Default)]
#[derive(Clone)]
struct Apu {
    enabled: bool,
    // How far the sound hardware has been run, in the same T-cycle clock as
    // `Gb::prev_cycles`.  Two counters and not one because `apu_run` is called
    // from the top of `ppu_run`, before the dots are stepped.
    prev_cycles: u16,
    odd: bool,        // the APU steps once per two T-cycles
    // Which half of the 1 MHz beat the 2 MHz step is on.  Nothing about the
    // channels' own counters depends on it -- the sweep unit does, and so does
    // every delay a trigger has to wait out.
    lf_div: bool,
    divider: u8,      // counts 512 Hz DIV events; its bits pick the 256/128/64 Hz jobs
    skip_div: u8,     // 0 inactive, 1 skipped, 2 skip
    samples: [u8; 4], // what each channel feeds its DAC, 0..15
    active: [bool; 4],
    square: [Square; 2],
    wave: Wave,
    noise: Noise,
    sweep_countdown: u8,
    sweep_calc_countdown: u8,
    sweep_calc_reload: u8,
    sweep_addend: u16,
    sweep_shadow: u16,
    sweep_completed_addend: u16,
    unshifted_sweep: bool,
    sweep_instant_done: bool,
    restart_hold: u8,
    noise_counting: bool,
    noise_background_counting: bool,
    noise_started_dac_off: bool,
    // output
    sample_rate: u32,
    sample_cycles: u32,
    sum: [f32; 2],
    sum_count: u32,
    highpass: [f32; 2],
    highpass_rate: f32,
    // Rendered samples, interleaved left/right, waiting to be taken away.  The
    // APU only fills this when `sample_rate` is set, and whoever set it is
    // expected to drain it every frame -- the window layer does, and so does the
    // harness's PG_WAV.  Nothing here bounds it, because nothing needs to.
    out: Vec<f32>,
}

impl Gb {
    // Each channel has an analogue converter in front of it, and it is switched
    // off by clearing the volume and direction bits of the channel's envelope
    // register -- the top five; the envelope period in the bottom three does not
    // hold it up.  A channel whose converter is off is silent no matter what it
    // is doing.  The wave channel has a converter bit of its own instead.
    fn apu_dac(&self, ch: usize) -> bool {
        match ch {
            0 => self.io[NR12] & 0xF8 != 0,
            1 => self.io[NR22] & 0xF8 != 0,
            2 => self.apu.wave.enable, // not the register: NR30 clears this first
            _ => self.io[NR42] & 0xF8 != 0,
        }
    }

    // With the DAC off the last sample stays on the pin, so it is held, not zeroed.
    fn apu_set(&mut self, ch: usize, value: u8) {
        if value == 0 && self.apu.samples[ch] == 0 {
            return;
        }
        if self.apu_dac(ch) {
            self.apu.samples[ch] = value;
        }
    }

    // A square channel outputs its volume or nothing, depending on where in the
    // duty pattern it currently sits.
    fn apu_set_square(&mut self, i: usize) {
        if self.apu.square[i].surpressed {
            return;
        }
        let duty = (self.io[NR11 + 5 * i] >> 6) as usize;
        let v = if DUTIES[duty][self.apu.square[i].sample_index as usize] != 0 {
            self.apu.square[i].volume
        } else {
            0
        };
        self.apu_set(i, v);
    }

    // Channel 3 outputs one of the 32 four-bit samples in FF30-FF3F -- two per
    // byte, high nibble first -- shifted right to give its four volume levels.
    fn apu_set_wave(&mut self) {
        let b = self.apu.wave.byte;
        let nibble = if self.apu.wave.index & 1 != 0 { b & 0xF } else { b >> 4 };
        self.apu_set(2, nibble >> self.apu.wave.shift);
    }

    // Channel 4 outputs its volume or nothing, on the shift register's low bit.
    fn apu_set_noise(&mut self) {
        self.apu.noise.lfsr_sample = self.apu.noise.lfsr & 1 != 0;
        if self.apu.active[3] {
            let v = if self.apu.noise.lfsr_sample { self.apu.noise.volume } else { 0 };
            self.apu_set(3, v);
        }
    }

    // The noise channel is a 15-bit shift register whose new top bit is the
    // exclusive-or of the bottom two.  In "narrow" mode the feedback also goes
    // into bit 6, which shortens the sequence enough to sound like a pitch.
    fn apu_step_lfsr(&mut self) {
        let mask = if self.apu.noise.narrow { 0x4040 } else { 0x4000 };
        let high = (self.apu.noise.lfsr ^ (self.apu.noise.lfsr >> 1) ^ 1) & 1;
        self.apu.noise.lfsr >>= 1;
        // Clearing matters too, it is what switching LFSR widths leans on.
        if high != 0 {
            self.apu.noise.lfsr |= mask;
        } else {
            self.apu.noise.lfsr &= !mask;
        }
        self.apu_set_noise();
    }

    // Catch the sound hardware up to `target`, one T-cycle at a time.  Called
    // from `ppu_run`, so the sound is always exactly as up to date as the
    // picture is.
    fn apu_run(&mut self, target: u16) {
        let mut div = self.div();
        while self.apu.prev_cycles != target {
            self.apu.prev_cycles = self.apu.prev_cycles.wrapping_add(1);
            // The frame sequencer runs off DIV bit 12; both of its edges do work.
            // The counter reaches the APU a machine cycle before the CPU can read
            // it, so the edges land four T-cycles ahead of the register.
            let old = div.wrapping_add(4);
            div = div.wrapping_add(1);
            let new = div.wrapping_add(4);
            if old & 0x1000 != 0 && new & 0x1000 == 0 {
                self.apu_div_event();
            } else if old & 0x1000 == 0 && new & 0x1000 != 0 {
                self.apu_div_secondary_event();
            }
            self.apu.odd = !self.apu.odd;
            if self.apu.odd {
                self.apu_tick();
            }
            if self.apu.sample_rate != 0 {
                self.apu_output();
            }
        }
    }

    // One 2 MHz APU step.
    fn apu_tick(&mut self) {
        let mut start_ch4 = false;
        if self.apu.noise.delayed_start != 0 {
            self.apu.noise.delayed_start -= 1;
            start_ch4 = self.apu.noise.delayed_start == 0;
        }
        self.apu.lf_div = !self.apu.lf_div;
        self.apu.noise.alignment = self.apu.noise.alignment.wrapping_add(1);

        // The sweep unit runs at 1 MHz, and its overflow check lags the reload.
        let mut sweep = !self.apu.lf_div as u8;
        if self.apu.sweep_calc_reload > sweep {
            self.apu.sweep_calc_reload -= sweep;
            sweep = 0;
        } else {
            if self.apu.sweep_calc_reload != 0
                && self.apu.sweep_calc_countdown == 0
                && self.apu.sweep_instant_done
            {
                self.apu_sweep_done();
            }
            self.apu.sweep_instant_done = false;
            sweep -= self.apu.sweep_calc_reload;
            self.apu.sweep_calc_reload = 0;
        }
        // Zero shift pauses the calculation.
        if self.apu.sweep_calc_countdown != 0 && (self.io[NR10] & 7 != 0 || self.apu.unshifted_sweep) {
            if self.apu.sweep_calc_countdown > sweep {
                self.apu.sweep_calc_countdown -= sweep;
            } else {
                self.apu.sweep_calc_countdown = 0;
                self.apu_sweep_done();
            }
        }
        self.apu.restart_hold = self.apu.restart_hold.saturating_sub(1);

        for i in 0..2 {
            if self.apu.active[i] {
                if self.apu.square[i].countdown == 0 {
                    self.apu.square[i].countdown = (self.apu.square[i].frequency ^ 0x7FF) * 2 + 1;
                    self.apu.square[i].sample_index = (self.apu.square[i].sample_index + 1) & 7;
                    self.apu.square[i].surpressed = false;
                    self.apu.square[i].just_reloaded = true;
                    self.apu_set_square(i);
                } else {
                    self.apu.square[i].countdown -= 1;
                    self.apu.square[i].just_reloaded = false;
                }
            }
        }

        self.apu.wave.just_read = false;
        if self.apu.active[2] {
            if self.apu.wave.countdown == 0 {
                self.apu.wave.countdown = self.apu.wave.frequency ^ 0x7FF;
                self.apu.wave.index = (self.apu.wave.index + 1) & 31;
                self.apu.wave.byte = self.io[WAVE + (self.apu.wave.index >> 1) as usize];
                self.apu_set_wave();
                self.apu.wave.just_read = true;
            } else {
                self.apu.wave.countdown -= 1;
            }
        }

        // A free-running 14-bit counter; the LFSR steps when its selected bit rises.
        // It keeps counting in the background after the channel stops, which is what
        // the restart alignment quirks below are reading.
        if self.apu.noise_counting || self.apu.noise_background_counting {
            let mut divisor = (self.io[NR43] & 7) << 2;
            if divisor == 0 {
                divisor = 2;
            }
            if self.apu.noise.counter_countdown == 0 {
                self.apu.noise.counter_countdown = divisor;
            }
            if self.apu.noise.counter_countdown <= 1 {
                self.apu.noise.counter_countdown = divisor;
                let mask = 1u16 << (self.io[NR43] >> 4);
                let old_bit = self.apu.noise.counter & mask;
                self.apu.noise.counter = (self.apu.noise.counter + 1) & 0x3FFF;
                self.apu.noise.did_step_counter = true;
                if old_bit == 0 && self.apu.noise.counter & mask != 0 && self.apu.active[3] {
                    self.apu_step_lfsr();
                }
                self.apu.noise.countdown_reloaded = true;
            } else {
                self.apu.noise.counter_countdown -= 1;
                self.apu.noise.countdown_reloaded = false;
            }
        }

        if start_ch4 {
            self.apu_write(0xFF23, self.io[NR44] | 0x80);
        }
    }

    // The 512 Hz frame sequencer: envelope at 64 Hz, length at 256 Hz, sweep at 128 Hz.
    fn apu_div_event(&mut self) {
        if !self.apu.enabled {
            return;
        }
        if self.apu.skip_div == 2 {
            self.apu.skip_div = 1;
            return;
        }
        if self.apu.skip_div == 1 {
            self.apu.skip_div = 0;
        } else {
            self.apu.divider = self.apu.divider.wrapping_add(1);
        }

        // 64 Hz: the envelopes.  The countdown is what makes an envelope with a
        // period of, say, 3 step once every three of these rather than every one.
        if self.apu.divider & 7 == 7 {
            for i in 0..2 {
                if !self.apu.square[i].env.clock {
                    let c = &mut self.apu.square[i].volume_countdown;
                    *c = c.wrapping_sub(1) & 7;
                }
            }
            if !self.apu.noise.env.clock {
                let c = &mut self.apu.noise.volume_countdown;
                *c = c.wrapping_sub(1) & 7;
            }
        }

        for i in 0..2 {
            if self.apu.square[i].env.clock {
                self.apu_tick_square_envelope(i);
            }
        }
        if self.apu.noise.env.clock {
            self.apu_tick_noise_envelope();
        }

        // 256 Hz: every channel with its length counter enabled counts down,
        // and switches itself off when it reaches zero.
        if self.apu.divider & 1 == 1 {
            for i in 0..2 {
                if self.apu.square[i].length_enabled && self.apu.square[i].pulse_length != 0 {
                    self.apu.square[i].pulse_length -= 1;
                    if self.apu.square[i].pulse_length == 0 {
                        self.apu.active[i] = false;
                        self.apu_set(i, 0);
                    }
                }
            }
            if self.apu.wave.length_enabled && self.apu.wave.pulse_length != 0 {
                self.apu.wave.pulse_length -= 1;
                if self.apu.wave.pulse_length == 0 {
                    self.apu.active[2] = false;
                    self.apu_set(2, 0);
                }
            }
            if self.apu.noise.length_enabled && self.apu.noise.pulse_length != 0 {
                self.apu.noise.pulse_length -= 1;
                if self.apu.noise.pulse_length == 0 {
                    self.apu.active[3] = false;
                    self.apu_set(3, 0);
                }
            }
        }

        // 128 Hz: the sweep.
        if self.apu.divider & 3 == 3 {
            self.apu.sweep_countdown = (self.apu.sweep_countdown + 1) & 7;
            self.apu_trigger_sweep();
        }
    }

    // The other DIV edge arms the envelope latches.
    fn apu_div_secondary_event(&mut self) {
        if !self.apu.enabled {
            return;
        }
        for i in 0..2 {
            let nrx2 = self.io[NR12 + 5 * i];
            if self.apu.active[i] && self.apu.square[i].volume_countdown == 0 {
                let s = &mut self.apu.square[i];
                s.volume_countdown = nrx2 & 7;
                let v = s.volume;
                s.env.set(nrx2 & 7 != 0, nrx2 & 8 != 0, v);
            }
        }
        let nr42 = self.io[NR42];
        if self.apu.active[3] && self.apu.noise.volume_countdown == 0 {
            let n = &mut self.apu.noise;
            n.volume_countdown = nr42 & 7;
            let v = n.volume;
            n.env.set(nr42 & 7 != 0, nr42 & 8 != 0, v);
        }
    }

    // One 64 Hz envelope step for a square channel: the volume walks one level
    // up or down, in the direction NRx2 bit 3 chose.
    fn apu_tick_square_envelope(&mut self, i: usize) {
        self.apu.square[i].env.set(false, false, 0);
        if self.apu.square[i].env.locked {
            return;
        }
        let nrx2 = self.io[NR12 + 5 * i];
        if nrx2 & 7 == 0 {
            return;
        }
        // The volume wraps rather than clamping; the lock is what stops it.
        let v = &mut self.apu.square[i].volume;
        *v = if nrx2 & 8 != 0 { v.wrapping_add(1) } else { v.wrapping_sub(1) };
        if self.apu.active[i] {
            self.apu_set_square(i);
        }
    }

    // The same, for the noise channel.
    fn apu_tick_noise_envelope(&mut self) {
        self.apu.noise.env.set(false, false, 0);
        if self.apu.noise.env.locked {
            return;
        }
        let nr42 = self.io[NR42];
        if nr42 & 7 == 0 {
            return;
        }
        let v = &mut self.apu.noise.volume;
        *v = if nr42 & 8 != 0 { v.wrapping_add(1) } else { v.wrapping_sub(1) };
        if self.apu.active[3] {
            let s = if self.apu.noise.lfsr & 1 != 0 { self.apu.noise.volume } else { 0 };
            self.apu_set(3, s);
        }
    }

    // The sweep slides channel 1's frequency by a fraction of itself every few
    // 128 Hz ticks.  If the slide would push it past the 11 bits the register
    // holds, the channel switches off instead of wrapping -- which is a real
    // effect games use deliberately, and which needs the shadow copy below,
    // because the check runs against the sweep's own copy of the frequency
    // rather than against what is in NR13/NR14.
    fn apu_trigger_sweep(&mut self) {
        let nr10 = self.io[NR10];
        if nr10 & 0x70 == 0 || self.apu.sweep_countdown != 7 {
            return;
        }
        if nr10 & 7 != 0 {
            self.apu.square[0].frequency =
                (self.apu.sweep_addend + self.apu.sweep_shadow + (nr10 & 8 != 0) as u16) & 0x7FF;
        }
        if self.apu.restart_hold == 0 {
            self.apu.sweep_addend = self.apu.square[0].frequency >> (nr10 & 7);
        }
        // Recalculation and the overflow check only happen after a delay.
        self.apu.sweep_calc_countdown = nr10 & 7;
        self.apu.sweep_calc_reload = 1 + self.apu.lf_div as u8;
        self.apu.unshifted_sweep = nr10 & 7 == 0;
        self.apu.sweep_countdown = (nr10 >> 4) & 7 ^ 7;
        if self.apu.sweep_calc_countdown == 0 {
            self.apu.sweep_instant_done = true;
        }
    }

    // The frequency is checked after the sweep delta has been added twice.
    fn apu_sweep_done(&mut self) {
        if self.apu.restart_hold == 0 {
            self.apu.sweep_shadow = self.apu.square[0].frequency;
        }
        if self.io[NR10] & 8 != 0 {
            self.apu.sweep_addend ^= 0x7FF;
        }
        if self.apu.sweep_shadow + self.apu.sweep_addend > 0x7FF && self.io[NR10] & 8 == 0 {
            self.apu.active[0] = false;
            self.apu_set(0, 0);
        }
        self.apu.sweep_completed_addend = self.apu.sweep_addend;
    }

    // Writing NRx2 while the channel plays feeds the volume counter directly --
    // "zombie mode".  Pokémon's sound engine does this constantly.
    fn apu_nrx2_step(volume: &mut u8, value: u8, old: u8, countdown: &mut u8, env: &mut Envelope) {
        if env.clock {
            *countdown = value & 7;
        }
        let mut tick = value & 7 != 0 && old & 7 == 0 && !env.locked;
        if value & 0xF == 8 && old & 0xF == 8 && !env.locked {
            tick = true;
        }
        if (value & 8) ^ (old & 8) != 0 {
            // How the counter's clocks are wired gives it several ways to invert.
            if value & 8 != 0 {
                if old & 7 == 0 && !env.locked {
                    *volume ^= 0xF;
                } else {
                    *volume = 0xEu8.wrapping_sub(*volume) & 0xF;
                }
                tick = false;
            } else {
                *volume = 0x10u8.wrapping_sub(*volume) & 0xF;
            }
        }
        if tick {
            *volume = if value & 8 != 0 { volume.wrapping_add(1) } else { volume.wrapping_sub(1) } & 0xF;
        } else if value & 7 == 0 && env.clock {
            env.set(false, false, 0);
        }
    }

    // On a DMG the register passes through all-ones on the way to its new value.
    fn apu_nrx2(volume: &mut u8, value: u8, old: u8, countdown: &mut u8, env: &mut Envelope) {
        Gb::apu_nrx2_step(volume, 0xFF, old, countdown, env);
        Gb::apu_nrx2_step(volume, value, 0xFF, countdown, env);
    }

    // Reading a sound register.  Most of them have bits that are not wired to
    // anything and read back as 1 -- that is READ_MASK.  NR52 is assembled from
    // which channels are alive, and wave RAM is almost unreadable while channel
    // 3 is playing.
    fn apu_read(&self, addr: u16) -> u8 {
        let reg = addr as usize & 511;
        if reg == NR52 {
            let mut value = 0x70 | (self.apu.enabled as u8) << 7;
            for ch in 0..4 {
                value |= (self.apu.active[ch] as u8) << ch;
            }
            return value;
        }
        if reg >= WAVE {
            // While channel 3 plays, the CPU only catches wave RAM on the very
            // cycle the channel reads it, and only the byte it read.
            if self.apu.active[2] {
                if !self.apu.wave.just_read {
                    return 0xFF;
                }
                return self.io[WAVE + (self.apu.wave.index >> 1) as usize];
            }
            return self.io[reg];
        }
        if reg > NR52 {
            return 0xFF;
        }
        self.io[reg] | READ_MASK[reg - NR10]
    }

    // Writing a sound register.  This is the longest function in the file and
    // very nearly all of it is hardware quirk: which writes take effect at once
    // and which wait for the next frame-sequencer tick, what a trigger (NRx4 bit
    // 7) restarts and what it leaves alone, and the zombie-volume rules in
    // `apu_nrx2`.  Each block says which behaviour it is reproducing.
    fn apu_write(&mut self, addr: u16, value: u8) {
        let mut reg = addr as usize & 511;
        // While the APU is off only NR52 and the DMG's length counters listen.
        if !self.apu.enabled
            && reg != NR52
            && reg < WAVE
            && reg != NR11
            && reg != NR21
            && reg != NR31
            && reg != NR41
        {
            return;
        }
        if reg >= WAVE && self.apu.active[2] {
            if !self.apu.wave.just_read {
                return;
            }
            reg = WAVE + (self.apu.wave.index >> 1) as usize;
        }
        let mut value = value;
        // Which channel the register belongs to -- five registers each, in
        // order.  NR50, NR51 and NR52 sit in the same range and come out as a
        // channel 4 that does not exist; none of their arms below looks at it.
        let ch = if reg < WAVE { (reg - NR10) / 5 } else { 0 };
        match reg {
            NR52 => {
                // A DMG keeps its length counters across a power cycle -- but
                // through an 8-bit path, so the wave channel's 0x100 comes back 0.
                let lengths = [
                    self.apu.square[0].pulse_length as u8,
                    self.apu.square[1].pulse_length as u8,
                    self.apu.wave.pulse_length as u8,
                    self.apu.noise.pulse_length as u8,
                ];
                if value & 0x80 != 0 && !self.apu.enabled {
                    self.apu_power_on();
                } else if value & 0x80 == 0 && self.apu.enabled {
                    // Backwards, as SameBoy silences them: `for (unsigned i =
                    // GB_N_CHANNELS; i--;)`.  Four events on one tick, and the
                    // comparison sorts them stably by tick alone, so the order
                    // they are emitted in is the order they are compared in.
                    // Blue never writes NR52 with bit 7 clear -- `.stopAllAudio`
                    // clears the registers one at a time -- so nothing measures
                    // this, which is exactly why it is worth matching by hand.
                    for c in (0..4).rev() {
                        self.apu_set(c, 0);
                    }
                    self.apu_clear();
                    for r in NR10..WAVE {
                        self.io[r] = 0;
                    }
                }
                if value & 0x80 != 0 {
                    self.apu.square[0].pulse_length = lengths[0] as u16;
                    self.apu.square[1].pulse_length = lengths[1] as u16;
                    self.apu.wave.pulse_length = lengths[2] as u16;
                    self.apu.noise.pulse_length = lengths[3] as u16;
                }
            }

            NR10 => {
                self.io[NR10] = value;
                // Clearing negate after a negated calculation kills the channel.
                // The `+ 1` is the negated calculation itself: subtracting the
                // addend is adding its one's complement plus one, and it is that
                // sum, not the frequency, that has to have overflowed.
                if self.apu.sweep_shadow + self.apu.sweep_completed_addend + 1 > 0x7FF && value & 8 == 0 {
                    self.apu.active[0] = false;
                    self.apu_set(0, 0);
                }
                self.apu_trigger_sweep();
            }

            NR11 | NR21 => {
                self.apu.square[ch].pulse_length = 0x40 - (value & 0x3F) as u16;
                if !self.apu.enabled {
                    value &= 0x3F;
                }
            }

            NR12 | NR22 => {
                if value & 0xF8 == 0 {
                    // The DAC goes off, so the channel stops and holds its sample.
                    self.io[reg] = value;
                    self.apu.active[ch] = false;
                    self.apu_set(ch, 0);
                } else if self.apu.active[ch] {
                    let old = self.io[reg];
                    let s = &mut self.apu.square[ch];
                    Gb::apu_nrx2(&mut s.volume, value, old, &mut s.volume_countdown, &mut s.env);
                    self.apu_set_square(ch);
                }
            }

            NR13 | NR23 => {
                let s = &mut self.apu.square[ch];
                s.frequency = s.frequency & 0x700 | value as u16;
                if s.just_reloaded {
                    s.countdown = (s.frequency ^ 0x7FF) * 2 + 1;
                }
            }

            NR14 | NR24 => {
                let nrx2 = self.io[NR12 + 5 * ch];
                let was_active = self.apu.active[ch];
                let lf_div = self.apu.lf_div;
                {
                    let s = &mut self.apu.square[ch];
                    s.frequency = s.frequency & 0xFF | (value as u16 & 7) << 8;
                    if s.just_reloaded {
                        s.countdown = (s.frequency ^ 0x7FF) * 2 + 1;
                    }
                }
                if value & 0x80 != 0 {
                    let s = &mut self.apu.square[ch];
                    // The duty position survives a restart; only power-off clears it.
                    s.env.locked = false;
                    s.env.clock = false;
                    // Restarting a channel that already plays starts it 2 ticks earlier.
                    let delay = (if was_active { 4 } else { 6 }) - lf_div as u16;
                    s.countdown = (s.frequency ^ 0x7FF) * 2 + delay;
                    s.volume = nrx2 >> 4;
                    // The volume change lands instantly, on the sound already playing;
                    // the new sound itself does not, which is why nothing else updates.
                    if was_active {
                        self.apu_set_square(ch);
                    }
                    self.apu.square[ch].volume_countdown = nrx2 & 7;
                    if nrx2 & 0xF8 != 0 && !was_active {
                        self.apu.active[ch] = true;
                        self.apu_set(ch, 0);
                        self.apu.square[ch].surpressed = true;
                    }
                    if self.apu.square[ch].pulse_length == 0 {
                        self.apu.square[ch].pulse_length = 0x40;
                        self.apu.square[ch].length_enabled = false;
                    }
                    if ch == 0 {
                        let nr10 = self.io[NR10];
                        self.apu.sweep_instant_done = false;
                        self.apu.sweep_shadow = 0;
                        self.apu.sweep_completed_addend = 0;
                        if nr10 & 7 != 0 {
                            // With a nonzero shift the overflow check runs on trigger too.
                            self.apu.sweep_calc_countdown = nr10 & 7;
                            self.apu.sweep_calc_reload =
                                (if lf_div { 2 } else { 3 }) + !was_active as u8;
                            self.apu.unshifted_sweep = false;
                            self.apu.sweep_addend = self.apu.square[0].frequency >> (nr10 & 7);
                        } else {
                            self.apu.sweep_addend = 0;
                        }
                        self.apu.restart_hold = 2 - lf_div as u8;
                        self.apu.sweep_countdown = (nr10 >> 4) & 7 ^ 7;
                    }
                }
                self.apu_length_enable(ch, value);
            }

            NR30 => {
                self.apu.wave.enable = value & 0x80 != 0;
                if !self.apu.wave.enable {
                    if self.apu.active[2] && self.apu.wave.countdown == 0 {
                        // Stopping the channel on the cycle it would have read wave
                        // RAM makes it latch whatever the address bus is holding.
                        self.apu.wave.byte = self.io[WAVE + (self.pc & 0xF) as usize];
                    } else if self.apu.active[2] && self.apu.wave.just_read {
                        // One cycle later the bus still holds NR30's own address.
                        self.apu.wave.byte = self.io[WAVE + 0xA];
                    }
                    self.apu.active[2] = false;
                    self.apu_set(2, 0);
                }
            }

            NR31 => self.apu.wave.pulse_length = 0x100 - value as u16,

            NR32 => {
                self.apu.wave.shift = [4, 0, 1, 2][(value >> 5 & 3) as usize];
                if self.apu.active[2] {
                    self.apu_set_wave();
                }
            }

            NR33 => self.apu.wave.frequency = self.apu.wave.frequency & 0x700 | value as u16,

            NR34 => {
                self.apu.wave.frequency = self.apu.wave.frequency & 0xFF | (value as u16 & 7) << 8;
                if value & 0x80 != 0 {
                    self.apu.wave.index = 0;
                    if self.apu.active[2] && self.apu.wave.countdown == 0 {
                        self.apu.wave.byte = self.io[WAVE];
                    }
                    if self.apu.wave.enable {
                        self.apu.active[2] = true;
                        let s = (self.apu.wave.byte >> 4) >> self.apu.wave.shift;
                        self.apu_set(2, s);
                    }
                    self.apu.wave.countdown = (self.apu.wave.frequency ^ 0x7FF) + 3;
                    if self.apu.wave.pulse_length == 0 {
                        self.apu.wave.pulse_length = 0x100;
                        self.apu.wave.length_enabled = false;
                    }
                    // Note that the sample itself does not change yet.
                }
                self.apu_length_enable(2, value);
            }

            NR41 => self.apu.noise.pulse_length = 0x40 - (value & 0x3F) as u16,

            NR42 => {
                if value & 0xF8 == 0 {
                    if self.apu.active[3] && self.io[NR43] & 7 != 0 {
                        if self.apu.noise.counter_countdown <= 2 {
                            self.apu.noise.counter = (self.apu.noise.counter + 1) & 0x3FFF;
                        }
                        self.apu.noise_background_counting = false;
                    }
                    self.io[NR42] = value;
                    self.apu.active[3] = false;
                    self.apu_set(3, 0);
                    self.apu.noise_counting = false;
                } else if self.apu.active[3] {
                    let old = self.io[NR42];
                    let n = &mut self.apu.noise;
                    Gb::apu_nrx2(&mut n.volume, value, old, &mut n.volume_countdown, &mut n.env);
                    let s = if n.lfsr_sample { n.volume } else { 0 };
                    self.apu_set(3, s);
                }
            }

            NR43 => {
                if self.apu.noise.countdown_reloaded {
                    let mut divisor = (value & 7) << 2;
                    if divisor == 0 {
                        divisor = 2;
                    }
                    self.apu.noise.counter_countdown = divisor
                        + if divisor == 2 {
                            0
                        } else {
                            [2, 1, 4, 3][(self.apu.noise.alignment & 3) as usize]
                        };

                    let counter = self.apu.noise.counter;
                    let bit = |c: u16, r: u8| (c >> (r >> 4)) & 1 != 0;
                    if !bit(counter, self.io[NR43]) && bit(counter, value) && counter & 0x80 != 0 {
                        let prev = counter.wrapping_sub(1) & 0x3FFF;
                        if bit(prev, self.io[NR43]) && !bit(prev, value) && prev & 0x80 != 0 {
                            self.apu_step_lfsr();
                        }
                    }
                }
                // A DMG's NR43 write passes through all-ones, so it glitches twice.
                self.apu_nr43_write(0xFF);
                self.apu_nr43_write(value);
            }

            NR44 => {
                if value & 0x80 != 0 {
                    self.apu.noise.env.locked = false;
                    self.apu.noise.env.clock = false;
                    if self.apu.noise.alignment & 3 != 0 {
                        // A DMG waits for the counter to line up before starting.
                        self.apu.noise.delayed_start = 6;
                    } else {
                        self.apu.noise.lfsr = 0;
                        self.apu_prepare_noise_start();
                        let nr42 = self.io[NR42];
                        self.apu.noise.volume = nr42 >> 4;
                        self.apu.noise.lfsr_sample = false;
                        self.apu.noise.volume_countdown = nr42 & 7;
                        self.apu.noise.did_step_counter = self.apu.noise.alignment & 3 == 2;
                        if nr42 & 0xF8 != 0 {
                            self.apu.active[3] = true;
                            self.apu_set(3, 0);
                        }
                        if self.apu.noise.pulse_length == 0 {
                            self.apu.noise.pulse_length = 0x40;
                            self.apu.noise.length_enabled = false;
                        }
                    }
                }
                self.apu_length_enable(3, value);
            }

            _ => {} // NR50, NR51 and wave RAM only need the store below
        }
        self.io[reg] = value;
    }

    // NRx4 bit 6.  Enabling the length counter in the second half of a 256 Hz
    // period clocks it once immediately.
    fn apu_length_enable(&mut self, ch: usize, value: u8) {
        let (enabled, mut length) = match ch {
            0 | 1 => (self.apu.square[ch].length_enabled, self.apu.square[ch].pulse_length),
            2 => (self.apu.wave.length_enabled, self.apu.wave.pulse_length),
            _ => (self.apu.noise.length_enabled, self.apu.noise.pulse_length),
        };
        if value & 0x40 != 0 && !enabled && self.apu.divider & 1 == 1 && length != 0 {
            length -= 1;
            if length == 0 {
                if value & 0x80 != 0 {
                    length = if ch == 2 { 0xFF } else { 0x3F };
                } else {
                    self.apu.active[ch] = false;
                    self.apu_set(ch, 0);
                }
            }
        }
        let on = value & 0x40 != 0;
        match ch {
            0 | 1 => (self.apu.square[ch].pulse_length, self.apu.square[ch].length_enabled) = (length, on),
            2 => (self.apu.wave.pulse_length, self.apu.wave.length_enabled) = (length, on),
            _ => (self.apu.noise.pulse_length, self.apu.noise.length_enabled) = (length, on),
        }
    }

    // Changing NR43's shift hands the LFSR a glitch clock.  Only the two
    // deterministic DMG cases are emulated; the rest vary between consoles.
    fn apu_nr43_write(&mut self, new: u8) {
        self.apu.noise.narrow = new & 8 != 0;
        let old = self.io[NR43];
        self.io[NR43] = new;
        if old & 0xF0 == new & 0xF0 {
            return;
        }
        // The counter value the glitch sees is ORed with the previous one.
        let mut counter = self.apu.noise.counter;
        if self.apu.noise.countdown_reloaded {
            counter |= counter.wrapping_sub(1) & 0x3FFF;
        }
        let bit = |r: u8| (counter >> (r >> 4)) & 1 != 0;
        let old_bit = bit(old);
        let glitch_bit = bit((old & 0x7F) | (new & 0x80));
        let new_bit = bit(new);

        if old_bit == new_bit && new_bit != glitch_bit {
            if !new_bit {
                self.apu_step_lfsr();
            }
        } else if !old_bit && new_bit {
            let narrow = self.apu.noise.narrow;
            self.apu.noise.narrow = true;
            self.apu_step_lfsr();
            self.apu.noise.narrow = narrow;
            if new & 0xF0 <= 0x20 && glitch_bit && counter & 8 == 0 {
                self.apu_step_lfsr();
                let (mask, bit) = if narrow { (0x4040, 0x2020) } else { (0x4000, 0x2000) };
                self.apu.noise.lfsr &= !mask;
                self.apu.noise.lfsr |= (self.apu.noise.lfsr & bit) << 1;
            }
        } else if new & 0xF0 <= 0x20 && !glitch_bit && !new_bit && !old_bit && counter & 8 != 0 {
            self.apu_step_lfsr();
        }
    }

    // Restarting channel 4 resynchronises its counter, and where in the counter's
    // period the restart lands changes how long the first step takes.
    // The if-chains below are SameBoy's, branch for branch: two arms that happen
    // to share a body are two separate cases in `apu.c` and are kept apart so the
    // two can still be read side by side.
    #[allow(clippy::if_same_then_else)]
    fn apu_prepare_noise_start(&mut self) {
        self.apu.noise_counting = self.io[NR42] & 0xF8 != 0;
        let was_dac_off = self.apu.noise_started_dac_off;
        self.apu.noise_started_dac_off = !self.apu.noise_counting;
        let was_background = self.apu.noise_background_counting;
        self.apu.noise_background_counting = true;
        let mut divisor = self.io[NR43] & 7;
        let align = self.apu.noise.alignment;
        let active = self.apu.active[3];
        let mut instant_step = false;
        let mut div_1_glitch = false;

        if divisor > 1 && self.apu.noise.counter_countdown == 1 {
            self.apu.noise.counter = (self.apu.noise.counter + 1) & 0x3FFF;
        } else if self.apu.noise.counter_countdown == 2 && align & 3 == 0 && active {
            if divisor == 0 {
                divisor = 8;
            } else if divisor == 1 {
                div_1_glitch = !self.apu.noise.did_step_counter;
                let mask = 1u16 << (self.io[NR43] >> 4);
                let old_bit = self.apu.noise.counter & mask;
                self.apu.noise.counter = (self.apu.noise.counter + 1) & 0x3FFF;
                instant_step = old_bit == 0 && self.apu.noise.counter & mask != 0;
            }
        }

        let mut cd: u8 = if divisor == 0 { 6 } else { divisor * 4 + 6 };
        if align & 1 != 0 {
            if divisor == 0 {
                cd = cd.wrapping_add(1);
            } else if align & 2 != 0 {
                if divisor == 1 && !active {
                    cd = cd.wrapping_add(1);
                } else {
                    cd = cd.wrapping_sub(3);
                }
            } else {
                cd = cd.wrapping_sub(1);
                if divisor == 1 && active {
                    cd = cd.wrapping_sub(4);
                }
            }
        } else if divisor != 0 {
            if align & 2 != 0 {
                cd = cd.wrapping_sub(2);
            } else if divisor > 1 {
                cd = cd.wrapping_sub(4);
            } else if active && self.io[NR43] & 0xF0 == 0 {
                cd = cd.wrapping_sub(4);
            }
        }

        // ...and so does what the counter was doing in the background.
        if divisor > 1 {
            if !self.apu.noise_counting && align & 3 == 0 {
                cd = cd.wrapping_add(4);
            }
        } else if was_background && !active && align & 3 == 0 {
            if divisor == 0 {
                if was_dac_off {
                    cd = cd.wrapping_add(28);
                }
            } else {
                cd = cd.wrapping_sub(4);
            }
        }
        if div_1_glitch {
            cd = cd.wrapping_sub(4);
        }
        self.apu.noise.counter_countdown = cd;

        // This one value is confirmed for this edge case, arbitrary as it looks.
        self.apu.noise.lfsr = if divisor == 0 && active && align & 3 == 3 { 0x0055 } else { 0 };
        if instant_step {
            self.apu_step_lfsr();
        }
    }

    // Everything the APU forgets when it is powered off, which is everything
    // except where the emulator has caught up to and the output mixer's state.
    fn apu_clear(&mut self) {
        let mut old = std::mem::take(&mut self.apu);
        self.apu = Apu {
            prev_cycles: old.prev_cycles,
            odd: old.odd,
            sample_rate: old.sample_rate,
            sample_cycles: old.sample_cycles,
            sum: old.sum,
            sum_count: old.sum_count,
            highpass: old.highpass,
            highpass_rate: old.highpass_rate,
            out: std::mem::take(&mut old.out),
            ..Default::default()
        };
    }

    // NR52 bit 7 going high: the frame sequencer restarts, and its first step
    // is skipped.
    fn apu_power_on(&mut self) {
        let div = self.div().wrapping_add(4);
        self.apu_clear();
        self.apu.enabled = true;
        self.apu.lf_div = true;
        self.apu.wave.shift = 4;
        self.apu.square[0].countdown = 0xFFFF;
        self.apu.square[1].countdown = 0xFFFF;
        // Powering on while DIV bit 12 is high swallows the first sequencer step.
        if div & 0x1000 != 0 {
            self.apu.skip_div = 2;
            self.apu.divider = 1;
        }
    }

    // Mixing.  NR51 says which of the four channels reaches which speaker and
    // NR50 sets each speaker's master volume; the result is averaged over every
    // T-cycle since the last sample was taken, so the output is a proper
    // downsample rather than a snapshot, and then run through a high-pass filter
    // to remove the DC offset a real Game Boy's output capacitor removes.
    fn apu_output(&mut self) {
        let nr50 = self.io[NR50];
        for ch in 0..4 {
            if self.apu_dac(ch) {
                // The converter is inverted: 0 is the loudest, 15 the quietest.
                let level = 15 - 2 * self.apu.samples[ch] as i32;
                if self.io[NR51] & (0x10 << ch) != 0 {
                    self.apu.sum[0] += (level * ((nr50 >> 4 & 7) as i32 + 1)) as f32;
                }
                if self.io[NR51] & (1 << ch) != 0 {
                    self.apu.sum[1] += (level * ((nr50 & 7) as i32 + 1)) as f32;
                }
            }
        }
        self.apu.sum_count += 1;
        self.apu.sample_cycles += self.apu.sample_rate;
        // `while`, not `if`: one subtraction is enough for every sample rate a
        // sound card has ever reported, but a rate above the Game Boy's own
        // clock would owe more than one sample per cycle and the accumulator
        // would climb for ever.
        while self.apu.sample_cycles >= CLOCK {
            self.apu.sample_cycles -= CLOCK;
            for side in 0..2 {
                // Four channels of +-15 at a master volume of up to 8 is a
                // peak of 480, so dividing by 960 leaves the loudest mix the
                // hardware can make at half of full scale.
                let level = self.apu.sum[side] / self.apu.sum_count as f32 / (15.0 * 8.0 * 8.0);
                let filtered = level - self.apu.highpass[side];
                self.apu.highpass[side] = level - (level - self.apu.highpass[side]) * self.apu.highpass_rate;
                self.apu.out.push(filtered);
            }
            self.apu.sum = [0.0; 2];
            self.apu.sum_count = 0;
        }
    }
}


// Point the APU at a sound card running at `rate`.  Two fields, and they are the
// only part of the machine that comes from outside it -- which is why they have
// to be put back by hand after anything that builds a fresh `Gb` or unpacks one
// from a file.  `Gb::new` leaves `sample_rate` at zero, and an APU with a sample
// rate of zero renders no samples at all: the ring then never refills, the frame
// loop reads that as "the sound card is starving" and runs the game at about two
// thousand frames a second.  That was Ctrl+R for one release.
//
// A rate of zero is the deliberate way to say there is no sound card at all:
// `apu_output` renders nothing at zero, and the high-pass coefficient works out
// to `0.999958^inf`, which is 0.0 rather than a NaN.
fn apu_tune(apu: &mut Apu, rate: u32) {
    apu.sample_rate = rate;
    apu.highpass_rate = 0.999958f64.powf(CLOCK as f64 / rate as f64) as f32;
}

// The emulator runs in the window's thread and the sound card pulls from its
// own, so they meet in a lock-free ring: the window layer pushes the samples the
// APU staged, the callback below pops them out.  How full the ring is also paces
// the emulator, and *how full it is kept* is the audio latency -- see `Audio`
// and `about_to_wait` above.  Everything here returns None rather than failing,
// so a machine with no sound device still runs the game.
fn audio_start(apu: &mut Apu) -> Option<Audio> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let device = cpal::default_host().default_output_device()?;
    // A device is free to describe itself with nonsense, and two of the things
    // it is allowed to say would take the audio thread down with it: no channels
    // at all, which makes `chunks_mut` panic, and a rate range whose bottom is
    // above its top, which makes `clamp` panic.  Neither deserves a special
    // case -- a device that says either is one this cannot use.
    let Some(config) = device.supported_output_configs().ok()?.find(|c| {
        c.sample_format() == cpal::SampleFormat::F32
            && c.channels() >= 1
            && c.min_sample_rate() <= c.max_sample_rate()
    }) else {
        // The silent `None`s above are a machine with no sound card, which is a
        // fine thing to be.  This one is a sound card that is there and cannot
        // be talked to, which is worth a word.
        eprintln!("audio: the output device offers nothing this can play -- running silent");
        return None;
    };
    let rate = 48000.clamp(config.min_sample_rate(), config.max_sample_rate());
    let config = config.with_sample_rate(rate);
    let channels = config.channels() as usize;
    // A tenth of a second of headroom.  Only a fraction of it is ever used --
    // AUDIO_LATENCY_MS is what the pacing actually keeps in there -- and the
    // rest is slack for a late frame, so a stutter costs nothing.
    let cap = rate as usize / 5;
    let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(cap);
    let stream = device
        .build_output_stream(
            config.into(),
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                for frame in data.chunks_mut(channels) {
                    // Both halves of a sample or neither.  The producer pushes
                    // them one after the other and not atomically, so a callback
                    // that lands between the two pushes would take a left with
                    // no right, and from then on every sample is paired with its
                    // neighbour's other half -- the speakers swap, quietly, for
                    // the rest of the run.  Running dry into silence is the only
                    // failure worth having here.
                    let (left, right) = if consumer.slots() >= 2 {
                        (consumer.pop().unwrap_or(0.0), consumer.pop().unwrap_or(0.0))
                    } else {
                        (0.0, 0.0)
                    };
                    for (i, s) in frame.iter_mut().enumerate() {
                        *s = if i % 2 == 0 { left } else { right };
                    }
                }
            },
            |err| eprintln!("audio: {err}"),
            None,
        )
        .ok()?;
    stream.play().ok()?;
    apu_tune(apu, rate);
    Some(Audio { _stream: stream, ring: producer, rate, cap })
}
