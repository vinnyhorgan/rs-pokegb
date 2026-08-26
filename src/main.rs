use memmap2::MmapMut;
use pixels::{Pixels, SurfaceTexture};
use std::fs::{self, OpenOptions};
use std::sync::Arc;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

const F_MASK: [u8; 4] = [128, 128, 16, 16];

// RGBA bytes packed little-endian: the four background shades, then the four
// sprite shades.
const PALETTE: [u32; 8] = [
    0xffffffff, 0xffffa563, 0xffff0000, 0xff000000,
    0xffffffff, 0xff8484ff, 0xff3a3a94, 0xff000000,
];

// reg8 is laid out C B E D L H F A so pairs read as little-endian u16s;
// this maps the opcode's register field (B C D E H L (HL) A) onto it.
const REG8_GROUP: [usize; 8] = [1, 0, 3, 2, 5, 4, 6, 7];
const F: usize = 6;
const A: usize = 7;

// io covers FE00-FFFF
const IF: usize = 271;
const LCDC: usize = 320;
const LY: usize = 324;
const IE: usize = 511;

struct Gb {
    rom: Vec<u8>,
    rom1: usize,
    extram: MmapMut,
    extrambank: usize,
    io: [u8; 512],
    video_ram: [u8; 8192],
    work_ram: [u8; 16384],
    reg8: [u8; 8],
    pc: u16,
    sp: u16,
    ime: bool,
    halt: bool,
    blank_frame: bool,
    ppu_dot: u16,
    window_on: bool,
    window_x: u8,
    window_line: u8,
    prev_cycles: u16,
    cycles: u16,
    frame_buffer: [u32; 23040],
    screen: [u32; 23040],
    presented: bool,
    // down up left right start select b a
    keys: [bool; 8],
    apu: Apu,
}

impl Gb {
    fn new(rom: Vec<u8>, extram: MmapMut) -> Gb {
        Gb {
            rom,
            rom1: 0,
            extram,
            extrambank: 0,
            io: [0; 512],
            video_ram: [0; 8192],
            work_ram: [0; 16384],
            reg8: [0; 8],
            pc: 256,
            sp: 65534,
            ime: false,
            halt: false,
            blank_frame: false,
            ppu_dot: 0,
            window_on: false,
            window_x: 0,
            window_line: 255,
            prev_cycles: 0,
            cycles: 0,
            frame_buffer: [0; 23040],
            screen: [0; 23040],
            presented: false,
            keys: [false; 8],
            apu: Apu::default(),
        }
    }

    fn tick(&mut self) {
        self.cycles = self.cycles.wrapping_add(4);
    }

    // DIV is the 16-bit T-cycle counter at io[259..261]; FF04 reads its high byte.
    fn div(&self) -> u16 {
        u16::from_le_bytes([self.io[259], self.io[260]])
    }

    fn set_div(&mut self, v: u16) {
        [self.io[259], self.io[260]] = v.to_le_bytes();
    }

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

    // BC DE HL SP
    fn group1(&self, i: usize) -> u16 {
        if i == 3 { self.sp } else { self.r16(i) }
    }

    fn set_group1(&mut self, i: usize, v: u16) {
        if i == 3 { self.sp = v } else { self.set_r16(i, v) }
    }

    // BC DE HL HL
    fn group2(&self, i: usize) -> u16 {
        self.r16(if i == 3 { 2 } else { i })
    }

    fn present(&mut self) {
        self.screen = self.frame_buffer;
        self.presented = true;
    }

