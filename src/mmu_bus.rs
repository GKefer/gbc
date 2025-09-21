use crate::timer::Timer;
use crate::cart::Cartridge;
use std::fs::File;
use std::io::Write;

/// 匯流排介面
pub trait Bus {
    fn read8(&mut self, addr: u16) -> u8;
    fn write8(&mut self, addr: u16, val: u8);
    fn write_io(&mut self, addr: u16, val: u8);
    fn read_word(&mut self, addr: u16) -> u16;
    fn write_word(&mut self, addr: u16, val: u16);
    fn disable_boot(&mut self);
    fn do_oam_dma(&mut self, page: u8);
    fn do_gdma_now(&mut self);
    fn step_ppu(&mut self, cpu_tcycles: u32);
    fn step_hw(&mut self, tcycles: u32);
    fn take_frame_ready(&mut self) -> bool;
}

/// I/O Registers (enum 形式, 帶位址)
#[repr(u16)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum IoReg {
    Joyp  = 0xFF00, // Joypad
    Sb    = 0xFF01, // Serial transfer data
    Sc    = 0xFF02, // Serial control
    Div   = 0xFF04, // Divider
    Tima  = 0xFF05, // Timer counter
    Tma   = 0xFF06, // Timer modulo
    Tac   = 0xFF07, // Timer control
    If    = 0xFF0F, // Interrupt flag
    Lcdc  = 0xFF40, // LCD Control
    Stat  = 0xFF41, // LCD Status
    Scy   = 0xFF42, // Scroll Y
    Scx   = 0xFF43, // Scroll X
    Ly    = 0xFF44, // LCD Y
    Lyc   = 0xFF45, // LY Compare
    Bgp   = 0xFF47, // BG Palette
    Obp0  = 0xFF48, // OBJ Palette 0
    Obp1  = 0xFF49, // OBJ Palette 1
    Wy    = 0xFF4A, // Window Y
    Wx    = 0xFF4B, // Window X
    Boot  = 0xFF50, // Boot ROM disable
}

impl IoReg {
    #[inline(always)]
    pub fn addr(self) -> u16 { self as u16 }
}

/// 主記憶體管理單元
pub struct MMU {
    pub boot_rom:  Box<[u8]>,
    pub rom:  Box<[u8]>,
    pub eram: Box<[u8]>,
    pub vram: Box<[u8]>,
    pub wram: Box<[u8]>,
    pub oam:  Box<[u8]>,
    pub hram: Box<[u8]>,
    pub io:   Box<[u8]>,  // 0xFF00—0xFF7F
    pub ie: u8,           // 0xFFFF
    pub iflag: u8,        // 0xFF0F (interrupt flag)
    pub timer: Timer,     // Timer 模組
    pub lcd_counter: u32, //（若你不再用，保留不影響）
    pub boot_enabled: bool,

    // CGB 相關
    pub cgb_double: bool, // KEY1.bit7
    pub key1_prep: u8,    // KEY1.bit0
    pub key1: u8,
    pub double_speed: bool,

    pub rp: u8,      // FF56 - IR port（stub）
    pub vbk: u8,     // FF4F - VRAM bank latch（0/1）
    pub svbk: u8,    // FF70 - WRAM bank latch（1..7；0視為1）

    // CGB palettes
    pub bgpi: u8,            // FF68 index (bit7=autoinc)
    pub bgpd: [u8; 64],      // 8 palettes * 4 colors * 2 bytes = 64
    pub obpi: u8,            // FF6A index (bit7=autoinc)
    pub obpd: [u8; 64],      // 同上

    // (H)DMA (FF51..FF55)
    pub hdma_src: u16,
    pub hdma_dst: u16,
    pub hdma_len: u16,       // bytes
    pub hdma_active: bool,

    // PPU
    pub ppu_dot_accum: u32, // 累積 T-cycles（PPU dots）
    pub framebuffer: Vec<u8>,   // 160*144*3 (RGB)
    pub frame_id: u64,
    pub frame_ready: bool,
    pub is_cgb: bool,  // 是否已偵測到 CGB 路徑    
    pub palette_initialized: bool, // 追蹤調色盤是否已初始化

    pub cart: Option<Cartridge>,
}

impl MMU {
    pub fn new() -> Self {
        Self {
            boot_rom: Vec::new().into_boxed_slice(),
            rom:  vec![0; 0x800000].into_boxed_slice(),
            eram: vec![0; 0x20000].into_boxed_slice(),
            vram: vec![0; 0x4000].into_boxed_slice(), // 2 banks * 8KB
            wram: vec![0; 0x8000].into_boxed_slice(),
            oam:  vec![0; 0xA0].into_boxed_slice(),
            hram: vec![0; 0x7F].into_boxed_slice(),
            io:   vec![0; 0x80].into_boxed_slice(),
            ie: 0,
            iflag: 0,
            timer: Timer::new(),
            lcd_counter: 0,
            boot_enabled: true,
            cart: None,

            rp: 0xC1, // stub
            key1: 0x00,
            vbk: 0x00,         // 0: bank 0
            svbk: 0x01,        // 1..7；硬體上 0 視為 1
            bgpi: 0x00,
            bgpd: [0; 64],
            obpi: 0x00,
            obpd: [0; 64],
            hdma_src: 0,
            hdma_dst: 0,
            hdma_len: 0,
            hdma_active: false,
            double_speed: false,
            cgb_double: false,
            key1_prep: 0,
            ppu_dot_accum: 0,
            framebuffer: vec![0; 160 * 144 * 3],
            frame_id: 0,
            frame_ready: false,
            is_cgb: false,
            palette_initialized: false,
        }
    }

