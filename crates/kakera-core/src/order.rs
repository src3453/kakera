//! Tile transmission order. Every fragment carries its tile index, so the
//! order is purely the sender's choice; the receiver does not need to know it.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Order {
    /// Left-to-right, top-to-bottom (like analogue SSTV).
    Raster,
    /// Coarse-to-fine passes (stride 8, 4, 2, 1): whole picture appears early.
    Interleaved,
    /// Nearest-to-centre first.
    CenterOut,
    /// Pseudo-random with a public seed (spreads burst losses over the image).
    Random { seed: u32 },
    /// Explicit list (e.g. tiles requested again by the receiver).
    List(Vec<u32>),
}

pub fn tile_order(order: &Order, tx: u32, ty: u32) -> Vec<u32> {
    let n = tx * ty;
    match order {
        Order::Raster => (0..n).collect(),
        Order::Interleaved => {
            let mut seen = vec![false; n as usize];
            let mut out = Vec::with_capacity(n as usize);
            for stride in [8u32, 4, 2, 1] {
                for y in (0..ty).step_by(stride as usize) {
                    for x in (0..tx).step_by(stride as usize) {
                        let i = y * tx + x;
                        if !seen[i as usize] {
                            seen[i as usize] = true;
                            out.push(i);
                        }
                    }
                }
            }
            out
        }
        Order::CenterOut => {
            let (cx, cy) = ((tx as f32 - 1.0) / 2.0, (ty as f32 - 1.0) / 2.0);
            let mut v: Vec<u32> = (0..n).collect();
            v.sort_by(|&a, &b| {
                let d = |i: u32| {
                    let (x, y) = ((i % tx) as f32, (i / tx) as f32);
                    (x - cx).powi(2) + (y - cy).powi(2)
                };
                d(a).partial_cmp(&d(b)).unwrap()
            });
            v
        }
        Order::Random { seed } => {
            let mut v: Vec<u32> = (0..n).collect();
            let mut s = (*seed as u64) | 1;
            for i in (1..v.len()).rev() {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                v.swap(i, (s % (i as u64 + 1)) as usize);
            }
            v
        }
        Order::List(l) => l.iter().copied().filter(|&i| i < n).collect(),
    }
}