    fn mem8(&mut self, addr: u16, val: u8, write: bool) -> u8 {
        self.tick();
        let a = addr as usize;
        match addr >> 13 {
            0 | 1 => {
                if write && addr >> 13 == 1 {
                    self.rom1 = (if val != 0 { val } else { 1 } as usize) << 14;
                }
                self.rom[a]
            }

            2 | 3 => {
                if write && addr >> 13 == 2 {
                    self.extrambank = (val as usize) << 13;
                }
                self.rom[self.rom1 + (a & 16383)]
            }

            4 => {
                let a = a & 8191;
                if write {
                    self.video_ram[a] = val;
                }
                self.video_ram[a]
            }

            5 => {
                let a = self.extrambank + (a & 8191);
                if write {
                    self.extram[a] = val;
                }
                self.extram[a]
            }

            7 if addr >= 65024 => {
                // The access lands on this memory cycle, so let the PPU catch up to
                // just before it; a read sees that moment, and the rest of the cycle
                // runs with whatever a write left behind.
                self.ppu_run(self.cycles.wrapping_sub(4));

                if (65296..=65343).contains(&addr) {
                    // FF10-FF3F belong to the APU
                    if write {
                        self.apu_write(addr, val);
                    }
                    return self.apu_read(addr);
                }

                if write {
                    if addr == 65350 {
                        // OAM DMA runs in parallel, so it costs the CPU nothing
                        for y in (0..160u16).rev() {
                            let v = self.mem8((val as u16) << 8 | y, 0, false);
                            self.io[y as usize] = v;
                            self.cycles = self.cycles.wrapping_sub(4);
                        }
                    }
                    if addr == 65344 {
                        if val & 128 == 0 {
                            // LCD off: the screen goes blank
                            self.frame_buffer = [0xffffffff; 23040];
                            self.present();
                        } else if self.io[LCDC] & 128 == 0 {
                            // switching it back on leaves the first frame blank on a DMG
                            self.blank_frame = true;
                        }
                    }
                    if (65351..=65353).contains(&addr) {
                        // A palette write reaches the LCD a dot before it reaches the
                        // register, so one pixel is drawn with the two values OR'd.
                        self.io[a & 511] |= val;
                        self.ppu_run(self.cycles.wrapping_sub(3));
                    }
                    self.io[a & 511] = val;
                }

                if addr == 65280 {
                    let k = self.keys.map(|k| k as u8);
                    return if self.io[256] & 16 == 0 {
                        !(k[0] * 8 + k[1] * 4 + k[2] * 2 + k[3])
                    } else if self.io[256] & 32 == 0 {
                        !(k[4] * 8 + k[5] * 4 + k[6] * 2 + k[7])
                    } else {
                        255
                    };
                }
                if addr == 65345 {
                    // STAT mode: Pokemon polls for H-blank (0) in the wavy screen effect
                    return if self.io[LY] > 143 {
                        1
                    } else if self.ppu_dot < 252 {
                        3
                    } else {
                        0
                    };
                }
                self.io[a & 511]
            }

            _ => {
                let a = a & 16383;
                if write {
                    self.work_ram[a] = val;
                }
                self.work_ram[a]
            }
        }
    }

    fn set_flags(&mut self, mask: u8, nz: bool, n: bool, h: bool, c: bool) {
        self.reg8[F] = self.reg8[F] & mask
            | (!nz as u8) << 7
            | (n as u8) << 6
            | (h as u8) << 5
            | (c as u8) << 4;
    }

    fn read16(&mut self, addr: u16) -> u16 {
        let lo = self.mem8(addr, 0, false);
        let hi = self.mem8(addr.wrapping_add(1), 0, false);
        (hi as u16) << 8 | lo as u16
    }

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

    fn pop16(&mut self) -> u16 {
        let v = self.read16(self.sp);
        self.sp = self.sp.wrapping_add(2);
        v
    }

    fn push(&mut self, val: u16) {
        self.sp = self.sp.wrapping_sub(1);
        self.mem8(self.sp, (val >> 8) as u8, true);
        self.sp = self.sp.wrapping_sub(1);
        self.mem8(self.sp, val as u8, true);
        self.tick();
    }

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

    fn get_color(&self, tile: usize, y_offset: usize, x_offset: u8) -> u8 {
        let d = tile * 16 + y_offset * 2;
        (self.video_ram[d + 1] >> x_offset) % 2 * 2 + (self.video_ram[d] >> x_offset) % 2
    }

    // condition field of a jump: NZ Z NC C, or unconditional for `always`
    fn cond(&self, opcode: u8, always: u8) -> bool {
        let r = ((opcode >> 3) & 3) as usize;
        opcode == always || (self.reg8[F] & F_MASK[r] == 0) ^ (r & 1 == 1)
    }

