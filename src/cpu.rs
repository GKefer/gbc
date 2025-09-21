use crate::mmu_bus::Bus;
use crate::cycle::Cycles;

pub struct CPU {
    pub a: u8,
    pub f: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub e: u8,
    pub h: u8,
    pub l: u8,
    pub sp: u16,
    pub pc: u16,
    pub debug: bool, // Debug flag
    pub cycles: u64, 
    pub ime: bool,          // 中斷允許
    pub ime_enabler: bool,  // EI 延遲一拍
    pub halted: bool,       // HALT 狀態
    pub stopped: bool,      // STOP 狀態
    pub halt_bug: bool,   // ★ 新增：IME=0 且有 pending 中斷時觸發
}

impl CPU {
    pub fn new() -> Self {
        CPU {
            a: 0,
            f: 0,
            b: 0,
            c: 0,
            d: 0,
            e: 0,
            h: 0,
            l: 0,
            sp: 0xFFFE,
            pc: 0x0100,
            debug:false,
            cycles:0,
            ime: false,
            ime_enabler: false,
            halted: false,
            stopped: false,
            halt_bug: false, 
        }
    }

    pub fn handle_interrupts<B: Bus>(&mut self, bus: &mut B) {
        
        if !self.ime { return; }

        let ie = bus.read8(0xFFFF);
        let iflag = bus.read8(0xFF0F);
        let fired = ie & iflag;

        if (fired & 0x01) != 0 {
            eprintln!("[INT] VBlank taken @PC={:04X}", self.pc);
        }
        
        if fired == 0 { return; }

        self.ime = false;         // 關閉中斷
        self.halted = false;      // 確保 HALT 解除

        for (bit, addr) in [(0, 0x40), (1, 0x48), (2, 0x50), (3, 0x58), (4, 0x60)] {
            if (fired >> bit) & 1 == 1 {
                // 清除 IF
                bus.write8(0xFF0F, iflag & !(1 << bit));

                // push PC
                self.sp = self.sp.wrapping_sub(2);
                bus.write_word(self.sp, self.pc);

                // 跳到中斷向量
                self.pc = addr;

                if self.debug {
                    eprintln!("[INT] vec={:04X} IF={:02X} IE={:02X}", addr, iflag, ie);
                }

                // 中斷進入消耗 20 cycles
                self.cycles = self.cycles.wrapping_add(20);

                return; // 處理第一個就離開
            }
        }
    }

    // Flag mask
    const FLAG_Z: u8 = 0b1000_0000;
    const FLAG_N: u8 = 0b0100_0000;
    const FLAG_H: u8 = 0b0010_0000;
    const FLAG_C: u8 = 0b0001_0000;

    /// 設定整個 F (同步 ZNHC)
    fn set_flag(&mut self, z: bool, n: bool, h: bool, c: bool) {
        self.f = 0;
        if z { self.f |= Self::FLAG_Z; }
        if n { self.f |= Self::FLAG_N; }
        if h { self.f |= Self::FLAG_H; }
        if c { self.f |= Self::FLAG_C; }
    }

    /// 單獨設定某個 flag
    fn set_z(&mut self, val: bool) {
        if val { self.f |= Self::FLAG_Z; } else { self.f &= !Self::FLAG_Z; }
    }
    fn set_n(&mut self, val: bool) {
        if val { self.f |= Self::FLAG_N; } else { self.f &= !Self::FLAG_N; }
    }
    fn set_h(&mut self, val: bool) {
        if val { self.f |= Self::FLAG_H; } else { self.f &= !Self::FLAG_H; }
    }
    fn set_c(&mut self, val: bool) {
        if val { self.f |= Self::FLAG_C; } else { self.f &= !Self::FLAG_C; }
    }

    /// 讀取某個 flag
    fn z(&self) -> bool { self.f & Self::FLAG_Z != 0 }
    fn n(&self) -> bool { self.f & Self::FLAG_N != 0 }
    fn h(&self) -> bool { self.f & Self::FLAG_H != 0 }
    fn c(&self) -> bool { self.f & Self::FLAG_C != 0 }


    pub fn get_af(&self) -> u16 {((self.a as u16) << 8) | ((self.f & 0xF0) as u16)}
    pub fn get_bc(&self) -> u16 {((self.b as u16) << 8) | (self.c as u16)}
    pub fn get_de(&self) -> u16 {((self.d as u16) << 8) | (self.e as u16)}
    pub fn get_hl(&self) -> u16 {((self.h as u16) << 8) | (self.l as u16)}

    pub fn set_af(&mut self,val: u16) { self.a = (val >> 8) as u8;self.f = (val as u8) & 0xF0;}
    pub fn set_bc(&mut self,val: u16) {self.b = (val >> 8) as u8;self.c = val as u8;}
    pub fn set_de(&mut self,val: u16) {self.d = (val >> 8) as u8;self.e = val as u8;}
    pub fn set_hl(&mut self,val: u16) {self.h = (val >> 8) as u8;self.l = val as u8;}


    pub fn dump_state(&self, opcode: u8) -> String {
        format!(
            "PC={:04X} OP={:02X} | A={:02X} F={:02X} B={:02X} C={:02X} \
             D={:02X} E={:02X} H={:02X} L={:02X} SP={:04X} cycles={}",
            self.pc.wrapping_sub(1),
            opcode,
            self.a, self.f, self.b, self.c, self.d, self.e,
            self.h, self.l, self.sp,
            self.cycles
        )
    }

