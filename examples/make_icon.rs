//! Рисует иконку дневника: assets/icon.ico и assets/icon.png.
//! Запуск: cargo run --release --example make_icon
//!
//! Каждый размер рисуется отдельно, чтобы на панели задач картинка была чёткой.

use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::{ExtendedColorType, Rgba, RgbaImage};

type Rgb = [f32; 3];

const TOP: Rgb = [58.0, 134.0, 255.0];
const BOTTOM: Rgb = [92.0, 62.0, 214.0];
const PAGE: Rgb = [255.0, 255.0, 255.0];
const SPINE: Rgb = [196.0, 210.0, 245.0];
const LINE: Rgb = [140.0, 156.0, 205.0];
const RIBBON: Rgb = [255.0, 140.0, 40.0];

struct Rect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl Rect {
    /// Точка внутри прямоугольника со скруглением r.
    fn has(&self, x: f32, y: f32, r: f32) -> bool {
        let dx = (self.x0 + r - x).max(x - (self.x1 - r)).max(0.0);
        let dy = (self.y0 + r - y).max(y - (self.y1 - r)).max(0.0);
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1 && dx * dx + dy * dy <= r * r
            || r == 0.0 && x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
}

/// Цвет точки, координаты от 0 до 1. None — прозрачно.
fn color(x: f32, y: f32, size: u32) -> Option<Rgb> {
    // Края по целым пикселям, иначе мелкая иконка размывается.
    let s = size as f32;
    let snap = |v: f32| (v * s).round() / s;
    let back = Rect { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 };
    if !back.has(x, y, 0.22) {
        return None;
    }
    let book = Rect { x0: snap(0.22), y0: snap(0.16), x1: snap(0.78), y1: snap(0.84) };
    if book.has(x, y, 0.06) {
        let ribbon = Rect { x0: snap(0.56), y0: book.y0, x1: snap(0.69), y1: snap(0.50) };
        if ribbon.has(x, y, 0.0) {
            // Вырез ласточкиным хвостом снизу
            let half = (ribbon.x1 - ribbon.x0) / 2.0;
            let notch = half - (x - ribbon.x0 - half).abs();
            if y < ribbon.y1 - notch {
                return Some(RIBBON);
            }
        }
        if x < snap(0.32) {
            return Some(SPINE);
        }
        // Строчки текста видно только на крупных размерах
        if size >= 32 {
            for (top, right) in [(0.58, 0.69), (0.69, 0.60)] {
                let h = (0.045 * s).round().max(1.0) / s;
                let line = Rect { x0: snap(0.40), y0: snap(top), x1: snap(right), y1: snap(top) + h };
                if line.has(x, y, 0.0) {
                    return Some(LINE);
                }
            }
        }
        return Some(PAGE);
    }
    Some(std::array::from_fn(|i| TOP[i] + (BOTTOM[i] - TOP[i]) * y))
}

fn draw(size: u32) -> RgbaImage {
    const N: u32 = 8;
    RgbaImage::from_fn(size, size, |px, py| {
        let (mut sum, mut hits) = ([0.0; 3], 0.0);
        for i in 0..N * N {
            let at = |p: u32, k: u32| (p as f32 + (k as f32 + 0.5) / N as f32) / size as f32;
            if let Some(c) = color(at(px, i % N), at(py, i / N), size) {
                for k in 0..3 {
                    sum[k] += c[k];
                }
                hits += 1.0;
            }
        }
        if hits == 0.0 {
            return Rgba([0; 4]);
        }
        let [r, g, b] = sum.map(|v| (v / hits).round() as u8);
        Rgba([r, g, b, (hits / (N * N) as f32 * 255.0).round() as u8])
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all("assets")?;
    let frames = [16, 20, 24, 32, 40, 48, 64, 128, 256]
        .map(|n| IcoFrame::as_png(draw(n).as_raw(), n, n, ExtendedColorType::Rgba8))
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    IcoEncoder::new(std::fs::File::create("assets/icon.ico")?).encode_images(&frames)?;
    draw(256).save("assets/icon.png")?;

    // Лист для проверки глазами: мелкие размеры, увеличенные без сглаживания.
    if let Some(path) = std::env::args().nth(1) {
        let mut sheet = RgbaImage::from_pixel(880, 540, Rgba([222, 226, 230, 255]));
        for y in 270..540 {
            for x in 0..880 {
                sheet.put_pixel(x, y, Rgba([32, 32, 36, 255]));
            }
        }
        for row in [0, 270] {
            let mut x = 10;
            for (n, zoom) in [(16, 10), (24, 8), (32, 6), (256, 1)] {
                let big = image::imageops::resize(
                    &draw(n),
                    n * zoom,
                    n * zoom,
                    image::imageops::FilterType::Nearest,
                );
                image::imageops::overlay(&mut sheet, &big, x, row + 7);
                x += (n * zoom) as i64 + 12;
            }
            image::imageops::overlay(&mut sheet, &draw(16), 10, row + 230);
            image::imageops::overlay(&mut sheet, &draw(24), 40, row + 230);
            image::imageops::overlay(&mut sheet, &draw(32), 80, row + 230);
        }
        sheet.save(path)?;
    }
    Ok(())
}