    fn ppu_run(&mut self, target: u16) {
        self.apu_run(target);
        let div = self.div().wrapping_add(target.wrapping_sub(self.prev_cycles));
        self.set_div(div);
        while self.prev_cycles != target {
            if self.io[LCDC] & 128 != 0 {
                // Mode 3 starts at dot 80 and the first pixel leaves the fetcher 12 dots
                // later, one per dot after that.  So a write to a video register only
                // affects the pixels drawn after it -- the wavy screen effect writes SCX
                // during h-blank, which moves the line after the one being drawn.
                self.ppu_dot += 1;
                let ly = self.io[LY];
                if self.ppu_dot >= 92 && self.ppu_dot < 252 && ly < 144 {
                    let x = (self.ppu_dot - 92) as u8;
                    let lcdc = self.io[LCDC];
                    let (scy, scx, wy, wx) = (self.io[322], self.io[323], self.io[330], self.io[331]);

                    // The window takes over the moment WX matches, and keeps its own
                    // pixel and line counters from there on.  The line counter only
                    // moves on the lines where that actually happened: Pokemon slides
                    // a picture in by lowering WX mid-frame, which leaves the line the
                    // write lands on without a match, and every line after it a row
                    // behind.
                    if !self.window_on && lcdc & 32 != 0 && ly >= wy && x.wrapping_add(7) == wx {
                        self.window_on = true;
                        self.window_x = 0;
                        self.window_line = self.window_line.wrapping_add(1);
                    }
                    let is_window = self.window_on;
                    let x_offset = if is_window { self.window_x } else { x.wrapping_add(scx) };
                    let y_offset = if is_window { self.window_line } else { ly.wrapping_add(scy) };
                    self.window_x = self.window_x.wrapping_add(is_window as u8);
                    let map = if lcdc & (if is_window { 64 } else { 8 }) != 0 { 7 } else { 6 };
                    if !self.blank_frame {
                    let tile = self.video_ram[map << 10 | (y_offset as usize / 8 * 32 + x_offset as usize / 8)];
                    let mut palette_index = 0;
                    let mut color = self.get_color(
                        (256 + tile as i8 as i32) as usize,
                        (y_offset & 7) as usize,
                        7u8.wrapping_sub(x_offset) & 7,
                    );

                    // DMG sprites: only the first 10 on the line (OAM order) are shown;
                    // among them the lowest X wins, then the lowest OAM index; transparent
                    // pixels fall through; the winner's BG-priority bit is applied last.
                    let (mut sprite_x_min, mut sprite_attr, mut sprite_color, mut sprite_count) = (255u8, 0u8, 0u8, 0);
                    let mut s = 0;
                    while s < 160 && sprite_count < 10 {
                        let sprite = [self.io[s], self.io[s + 1], self.io[s + 2], self.io[s + 3]];
                        let row = ly.wrapping_sub(sprite[0]).wrapping_add(16);
                        if row < 8 {
                            sprite_count += 1;
                            let sprite_x = x.wrapping_sub(sprite[1]).wrapping_add(8);
                            if sprite_x < 8 && sprite[1] < sprite_x_min {
                                let tmp_color = self.get_color(
                                    sprite[2] as usize,
                                    (row ^ if sprite[3] & 64 != 0 { 7 } else { 0 }) as usize,
                                    sprite_x ^ if sprite[3] & 32 != 0 { 0 } else { 7 },
                                );
                                if tmp_color != 0 {
                                    sprite_x_min = sprite[1];
                                    sprite_attr = sprite[3];
                                    sprite_color = tmp_color;
                                }
                            }
                        }
                        s += 4;
                    }
                    if sprite_color != 0 && !(sprite_attr & 128 != 0 && color != 0) {
                        color = sprite_color;
                        palette_index = 1 + (sprite_attr & 16 != 0) as usize;
                    }

                    self.frame_buffer[ly as usize * 160 + x as usize] =
                        PALETTE[((self.io[327 + palette_index] >> (2 * color)) as usize % 4 + palette_index * 4) & 7];
                    }
                }

                // LY moves on a few dots before the line actually ends, so a poll that
                // samples it right on the boundary already sees the new line.
                if self.ppu_dot == 452 {
                    self.io[LY] = (self.io[LY] + 1) % 154;
                }

                if self.ppu_dot == 456 {
                    if self.io[LY] == 144 {
                        self.io[IF] |= 1;
                        self.present();
                        self.blank_frame = false;
                        self.window_line = 255;
                    }

                    self.window_on = false;
                    self.ppu_dot = 0;
                }
            } else {
                self.io[LY] = 0;
                self.ppu_dot = 0;
                self.window_on = false;
                self.window_line = 255;
            }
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
                    0x30 => (tmp8 << 4 | tmp8 >> 4, false), // SWAP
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

    fn step(&mut self) {
        if self.ime && self.io[IF] & self.io[IE] & 1 != 0 {
            self.io[IF] = 0;
            self.halt = false;
            self.ime = false;
            self.cycles = self.cycles.wrapping_add(8);
            self.push(self.pc);
            self.pc = 64;
        } else if self.halt {
            self.tick();
        } else {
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
                    // DAA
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
                    self.set_flags(65, a != 0, false, false, carry);
                }

                0x2F => {
                    // CPL
                    self.reg8[A] = !self.reg8[A];
                    self.set_flags(144, true, true, true, false);
                }

                0x37 | 0x3F => {
                    // SCF / CCF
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
                    self.tick();
                    if carry {
                        self.pc = self.pop16();
                        if opcode & 1 == 0 {
                            self.cycles = self.cycles.wrapping_add(4);
                        }
                    }
                }

                0xC1 | 0xD1 | 0xE1 | 0xF1 => {
                    // POP r16
                    let v = self.pop16();
                    self.set_r16(((opcode >> 4) & 3) as usize, v);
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

                0xCB => {
                    let op = self.fetch8();
                    self.rotate(op, false);
                }

                0xE0 | 0xE2 | 0xEA | 0xF0 | 0xFA => {
                    // LD A, (FF00 + u8) / LD A, (u16)
                    // LD (FF00 + u8), A / LD (FF00 + C), A / LD (u16), A
                    let load = opcode & 16 != 0;
                    let addr = if opcode & 8 != 0 {
                        self.fetch16()
                    } else if opcode & 2 != 0 {
                        65280 + self.reg8[0] as u16
                    } else {
                        65280 + self.fetch8() as u16
                    };
                    let v = self.mem8(addr, self.reg8[A], !load);
                    if load {
                        self.reg8[A] = v;
                    }
                }

                0xE9 => self.pc = self.hl(), // JP HL

                0xF3 | 0xFB => self.ime = opcode != 0xF3, // DI / EI

                0xF8 => {
                    // LD HL, SP + i8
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

                _ => {}
            }
        }

        self.ppu_run(self.cycles);
    }

    fn run_until_present(&mut self) {
        self.presented = false;
        while !self.presented {
            self.step();
        }
    }
}

struct App {
    gb: Gb,
    window: Option<Arc<Window>>,
    pixels: Option<Pixels<'static>>,
    alt: bool,
    fast: bool,
    _audio: Option<cpal::Stream>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("pokegb")
            .with_inner_size(PhysicalSize::new(800, 720))
            .with_resizable(false);
        let window = Arc::new(event_loop.create_window(attrs).unwrap());
        let size = window.inner_size();
        let surface = SurfaceTexture::new(size.width, size.height, window.clone());
        self.pixels = Some(Pixels::new(160, 144, surface).unwrap());
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),

            WindowEvent::Resized(size) => {
                if let Some(pixels) = &mut self.pixels {
                    pixels.resize_surface(size.width, size.height).unwrap();
                }
            }

            WindowEvent::ModifiersChanged(modifiers) => self.alt = modifiers.state().alt_key(),

            // A key released while the window is unfocused never reaches us, so
            // don't leave it stuck down.
            WindowEvent::Focused(false) => {
                self.gb.keys = [false; 8];
                self.alt = false;
                self.fast = false;
            }

            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    if code == KeyCode::Enter && self.alt {
                        if event.state == ElementState::Pressed && !event.repeat {
                            if let Some(window) = &self.window {
                                let full = window.fullscreen().is_none();
                                window.set_fullscreen(full.then_some(Fullscreen::Borderless(None)));
                            }
                        }
                        return;
                    }
                    if code == KeyCode::ShiftLeft {
                        self.fast = event.state == ElementState::Pressed;
                        return;
                    }
                    let key = match code {
                        KeyCode::KeyS => 0,
                        KeyCode::KeyW => 1,
                        KeyCode::KeyA => 2,
                        KeyCode::KeyD => 3,
                        KeyCode::Enter => 4,
                        KeyCode::Backspace => 5,
                        KeyCode::KeyK => 6,
                        KeyCode::KeyJ => 7,
                        _ => return,
                    };
                    self.gb.keys[key] = event.state == ElementState::Pressed;
                }
            }

            WindowEvent::RedrawRequested => {
                // Audio paces the emulator: one frame for every frame's worth of
                // room in the ring buffer.  Without audio, one per vsync.  Fast
                // mode runs five and shows the last.
                let mut frames = 1;
                if self.fast {
                    frames = 5;
                } else if let Some(out) = &self.gb.apu.out {
                    frames = out.slots() / (self.gb.apu.sample_rate as usize * 2 / 60);
                }
                for _ in 0..frames {
                    self.gb.run_until_present();
                }
                if let (Some(pixels), Some(window)) = (&mut self.pixels, &self.window) {
                    for (dst, src) in pixels.frame_mut().chunks_exact_mut(4).zip(&self.gb.screen) {
                        dst.copy_from_slice(&src.to_le_bytes());
                    }
                    pixels.render().unwrap();
                    window.request_redraw();
                }
            }

            _ => {}
        }
    }
}