    pub fn load_boot_rom(&mut self, data: &[u8]) {
        self.boot_rom = data.to_vec().into_boxed_slice();
        self.boot_enabled = true;
    }
    pub fn load_cart_rom(&mut self, data: &[u8]) {
        self.cart = Some(Cartridge::from_rom(data.to_vec()));
    }

    #[inline(always)]
    fn vram_index(&self, addr: u16) -> usize {
        // 0x8000..=0x9FFF
        let bank = (self.vbk & 0x01) as usize;      // 0 or 1
        let ofs  = (addr - 0x8000) as usize;        // 0..0x1FFF
        bank * 0x2000 + ofs                         // 0..0x3FFF
    }
    #[inline(always)]
    fn vram_index_bank(&self, addr: u16, bank: u8) -> usize {
        let bank = (bank & 0x01) as usize;
        let ofs  = (addr - 0x8000) as usize;
        bank * 0x2000 + ofs
    }

    #[inline(always)]
    fn wram0_index(&self, addr: u16) -> usize {
        (addr - 0xC000) as usize // 0..0x0FFF
    }
    #[inline(always)]
    fn wramx_index(&self, addr: u16) -> usize {
        let mut bank = (self.svbk & 0x07) as usize;
        if bank == 0 { bank = 1; } // 0 => 1
        let ofs = (addr - 0xD000) as usize; // 0..0x0FFF
        bank * 0x1000 + ofs                 // 0x1000..0x7FFF
    }

    // ===== DMG palette 映射 =====
    #[inline]
    fn dmg_pal_map(pal: u8, ci: u8) -> u8 {
        let shift = (ci * 2) & 6; // 0,2,4,6
        (pal >> shift) & 0x03
    }
    #[inline]
    fn dmg_shade(i: u8) -> u8 {
        match i {
            0 => 0xFF, // 白
            1 => 0xAA,
            2 => 0x55,
            _ => 0x00, // 黑
        }
    }

    // 把 5-bit 轉 8-bit（擴展）
    #[inline]
    fn expand_5_to_8(x: u16) -> u8 {
        let x = (x & 0x1F) as u8;
        (x << 3) | (x >> 2)
    }

    // 依 CGB palette RAM 取 RGB（is_obj 決定用 BG 還是 OBJ palette）
    #[inline]
    fn cgb_rgb_from(&self, is_obj: bool, pal_idx: u8, ci: u8) -> (u8, u8, u8) {
        let pal = (pal_idx & 0x07) as usize;
        let ci  = (ci & 0x03) as usize;
        let base = pal * 8 + ci * 2;
        let arr = if is_obj { &self.obpd } else { &self.bgpd };
        
        if base + 1 >= arr.len() {
            return (255, 0, 255); // 錯誤標記：粉紅色
        }
        
        let lo = arr[base] as u16;
        let hi = arr[base + 1] as u16;
        let col = lo | (hi << 8); // 15-bit color; GBC/GBA: 0..4 R, 5..9 G, 10..14 B
        
        if col == 0 && !self.palette_initialized {
            // 如果調色盤沒初始化，提供默認顏色
            match ci {
                0 => (255, 255, 255), // 白
                1 => (170, 170, 170), // 淺灰
                2 => (85, 85, 85),    // 深灰
                _ => (0, 0, 0),       // 黑
            }
        } else {
            let r = Self::expand_5_to_8( col        & 0x1F);
            let g = Self::expand_5_to_8((col >> 5)  & 0x1F);
            let b = Self::expand_5_to_8((col >> 10) & 0x1F);
            (r, g, b)
        }
    }

    // 初始化默認調色盤
    pub fn init_default_palettes(&mut self) {
        // 初始化所有 BG 調色盤為灰度
        for pal in 0..8 {
            let base = pal * 8;
            // Color 0: 白色 (0x7FFF)
            self.bgpd[base + 0] = 0xFF;
            self.bgpd[base + 1] = 0x7F;
            // Color 1: 淺灰 (0x56B5)
            self.bgpd[base + 2] = 0xB5;
            self.bgpd[base + 3] = 0x56;
            // Color 2: 深灰 (0x294A)
            self.bgpd[base + 4] = 0x4A;
            self.bgpd[base + 5] = 0x29;
            // Color 3: 黑色 (0x0000)
            self.bgpd[base + 6] = 0x00;
            self.bgpd[base + 7] = 0x00;
        }
        
        // 複製到 OBJ 調色盤
        self.obpd = self.bgpd;
        self.palette_initialized = true;
        eprintln!("Default CGB palettes initialized");
    }

