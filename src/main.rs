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
    prev_cycles: u16,
    cycles: u16,
    frame_buffer: [u32; 23040],
    screen: [u32; 23040],
    presented: bool,
    // down up left right start select b a
    keys: [bool; 8],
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
            prev_cycles: 0,
            cycles: 0,
            frame_buffer: [0; 23040],
            screen: [0; 23040],
            presented: false,
            keys: [false; 8],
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
                if self.ppu_dot >= 92 && self.ppu_dot < 252 && ly < 144 && !self.blank_frame {
                    let x = (self.ppu_dot - 92) as u8;
                    let lcdc = self.io[LCDC];
                    let (scy, scx, wy, wx) = (self.io[322], self.io[323], self.io[330], self.io[331]);
                    let is_window = lcdc & 32 != 0 && ly >= wy && x as i32 >= wx as i32 - 7;
                    let x_offset = if is_window { x.wrapping_sub(wx).wrapping_add(7) } else { x.wrapping_add(scx) };
                    let y_offset = if is_window { ly.wrapping_sub(wy) } else { ly.wrapping_add(scy) };
                    let map = if lcdc & (if is_window { 64 } else { 8 }) != 0 { 7 } else { 6 };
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
                    }

                    self.ppu_dot = 0;
                }
            } else {
                self.io[LY] = 0;
                self.ppu_dot = 0;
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
                // Fast mode shows every fifth frame, so it runs 5x under vsync.
                for _ in 0..if self.fast { 5 } else { 1 } {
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
    let mut app = App { gb: Gb::new(rom, extram), window: None, pixels: None, alt: false, fast: false };
    event_loop.run_app(&mut app).unwrap();
}