    /// CPU 單步執行
    pub fn step<B: Bus>(&mut self, bus: &mut B) {
        
        let before = self.cycles;
        // 1. HALT 狀態處理
        if self.halted {
            let ie    = bus.read8(0xFFFF) & 0x1F;
            let iflag = bus.read8(0xFF0F) & 0x1F;
            let pending = ie & iflag;

            if pending == 0 {
                self.cycles += 4;
                // ★ early return 路徑：在這裡餵一次就好
                let used = (self.cycles - before) as u32;
                if used > 0 { bus.step_hw(used); }
                return;
            }

            // 有 pending：先喚醒
            self.halted = false;

            if self.ime {
                if self.ime_enabler { self.ime = true; self.ime_enabler = false; }
                self.handle_interrupts(bus);
                // ★ early return 路徑：在這裡餵一次就好
                let used = (self.cycles - before) as u32;
                if used > 0 { bus.step_hw(used); }
                return;
            } else {
                // ★ HALT bug：不服務中斷，下一條不自增 PC
                self.halt_bug = true;
                //self.cycles += 4;     // 記錄已花 4T
                // 不要在這裡餵 step_hw，最後統一餵
                // 繼續往下取指
            }
        }

        // 2. 取指 & 解碼
        let opcode = bus.read8(self.pc);
        if self.halt_bug {
            // 下一次取指不自增 PC（只這一次）
            self.halt_bug = false;
        } else {
            self.pc = self.pc.wrapping_add(1);
        }

        // 3. 執行指令
        match opcode {
            0x00 => {},//NOP
            0x01 =>  {                               //LD BC,d16 
                let val = bus.read_word(self.pc);
                self.pc = self.pc.wrapping_add(2);
                self.set_bc(val);
            },
            0x02 => { // LD (BC),A
                bus.write8(self.get_bc(), self.a);
            },
            0x03 => { // INC BC
                let v = self.get_bc().wrapping_add(1);
                self.set_bc(v);
            },
            0x04 => { self.b = self.inc8(self.b); }, // INC B
            0x05 => { self.b = self.dec8(self.b); }, // DEC B
            0x06 => { self.b = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); }, // LD B,d8
            0x07 => self.rlca(),
            0x08 => { // LD (a16),SP
                let addr = bus.read_word(self.pc);
                self.pc = self.pc.wrapping_add(2);
                bus.write_word(addr, self.sp);
            },
            0x09 => { // ADD HL,BC
                let v = self.get_bc();
                self.add_hl(v);
            },
            0x0A => { // LD A,(BC)
                self.a = bus.read8(self.get_bc());
            },
            0x0B => { // DEC BC
                let v = self.get_bc().wrapping_sub(1);
                self.set_bc(v);
            },
            0x0C => { self.c = self.inc8(self.c); }, // INC C
            0x0D => { self.c = self.dec8(self.c); }, // DEC C
            0x0E => { self.c = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); }, // LD C,d8
            0x0F => self.rrca(),
            // -------------------------
            0x10 => { // STOP 0
                //let _next = bus.read8(self.pc); // 忽略值
                //self.pc = self.pc.wrapping_add(1); // 消耗掉它
                //self.stopped = true;
                //self.cycles += 4;
                let _next = bus.read8(self.pc); // 取出後面的 00
                self.pc = self.pc.wrapping_add(1);

                // 讀 KEY1
                let k = bus.read8(0xFF4D);
                if (k & 0x01) != 0 {
                    // 準備切換：翻轉 bit7、清 bit0
                    let new_k = ((k ^ 0x80) & !0x01) | 0x7E; // 維持 bits1-6=1
                    bus.write_io(0xFF4D, new_k);
                    // 這裡你可以選擇不真的進入 stopped，因為 CGB 實機會在切速時透過 STOP 觸發切換立即返回
                    self.stopped = false;
                } else {
                    // 沒準備切換才真的 STOP（你也可以簡化為什麼事都不做）
                    self.stopped = true;
                }

                self.cycles += 4;
                return;
            },
            0x11 => {                               //LD DE,d16 
                let val = bus.read_word(self.pc);
                self.pc = self.pc.wrapping_add(2);
                self.set_de(val);
            },
            0x12 => { // LD (DE),A
                bus.write8(self.get_de(), self.a);
            },
            0x13 => { let v = self.get_de().wrapping_add(1); self.set_de(v); }, // INC DE
            0x14 => { self.d = self.inc8(self.d); }, // INC D
            0x15 => { self.d = self.dec8(self.d); }, // DEC D
            0x16 => { self.d = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); } ,// LD D,d8
            0x17 => { self.rla(); }, // RLA
            0x18 => self.jr(bus, true),              // JR r8
            0x19 => { // ADD HL,DE
                let v = self.get_de();
                self.add_hl(v);
            },
            0x1A => { // LD A,(DE)
                self.a = bus.read8(self.get_de());
            },
            0x1B => { let v = self.get_de().wrapping_sub(1); self.set_de(v); }, // DEC DE
            0x1C => { self.e = self.inc8(self.e); }, // INC E
            0x1D => { self.e = self.dec8(self.e); }, // DEC E
            0x1E => { self.e = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); } ,// LD E,d8
            0x1F => { self.rra(); }, // RRA
            // -------------------------
            0x20 => self.jr(bus, !self.z()),         // JR NZ,r8
            0x21 => {                               //LD HL,d16 
                let val = bus.read_word(self.pc);
                self.pc = self.pc.wrapping_add(2);
                self.set_hl(val);
            },
            0x22 => { // LD (HL+),A
                let addr = self.get_hl();
                bus.write8(addr, self.a);
                self.set_hl(addr.wrapping_add(1));
            },
            0x23 => { let v = self.get_hl().wrapping_add(1); self.set_hl(v); }, // INC HL
            0x24 => { self.h = self.inc8(self.h); }, // INC H
            0x25 => { self.h = self.dec8(self.h); }, // DEC H
            0x26 => { self.h = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); } ,// LD H,d8
            0x27 => { self.daa(); } ,// DAA  
            0x28 => self.jr(bus, self.z()),          // JR Z,r8
            0x29 => { // ADD HL,HL
                let v = self.get_hl();
                self.add_hl(v);
            },
            0x2A => { // LD A,(HL+)
                let addr = self.get_hl();
                self.a = bus.read8(addr);
                self.set_hl(addr.wrapping_add(1));
            },
            0x2B => { let v = self.get_hl().wrapping_sub(1); self.set_hl(v); }, // DEC HL
            0x2C => { self.l = self.inc8(self.l); }, // INC L
            0x2D => { self.l = self.dec8(self.l); }, // DEC L
            0x2E => { self.l = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); } ,// LD L,d8
            0x2F => { self.cpl();},// CPL
            // -------------------------    
            0x30 => self.jr(bus, !self.c()),         // JR NC,r8
            0x31 => { // LD SP,d16
                let val = bus.read_word(self.pc);
                self.pc = self.pc.wrapping_add(2);
                self.sp = val;
            },
            0x32 => { // LD (HL-),A
                let addr = self.get_hl();
                bus.write8(addr, self.a);
                self.set_hl(addr.wrapping_sub(1));
            },
            0x33 => { self.sp = self.sp.wrapping_add(1); }, // INC SP
            0x34 => { // INC (HL)
                let addr = self.get_hl();
                let val = bus.read8(addr);
                let res = self.inc8(val);   // 用 inc8() 處理旗標
                bus.write8(addr, res);
            },
            0x35 => { // DEC (HL)
                let addr = self.get_hl();
                let val = bus.read8(addr);
                let res = self.dec8(val);   // 用 dec8() 處理旗標
                bus.write8(addr, res);
            },
            0x36 => { // LD (HL),d8
                let val = bus.read8(self.pc);
                self.pc = self.pc.wrapping_add(1);
                bus.write8(self.get_hl(), val);
            },
            0x37 => { self.scf(); },// SCF
            0x38 => self.jr(bus, self.c()),          // JR C,r8
            0x39 => { // ADD HL,SP
                let v = self.sp;
                self.add_hl(v);
            },
            0x3A => { // LD A,(HL-)
                let addr = self.get_hl();
                self.a = bus.read8(addr);
                self.set_hl(addr.wrapping_sub(1));
            },
            0x3B => { self.sp = self.sp.wrapping_sub(1); }, // DEC SP
            0x3C => { self.a = self.inc8(self.a); }, // INC A
            0x3D => { self.a = self.dec8(self.a); }, // DEC A
            0x3E => {self.a = bus.read8(self.pc);self.pc = self.pc.wrapping_add(1);},// LD A, d8
            0x3F => { self.ccf(); }, // CCF
            // / LD r,r
            0x40 => { self.b = self.b; },                // LD B,B
            0x41 => { self.b = self.c; },                // LD B,C
            0x42 => { self.b = self.d; },                // LD B,D
            0x43 => { self.b = self.e; },                // LD B,E
            0x44 => { self.b = self.h; },                // LD B,H
            0x45 => { self.b = self.l; },                // LD B,L
            0x46 => { self.b = bus.read8(self.get_hl()); }, // LD B,(HL)
            0x47 => { self.b = self.a; },                // LD B,A

            0x48 => { self.c = self.b; },                // LD C,B
            0x49 => { self.c = self.c; },                // LD C,C
            0x4A => { self.c = self.d; },                // LD C,D
            0x4B => { self.c = self.e; },                // LD C,E
            0x4C => { self.c = self.h; },                // LD C,H
            0x4D => { self.c = self.l; },                // LD C,L
            0x4E => { self.c = bus.read8(self.get_hl()); }, // LD C,(HL)
            0x4F => { self.c = self.a; },                // LD C,A

            0x50 => { self.d = self.b; },                // LD D,B
            0x51 => { self.d = self.c; },                // LD D,C
            0x52 => { self.d = self.d; },                // LD D,D
            0x53 => { self.d = self.e; },                // LD D,E
            0x54 => { self.d = self.h; },                // LD D,H
            0x55 => { self.d = self.l; },                // LD D,L
            0x56 => { self.d = bus.read8(self.get_hl()); }, // LD D,(HL)
            0x57 => { self.d = self.a; },                // LD D,A

            0x58 => { self.e = self.b; },                // LD E,B
            0x59 => { self.e = self.c; },                // LD E,C
            0x5A => { self.e = self.d; },                // LD E,D
            0x5B => { self.e = self.e; },                // LD E,E
            0x5C => { self.e = self.h; },                // LD E,H
            0x5D => { self.e = self.l; },                // LD E,L
            0x5E => { self.e = bus.read8(self.get_hl()); }, // LD E,(HL)
            0x5F => { self.e = self.a; },                // LD E,A

            0x60 => { self.h = self.b; },                // LD H,B
            0x61 => { self.h = self.c; },                // LD H,C
            0x62 => { self.h = self.d; },                // LD H,D
            0x63 => { self.h = self.e; },                // LD H,E
            0x64 => { self.h = self.h; },                // LD H,H
            0x65 => { self.h = self.l; },                // LD H,L
            0x66 => { self.h = bus.read8(self.get_hl()); }, // LD H,(HL)
            0x67 => { self.h = self.a; },                // LD H,A

            0x68 => { self.l = self.b; },                // LD L,B
            0x69 => { self.l = self.c; },                // LD L,C
            0x6A => { self.l = self.d; },                // LD L,D
            0x6B => { self.l = self.e; },                // LD L,E
            0x6C => { self.l = self.h; },                // LD L,H
            0x6D => { self.l = self.l; },                // LD L,L
            0x6E => { self.l = bus.read8(self.get_hl()); }, // LD L,(HL)
            0x6F => { self.l = self.a; },                // LD L,A

            0x70 => { bus.write8(self.get_hl(), self.b); }, // LD (HL),B
            0x71 => { bus.write8(self.get_hl(), self.c); }, // LD (HL),C
            0x72 => { bus.write8(self.get_hl(), self.d); }, // LD (HL),D
            0x73 => { bus.write8(self.get_hl(), self.e); }, // LD (HL),E
            0x74 => { bus.write8(self.get_hl(), self.h); }, // LD (HL),H
            0x75 => { bus.write8(self.get_hl(), self.l); }, // LD (HL),L
            0x76 => { // HALT
                self.halted = true;
                self.cycles = self.cycles.wrapping_add(4);
            },
            0x77 => { bus.write8(self.get_hl(), self.a); }, // LD (HL),A

            0x78 => { self.a = self.b; },                // LD A,B
            0x79 => { self.a = self.c; },                // LD A,C
            0x7A => { self.a = self.d; },                // LD A,D
            0x7B => { self.a = self.e; },                // LD A,E
            0x7C => { self.a = self.h; },                // LD A,H
            0x7D => { self.a = self.l; },                // LD A,L
            0x7E => { self.a = bus.read8(self.get_hl()); }, // LD A,(HL)
            0x7F => { self.a = self.a; },                // LD A,A

            // ADD A,r
            0x80 => {self.a = self.add(self.b);},
            0x81 => {self.a = self.add(self.c);},
            0x82 => {self.a = self.add(self.d);},
            0x83 => {self.a = self.add(self.e);},
            0x84 => {self.a = self.add(self.h);},
            0x85 => {self.a = self.add(self.l);},
            0x86 => {self.a = self.add(bus.read8(self.get_hl()));},
            0x87 => {self.a = self.add(self.a);},
            // ADC A,r
            0x88 => self.adc(self.b),
            0x89 => self.adc(self.c),
            0x8A => self.adc(self.d),
            0x8B => self.adc(self.e),
            0x8C => self.adc(self.h),
            0x8D => self.adc(self.l),
            0x8E => { let v = bus.read8(self.get_hl()); self.adc(v); }
            0x8F => self.adc(self.a),
            
            // SUB r
            0x90 => self.sub(self.b),
            0x91 => self.sub(self.c),
            0x92 => self.sub(self.d),
            0x93 => self.sub(self.e),
            0x94 => self.sub(self.h),
            0x95 => self.sub(self.l),
            0x96 => self.sub(bus.read8(self.get_hl())),
            0x97 => self.sub(self.a),
            // SBC A,r
            0x98 => self.sbc(self.b),
            0x99 => self.sbc(self.c),
            0x9A => self.sbc(self.d),
            0x9B => self.sbc(self.e),
            0x9C => self.sbc(self.h),
            0x9D => self.sbc(self.l),
            0x9E => { let v = bus.read8(self.get_hl()); self.sbc(v); },
            0x9F => self.sbc(self.a),
            // AND r
            0xA0 => self.and(self.b),
            0xA1 => self.and(self.c),
            0xA2 => self.and(self.d),
            0xA3 => self.and(self.e),
            0xA4 => self.and(self.h),
            0xA5 => self.and(self.l),
            0xA6 => self.and(bus.read8(self.get_hl())),
            0xA7 => self.and(self.a),
            // XOR r
            0xA8 => self.xor(self.b),
            0xA9 => self.xor(self.c),
            0xAA => self.xor(self.d),
            0xAB => self.xor(self.e),
            0xAC => self.xor(self.h),
            0xAD => self.xor(self.l),
            0xAE => self.xor(bus.read8(self.get_hl())),
            0xAF => self.xor(self.a),
            // OR r
            0xB0 => self.or(self.b),
            0xB1 => self.or(self.c),
            0xB2 => self.or(self.d),
            0xB3 => self.or(self.e),
            0xB4 => self.or(self.h),
            0xB5 => self.or(self.l),
            0xB6 => self.or(bus.read8(self.get_hl())),
            0xB7 => self.or(self.a),

            // CP r
            0xB8 => self.cp(self.b),
            0xB9 => self.cp(self.c),
            0xBA => self.cp(self.d),
            0xBB => self.cp(self.e),
            0xBC => self.cp(self.h),
            0xBD => self.cp(self.l),
            0xBE => self.cp(bus.read8(self.get_hl())),
            0xBF => self.cp(self.a),

            0xC0 => self.ret(bus, !self.z()),       // RET NZ
            0xC1 => { let v = self.pop(bus); self.set_bc(v); }, // POP BC
            0xC2 => self.jp(bus, !self.z()),        // JP NZ,a16
            0xC3 => self.jp(bus, true),             // JP a16
            0xC4 => self.call(bus, !self.z()),      // CALL NZ,a16
            0xC5 => self.push(bus, self.get_bc()),  // PUSH BC
            0xC6 => { // ADD A,d8
                let v = bus.read8(self.pc);
                self.pc = self.pc.wrapping_add(1);
                self.a = self.add(v);
            },
            0xC7 => self.rst(bus, 0x00),

            0xC8 => self.ret(bus, self.z()),        // RET Z
            0xC9 => { self.pc = self.pop(bus); self.cycles += 16; }, // RET
            0xCA => self.jp(bus, self.z()),         // JP Z,a16
            0xCB => { let cb = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); self.exec_cb(cb,bus); },
            0xCC => self.call(bus, self.z()),       // CALL Z,a16
            0xCD => self.call(bus, true),           // CALL a16
            0xCE => { let v = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); self.adc(v); },
            0xCF => self.rst(bus, 0x08),

            0xD0 => self.ret(bus, !self.c()),       // RET NC
            0xD1 => { let v = self.pop(bus); self.set_de(v); }, // POP DE
            0xD2 => self.jp(bus, !self.c()),        // JP NC,a16
            0xD3 => {},   // NOP
            0xD4 => self.call(bus, !self.c()),      // CALL NC,a16
            0xD5 => self.push(bus, self.get_de()),  // PUSH DE
            0xD6 => { let v = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); self.sub(v); },
            0xD7 => self.rst(bus, 0x10),
            0xD8 => self.ret(bus, self.c()),        // RET C
            0xD9 => { self.pc = self.pop(bus); self.ime = true; self.cycles += 16; }, // RETI
            0xDA => self.jp(bus, self.c()),         // JP C,a16
            0xDB => {},   // NOP
            0xDC => self.call(bus, self.c()),       // CALL C,a16
            0xDD => {},   // NOP
            0xDE => { let v = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); self.sbc(v); },
            0xDF => self.rst(bus, 0x18),

            0xE0 => {
                let off = bus.read8(self.pc) as u16;
                self.pc = self.pc.wrapping_add(1);
                if self.debug { eprintln!("[LDH (FF{:02X}),A] A={:02X}", off, self.a); }
                bus.write8(0xFF00 + off, self.a);
            },
            0xE1 => { let v = self.pop(bus); self.set_hl(v); }, // POP HL
            0xE2 => { let addr = 0xFF00 + self.c as u16; bus.write8(addr, self.a); }, // LD (C),A
            0xE3 => {},   // NOP
            0xE4 => {},   // NOP
            0xE5 => self.push(bus, self.get_hl()),  // PUSH HL
            0xE6 => { let v = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); self.and(v); },
            0xE7 => self.rst(bus, 0x20),
            0xE8 => { let off = bus.read8(self.pc) as i8; self.pc = self.pc.wrapping_add(1); self.add_sp(off); },
            0xE9 => { self.pc = self.get_hl(); self.cycles += 4; }, // JP (HL)
            0xEA => { let addr = bus.read_word(self.pc); self.pc = self.pc.wrapping_add(2); bus.write8(addr, self.a); },
            0xEB => {},   // NOP
            0xEC => {},   // NOP
            0xED => {},   // NOP
            0xEE => { let v = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); self.xor(v); },
            0xEF => self.rst(bus, 0x28),

            // 在 CPU::step 的 match 裡覆蓋 0xF0/0xE0
            0xF0 => {
                let off = bus.read8(self.pc) as u16;
                self.pc = self.pc.wrapping_add(1);
                let val = bus.read8(0xFF00 + off);
                if self.debug { eprintln!("[LDH A,(FF{:02X})] -> {:02X}", off, val); }
                self.a = val;
            },
            0xF1 => { let v = self.pop(bus); self.set_af(v); self.f &= 0xF0; }, // POP AF
            0xF2 => { let addr = 0xFF00 + self.c as u16; self.a = bus.read8(addr); },
            0xF3 => { self.ime = false; self.cycles += 4; }, // DI
            0xF4 => {},   // NOP
            0xF5 => self.push(bus, self.get_af()),  // PUSH AF
            0xF6 => { let v = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); self.or(v); },
            0xF7 => self.rst(bus, 0x30),
            0xF8 => { let off = bus.read8(self.pc) as i8; self.pc = self.pc.wrapping_add(1); self.ld_hl_sp_offset(off); },
            0xF9 => { self.sp = self.get_hl(); }, // LD SP,HL
            0xFA => { let addr = bus.read_word(self.pc); self.pc = self.pc.wrapping_add(2); self.a = bus.read8(addr); },
            0xFB => { self.ime_enabler = true; self.cycles += 4; }, // EI
            0xFC => {},   // NOP
            0xFD => {},   // NOP
            0xFE => { let v = bus.read8(self.pc); self.pc = self.pc.wrapping_add(1); self.cp(v); },
            0xFF => self.rst(bus, 0x38),

             //_ => panic!("未知指令: {:02X} at PC={:04X}", opcode, self.pc - 1),
        }

        // 4. 加上 cycles（依據對應表）
        let base = Cycles::VALUE[opcode as usize];
        if base > 0 {
            self.cycles = self.cycles.wrapping_add(base as u64);
        }
    
        


        // 5. EI 延遲處理
        if self.ime_enabler {
            self.ime = true;
            self.ime_enabler = false;
        }
        // 6.再處理中斷（這樣就能達成：EI 後“下一條”指令跑完就立刻進 ISR）
        self.handle_interrupts(bus);

        // ★  T-cycles 丟給 PPU
        let used = (self.cycles - before) as u32;
        if used > 0 { bus.step_hw(used); }
        
        
    }

    /// CB 前綴指令
    fn exec_cb<B: Bus>(&mut self, opcode: u8, bus: &mut B) {
        match opcode {
            // === RLC r ===
            0x00 => { self.b = self.rlc(self.b); },
            0x01 => { self.c = self.rlc(self.c); },
            0x02 => { self.d = self.rlc(self.d); },
            0x03 => { self.e = self.rlc(self.e); },
            0x04 => { self.h = self.rlc(self.h); },
            0x05 => { self.l = self.rlc(self.l); },
            0x06 => { let mut v = bus.read8(self.get_hl()); v = self.rlc(v); bus.write8(self.get_hl(), v); },
            0x07 => { self.a = self.rlc(self.a); },

            // === RRC r ===
            0x08 => { self.b = self.rrc(self.b); },
            0x09 => { self.c = self.rrc(self.c); },
            0x0A => { self.d = self.rrc(self.d); },
            0x0B => { self.e = self.rrc(self.e); },
            0x0C => { self.h = self.rrc(self.h); },
            0x0D => { self.l = self.rrc(self.l); },
            0x0E => { let mut v = bus.read8(self.get_hl()); v = self.rrc(v); bus.write8(self.get_hl(), v); },
            0x0F => { self.a = self.rrc(self.a); },

            // === RL r ===
            0x10 => { self.b = self.rl(self.b); },
            0x11 => { self.c = self.rl(self.c); },
            0x12 => { self.d = self.rl(self.d); },
            0x13 => { self.e = self.rl(self.e); },
            0x14 => { self.h = self.rl(self.h); },
            0x15 => { self.l = self.rl(self.l); },
            0x16 => { let mut v = bus.read8(self.get_hl()); v = self.rl(v); bus.write8(self.get_hl(), v); },
            0x17 => { self.a = self.rl(self.a); },

            // === RR r ===
            0x18 => { self.b = self.rr(self.b); },
            0x19 => { self.c = self.rr(self.c); },
            0x1A => { self.d = self.rr(self.d); },
            0x1B => { self.e = self.rr(self.e); },
            0x1C => { self.h = self.rr(self.h); },
            0x1D => { self.l = self.rr(self.l); },
            0x1E => { let mut v = bus.read8(self.get_hl()); v = self.rr(v); bus.write8(self.get_hl(), v); },
            0x1F => { self.a = self.rr(self.a); },

            // === SLA r ===
            0x20 => { self.b = self.sla(self.b); },
            0x21 => { self.c = self.sla(self.c); },
            0x22 => { self.d = self.sla(self.d); },
            0x23 => { self.e = self.sla(self.e); },
            0x24 => { self.h = self.sla(self.h); },
            0x25 => { self.l = self.sla(self.l); },
            0x26 => { let mut v = bus.read8(self.get_hl()); v = self.sla(v); bus.write8(self.get_hl(), v); },
            0x27 => { self.a = self.sla(self.a); },

            // === SRA r ===
            0x28 => { self.b = self.sra(self.b); },
            0x29 => { self.c = self.sra(self.c); },
            0x2A => { self.d = self.sra(self.d); },
            0x2B => { self.e = self.sra(self.e); },
            0x2C => { self.h = self.sra(self.h); },
            0x2D => { self.l = self.sra(self.l); },
            0x2E => { let mut v = bus.read8(self.get_hl()); v = self.sra(v); bus.write8(self.get_hl(), v); },
            0x2F => { self.a = self.sra(self.a); },

            // === SWAP r ===
            0x30 => { self.b = self.swap(self.b); },
            0x31 => { self.c = self.swap(self.c); },
            0x32 => { self.d = self.swap(self.d); },
            0x33 => { self.e = self.swap(self.e); },
            0x34 => { self.h = self.swap(self.h); },
            0x35 => { self.l = self.swap(self.l); },
            0x36 => { let mut v = bus.read8(self.get_hl()); v = self.swap(v); bus.write8(self.get_hl(), v); },
            0x37 => { self.a = self.swap(self.a); },

            // === SRL r ===
            0x38 => { self.b = self.srl(self.b); },
            0x39 => { self.c = self.srl(self.c); },
            0x3A => { self.d = self.srl(self.d); },
            0x3B => { self.e = self.srl(self.e); },
            0x3C => { self.h = self.srl(self.h); },
            0x3D => { self.l = self.srl(self.l); },
            0x3E => { let mut v = bus.read8(self.get_hl()); v = self.srl(v); bus.write8(self.get_hl(), v); },
            0x3F => { self.a = self.srl(self.a); },
            // === BIT 0,r ===
            0x40 => { self.bit(0, self.b); },
            0x41 => { self.bit(0, self.c); },
            0x42 => { self.bit(0, self.d); },
            0x43 => { self.bit(0, self.e); },
            0x44 => { self.bit(0, self.h); },
            0x45 => { self.bit(0, self.l); },
            0x46 => { let v = bus.read8(self.get_hl()); self.bit(0, v); },
            0x47 => { self.bit(0, self.a); },

            // === BIT 1,r ===
            0x48 => { self.bit(1, self.b); },
            0x49 => { self.bit(1, self.c); },
            0x4A => { self.bit(1, self.d); },
            0x4B => { self.bit(1, self.e); },
            0x4C => { self.bit(1, self.h); },
            0x4D => { self.bit(1, self.l); },
            0x4E => { let v = bus.read8(self.get_hl()); self.bit(1, v); },
            0x4F => { self.bit(1, self.a); },

            // === BIT 2,r ===
            0x50 => { self.bit(2, self.b); },
            0x51 => { self.bit(2, self.c); },
            0x52 => { self.bit(2, self.d); },
            0x53 => { self.bit(2, self.e); },
            0x54 => { self.bit(2, self.h); },
            0x55 => { self.bit(2, self.l); },
            0x56 => { let v = bus.read8(self.get_hl()); self.bit(2, v); },
            0x57 => { self.bit(2, self.a); },

            // === BIT 3,r ===
            0x58 => { self.bit(3, self.b); },
            0x59 => { self.bit(3, self.c); },
            0x5A => { self.bit(3, self.d); },
            0x5B => { self.bit(3, self.e); },
            0x5C => { self.bit(3, self.h); },
            0x5D => { self.bit(3, self.l); },
            0x5E => { let v = bus.read8(self.get_hl()); self.bit(3, v); },
            0x5F => { self.bit(3, self.a); },

            // === BIT 4,r ===
            0x60 => { self.bit(4, self.b); },
            0x61 => { self.bit(4, self.c); },
            0x62 => { self.bit(4, self.d); },
            0x63 => { self.bit(4, self.e); },
            0x64 => { self.bit(4, self.h); },
            0x65 => { self.bit(4, self.l); },
            0x66 => { let v = bus.read8(self.get_hl()); self.bit(4, v); },
            0x67 => { self.bit(4, self.a); },

            // === BIT 5,r ===
            0x68 => { self.bit(5, self.b); },
            0x69 => { self.bit(5, self.c); },
            0x6A => { self.bit(5, self.d); },
            0x6B => { self.bit(5, self.e); },
            0x6C => { self.bit(5, self.h); },
            0x6D => { self.bit(5, self.l); },
            0x6E => { let v = bus.read8(self.get_hl()); self.bit(5, v); },
            0x6F => { self.bit(5, self.a); },

            // === BIT 6,r ===
            0x70 => { self.bit(6, self.b); },
            0x71 => { self.bit(6, self.c); },
            0x72 => { self.bit(6, self.d); },
            0x73 => { self.bit(6, self.e); },
            0x74 => { self.bit(6, self.h); },
            0x75 => { self.bit(6, self.l); },
            0x76 => { let v = bus.read8(self.get_hl()); self.bit(6, v); },
            0x77 => { self.bit(6, self.a); },

            // === BIT 7,r ===
            0x78 => { self.bit(7, self.b); },
            0x79 => { self.bit(7, self.c); },
            0x7A => { self.bit(7, self.d); },
            0x7B => { self.bit(7, self.e); },
            0x7C => { self.bit(7, self.h); },
            0x7D => { self.bit(7, self.l); },
            0x7E => { let v = bus.read8(self.get_hl()); self.bit(7, v); },
            0x7F => { self.bit(7, self.a); },
            // === RES 0,r ===
            0x80 => { self.b &= !1; },
            0x81 => { self.c &= !1; },
            0x82 => { self.d &= !1; },
            0x83 => { self.e &= !1; },
            0x84 => { self.h &= !1; },
            0x85 => { self.l &= !1; },
            0x86 => { let mut v = bus.read8(self.get_hl()); v &= !1; bus.write8(self.get_hl(), v); },
            0x87 => { self.a &= !1; },

            // === RES 1,r ===
            0x88 => { self.b &= !(1<<1); },
            0x89 => { self.c &= !(1<<1); },
            0x8A => { self.d &= !(1<<1); },
            0x8B => { self.e &= !(1<<1); },
            0x8C => { self.h &= !(1<<1); },
            0x8D => { self.l &= !(1<<1); },
            0x8E => { let mut v = bus.read8(self.get_hl()); v &= !(1<<1); bus.write8(self.get_hl(), v); },
            0x8F => { self.a &= !(1<<1); },

            // === RES 2,r ===
            0x90 => { self.b &= !(1<<2); },
            0x91 => { self.c &= !(1<<2); },
            0x92 => { self.d &= !(1<<2); },
            0x93 => { self.e &= !(1<<2); },
            0x94 => { self.h &= !(1<<2); },
            0x95 => { self.l &= !(1<<2); },
            0x96 => { let mut v = bus.read8(self.get_hl()); v &= !(1<<2); bus.write8(self.get_hl(), v); },
            0x97 => { self.a &= !(1<<2); },

            // === RES 3,r ===
            0x98 => { self.b &= !(1<<3); },
            0x99 => { self.c &= !(1<<3); },
            0x9A => { self.d &= !(1<<3); },
            0x9B => { self.e &= !(1<<3); },
            0x9C => { self.h &= !(1<<3); },
            0x9D => { self.l &= !(1<<3); },
            0x9E => { let mut v = bus.read8(self.get_hl()); v &= !(1<<3); bus.write8(self.get_hl(), v); },
            0x9F => { self.a &= !(1<<3); },

            // === RES 4,r ===
            0xA0 => { self.b &= !(1<<4); },
            0xA1 => { self.c &= !(1<<4); },
            0xA2 => { self.d &= !(1<<4); },
            0xA3 => { self.e &= !(1<<4); },
            0xA4 => { self.h &= !(1<<4); },
            0xA5 => { self.l &= !(1<<4); },
            0xA6 => { let mut v = bus.read8(self.get_hl()); v &= !(1<<4); bus.write8(self.get_hl(), v); },
            0xA7 => { self.a &= !(1<<4); },

            // === RES 5,r ===
            0xA8 => { self.b &= !(1<<5); },
            0xA9 => { self.c &= !(1<<5); },
            0xAA => { self.d &= !(1<<5); },
            0xAB => { self.e &= !(1<<5); },
            0xAC => { self.h &= !(1<<5); },
            0xAD => { self.l &= !(1<<5); },
            0xAE => { let mut v = bus.read8(self.get_hl()); v &= !(1<<5); bus.write8(self.get_hl(), v); },
            0xAF => { self.a &= !(1<<5); },

            // === RES 6,r ===
            0xB0 => { self.b &= !(1<<6); },
            0xB1 => { self.c &= !(1<<6); },
            0xB2 => { self.d &= !(1<<6); },
            0xB3 => { self.e &= !(1<<6); },
            0xB4 => { self.h &= !(1<<6); },
            0xB5 => { self.l &= !(1<<6); },
            0xB6 => { let mut v = bus.read8(self.get_hl()); v &= !(1<<6); bus.write8(self.get_hl(), v); },
            0xB7 => { self.a &= !(1<<6); },

            // === RES 7,r ===
            0xB8 => { self.b &= !(1<<7); },
            0xB9 => { self.c &= !(1<<7); },
            0xBA => { self.d &= !(1<<7); },
            0xBB => { self.e &= !(1<<7); },
            0xBC => { self.h &= !(1<<7); },
            0xBD => { self.l &= !(1<<7); },
            0xBE => { let mut v = bus.read8(self.get_hl()); v &= !(1<<7); bus.write8(self.get_hl(), v); },
            0xBF => { self.a &= !(1<<7); },
            // === SET 0,r ===
            0xC0 => { self.b |= 1; },
            0xC1 => { self.c |= 1; },
            0xC2 => { self.d |= 1; },
            0xC3 => { self.e |= 1; },
            0xC4 => { self.h |= 1; },
            0xC5 => { self.l |= 1; },
            0xC6 => { let mut v = bus.read8(self.get_hl()); v |= 1; bus.write8(self.get_hl(), v); },
            0xC7 => { self.a |= 1; },

            // === SET 1,r ===
            0xC8 => { self.b |= 1<<1; },
            0xC9 => { self.c |= 1<<1; },
            0xCA => { self.d |= 1<<1; },
            0xCB => { self.e |= 1<<1; },
            0xCC => { self.h |= 1<<1; },
            0xCD => { self.l |= 1<<1; },
            0xCE => { let mut v = bus.read8(self.get_hl()); v |= 1<<1; bus.write8(self.get_hl(), v); },
            0xCF => { self.a |= 1<<1; },

            // === SET 2,r ===
            0xD0 => { self.b |= 1<<2; },
            0xD1 => { self.c |= 1<<2; },
            0xD2 => { self.d |= 1<<2; },
            0xD3 => { self.e |= 1<<2; },
            0xD4 => { self.h |= 1<<2; },
            0xD5 => { self.l |= 1<<2; },
            0xD6 => { let mut v = bus.read8(self.get_hl()); v |= 1<<2; bus.write8(self.get_hl(), v); },
            0xD7 => { self.a |= 1<<2; },

            // === SET 3,r ===
            0xD8 => { self.b |= 1<<3; },
            0xD9 => { self.c |= 1<<3; },
            0xDA => { self.d |= 1<<3; },
            0xDB => { self.e |= 1<<3; },
            0xDC => { self.h |= 1<<3; },
            0xDD => { self.l |= 1<<3; },
            0xDE => { let mut v = bus.read8(self.get_hl()); v |= 1<<3; bus.write8(self.get_hl(), v); },
            0xDF => { self.a |= 1<<3; },

            // === SET 4,r ===
            0xE0 => { self.b |= 1<<4; },
            0xE1 => { self.c |= 1<<4; },
            0xE2 => { self.d |= 1<<4; },
            0xE3 => { self.e |= 1<<4; },
            0xE4 => { self.h |= 1<<4; },
            0xE5 => { self.l |= 1<<4; },
            0xE6 => { let mut v = bus.read8(self.get_hl()); v |= 1<<4; bus.write8(self.get_hl(), v); },
            0xE7 => { self.a |= 1<<4; },

            // === SET 5,r ===
            0xE8 => { self.b |= 1<<5; },
            0xE9 => { self.c |= 1<<5; },
            0xEA => { self.d |= 1<<5; },
            0xEB => { self.e |= 1<<5; },
            0xEC => { self.h |= 1<<5; },
            0xED => { self.l |= 1<<5; },
            0xEE => { let mut v = bus.read8(self.get_hl()); v |= 1<<5; bus.write8(self.get_hl(), v); },
            0xEF => { self.a |= 1<<5; },

            // === SET 6,r ===
            0xF0 => { self.b |= 1<<6; },
            0xF1 => { self.c |= 1<<6; },
            0xF2 => { self.d |= 1<<6; },
            0xF3 => { self.e |= 1<<6; },
            0xF4 => { self.h |= 1<<6; },
            0xF5 => { self.l |= 1<<6; },
            0xF6 => { let mut v = bus.read8(self.get_hl()); v |= 1<<6; bus.write8(self.get_hl(), v); },
            0xF7 => { self.a |= 1<<6; },

            // === SET 7,r ===
            0xF8 => { self.b |= 1<<7; },
            0xF9 => { self.c |= 1<<7; },
            0xFA => { self.d |= 1<<7; },
            0xFB => { self.e |= 1<<7; },
            0xFC => { self.h |= 1<<7; },
            0xFD => { self.l |= 1<<7; },
            0xFE => { let mut v = bus.read8(self.get_hl()); v |= 1<<7; bus.write8(self.get_hl(), v); },
            0xFF => { self.a |= 1<<7; },
            
            //_ => unreachable!("CB opcode 超出範圍: {:02X}", opcode),
        }
    }
    
    /// ADD ?,r
    fn add(&mut self, val: u8) -> u8{
        let a = self.a;
        let result = a.wrapping_add(val);
        self.set_flag(
            result == 0,                          // Z
            false,                                // N
            (a & 0x0F) + (val & 0x0F) > 0x0F,     // H
            (a as u16) + (val as u16) > 0xFF,     // C
        );
        result
    }
    /// ADD HL
    fn add_hl(&mut self, val: u16) {
        let hl = self.get_hl();
        let result = hl.wrapping_add(val);

        // 計算 H flag: 檢查 bit 11 是否進位
        let h = (hl & 0x0FFF) + (val & 0x0FFF) > 0x0FFF;
        // 計算 C flag: 檢查 bit 15 是否進位
        let c = (hl as u32) + (val as u32) > 0xFFFF;

        self.set_hl(result);

        self.set_flag(
            self.z(), // Z 保持原狀
            false,    // N = 0
            h,
            c,
        );
    }
    fn add_sp(&mut self, offset: i8) {
        let sp = self.sp;
        let val = offset as i16; // 確保是 signed
        let result = sp.wrapping_add(val as u16);

        // H: bit3 進位 (低4位檢查)
        let h = ((sp & 0xF) + ((val as u16) & 0xF)) > 0xF;
        // C: bit7 進位 (低8位檢查)
        let c = ((sp & 0xFF) + ((val as u16) & 0xFF)) > 0xFF;

        self.sp = result;

        self.set_flag(
            false, // Z=0
            false, // N=0
            h,
            c,
        );
    }
    /// SUB r
    fn sub(&mut self, val: u8) {
        let a = self.a;
        let result = a.wrapping_sub(val);

        self.a = result;
        self.set_flag(
            result == 0,               // Z
            true,                      // N
            (a & 0x0F) < (val & 0x0F), // H
            a < val,                   // C
        );
    }
    /// AND r
    fn and(&mut self, val: u8) {
        let result = self.a & val;

        self.a = result;
        self.set_flag(
            result == 0, // Z
            false,       // N
            true,        // H
            false,       // C
        );
    }
    /// OR r
    fn or(&mut self, val: u8) {
        let result = self.a | val;

        self.a = result;
        self.set_flag(
            result == 0, // Z
            false,       // N
            false,       // H
            false,       // C
        );
    }
    /// XOR r
    fn xor(&mut self, val: u8) {
        let result = self.a ^ val;

        self.a = result;
        self.set_flag(
            result == 0, // Z
            false,       // N
            false,       // H
            false,       // C
        );
    }
    /// CP r (Compare A with val)
    fn cp(&mut self, val: u8) {
        let a = self.a;
        let result = a.wrapping_sub(val);

        self.set_flag(
            result == 0,               // Z
            true,                      // N
            (a & 0x0F) < (val & 0x0F), // H
            a < val,                   // C
        );
    }
    /// ADC A,r (Add with carry)
    fn adc(&mut self, val: u8) {
        let a = self.a;
        let carry = if self.c() { 1 } else { 0 };
        let result = a.wrapping_add(val).wrapping_add(carry);

        self.a = result;
        self.set_flag(
            result == 0, // Z
            false,       // N
            (a & 0x0F) + (val & 0x0F) + carry > 0x0F, // H
            (a as u16) + (val as u16) + (carry as u16) > 0xFF, // C
        );
    }
    /// SBC A,r (Subtract with carry)
    fn sbc(&mut self, val: u8) {
        let a = self.a;
        let carry = if self.c() { 1 } else { 0 };
        let result = a.wrapping_sub(val).wrapping_sub(carry);

        self.a = result;
        self.set_flag(
            result == 0, // Z
            true,        // N
            (a & 0x0F) < ((val & 0x0F) + carry), // H
            (a as u16) < (val as u16 + carry as u16), // C
        );
    }
    /// INC 8-bit（回傳新值）：Z=新值為0、N=0、H=半進位、C不變
    fn inc8(&mut self, x: u8) -> u8 {
        let res = x.wrapping_add(1);
        let z = res == 0;
        let h = (x & 0x0F) == 0x0F; // 低4位從 0xF -> 0x0 代表半進位
        let c = self.c();           // C 不變
        self.set_flag(z, false, h, c);
        res
    }
    /// DEC 8-bit（回傳新值）：Z=新值為0、N=1、H=半借位、C不變
    fn dec8(&mut self, x: u8) -> u8 {
        let res = x.wrapping_sub(1);
        let z = res == 0;
        let h = (x & 0x0F) == 0x00; // 從 ...0x0 -> ...0xF 代表向 bit4 借位
        let c = self.c();           // C 不變
        self.set_flag(z, true, h, c);
        res
    }
    /// SCF: Set Carry Flag
    fn scf(&mut self) {
        let z = self.z();
        self.set_flag(z, false, false, true);
    }
    /// CCF: Complement Carry Flag
    fn ccf(&mut self) {
        let z = self.z();
        let c = !self.c();
        self.set_flag(z, false, false, c);
    }
    /// CPL: Complement A
    fn cpl(&mut self) {
        self.a = !self.a;
        // N=1, H=1, Z 和 C 不變
        let z = self.z();
        let c = self.c();
        self.set_flag(z, true, true, c);
    }
    /// DAA: Decimal Adjust Accumulator
    fn daa(&mut self) {
        let mut a = self.a;
        let mut adjust = 0u8;
        let mut carry = false;

        if !self.n() {
            // 加法情境
            if self.h() || (a & 0x0F) > 0x09 {
                adjust |= 0x06;
            }
            if self.c() || a > 0x99 {
                adjust |= 0x60;
                carry = true;
            }
            a = a.wrapping_add(adjust);
        } else {
            // 減法情境
            if self.h() {
                adjust |= 0x06;
            }
            if self.c() {
                adjust |= 0x60;
            }
            a = a.wrapping_sub(adjust);
        }

        self.a = a;

        // 更新旗標
        self.set_flag(
            self.a == 0,   // Z
            self.n(), // N 保持不變
            false,         // H 清除
            carry          // C 可能更新
        );
    }
    fn ld_hl_sp_offset(&mut self, offset: i8) {
        let sp = self.sp;
        let val = offset as i16;
        let result = sp.wrapping_add(val as u16);

        // H flag
        let h = ((sp & 0xF) + ((val as u16) & 0xF)) > 0xF;
        // C flag
        let c = ((sp & 0xFF) + ((val as u16) & 0xFF)) > 0xFF;

        self.set_hl(result);

        self.set_flag(
            false, // Z=0
            false, // N=0
            h,
            c,
        );
    }
    // RLCA: A = (A << 1) | (A >> 7), Z=0, N=0, H=0, C=old bit7
    fn rlca(&mut self) {
        let old = self.a;
        let c = (old & 0x80) != 0;            // 取 bit7
        let res = (old << 1) | ((old >> 7) & 1);
        self.a = res;
        self.set_flag(false, false, false, c); // Z=0, N=0, H=0, C=bit7
         //eprintln!("[DBG] RLCA called: old={:02X} -> new={:02X}, C={}", old, self.a, c as u8);
    }
    // RRCA: A = (A >> 1) | (A << 7), Z=0, N=0, H=0, C=old bit0
    fn rrca(&mut self) {
        let old = self.a;
        let c = (old & 1) != 0;               // 取 bit0
        let res = (old >> 1) | ((old & 1) << 7);
        self.a = res;
        self.set_flag(false, false, false, c); // Z=0, N=0, H=0, C=bit0
        //eprintln!("[DBG] RRCA called: old={:02X} -> new={:02X}, C={}", old, self.a, c as u8);
    }
    // RLA (Rotate A left through Carry)
    fn rla(&mut self) {
        let old_a = self.a;
        let old_carry = if self.c() { 1 } else { 0 }; // 取舊的 C
        let new_carry = (old_a & 0x80) >> 7;          // bit7 移到新 C
        self.a = (old_a << 1) | old_carry;

        self.set_flag(
            false,           // Z = 0
            false,           // N = 0
            false,           // H = 0
            new_carry == 1,  // C = 原 bit7
        );
    }
    // RRA (Rotate A right through Carry)
    fn rra(&mut self) {
        let old_a = self.a;
        let old_carry = if self.c() { 1 } else { 0 }; // 取舊的 C
        let new_carry = old_a & 0x01;                 // bit0 移到新 C
        self.a = (old_a >> 1) | (old_carry << 7);

        self.set_flag(
            false,           // Z = 0
            false,           // N = 0
            false,           // H = 0
            new_carry == 1,  // C = 原 bit0
        );
    }
    // ---- push/pop/rst/jr/jp/call/ret ----
    fn push<B: Bus>(&mut self, bus: &mut B, val: u16) {
        self.sp = self.sp.wrapping_sub(2);
        bus.write_word(self.sp, val);
    }
    fn pop<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let v = bus.read_word(self.sp);
        self.sp = self.sp.wrapping_add(2);
        v
    }
    fn rst<B: Bus>(&mut self, bus: &mut B, addr: u16) {
        self.push(bus, self.pc);
        self.pc = addr;
    }
    fn jr<B: Bus>(&mut self, bus: &mut B, cond: bool) {
        let offset = bus.read8(self.pc) as i8;
        self.pc = self.pc.wrapping_add(1); // 消耗立即數
        if cond {
            self.pc = self.pc.wrapping_add(offset as u16);
            self.cycles += Cycles::JUMP_RELATIVE_TRUE as u64;
        } else {
            self.cycles += Cycles::JUMP_RELATIVE_FALSE as u64;
        }
    }
    fn jp<B: Bus>(&mut self, bus: &mut B, cond: bool) {
        let addr = bus.read_word(self.pc);
        self.pc = self.pc.wrapping_add(2);
        if cond {
            self.pc = addr;
            self.cycles += Cycles::JUMP_TRUE as u64;
        } else {
            self.cycles += Cycles::JUMP_FALSE as u64;
        }
    }
    fn call<B: Bus>(&mut self, bus: &mut B, cond: bool) {
        let addr = bus.read_word(self.pc);
        self.pc = self.pc.wrapping_add(2); // 消耗立即數
        if cond {
            self.push(bus, self.pc);
            self.pc = addr;
            self.cycles += Cycles::CALL_TRUE as u64;
        } else {
            self.cycles += Cycles::CALL_FALSE as u64;
        }
    }
    fn ret<B: Bus>(&mut self, bus: &mut B, cond: bool) {
        if cond {
            self.pc = self.pop(bus);
            self.cycles += Cycles::RETURN_TRUE as u64;
        } else {
            self.cycles += Cycles::RETURN_FALSE as u64;
        }
    }
    fn rlc(&mut self, val: u8) -> u8 {
        let res = (val << 1) | (val >> 7);
        self.set_flag(
            res == 0,
            false,
            false,
            val & 0x80 != 0
        );
        res
    }
    fn rrc(&mut self, val: u8) -> u8 {
        let res = (val >> 1) | ((val & 1) << 7);
        self.set_flag(
            res == 0,
            false,
            false,
            val & 1 != 0
        );
        res
    }
    fn bit(&mut self, bit: u8, val: u8) {
        let mask = 1 << bit;
        self.set_flag(
            val & mask == 0,
            false,
            true,
            self.c()
        );
    }
    // Rotate Left through Carry
    fn rl(&mut self, val: u8) -> u8 {
        let carry_in = if self.c() { 1 } else { 0 };
        let carry_out = (val & 0x80) != 0;
        let res = (val << 1) | carry_in;
        self.set_flag(
            res == 0,
            false,
            false,
            carry_out
        );
        res
    }
    // Rotate Right through Carry
    fn rr(&mut self, val: u8) -> u8 {
        let carry_in = if self.c() { 0x80 } else { 0 };
        let carry_out = (val & 0x01) != 0;
        let res = (val >> 1) | carry_in;
        self.set_flag(
            res == 0,
            false,
            false,
            carry_out
        );
        res
    }
    // Shift Left Arithmetic (<<, bit0=0)
    fn sla(&mut self, val: u8) -> u8 {
        let carry_out = (val & 0x80) != 0;
        let res = val << 1;
        self.set_flag(
            res == 0,
            false,
            false,
            carry_out
        );
        res
    }
    // Shift Right Arithmetic (保持符號位)
    fn sra(&mut self, val: u8) -> u8 {
        let carry_out = (val & 0x01) != 0;
        let res = (val >> 1) | (val & 0x80);
        self.set_flag(
            res == 0,
            false,
            false,
            carry_out
        );
        res
    }
    // SWAP (高低位交換)
    fn swap(&mut self, val: u8) -> u8 {
        let res = (val >> 4) | (val << 4);
        self.set_flag(
            res == 0,
            false,
            false,
            false
        );
        res
    }
    // Shift Right Logical (>>，bit7=0)
    fn srl(&mut self, val: u8) -> u8 {
        let carry_out = (val & 0x01) != 0;
        let res = val >> 1;
        self.set_flag(
            res == 0,
            false,
            false,
            carry_out
        );
        res
    }









}