    /// 背景/視窗 + 精靈（DMG/CGB 自動切換），把一行畫進 framebuffer
    pub fn render_scanline(&mut self, ly: u8) {
        let lcdc = self.io[0x40];
        let bg_enable   = (lcdc & 0x01) != 0;
        let obj_enable  = (lcdc & 0x02) != 0;
        let obj_8x16    = (lcdc & 0x04) != 0;
        let bg_map_sel  = (lcdc & 0x08) != 0; // 0:9800,1:9C00
        let tile_sel    = (lcdc & 0x10) != 0; // 1:8000,0:8800(signed)
        let win_enable  = (lcdc & 0x20) != 0;
        let win_map_sel = (lcdc & 0x40) != 0;

        let scy = self.io[0x42];
        let scx = self.io[0x43];
        let wy  = self.io[0x4A];
        let wx  = self.io[0x4B]; // 螢幕起點 = WX-7

        let bgp  = self.io[0x47]; // DMG 背景調色盤
        let obp0 = self.io[0x48];
        let obp1 = self.io[0x49];

        let bg_map_base  = if bg_map_sel  { 0x9C00 } else { 0x9800 };
        let win_map_base = if win_map_sel { 0x9C00 } else { 0x9800 };

        let y = ly as usize;
        let fb_width = 160usize;

        // 是否應該走 CGB 上色
        let use_cgb = self.is_cgb;

        // 如果 CGB 模式但調色盤未初始化，初始化默認調色盤
        if use_cgb && !self.palette_initialized {
            self.init_default_palettes();
        }

        // 記下 BG 的 CI 與「bg優先」旗標（CGB attr bit7），供 OBJ 疊加時用
        let mut bg_ci_line: [u8; 160] = [0; 160];
        let mut bg_pri_line: [bool; 160] = [false; 160];

        // 調試輸出
        if ly == 0 {
            eprintln!("Render LY={} LCDC={:02X} BGP={:02X} SCX={} SCY={} is_cgb={} bg_enable={}", 
                      ly, lcdc, bgp, scx, scy, use_cgb, bg_enable);
            
            if use_cgb {
                eprintln!("=== CGB Palette Debug ===");
                eprintln!("BG Palette 7 (frequently used):");
                for ci in 0..4 {
                    let base = 7 * 8 + ci * 2; // palette 7, color ci
                    let lo = self.bgpd[base] as u16;
                    let hi = self.bgpd[base + 1] as u16;
                    let col = lo | (hi << 8);
                    let r = Self::expand_5_to_8( col        & 0x1F);
                    let g = Self::expand_5_to_8((col >> 5)  & 0x1F);
                    let b = Self::expand_5_to_8((col >> 10) & 0x1F);
                    eprintln!("  Color {}: raw={:04X} RGB=({},{},{})", ci, col, r, g, b);
                }
                eprintln!("=========================");
            }
        }

        // === 渲染背景/視窗 ===
        for x in 0..160u8 {
            let win_visible = win_enable && ly >= wy && (x as i16) >= (wx as i16 - 7);

            // 在 CGB 模式下，即使 bg_enable=false，背景仍會渲染（影響精靈優先權）
            let should_render_bg = bg_enable || use_cgb;
            
            let (ci, attr) = if should_render_bg {
                let (map_base, inner_x, inner_y) = if win_visible {
                    let inner_x_i16 = (x as i16) - ((wx as i16) - 7);
                    let inner_y_i16 = (ly as i16) - (wy as i16);
                    (win_map_base, inner_x_i16.max(0) as u8, inner_y_i16.max(0) as u8)
                } else {
                    let bx = x.wrapping_add(scx);
                    let by = ly.wrapping_add(scy);
                    (bg_map_base, bx, by)
                };

                let t_y = (inner_y / 8) as u16;
                let t_x = (inner_x / 8) as u16;
                let map_addr = map_base + t_y * 32 + t_x;

                // Tile number 永遠從 VRAM bank0 取
                let tile_id = {
                    let i = self.vram_index_bank(map_addr, 0);
                    if i < self.vram.len() {
                        self.vram[i]
                    } else {
                        0
                    }
                };

                // CGB attr 從 VRAM bank1 取（DMG 時通常是 0）
                let attr = if use_cgb {
                    let i = self.vram_index_bank(map_addr, 1);
                    if i < self.vram.len() {
                        self.vram[i]
                    } else {
                        0
                    }
                } else {
                    0
                };

                let ci = if use_cgb {
                    // --- CGB 像素抓取 ---
                    let bank  = if (attr & 0x08) != 0 { 1 } else { 0 }; // bit3
                    let xflip = (attr & 0x20) != 0;
                    let yflip = (attr & 0x40) != 0;

                    let mut px = inner_x & 7;
                    let mut py = inner_y & 7;
                    if xflip { px = 7 - px; }
                    if yflip { py = 7 - py; }

                    let tile_addr: u16 = if tile_sel {
                        0x8000 + (tile_id as u16) * 16
                    } else {
                        // 0x8800 base（signed）
                        let id = tile_id as i8 as i32;
                        (0x9000i32 + id * 16) as u16
                    };
                    
                    let line_addr = tile_addr + (py as u16) * 2;
                    let line_idx = self.vram_index_bank(line_addr, bank);
                    
                    if line_idx + 1 < self.vram.len() {
                        let lo = self.vram[line_idx];
                        let hi = self.vram[line_idx + 1];
                        let bit = 7 - (px & 7);
                        ((hi >> bit) & 1) << 1 | ((lo >> bit) & 1)
                    } else {
                        0
                    }
                } else {
                    // --- DMG 路徑 ---
                    let tile_addr: u16 = if tile_sel {
                        0x8000 + (tile_id as u16) * 16
                    } else {
                        let id = tile_id as i8 as i32;
                        (0x9000i32 + id * 16) as u16
                    };
                    
                    let py = inner_y & 7;
                    let px = inner_x & 7;
                    let line_addr = tile_addr + (py as u16) * 2;
                    
                    if line_addr >= 0x8000 && line_addr + 1 <= 0x9FFF {
                        let line_idx = (line_addr - 0x8000) as usize;
                        if line_idx + 1 < self.vram.len() {
                            let lo = self.vram[line_idx];
                            let hi = self.vram[line_idx + 1];
                            let bit = 7 - (px & 7);
                            ((hi >> bit) & 1) << 1 | ((lo >> bit) & 1)
                        } else {
                            0
                        }
                    } else {
                        0
                    }
                };

                // 調試輸出前幾個像素
                if ly < 3 && x < 8 {
                    let pal = attr & 0x07;
                    let (r, g, b) = Self::cgb_rgb_from(self, false, pal, ci);
                    eprintln!("  LY={} x={} tile_id={:02X} ci={} attr={:02X} pal={} RGB=({},{},{})", 
                              ly, x, tile_id, ci, attr, pal, r, g, b);
                }

                (ci, attr)
            } else {
                (0, 0)
            };

            bg_ci_line[x as usize] = ci;
            bg_pri_line[x as usize] = (attr & 0x80) != 0; // CGB: BG priority

            // --- 寫 BG 像素（先畫背景） ---
            let (r, g, b) = if use_cgb {
                let pal = attr & 0x07;
                Self::cgb_rgb_from(self, false, pal, ci)
            } else {
                let shade = Self::dmg_pal_map(bgp, ci);
                let v = Self::dmg_shade(shade);
                (v, v, v)
            };
            
            let fb_idx = (y * fb_width + (x as usize)) * 3;
            if fb_idx + 2 < self.framebuffer.len() {
                self.framebuffer[fb_idx + 0] = r;
                self.framebuffer[fb_idx + 1] = g;
                self.framebuffer[fb_idx + 2] = b;
            }
        }

        // === 疊 OBJ ===
        if obj_enable {
            let height = if obj_8x16 { 16 } else { 8 };
            let mut on_line = 0u8;

            for i in 0..40 {
                let o = i * 4;
                if o + 3 >= self.oam.len() {
                    break;
                }
                
                let oy = self.oam[o] as i16 - 16;
                let ox = self.oam[o + 1] as i16 - 8;
                let mut tile_id = self.oam[o + 2];
                let attr = self.oam[o + 3];

                if (ly as i16) < oy || (ly as i16) >= oy + height { 
                    continue; 
                }
                
                on_line += 1;
                if on_line > 10 { 
                    break; 
                }

                let mut y_in = (ly as i16 - oy) as u8;
                let xflip = (attr & 0x20) != 0;
                let yflip = (attr & 0x40) != 0;
                let bg_pri = (attr & 0x80) != 0;

                if yflip {
                    y_in = if obj_8x16 { 15 - y_in } else { 7 - y_in };
                }
                if obj_8x16 {
                    tile_id &= 0xFE;
                    if y_in >= 8 { 
                        tile_id = tile_id.wrapping_add(1); 
                        y_in -= 8; 
                    }
                }

                let bank = if use_cgb { if (attr & 0x08) != 0 { 1 } else { 0 } } else { 0 };
                let pal = if use_cgb { 
                    attr & 0x07 
                } else { 
                    if (attr & 0x10) != 0 { 1 } else { 0 } 
                };

                for sx in 0..8u8 {
                    let mut px = sx;
                    if xflip { px = 7 - px; }
                    let x_screen = ox + sx as i16;
                    if x_screen < 0 || x_screen >= 160 { 
                        continue; 
                    }

                    let tile_addr = 0x8000 + (tile_id as u16) * 16;
                    let line_addr = tile_addr + (y_in as u16) * 2;
                    let line_idx = self.vram_index_bank(line_addr, bank);
                    
                    if line_idx + 1 >= self.vram.len() {
                        continue;
                    }
                    
                    let lo = self.vram[line_idx];
                    let hi = self.vram[line_idx + 1];
                    let bit = 7 - (px & 7);
                    let ci = ((hi >> bit) & 1) << 1 | ((lo >> bit) & 1);
                    
                    if ci == 0 { 
                        continue; // OBJ 的 color 0 透明
                    }

                    let xidx = x_screen as usize;
                    if xidx >= 160 {
                        continue;
                    }
                    
                    // 優先權檢查
                    if bg_pri && bg_ci_line[xidx] != 0 { 
                        continue; // OBJ 的優先權旗標
                    }
                    if use_cgb && bg_pri_line[xidx] && bg_ci_line[xidx] != 0 { 
                        continue; // CGB: 背景 priority
                    }

                    let (r, g, b) = if use_cgb {
                        Self::cgb_rgb_from(self, true, pal, ci)
                    } else {
                        let obp = if pal == 1 { obp1 } else { obp0 };
                        let shade = Self::dmg_pal_map(obp, ci);
                        let v = Self::dmg_shade(shade);
                        (v, v, v)
                    };

                    let fb_idx = (y * fb_width + xidx) * 3;
                    if fb_idx + 2 < self.framebuffer.len() {
                        self.framebuffer[fb_idx + 0] = r;
                        self.framebuffer[fb_idx + 1] = g;
                        self.framebuffer[fb_idx + 2] = b;
                    }
                }
            }
        }
    }