fn main() {
    let rom = fs::read("rom.gb").unwrap();
    let sav = OpenOptions::new().read(true).write(true).create(true).open("rom.sav").unwrap();
    sav.set_len(32768).unwrap();
    let extram = unsafe { MmapMut::map_mut(&sav) }.unwrap();

    let event_loop = EventLoop::new().unwrap();
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut gb = Gb::new(rom, extram);
    let audio = audio_start(&mut gb.apu);
    let mut app = App { gb, window: None, pixels: None, alt: false, fast: false, _audio: audio };
    event_loop.run_app(&mut app).unwrap();
}

// =============================================================================
// Audio.  Adapted from SameBoy's Core/apu.c, keeping the parts of the DMG APU
// that Pokémon Blue's sound engine exercises: the DIV-driven frame sequencer,
// two pulse channels with sweep and envelope, the wave channel, the noise
// channel with its 14-bit counter, NR50/NR51 mixing and the output high-pass
// filter.  Everything below this line is the APU; above it, the emulator only
// calls apu_run, apu_read and apu_write.
// =============================================================================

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

const CLOCK: u32 = 4194304;

#[derive(Default)]
struct Pulse {
    active: bool,
    length_enabled: bool,
    pulse_length: u16, // remaining 256 Hz ticks
    volume: u8,
    volume_countdown: u8,
    sample_index: u8,
    frequency: u16,
    countdown: u16, // 2 MHz ticks until the next duty step
}

