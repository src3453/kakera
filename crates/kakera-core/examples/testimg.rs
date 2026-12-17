// Generates a 320x240 test card.
fn main() {
    let (w, h) = (320u32, 240u32);
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        let bar = (x * 8 / w) as u8;
        let mut p = [((bar & 1) * 255), (((bar >> 1) & 1) * 255), (((bar >> 2) & 1) * 255)];
        if y > h / 2 {
            let g = (x * 255 / w) as u8;
            p = [g, (y * 255 / h) as u8, 255 - g];
        }
        let (dx, dy) = (x as i32 - 160, y as i32 - 150);
        if dx * dx + dy * dy < 50 * 50 && (dx * dx + dy * dy) > 40 * 40 { p = [255, 255, 255]; }
        if (x / 4 + y / 4) % 2 == 0 && y > 200 && x < 80 { p = [0, 0, 0]; }
        image::Rgb(p)
    });
    img.save(std::env::args().nth(1).unwrap()).unwrap();
}