    /// 輸出一張 PPM（方便快速看畫面）
    pub fn dump_frame_ppm(&self) {
        let fname = format!("frame_{:06}.ppm", self.frame_id);
        if let Ok(mut f) = File::create(&fname) {
            let _ = writeln!(f, "P6\n{} {}\n255", 160, 144);
            let _ = f.write_all(&self.framebuffer);
        }
    }
    pub fn apply_grayscale_palette(&mut self, pal_idx: usize) {
        let base = pal_idx * 8;
        if base + 7 < self.bgpd.len() {
            // 設置一個合理的灰度調色盤
            // Color 0: 淺灰 (0x6318 = RGB 12,6,24 -> 約 96,48,192)
            self.bgpd[base + 0] = 0x18;
            self.bgpd[base + 1] = 0x63;
            
            // Color 1: 中灰 (0x4210 = RGB 8,4,16)
            self.bgpd[base + 2] = 0x10;
            self.bgpd[base + 3] = 0x42;
            
            // Color 2: 深灰 (0x2108 = RGB 4,2,8)
            self.bgpd[base + 4] = 0x08;
            self.bgpd[base + 5] = 0x21;
            
            // Color 3: 黑色 (0x0000)
            self.bgpd[base + 6] = 0x00;
            self.bgpd[base + 7] = 0x00;
            
            eprintln!("Applied grayscale palette to palette {}", pal_idx);
        }
    }
}

