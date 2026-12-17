// App icon source: a 4x4 grid of tiles, some missing (fragments).
fn main() {
    let n = 1024u32;
    let cols = [[0x2a, 0x9d, 0x8f], [0xe9, 0xc4, 0x6a], [0xf4, 0xa2, 0x61], [0xe7, 0x6f, 0x51], [0x26, 0x46, 0x53]];
    let missing = [5usize, 10, 15];
    let img = image::RgbaImage::from_fn(n, n, |x, y| {
        let (m, cell) = (64u32, (n - 128) / 4);
        if x < m || y < m || x >= n - m || y >= n - m { return image::Rgba([0, 0, 0, 0]); }
        let (cx, cy) = ((x - m) / cell, (y - m) / cell);
        let (ix, iy) = ((x - m) % cell, (y - m) % cell);
        let i = (cy * 4 + cx) as usize;
        if ix < 16 || iy < 16 || ix > cell - 16 || iy > cell - 16 { return image::Rgba([0x1b, 0x1f, 0x24, 255]); }
        if missing.contains(&i) { return image::Rgba([0x1b, 0x1f, 0x24, 255]); }
        let c = cols[(i * 7 + 3) % 5];
        image::Rgba([c[0], c[1], c[2], 255])
    });
    img.save(std::env::args().nth(1).unwrap()).unwrap();
}