#[derive(Default)]
struct Apu {
    enabled: bool,
    prev_cycles: u16,
    odd: bool,    // the APU steps once per two T-cycles
    divider: u8,  // counts 512 Hz DIV events; its bits pick the 256/128/64 Hz jobs
    pulse: [Pulse; 2],
    sweep_countdown: u8,
    sweep_shadow: u16,
    sweep_enabled: bool,
    sweep_negated: bool,
    wave_active: bool,
    wave_length_enabled: bool,
    wave_pulse_length: u16,
    wave_shift: u8,
    wave_countdown: u16,
    wave_index: u8,
    wave_byte: u8,
    noise_active: bool,
    noise_length_enabled: bool,
    noise_pulse_length: u16,
    noise_volume: u8,
    noise_volume_countdown: u8,
    noise_countdown: u16,
    noise_counter: u16,
    lfsr: u16,
    samples: [u8; 4], // what each channel feeds its DAC, 0..15
    // output
    sample_rate: u32,
    sample_cycles: u32,
    sum: [f32; 2],
    sum_count: u32,
    highpass: [f32; 2],
    highpass_rate: f32,
    out: Option<rtrb::Producer<f32>>,
}

impl Gb {
    fn apu_dac(&self, ch: usize) -> bool {
        match ch {
            0 => self.io[NR12] & 0xF8 != 0,
            1 => self.io[NR12 + 5] & 0xF8 != 0,
            2 => self.io[NR30] & 0x80 != 0,
            _ => self.io[NR42] & 0xF8 != 0,
        }
    }