impl Bus for MMU {
    fn read8(&mut self, addr: u16) -> u8 {
        // --- DMG/CGB Boot ROM 覆蓋 ---
        if self.boot_enabled {
            let a = addr as usize;
            let boot_len = self.boot_rom.len();
            let is_cgb_boot = boot_len > 0x100;
            if is_cgb_boot {
                // CGB: 0000—00FF 與 0200—08FF 映射 BIOS
                if (addr <= 0x00FF) || (0x0200..=0x08FF).contains(&addr) {
                    if a < boot_len { return self.boot_rom[a]; }
                }
            } else {
                // DMG: 只有 0000—00FF 映射 BIOS
                if addr <= 0x00FF {
                    if a < boot_len { return self.boot_rom[a]; }
                }
            }
        }

        match addr {
            // ---- ROM window：交給卡匣（MBC），否則回退 self.rom ----
            0x0000..=0x7FFF => {
                if let Some(c) = &mut self.cart { c.read(addr) } else { self.rom[addr as usize] }
            }

            // ---- VRAM（CGB: 2 banks）----
            0x8000..=0x9FFF => {
                let i = self.vram_index(addr);
                self.vram[i]
            }

            // ---- 外部 RAM：交給卡匣（MBC RAM/RTC），否則回退 self.eram ----
            0xA000..=0xBFFF => {
                if let Some(c) = &mut self.cart { c.read(addr) }
                else { self.eram[(addr - 0xA000) as usize] }
            }

            // ---- WRAM（bank0 + bankX）----
            0xC000..=0xCFFF => self.wram[self.wram0_index(addr)],
            0xD000..=0xDFFF => self.wram[self.wramx_index(addr)],

            // ---- Echo RAM（顯射 C000—DDFF）----
            0xE000..=0xEFFF => {
                self.wram[self.wram0_index(addr - 0x2000)]
            }
            0xF000..=0xFDFF => {
                let src = addr - 0x2000; // → D000—DDFF
                self.wram[self.wramx_index(src)]
            }

            // ---- OAM / Unusable ----
            0xFE00..=0xFE9F => self.oam[(addr - 0xFE00) as usize],
            0xFEA0..=0xFEFF => 0xFF, // 不可用區域

            // ---- Timer / IF ----
            0xFF04..=0xFF07 => self.timer.read(addr),
            0xFF0F           => self.iflag,

            // ---- I/O（特例）----
            0xFF00 => { // JOYP（active-low）
                let sel = self.io[0x00] & 0x30;      // 保留 P14/P15
                0xCF | sel                           // 沒有按鈕 → 全 1
            }
            0xFF01 => self.io[0x01],                 // SB
            0xFF02 => self.io[0x02] & 0x7F,          // SC 讀回「完成」：bit7=0

            // APU（暫存）
            0xFF10..=0xFF3F => self.io[(addr - 0xFF00) as usize],

            // PPU/LCD（暫存）
            0xFF40..=0xFF4B => self.io[(addr - 0xFF00) as usize],

            // ---- CGB：KEY1 / VBK / HDMA / RP / 調色盤 / SVBK ----
            0xFF4D => (self.io[0x4D] & 0x81) | 0x7E, // bits1..6 讀作 1
            0xFF4F => 0xFE | (self.vbk & 0x01),      // VBK（bit0）
            0xFF51..=0xFF55 => self.io[(addr - 0xFF00) as usize],
            0xFF56 => 0xC1,                           // RP idle

            // ---- 調色盤讀取 ----
            0xFF68 => self.bgpi,
            0xFF69 => {
                let idx = (self.bgpi & 0x3F) as usize;
                self.bgpd[idx]
            }
            0xFF6A => self.obpi,
            0xFF6B => {
                let idx = (self.obpi & 0x3F) as usize;
                self.obpd[idx]
            }

            0xFF70 => 0xF8 | (self.svbk & 0x07),      // SVBK 回讀

            // 其他 I/O
            0xFF71..=0xFF7F => self.io[(addr - 0xFF00) as usize],

            // ---- HRAM / IE ----
            0xFF80..=0xFFFE => self.hram[(addr - 0xFF80) as usize],
            0xFFFF           => self.ie,

            _ => 0xFF,
        }
     }

