// src/cart.rs
#[derive(Clone, Copy, Debug)]
pub enum MbcKind {
    RomOnly,
    Mbc1,
    Mbc3,
    Mbc5,
}

pub struct Cartridge {
    pub rom: Vec<u8>,
    pub ram: Vec<u8>,
    pub kind: MbcKind,
    pub has_battery: bool,
    // ---- MBC state ----
    // MBC1
    mbc1_rom_low5: u8,   // 5-bit
    mbc1_bank_hi2: u8,   // 2-bit
    mbc1_mode: u8,       // 0 or 1
    mbc_ram_enable: bool,

    // MBC3
    mbc3_rom_bank: u8,   // 7-bit (1..=0x7F, 0->1)
    mbc3_ram_rtc_sel: u8, // 0..=3 -> RAM bank, 0x08..0x0C -> RTC regs
    // (RTC 未實作)

    // MBC5
    mbc5_rom_bank: u16,  // 0..=0x1FF（9-bit）
    mbc5_ram_bank: u8,   // 0..=0x0F

    ram_enabled: bool,
}

impl Cartridge {
    pub fn from_rom(rom: Vec<u8>) -> Self {
        let cart_type = rom.get(0x0147).copied().unwrap_or(0);
        let ram_code  = rom.get(0x0149).copied().unwrap_or(0);

        let (kind, has_battery) = match cart_type {
            0x00 => (MbcKind::RomOnly, false),
            0x01 | 0x02 | 0x03 => (MbcKind::Mbc1, cart_type == 0x03),
            0x10 | 0x11 | 0x12 | 0x13 => (MbcKind::Mbc3, matches!(cart_type, 0x10 | 0x13)),
            0x19 | 0x1A | 0x1B | 0x1C | 0x1D | 0x1E => (MbcKind::Mbc5, matches!(cart_type, 0x1B | 0x1E)),
            _ => (MbcKind::RomOnly, false), // 先保守
        };

        let ram_bytes = match ram_code {
            0x00 => 0,       // 無
            0x01 => 2 * 1024,
            0x02 => 8 * 1024,
            0x03 => 32 * 1024,  // 4 banks
            0x04 => 128 * 1024, // 16 banks
            0x05 => 64 * 1024,  // 8 banks
            _ => 0,
        };

        let mut c = Self {
            rom,
            ram: vec![0xFF; ram_bytes],
            kind,
            has_battery,
            mbc1_rom_low5: 1,     // 低5位初值=1，避免 bank=0
            mbc1_bank_hi2: 0,
            mbc1_mode: 0,
            mbc_ram_enable: false,

            mbc3_rom_bank: 1,
            mbc3_ram_rtc_sel: 0,

            mbc5_rom_bank: 1,     // MBC5 bank 0 也可用，但常見起始為1
            mbc5_ram_bank: 0,

            ram_enabled: false,
        };
        // 對於 ROM ONLY 或沒 RAM 的卡，直接把 ram_enabled=false
        c.ram_enabled = false;
        c
    }

    #[inline]
    fn rom_len(&self) -> usize { self.rom.len() }
    #[inline]
    fn ram_len(&self) -> usize { self.ram.len() }

