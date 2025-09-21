mod cpu;
mod mmu_bus;
mod timer;
mod cycle;
mod cart;

use cpu::CPU;
use mmu_bus::MMU;
use crate::mmu_bus::Bus;

use std::fs;
use minifb::{Window, WindowOptions, Scale, Key};

const W: usize = 160;
const H: usize = 144;

struct GBWindow {
    win: Window,
    buf: Vec<u32>, // 0x00RRGGBB
}

impl GBWindow {
    fn new(title: &str) -> GBWindow {
        let mut win = Window::new(
            title,
            W as usize,
            H as usize,
            WindowOptions {
                resize: false,
                scale: Scale::X4, // 放大 4 倍好看
                ..WindowOptions::default()
            },
        ).expect("create window");
        win.limit_update_rate(Some(std::time::Duration::from_micros(16_666))); // ~60Hz
        GBWindow { win, buf: vec![0; W*H] }
    }

    fn present(&mut self, fb_rgb: &[u8]) {
        // fb_rgb: 160*144*3, RGB888
        for i in 0..(W*H) {
            let r = fb_rgb[i*3 + 0] as u32;
            let g = fb_rgb[i*3 + 1] as u32;
            let b = fb_rgb[i*3 + 2] as u32;
            self.buf[i] = (r << 16) | (g << 8) | b; // 0x00RRGGBB
        }
        let _ = self.win.update_with_buffer(&self.buf, W, H);
    }

    fn should_close(&self) -> bool {
        !self.win.is_open() || self.win.is_key_down(Key::Escape)
    }
}

fn dump_range<B: Bus>(bus: &mut B, start: u16, end_inclusive: u16) -> Vec<u8> {
    // 長度用 usize 計算，避免 u16 溢位（特別是 0x0000..=0xFFFF 會是 65536）
    let len = (end_inclusive as usize)
        .wrapping_sub(start as usize)
        .wrapping_add(1);

    let mut v = Vec::with_capacity(len);
    // 用手動循環，避免一次性建立 0..= 的中介 iterator（效能差異不大，較直觀）
    let mut a = start;
    loop {
        v.push(bus.read8(a));
        if a == end_inclusive { break; }
        a = a.wrapping_add(1);
    }
    v
}

fn dump_at_breakpoint(cpu: &CPU, mmu: &mut MMU, label: &str) {
    // 1) 64KB 整體快照（線性映射 0x0000..=0xFFFF）
    let full = dump_range(mmu, 0x0000, 0xFFFF);
    fs::write(format!("dump_{}_mem_0000_ffff.bin", label), &full)
        .expect("write full mem failed");

    // 2) 關鍵區塊：IO/HRAM/OAM
    let io   = dump_range(mmu, 0xFF00, 0xFF7F);
    let hram = dump_range(mmu, 0xFF80, 0xFFFE);
    let oam  = dump_range(mmu, 0xFE00, 0xFE9F);
    fs::write(format!("dump_{}_io_ff00_ff7f.bin",   label), &io).unwrap();
    fs::write(format!("dump_{}_hram_ff80_fffe.bin", label), &hram).unwrap();
    fs::write(format!("dump_{}_oam_fe00_fe9f.bin",  label), &oam).unwrap();

    // 3) 重要暫存器 / 狀態
    let iflag = mmu.read8(0xFF0F);
    let ie    = mmu.read8(0xFFFF);
    let ly    = mmu.read8(0xFF44);
    let stat  = mmu.read8(0xFF41);
    let lcdc  = mmu.read8(0xFF40);
    let p1    = mmu.read8(0xFF00);

    let state = format!(
        concat!(
            "label={}\n",
            "PC={:04X} SP={:04X} AF={:04X} BC={:04X} DE={:04X} HL={:04X}\n",
            "IME={} IE={:02X} IF={:02X} cycles={}\n",
            "LCDC={:02X} STAT={:02X} LY={:02X} P1={:02X}\n",
            "boot_enabled={}\n"
        ),
        label,
        cpu.pc, cpu.sp, cpu.get_af(), cpu.get_bc(), cpu.get_de(), cpu.get_hl(),
        cpu.ime, ie, iflag, cpu.cycles,
        lcdc, stat, ly, p1,
        mmu.boot_enabled
    );
    fs::write(format!("dump_{}_state.txt", label), state).unwrap();

    eprintln!("== 已輸出 dump（label={}） ==", label);
}