    fn write8(&mut self, addr: u16, val: u8) {
        match addr {
            // 關閉 Boot ROM
            0xFF50 => { if val != 0 { self.disable_boot(); } }

            // ---- ROM window：MBC 控制 ----
            0x0000..=0x7FFF => {
                if let Some(c) = &mut self.cart { c.write(addr, val); }
            }

            // ---- VRAM（依 VBK）----
            0x8000..=0x9FFF => {
                let i = self.vram_index(addr);
                self.vram[i] = val;
            }

            // ---- 外部 RAM ----
            0xA000..=0xBFFF => {
                if let Some(c) = &mut self.cart { c.write(addr, val); }
                else { self.eram[(addr - 0xA000) as usize] = val; }
            }

            // ---- WRAM / Echo ----
            0xC000..=0xCFFF => {
                let i = self.wram0_index(addr);
                self.wram[i] = val;
            }
            0xD000..=0xDFFF => {
                let i = self.wramx_index(addr);
                self.wram[i] = val;
            }
            0xE000..=0xEFFF => {
                // mirror of C000—CFFF
                let src = addr - 0x2000;
                let i = self.wram0_index(src);
                self.wram[i] = val;
            }
            0xF000..=0xFDFF => {
                // mirror of D000—DDFF
                let src = addr - 0x2000;
                let i = self.wramx_index(src);
                self.wram[i] = val;
            }

            // ---- OAM / Unusable ----
            0xFE00..=0xFE9F => { self.oam[(addr - 0xFE00) as usize] = val; }
            0xFEA0..=0xFEFF => { /* 無效區，忽略 */ }

            // ---- JOYP ----
            0xFF00 => {
                // 只接收 P14/P15（bit4/5）；bit3..0 讀時會被視為 1，bit7..6 讀為 1
                let sel = val & 0x30;
                self.io[0x00] = (self.io[0x00] & 0xCF) | sel;
            }

            // ---- Serial ----
            0xFF01 => { self.io[0x01] = val; } // SB
            0xFF02 => {
                let was_start = (self.io[0x02] & 0x80) != 0;
                let now_start = (val & 0x80) != 0;

                // 先寫，但立刻清 bit7：視為瞬間完成
                self.io[0x02] = val & 0x7F;

                if !was_start && now_start {
                    self.io[0x01] = 0xFF; // 沒連線就塞 0xFF
                    // 若真的要觸發一次 Serial IF，可打開：
                    // self.iflag |= 0x08;
                }
            }

            // ---- Timer ----
            0xFF04..=0xFF07 => self.timer.write(addr, val),

            // ---- IF ----
            0xFF0F => { self.iflag = val; }

            // ---- APU（暫存）----
            0xFF10..=0xFF3F => { self.io[(addr - 0xFF00) as usize] = val; }

            // ---- LCD/PPU ----
            0xFF40 => {
                let old = self.io[0x40];
                self.io[0x40] = val;

                // ★ 關→開：把 PPU 狀態重置到 line 0 / mode 2（與真機相符）
                if (old & 0x80) == 0 && (val & 0x80) != 0 {
                    self.ppu_dot_accum = 0;
                    self.io[0x44] = 0; // LY=0

                    // STAT: mode=2（OAM 搜尋起始 80dots），coincidence 依 LYC==0
                    let mut stat = (self.io[0x41] & !0x07) | 0x02; // mode=2
                    if self.io[0x45] == 0 { stat |= 0x04; } else { stat &= !0x04; }
                    self.io[0x41] = stat;
                }

                // ★ 開→關：交給 step_ppu 也會維持 LY=0/mode=0，但這裡只 log 即可
                if (old ^ val) != 0 {
                    eprintln!(
                        "[LCDC] {:02X} -> {:02X} (BG={}, OBJ={}, WIN={}, MAP={}, TILESEL={}, LCD={})",
                        old, val,
                        (val & 0x01) != 0, (val & 0x02) != 0, (val & 0x20) != 0,
                        if (val & 0x08) != 0 { "9C00" } else { "9800" },
                        if (val & 0x10) != 0 { "8000" } else { "8800(signed)" },
                        (val & 0x80) != 0
                    );
                }
            }
            0xFF41 => { // STAT: 只有 6..3 可寫；2..0 由 PPU 控
                let cur = self.io[0x41];
                let ro  = cur & 0x87;       // 保留 7,2,1,0
                let wr  =  val & 0x78;      // 只接受 6..3
                self.io[0x41] = ro | wr;
            }
            0xFF42..=0xFF43 => { self.io[(addr - 0xFF00) as usize] = val; } // SCY/SCX
            0xFF44 => { // LY：CPU 寫入重設為 0（也建議把行內進度清掉）
                self.io[0x44] = 0;
                self.ppu_dot_accum = 0;
                let mut stat = self.io[0x41] & !0x04;
                if self.io[0x45] == 0 { stat |= 0x04; }
                self.io[0x41] = (stat & !0x03) | 0x00;
            }
            0xFF45 => { // LYC
                self.io[0x45] = val;
                let mut stat = self.io[0x41];
                if self.io[0x44] == val {
                    stat |= 0x04;
                    if stat & 0x40 != 0 { self.iflag |= 0x02; }
                } else {
                    stat &= !0x04;
                }
                self.io[0x41] = stat;
            }
            0xFF46 => { // OAM DMA
                self.io[0x46] = val;
                let base = (val as u16) << 8;
                for i in 0..=0x9F {
                    let b = self.read8(base.wrapping_add(i));
                    self.oam[i as usize] = b;
                }
            }
            0xFF47..=0xFF49 => { self.io[(addr - 0xFF00) as usize] = val; } // DMG 調色盤

            // ---- KEY1（CGB 速度切換，stub）----
            // KEY1（CGB only）
            0xFF4D => {
                self.key1_prep = val & 0x01;
                self.io[0x4D] = 0x7E | (self.key1_prep & 1) | ((self.cgb_double as u8) << 7);
                self.is_cgb = true;  // ★ 開啟 CGB 渲染
            }

            // ---- VBK（CGB VRAM bank）----
            // VBK（CGB only）
            0xFF4F => {
                self.vbk = val & 0x01;
                self.io[0x4F] = 0xFE | self.vbk;
                self.is_cgb = true;  // ★
            }

            // ---- HDMA / GDMA（簡化：一次性拷貝，完成後 bit7=1）----
            0xFF51..=0xFF54 => {
                self.io[(addr - 0xFF00) as usize] = val; // 記錄來源/目的
            }
            0xFF55 => {
                // N = (val & 0x7F) 表示 (N+1) * 16 bytes
                let blocks = ((val & 0x7F) as u16) + 1;
                let src = ((((self.io[0x51] as u16) << 8) | (self.io[0x52] as u16)) & 0xFFF0);
                let dst = 0x8000 | ((((self.io[0x53] as u16) << 8) | (self.io[0x54] as u16)) & 0x1FF0);

                self.hdma_src = src;
                self.hdma_dst = dst;
                self.hdma_len = blocks * 16;

                let hblank_mode = (val & 0x80) != 0; // bit7=1 → H-Blank HDMA

                if hblank_mode {
                    // 啟動 H-Blank HDMA：bit7 讀回 0，低7bits 為剩餘 blocks-1
                    self.hdma_active = true;
                    self.io[0x55] = ((blocks - 1) as u8) & 0x7F; // bit7=0 during active
                    eprintln!(
                        "[HDMA start] HBlank mode  blocks={}  src={:04X} dst={:04X} vbk={}",
                        blocks, self.hdma_src, self.hdma_dst, self.vbk
                    );
                } else {
                    // GDMA 一次性拷貝
                    self.do_gdma_now();       // 下面第 2 點會一併修正內容
                    self.io[0x55] = 0xFF;     // 完成
                    eprintln!(
                        "[HDMA] GDMA blocks={}  src={:04X} dst={:04X} vbk={}",
                        blocks, src, dst, self.vbk
                    );
                }
            }

            // ---- RP（CGB IR，stub）----
            0xFF56 => { self.io[0x56] = val & 0xC1; }

            // ---- 調色盤索引/資料（CGB 真實 palette RAM）----
            // BGPI / BGPD（CGB only）
            0xFF68 => {
                self.bgpi = val & 0xBF;      // 清 bit6，保留 bit7 自動遞增
                self.io[0x68] = self.bgpi;
                self.is_cgb = true;          // ★
            }
            0xFF69 => {
                let idx = (self.bgpi & 0x3F) as usize;
                let old_val = self.bgpd[idx];
                self.bgpd[idx] = val;
                self.io[0x69] = val;
                
                // 詳細記錄調色盤寫入
                eprintln!("[BGPD] Write idx={:02X} val={:02X} (was {:02X})", idx, val, old_val);
                
                // 如果寫入的是 0xFF（可能是初始化為白色的問題）
                if val == 0xFF && idx < 64 {
                    // 檢查是否整個調色盤都被設為 0xFF
                    let pal_start = (idx / 8) * 8;
                    let all_ff = (pal_start..pal_start+8).all(|i| self.bgpd[i] == 0xFF);
                    if all_ff {
                        eprintln!("[WARNING] Palette {} seems to be all white, applying correction", idx / 8);
                        // 應用一個更合理的灰度調色盤
                        self.apply_grayscale_palette(idx / 8);
                    }
                }
                
                if (self.bgpi & 0x80) != 0 { // autoinc
                    let low6 = (self.bgpi & 0x3F).wrapping_add(1) & 0x3F;
                    self.bgpi = (self.bgpi & 0x80) | low6;
                    self.io[0x68] = self.bgpi;
                }
                self.is_cgb = true;
                self.palette_initialized = true;
            }

            // OBPI / OBPD（CGB only）
            0xFF6A => {
                self.obpi = val & 0xBF;
                self.io[0x6A] = self.obpi;
                self.is_cgb = true;          // ★
            }
            0xFF6B => {
                let idx = (self.obpi & 0x3F) as usize;
                self.obpd[idx] = val;
                self.io[0x6B] = val;
                if (self.obpi & 0x80) != 0 { // autoinc
                    let low6 = (self.obpi & 0x3F).wrapping_add(1) & 0x3F;
                    self.obpi = (self.obpi & 0x80) | low6;
                    self.io[0x6A] = self.obpi;
                }
                self.is_cgb = true;          // ★
                self.palette_initialized = true; // 標記調色盤已被設置
            }

            // ---- SVBK（CGB WRAM bank；0 視為 1）----
            0xFF70 => {
                self.svbk = val & 0x07;
                self.io[0x70] = 0xF8 | self.svbk;
            }

            // 其他 I/O
            0xFF71..=0xFF7F => { self.io[(addr - 0xFF00) as usize] = val; }

            // ---- HRAM / IE ----
            0xFF80..=0xFFFE => { self.hram[(addr - 0xFF80) as usize] = val; }
            0xFFFF           => { self.ie = val; }

            _ => { /* ignore */ }
        }
     }

