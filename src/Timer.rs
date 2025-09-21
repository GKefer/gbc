use crate::mmu_bus::Bus;

/// 模擬 Game Boy 的定時器
pub struct Timer {
    div: u16,     // Divider (FF04，高 8 位可讀)
    tima: u8,     // Timer counter (FF05)
    tma: u8,      // Timer modulo (FF06)
    tac: u8,      // Timer control (FF07)
    counter: u32, // 內部計數器，用來判斷 TIMA 何時加一
    div_counter: u32, // 計算 DIV 用
}

impl Timer {
    pub fn new() -> Self {
        Self {
            div: 0,
            tima: 0,
            tma: 0,
            tac: 0,
            counter: 0,
            div_counter: 0,
        }
    }

    /// 時鐘推進
    /// return = 是否觸發 Timer interrupt (bit2 of IF)
    pub fn tick(&mut self, cycles: u32) -> bool {
        // === Divider ===
        self.div_counter += cycles;
        while self.div_counter >= 4 {
            self.div_counter -= 4;
            self.div = self.div.wrapping_add(1);
        }

        // === Timer ===
        if self.tac & 0x04 != 0 {
            self.counter += cycles;

            let threshold = match self.tac & 0x03 {
                0 => 1024, // 4096 Hz
                1 => 16,   // 262144 Hz
                2 => 64,   // 65536 Hz
                3 => 256,  // 16384 Hz
                _ => 1024,
            };

            while self.counter >= threshold {
                self.counter -= threshold;
                self.tima = self.tima.wrapping_add(1);

                if self.tima == 0 {
                    self.tima = self.tma;
                    return true; // 溢出 → 觸發 interrupt
                }
            }
        }
        false
    }

    pub fn read(&self, addr: u16) -> u8 {
        match addr {
            0xFF04 => (self.div >> 8) as u8, // Divider 高 8 bits
            0xFF05 => self.tima,
            0xFF06 => self.tma,
            0xFF07 => self.tac,
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, addr: u16, val: u8) {
        match addr {
            0xFF04 => self.div = 0, // 寫入會清零
            0xFF05 => self.tima = val,
            0xFF06 => self.tma = val,
            0xFF07 => self.tac = val,
            _ => {}
        }
    }
}