    fn apu_run(&mut self, target: u16) {
        let mut div = self.div();
        while self.apu.prev_cycles != target {
            self.apu.prev_cycles = self.apu.prev_cycles.wrapping_add(1);
            let old = div;
            div = div.wrapping_add(1);
            // The frame sequencer is DIV bit 4 falling.
            if old & 0x1000 != 0 && div & 0x1000 == 0 {
                self.apu_div_event();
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
        if !self.apu.enabled {
            return;
        }
        for i in 0..2 {
            let p = &mut self.apu.pulse[i];
            if p.active {
                p.countdown -= 1;
                if p.countdown == 0 {
                    p.countdown = (2048 - p.frequency) * 2;
                    p.sample_index = (p.sample_index + 1) & 7;
                }
                let duty = (self.io[NR11 + 5 * i] >> 6) as usize;
                self.apu.samples[i] = if DUTIES[duty][p.sample_index as usize] != 0 { p.volume } else { 0 };
            }
        }

        if self.apu.wave_active {
            self.apu.wave_countdown -= 1;
            if self.apu.wave_countdown == 0 {
                let frequency = self.io[NR33] as u16 | (self.io[NR34] as u16 & 7) << 8;
                self.apu.wave_countdown = 2048 - frequency;
                self.apu.wave_index = (self.apu.wave_index + 1) & 31;
                self.apu.wave_byte = self.io[WAVE + (self.apu.wave_index >> 1) as usize];
            }
            let nibble = if self.apu.wave_index & 1 != 0 { self.apu.wave_byte & 0xF } else { self.apu.wave_byte >> 4 };
            self.apu.samples[2] = nibble >> self.apu.wave_shift;
        }

        // A free-running 14-bit counter; the LFSR steps when its selected bit rises.
        let divisor = ((self.io[NR43] & 7) as u16) << 2;
        self.apu.noise_countdown -= 1;
        if self.apu.noise_countdown == 0 {
            self.apu.noise_countdown = if divisor == 0 { 2 } else { divisor };
            let mask = 1 << (self.io[NR43] >> 4);
            let old_bit = self.apu.noise_counter & mask;
            self.apu.noise_counter = (self.apu.noise_counter + 1) & 0x3FFF;
            if old_bit == 0 && self.apu.noise_counter & mask != 0 && self.apu.noise_active {
                let high = (self.apu.lfsr ^ (self.apu.lfsr >> 1) ^ 1) & 1;
                let high_mask = if self.io[NR43] & 8 != 0 { 0x4040 } else { 0x4000 };
                self.apu.lfsr >>= 1;
                if high != 0 {
                    self.apu.lfsr |= high_mask;
                } else {
                    self.apu.lfsr &= !high_mask;
                }
            }
        }
        if self.apu.noise_active {
            self.apu.samples[3] = if self.apu.lfsr & 1 != 0 { self.apu.noise_volume } else { 0 };
        }
    }

    // Mix the four DACs like SameBoy does, average over each output sample,
    // high-pass, and hand it to the audio thread.
    fn apu_output(&mut self) {
        let nr50 = self.io[NR50];
        for ch in 0..4 {
            if self.apu_dac(ch) {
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
        if self.apu.sample_cycles >= CLOCK {
            self.apu.sample_cycles -= CLOCK;
            for side in 0..2 {
                let level = self.apu.sum[side] / self.apu.sum_count as f32 / (15.0 * 8.0 * 8.0);
                let filtered = level - self.apu.highpass[side];
                self.apu.highpass[side] = level - (level - self.apu.highpass[side]) * self.apu.highpass_rate;
                if let Some(out) = &mut self.apu.out {
                    let _ = out.push(filtered); // full means fast mode: drop
                }
            }
            self.apu.sum = [0.0; 2];
            self.apu.sum_count = 0;
        }
    }

    // The 512 Hz frame sequencer: length at 256 Hz, sweep at 128 Hz, envelope at 64 Hz.
    fn apu_div_event(&mut self) {
        if !self.apu.enabled {
            return;
        }
        self.apu.divider = self.apu.divider.wrapping_add(1);

        if self.apu.divider & 7 == 7 {
            for i in 0..2 {
                let nrx2 = self.io[NR12 + 5 * i];
                let p = &mut self.apu.pulse[i];
                Gb::apu_envelope(nrx2, &mut p.volume, &mut p.volume_countdown);
            }
            let nr42 = self.io[NR42];
            Gb::apu_envelope(nr42, &mut self.apu.noise_volume, &mut self.apu.noise_volume_countdown);
        }

        if self.apu.divider & 1 == 1 {
            for i in 0..2 {
                let p = &mut self.apu.pulse[i];
                if p.length_enabled && p.pulse_length > 0 {
                    p.pulse_length -= 1;
                    if p.pulse_length == 0 {
                        p.active = false;
                        self.apu.samples[i] = 0;
                    }
                }
            }
            if self.apu.wave_length_enabled && self.apu.wave_pulse_length > 0 {
                self.apu.wave_pulse_length -= 1;
                if self.apu.wave_pulse_length == 0 {
                    self.apu.wave_active = false;
                    self.apu.samples[2] = 0;
                }
            }
            if self.apu.noise_length_enabled && self.apu.noise_pulse_length > 0 {
                self.apu.noise_pulse_length -= 1;
                if self.apu.noise_pulse_length == 0 {
                    self.apu.noise_active = false;
                    self.apu.samples[3] = 0;
                }
            }
        }

        if self.apu.divider & 3 == 3 {
            self.apu.sweep_countdown -= 1;
            if self.apu.sweep_countdown == 0 {
                let period = self.io[NR10] >> 4 & 7;
                self.apu.sweep_countdown = if period == 0 { 8 } else { period };
                if self.apu.sweep_enabled && period != 0 {
                    let new = self.apu_sweep_calculate();
                    if new <= 2047 && self.io[NR10] & 7 != 0 {
                        self.apu.pulse[0].frequency = new;
                        self.apu.sweep_shadow = new;
                        self.apu_sweep_calculate();
                    }
                }
            }
        }
    }

    fn apu_envelope(nrx2: u8, volume: &mut u8, countdown: &mut u8) {
        if nrx2 & 7 == 0 {
            return;
        }
        *countdown = countdown.wrapping_sub(1) & 7;
        if *countdown == 0 {
            *countdown = nrx2 & 7;
            if nrx2 & 8 != 0 && *volume < 15 {
                *volume += 1;
            } else if nrx2 & 8 == 0 && *volume > 0 {
                *volume -= 1;
            }
        }
    }

    // Returns the new frequency; above 2047 also silences the channel.
    fn apu_sweep_calculate(&mut self) -> u16 {
        let delta = self.apu.sweep_shadow >> (self.io[NR10] & 7);
        let new = if self.io[NR10] & 8 != 0 {
            self.apu.sweep_negated = true;
            self.apu.sweep_shadow.wrapping_sub(delta)
        } else {
            self.apu.sweep_shadow + delta
        };
        if new > 2047 {
            self.apu.pulse[0].active = false;
            self.apu.samples[0] = 0;
        }
        new
    }

    fn apu_read(&self, addr: u16) -> u8 {
        let reg = addr as usize & 511;
        if reg == NR52 {
            let mut value = if self.apu.enabled { 0xF0 } else { 0x70 };
            value |= self.apu.pulse[0].active as u8;
            value |= (self.apu.pulse[1].active as u8) << 1;
            value |= (self.apu.wave_active as u8) << 2;
            value |= (self.apu.noise_active as u8) << 3;
            return value;
        }
        if reg >= WAVE {
            // The CPU can only see wave RAM while the channel is not using it.
            return if self.apu.wave_active { 0xFF } else { self.io[reg] };
        }
        if reg > NR52 {
            return 0xFF;
        }
        self.io[reg] | READ_MASK[reg - NR10]
    }

    fn apu_write(&mut self, addr: u16, value: u8) {
        let reg = addr as usize & 511;
        // Off, only NR52 and the DMG's length counters listen.
        if !self.apu.enabled && reg != NR52 && reg < WAVE && reg != NR11 && reg != NR21 && reg != NR31 && reg != NR41 {
            return;
        }
        if reg >= WAVE {
            if !self.apu.wave_active {
                self.io[reg] = value;
            }
            return;
        }
        let ch = (reg - NR10) / 5;
        match reg {
            NR52 => {
                if value & 0x80 != 0 && !self.apu.enabled {
                    // Power on restarts the sequencer and the channels; the DMG
                    // keeps its length counters.
                    self.apu.enabled = true;
                    self.apu.divider = 0;
                    for i in 0..2 {
                        self.apu.pulse[i] = Pulse { pulse_length: self.apu.pulse[i].pulse_length, ..Default::default() };
                    }
                    self.apu.sweep_countdown = 8;
                    self.apu.wave_active = false;
                    self.apu.wave_shift = 4;
                    self.apu.noise_active = false;
                    self.apu.noise_countdown = 2;
                    self.apu.lfsr = 0;
                    self.apu.samples = [0; 4];
                } else if value & 0x80 == 0 && self.apu.enabled {
                    self.apu.enabled = false;
                    for i in 0..2 {
                        self.apu.pulse[i].active = false;
                    }
                    self.apu.wave_active = false;
                    self.apu.noise_active = false;
                    self.apu.samples = [0; 4];
                    for r in NR10..NR52 {
                        self.io[r] = 0;
                    }
                }
            }

            NR10 => {
                // Clearing negate after a negated sweep calculation kills the channel.
                if self.apu.sweep_negated && value & 8 == 0 {
                    self.apu.pulse[0].active = false;
                    self.apu.samples[0] = 0;
                }
            }

            NR11 | NR21 => {
                self.apu.pulse[ch].pulse_length = 64 - (value & 0x3F) as u16;
                if !self.apu.enabled {
                    self.io[reg] = value & 0x3F;
                    return;
                }
            }

            NR12 | NR22 => {
                if value & 0xF8 == 0 {
                    // DAC off
                    self.apu.pulse[ch].active = false;
                    self.apu.samples[ch] = 0;
                }
            }

            NR13 | NR23 => {
                self.apu.pulse[ch].frequency = self.apu.pulse[ch].frequency & 0x700 | value as u16;
            }

            NR14 | NR24 => {
                let nrx2 = self.io[reg - 2];
                let p = &mut self.apu.pulse[ch];
                p.frequency = p.frequency & 0xFF | (value as u16 & 7) << 8;
                let frequency = p.frequency;
                if value & 0x80 != 0 {
                    // Restart; the duty position is deliberately kept.
                    p.countdown = (2048 - frequency) * 2 + 3;
                    p.volume = nrx2 >> 4;
                    p.volume_countdown = nrx2 & 7;
                    if nrx2 & 0xF8 != 0 {
                        p.active = true;
                    }
                    if p.pulse_length == 0 {
                        p.pulse_length = 64;
                        p.length_enabled = false;
                    }
                    if ch == 0 {
                        let nr10 = self.io[NR10];
                        self.apu.sweep_shadow = frequency;
                        self.apu.sweep_negated = false;
                        self.apu.sweep_countdown = if nr10 >> 4 & 7 == 0 { 8 } else { nr10 >> 4 & 7 };
                        self.apu.sweep_enabled = nr10 & 0x77 != 0;
                        if nr10 & 7 != 0 {
                            self.apu_sweep_calculate();
                        }
                    }
                }
                self.apu_length_enable(ch, value);
            }

            NR30 => {
                if value & 0x80 == 0 {
                    self.apu.wave_active = false;
                    self.apu.samples[2] = 0;
                }
            }

            NR31 => self.apu.wave_pulse_length = 256 - value as u16,

            NR32 => self.apu.wave_shift = [4, 0, 1, 2][(value >> 5 & 3) as usize],

            NR34 => {
                if value & 0x80 != 0 {
                    let frequency = self.io[NR33] as u16 | (value as u16 & 7) << 8;
                    self.apu.wave_index = 0;
                    self.apu.wave_countdown = 2048 - frequency + 3;
                    if self.io[NR30] & 0x80 != 0 {
                        self.apu.wave_active = true;
                    }
                    if self.apu.wave_pulse_length == 0 {
                        self.apu.wave_pulse_length = 256;
                        self.apu.wave_length_enabled = false;
                    }
                }
                self.apu_length_enable(2, value);
            }

            NR41 => self.apu.noise_pulse_length = 64 - (value & 0x3F) as u16,

            NR42 => {
                if value & 0xF8 == 0 {
                    self.apu.noise_active = false;
                    self.apu.samples[3] = 0;
                }
            }

            NR44 => {
                if value & 0x80 != 0 {
                    let nr42 = self.io[NR42];
                    self.apu.lfsr = 0;
                    self.apu.noise_volume = nr42 >> 4;
                    self.apu.noise_volume_countdown = nr42 & 7;
                    if nr42 & 0xF8 != 0 {
                        self.apu.noise_active = true;
                    }
                    if self.apu.noise_pulse_length == 0 {
                        self.apu.noise_pulse_length = 64;
                        self.apu.noise_length_enabled = false;
                    }
                }
                self.apu_length_enable(3, value);
            }

            _ => {}
        }
        self.io[reg] = value;
    }

    // NRx4 bit 6.  Enabling the length counter in the first half of a 256 Hz
    // period clocks it once immediately.
    fn apu_length_enable(&mut self, ch: usize, value: u8) {
        let first_half = self.apu.divider & 1 == 1;
        let apu = &mut self.apu;
        let (enabled, length, active) = match ch {
            0 | 1 => {
                let p = &mut apu.pulse[ch];
                (&mut p.length_enabled, &mut p.pulse_length, &mut p.active)
            }
            2 => (&mut apu.wave_length_enabled, &mut apu.wave_pulse_length, &mut apu.wave_active),
            _ => (&mut apu.noise_length_enabled, &mut apu.noise_pulse_length, &mut apu.noise_active),
        };
        if value & 0x40 != 0 && !*enabled && first_half && *length > 0 {
            *length -= 1;
            if *length == 0 {
                if value & 0x80 != 0 {
                    *length = if ch == 2 { 255 } else { 63 };
                } else {
                    *active = false;
                    apu.samples[ch] = 0;
                }
            }
        }
        *enabled = value & 0x40 != 0;
    }
}

// Opens the default output device and hands the APU a ring buffer feeding it.
fn audio_start(apu: &mut Apu) -> Option<cpal::Stream> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let device = cpal::default_host().default_output_device()?;
    let config = device.supported_output_configs().ok()?.find(|c| c.sample_format() == cpal::SampleFormat::F32)?;
    let rate = 48000.clamp(config.min_sample_rate(), config.max_sample_rate());
    let config = config.with_sample_rate(rate);
    let channels = config.channels() as usize;
    let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(rate as usize / 5);
    let stream = device
        .build_output_stream(
            config.into(),
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                for frame in data.chunks_mut(channels) {
                    let left = consumer.pop().unwrap_or(0.0);
                    let right = consumer.pop().unwrap_or(0.0);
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
    apu.sample_rate = rate;
    apu.highpass_rate = 0.999958f64.powf(CLOCK as f64 / rate as f64) as f32;
    apu.out = Some(producer);
    Some(stream)
}