    pub fn read(&self, addr: u16) -> u8 {
        match addr {
            0x0000..=0x7FFF => self.read_rom(addr),
            0xA000..=0xBFFF => self.read_ram(addr),
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, addr: u16, val: u8) {
        match addr {
            0x0000..=0x7FFF => self.ctrl_write(addr, val),
            0xA000..=0xBFFF => self.write_ram(addr, val),
            _ => {}
        }
    }

    // ---------------- ROM window ----------------
    fn read_rom(&self, addr: u16) -> u8 {
        match self.kind {
            MbcKind::RomOnly => self.rom[(addr as usize).min(self.rom_len().saturating_sub(1))],
            MbcKind::Mbc1    => self.read_mbc1_rom(addr),
            MbcKind::Mbc3    => self.read_mbc3_rom(addr),
            MbcKind::Mbc5    => self.read_mbc5_rom(addr),
        }
    }

    fn read_mbc1_rom(&self, addr: u16) -> u8 {
        // bank 計算
        let low5 = (self.mbc1_rom_low5 & 0x1F).max(1); // 0 -> 1
        let hi2  = self.mbc1_bank_hi2 & 0x03;

        let (bank0, bankX) = if self.mbc1_mode == 0 {
            // 16/8 mode: bank0 固定 0，bankX = hi2:low5
            (0u16, ((hi2 as u16) << 5) | (low5 as u16))
        } else {
            // 4/32 mode: bank0 = hi2<<5, bankX = hi2:low5
            (((hi2 as u16) << 5), ((hi2 as u16) << 5) | (low5 as u16))
        };

        let idx = if addr < 0x4000 {
            (bank0 as usize) * 0x4000 + (addr as usize)
        } else {
            (bankX as usize) * 0x4000 + ((addr as usize) - 0x4000)
        };

        *self.rom.get(idx).unwrap_or(&0xFF)
    }

    fn read_mbc3_rom(&self, addr: u16) -> u8 {
        let bank = (self.mbc3_rom_bank & 0x7F).max(1);
        let idx = if addr < 0x4000 {
            addr as usize
        } else {
            (bank as usize) * 0x4000 + ((addr as usize) - 0x4000)
        };
        *self.rom.get(idx).unwrap_or(&0xFF)
    }

    fn read_mbc5_rom(&self, addr: u16) -> u8 {
        let bank = self.mbc5_rom_bank & 0x01FF; // 9-bit
        let idx = if addr < 0x4000 {
            addr as usize
        } else {
            (bank as usize) * 0x4000 + ((addr as usize) - 0x4000)
        };
        *self.rom.get(idx).unwrap_or(&0xFF)
    }

    // ---------------- EXTRAM window ----------------
    fn read_ram(&self, addr: u16) -> u8 {
        if !self.ram_enabled || self.ram.is_empty() {
            return 0xFF;
        }
        match self.kind {
            MbcKind::RomOnly => 0xFF,
            MbcKind::Mbc1    => {
                let bank = if self.mbc1_mode == 0 { 0 } else { (self.mbc1_bank_hi2 & 0x03) as usize };
                let ofs = (bank * 0x2000) + ((addr - 0xA000) as usize);
                *self.ram.get(ofs).unwrap_or(&0xFF)
            }
            MbcKind::Mbc3    => {
                // 0..=3 => RAM bank; 0x08..=0x0C => RTC（未實作，先回 0xFF）
                let sel = self.mbc3_ram_rtc_sel;
                if sel <= 3 {
                    let bank = sel as usize;
                    let ofs = (bank * 0x2000) + ((addr - 0xA000) as usize);
                    *self.ram.get(ofs).unwrap_or(&0xFF)
                } else {
                    0xFF // RTC stub
                }
            }
            MbcKind::Mbc5    => {
                let bank = (self.mbc5_ram_bank & 0x0F) as usize;
                let ofs = (bank * 0x2000) + ((addr - 0xA000) as usize);
                *self.ram.get(ofs).unwrap_or(&0xFF)
            }
        }
    }

    fn write_ram(&mut self, addr: u16, val: u8) {
        if !self.ram_enabled || self.ram.is_empty() {
            return;
        }
        match self.kind {
            MbcKind::RomOnly => {}
            MbcKind::Mbc1    => {
                let bank = if self.mbc1_mode == 0 { 0 } else { (self.mbc1_bank_hi2 & 0x03) as usize };
                let ofs = (bank * 0x2000) + ((addr - 0xA000) as usize);
                if let Some(b) = self.ram.get_mut(ofs) { *b = val; }
            }
            MbcKind::Mbc3    => {
                let sel = self.mbc3_ram_rtc_sel;
                if sel <= 3 {
                    let bank = sel as usize;
                    let ofs = (bank * 0x2000) + ((addr - 0xA000) as usize);
                    if let Some(b) = self.ram.get_mut(ofs) { *b = val; }
                } else {
                    // RTC 未實作
                }
            }
            MbcKind::Mbc5    => {
                let bank = (self.mbc5_ram_bank & 0x0F) as usize;
                let ofs = (bank * 0x2000) + ((addr - 0xA000) as usize);
                if let Some(b) = self.ram.get_mut(ofs) { *b = val; }
            }
        }
    }

    // ---------------- control writes (0000-7FFF) ----------------
    fn ctrl_write(&mut self, addr: u16, val: u8) {
        match self.kind {
            MbcKind::RomOnly => {
                // 無控制暫存器
            }
            MbcKind::Mbc1 => {
                match addr {
                    0x0000..=0x1FFF => {
                        self.ram_enabled = (val & 0x0F) == 0x0A;
                    }
                    0x2000..=0x3FFF => {
                        let mut low5 = val & 0x1F;
                        if low5 == 0 { low5 = 1; }
                        self.mbc1_rom_low5 = low5;
                    }
                    0x4000..=0x5FFF => {
                        self.mbc1_bank_hi2 = val & 0x03;
                    }
                    0x6000..=0x7FFF => {
                        self.mbc1_mode = val & 0x01; // 0=16/8, 1=4/32
                    }
                    _ => {}
                }
            }
            MbcKind::Mbc3 => {
                match addr {
                    0x0000..=0x1FFF => { self.ram_enabled = (val & 0x0F) == 0x0A; }
                    0x2000..=0x3FFF => {
                        let v = val & 0x7F;
                        self.mbc3_rom_bank = if v == 0 { 1 } else { v };
                    }
                    0x4000..=0x5FFF => { self.mbc3_ram_rtc_sel = val; }
                    0x6000..=0x7FFF => { /* RTC latch，先略過 */ }
                    _ => {}
                }
            }
            MbcKind::Mbc5 => {
                match addr {
                    0x0000..=0x1FFF => { self.ram_enabled = (val & 0x0F) == 0x0A; }
                    0x2000..=0x2FFF => {
                        self.mbc5_rom_bank = (self.mbc5_rom_bank & 0x100) | (val as u16);
                    }
                    0x3000..=0x3FFF => {
                        self.mbc5_rom_bank = (self.mbc5_rom_bank & 0x0FF) | (((val as u16) & 0x01) << 8);
                    }
                    0x4000..=0x5FFF => { self.mbc5_ram_bank = val & 0x0F; }
                    0x6000..=0x7FFF => { /* 未使用 */ }
                    _ => {}
                }
            }
        }
    }
}