fn main() {
    // === 載入 Boot ROM & Cartridge ROM ===
    let boot_rom = fs::read("C:\\Users\\losen\\Desktop\\cgb_boot.bin").expect("無法讀取 boot rom");
    let cart_rom = fs::read("C:\\Users\\losen\\Desktop\\Legend of Zelda, The - Oracle of Ages (USA).gbc").expect("無法讀取測試 rom");

    let mut mmu = MMU::new();
    mmu.load_boot_rom(&boot_rom);
    mmu.load_cart_rom(&cart_rom); 
    let mut cpu = CPU::new();
    cpu.pc = 0x0000; // Boot ROM 從 0x0000 開始

    println!("==== Boot ROM 開始 ====");

    let mut hit_00db: u32 = 0;
    let mut last_pc: u16 = 0xFFFF;
    let mut before_LY: u8 = 0;
    let mut gbwin = GBWindow::new("GBC");

    loop {
        //let before = cpu.cycles;
        cpu.step(&mut mmu);
        //let delta = (cpu.cycles - before) as u32;
        //mmu.tick(delta);
        if mmu.take_frame_ready() {
            gbwin.present(&mmu.framebuffer);   // <── 顯示一幀
        }
        if gbwin.should_close() { break; }

        // 追蹤輸出
        let ly = mmu.read8(0xFF44);
        let iflag = mmu.read8(0xFF0F);
        let ie = mmu.read8(0xFFFF);

       /* if cpu.pc == 0x0000 || cpu.pc == 0x4020 || cpu.pc == 0x0058 {
            let o0 = mmu.read8(cpu.pc);
            let o1 = mmu.read8(cpu.pc.wrapping_add(1));
            let o2 = mmu.read8(cpu.pc.wrapping_add(2));
            eprintln!("CODE @{:04X}: {:02X} {:02X} {:02X}", cpu.pc, o0, o1, o2);
        }
        if cpu.pc == 0x4084 || cpu.pc == 0x4086 || cpu.pc == 0x4087 {
            let o0 = mmu.read8(cpu.pc);
            let o1 = mmu.read8(cpu.pc.wrapping_add(1));
            let o2 = mmu.read8(cpu.pc.wrapping_add(2));
            eprintln!("CODE @{:04X}: {:02X} {:02X} {:02X}", cpu.pc, o0, o1, o2);
        }*/
        /*if !mmu.boot_enabled & (ly != before_LY) {
                before_LY=ly;
                println!(
                    "PC={:04X} AF={:04X} BC={:04X} DE={:04X} HL={:04X} SP={:04X} cycles={} LY={} IF={:02X} IE={:02X} IME={} boot_enabled={}",
                    cpu.pc, cpu.get_af(), cpu.get_bc(), cpu.get_de(), cpu.get_hl(), cpu.sp, cpu.cycles, ly, iflag, ie, cpu.ime, mmu.boot_enabled
                );


        }*/
        

        // 斷點：PC=0x00DB 偵測長期停留 -> dump
        /*if cpu.pc == 0x00DB {
            if last_pc == 0x00DB { hit_00db += 1; } else { hit_00db = 1; }
            if hit_00db == 1 {
                eprintln!("== 命中 0x00DB ==");
            }
            if hit_00db >= 64 {
                eprintln!("== 0x00DB 連續命中 {} 次，輸出 dump 後結束 ==", hit_00db);
                dump_at_breakpoint(&cpu, &mut mmu, "pc00db");
                break;
            }
        } else {
            hit_00db = 0;
        }*/

        // 若要同時監看 0x0211，可解註：
        /*
        if cpu.pc == 0x0211 {
            eprintln!("== 觸發斷點 at PC=0211 ==");
            dump_at_breakpoint(&cpu, &mut mmu, "pc0211");
            break;
        }
        */

        last_pc = cpu.pc;
    }

    println!("==== Boot ROM 停止 ====");
}