    #[inline(always)]
    fn read_word(&mut self, addr: u16) -> u16 {
        let lo = self.read8(addr) as u16;
        let hi = self.read8(addr.wrapping_add(1)) as u16;
        (hi << 8) | lo
     }

    #[inline(always)]
    fn write_word(&mut self, addr: u16, val: u16) {
        let lo = (val & 0x00FF) as u8;
        let hi = (val >> 8) as u8;
        self.write8(addr, lo);
        self.write8(addr.wrapping_add(1), hi);
     }

    /// 非 CPU 專用 I/O（允許寫 LY，方便測試/初始化）
    fn write_io(&mut self, addr: u16, val: u8) {
        match addr {
            0xFF4D => {
                // 由 STOP 來這裡：要能同時更新 bit7/bit0
                self.cgb_double = (val & 0x80) != 0;
                self.key1_prep  =  val & 0x01;
                self.io[0x4D]   = 0x7E | (self.key1_prep & 1) | ((self.cgb_double as u8) << 7);
            }
            0xFF04..=0xFF07 => self.timer.write(addr, val),
            0xFF0F          => self.iflag = val,
            0xFF44          => self.io[0x44] = val, // 允許覆寫 LY
            _ => self.io[(addr - 0xFF00) as usize] = val,
        }
     }

    fn disable_boot(&mut self) {
        self.boot_enabled = false;
     }

    fn do_oam_dma(&mut self, page: u8) {
        let base = (page as u16) << 8;
        for i in 0..=0x9F {
            let b = self.read8(base + i as u16);
            self.oam[i] = b;
        }
     }
    
    fn do_gdma_now(&mut self) {
        let mut src = self.hdma_src;
        let mut dst = self.hdma_dst;
        let mut len = self.hdma_len;

        while len > 0 {
            let b = self.read8(src);

            if (0x8000..=0x9FFF).contains(&dst) {
                let i = self.vram_index(dst);
                self.vram[i] = b;
            } else if (0xC000..=0xDFFF).contains(&dst) {
                // 也允許搬到 WRAM（少見，但要格允許）
                if (0xC000..=0xCFFF).contains(&dst) {
                    let i = self.wram0_index(dst);
                    self.wram[i] = b;
                } else {
                    let i = self.wramx_index(dst);
                    self.wram[i] = b;
                }
            }
            src = src.wrapping_add(1);
            dst = dst.wrapping_add(1);
            len -= 1;
        }

        self.hdma_src = src;
        self.hdma_dst = dst & 0x1FF0; // 硬體回寫常只保留對齊位
        self.hdma_len = 0;
        self.hdma_active = false;
    }
    fn take_frame_ready(&mut self) -> bool {
        if self.frame_ready { self.frame_ready = false; true } else { false }
     }

    fn step_ppu(&mut self, cpu_tcycles: u32) {
        // LCD 關：重置
        if self.io[0x40] & 0x80 == 0 {
            self.ppu_dot_accum = 0;
            self.io[0x44] = 0; // LY=0
            let mut stat = self.io[0x41] & !0x07; // 清 mode/coincidence
            if self.io[0x45] == 0 { stat |= 0x04; } else { stat &= !0x04; }
            self.io[0x41] = stat; // mode=0
            return;
        }

        const DOTS_PER_LINE: u32 = 456;
        self.ppu_dot_accum = self.ppu_dot_accum.wrapping_add(cpu_tcycles);

        while self.ppu_dot_accum >= DOTS_PER_LINE {
            self.ppu_dot_accum -= DOTS_PER_LINE;

            let prev_ly = self.io[0x44];

            // 可見區的行，在「行結束」時點繪製該行
            if prev_ly < 144 {
                self.render_scanline(prev_ly);
            }

            // 前進到下一行
            let mut ly = prev_ly.wrapping_add(1);
            if ly >= 154 { ly = 0; }
            self.io[0x44] = ly;

            // ----- LYC=LY（STAT bit2）& 其邊沿中斷（bit6）-----
            let old_stat   = self.io[0x41];
            let old_coinc  = (old_stat & 0x04) != 0;
            let new_coinc  = ly == self.io[0x45];
            let mut stat   = (old_stat & !0x04) | if new_coinc { 0x04 } else { 0 };
            if !old_coinc && new_coinc && (old_stat & 0x40) != 0 {
                self.iflag |= 0x02; // STAT IF（LYC=LY）
            }

            // ----- 只在 143 -> 144 的瞬間觸發 VBlank -----
            if prev_ly < 144 && ly >= 144 {
                self.frame_ready = true;
                stat = (stat & !0x03) | 0x01; // mode=1
                self.iflag |= 0x01;           // VBlank IF（一次）
                if (old_stat & 0x10) != 0 {   // mode1 允許用「舊 STAT」
                    self.iflag |= 0x02;       // STAT IF（mode1）
                }
            } else if ly < 144 {
                // 新的可見行開頭 = mode2；若允許則觸發一次 STAT
                if (old_stat & 0x20) != 0 {   // mode2 中斷允許
                    self.iflag |= 0x02;
                }
                stat = (stat & !0x03) | 0x02;
            } else {
                // 仍在 VBlank（145..153）
                stat = (stat & !0x03) | 0x01;
            }

            self.io[0x41] = stat;
        }

        // ----- 行內 mode 推進（僅 0..143）-----
        let ly = self.io[0x44];
        if ly < 144 {
            let old_stat  = self.io[0x41];
            let prev_mode = old_stat & 0x03;
            let x         = self.ppu_dot_accum; // 0..455
            let new_mode  = if x < 80 { 0x02 } else if x < 252 { 0x03 } else { 0x00 };

            if new_mode != prev_mode {
                // mode0 / mode2 的 STAT 中斷在「轉換時」觸發（用舊 STAT 的 enable）
                if new_mode == 0 && (old_stat & 0x08) != 0 { self.iflag |= 0x02; } // HBlank
                if new_mode == 2 && (old_stat & 0x20) != 0 { self.iflag |= 0x02; } // OAM

                let mut stat = old_stat;
                stat = (stat & !0x03) | new_mode;
                self.io[0x41] = stat;

                // HBlank HDMA：每次進 mode0 搬 16 bytes（可選）
                if new_mode == 0 && self.hdma_active {
                    let mut n = 16u16;
                    while n > 0 && self.hdma_len > 0 {
                        let b = self.read8(self.hdma_src);
                        if (0x8000..=0x9FFF).contains(&self.hdma_dst) {
                            let i = self.vram_index(self.hdma_dst);
                            self.vram[i] = b;
                        }
                        self.hdma_src = self.hdma_src.wrapping_add(1);
                        self.hdma_dst = self.hdma_dst.wrapping_add(1);
                        self.hdma_len -= 1;
                        n -= 1;
                    }
                    if self.hdma_len == 0 {
                        self.hdma_active = false;
                        self.io[0x55] = 0xFF; // 完成
                    } else {
                        let remain_blocks = (self.hdma_len / 16).saturating_sub(1);
                        self.io[0x55] = (remain_blocks as u8) & 0x7F; // bit7=0 表示仍有效
                    }
                }
            }
        } else {
            // VBlank 期間強制 mode=1（這裡不再觸發任何中斷）
            let mut stat = self.io[0x41];
            if (stat & 0x03) != 0x01 {
                stat = (stat & !0x03) | 0x01;
                self.io[0x41] = stat;
            }
        }
    }

    fn step_hw(&mut self, tcycles: u32) {
        // 先跑 PPU
        self.step_ppu(tcycles);
        // 再跑 Timer；溢出時設 IF bit2
        if self.timer.tick(tcycles) {
            self.iflag |= 0x04; // Timer interrupt
        }
     }
}