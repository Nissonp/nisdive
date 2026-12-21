#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeReport {
    pub changed: bool,
    pub changed_tiles: u32,
    pub total_tiles: u32,
}

#[derive(Debug, Clone)]
struct FrameHash {
    width: u32,
    height: u32,
    tiles: Vec<u64>,
}

/// Tile hash of a redacted frame. The loop uses this instead of polling blindly.
#[derive(Debug, Clone)]
pub struct ChangeDetector {
    tile: u32,
    prev: Option<FrameHash>,
}

impl ChangeDetector {
    pub fn new(tile: u32) -> Self {
        Self {
            tile: tile.max(1),
            prev: None,
        }
    }

    pub fn push(&mut self, rgba: &[u8], width: u32, height: u32) -> ChangeReport {
        let tiles = hash_tiles(rgba, width, height, self.tile);
        let total = tiles.len() as u32;
        let report = match &self.prev {
            None => ChangeReport {
                changed: true,
                changed_tiles: total,
                total_tiles: total,
            },
            Some(prev) if prev.width != width || prev.height != height => ChangeReport {
                changed: true,
                changed_tiles: total,
                total_tiles: total,
            },
            Some(prev) => {
                let changed_tiles = tiles
                    .iter()
                    .zip(prev.tiles.iter())
                    .filter(|(next, old)| next != old)
                    .count() as u32;
                ChangeReport {
                    changed: changed_tiles > 0,
                    changed_tiles,
                    total_tiles: total,
                }
            }
        };
        self.prev = Some(FrameHash {
            width,
            height,
            tiles,
        });
        report
    }
}

fn hash_tiles(rgba: &[u8], width: u32, height: u32, tile: u32) -> Vec<u64> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let tiles_x = width.div_ceil(tile);
    let tiles_y = height.div_ceil(tile);
    let mut out = Vec::with_capacity((tiles_x * tiles_y) as usize);
    for ty in 0..tiles_y {
        for tx in 0..tiles_x {
            let mut hash = 0xcbf29ce484222325u64;
            let y0 = ty * tile;
            let x0 = tx * tile;
            let y1 = (y0 + tile).min(height);
            let x1 = (x0 + tile).min(width);
            for y in y0..y1 {
                let row = (y * width) as usize * 4;
                let start = row + x0 as usize * 4;
                let end = row + x1 as usize * 4;
                if end <= rgba.len() {
                    hash = fnv(&rgba[start..end], hash);
                }
            }
            out.push(hash);
        }
    }
    out
}

fn fnv(bytes: &[u8], mut hash: u64) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::ChangeDetector;

    #[test]
    fn identical_frames_are_quiet_and_one_pixel_is_not() {
        let mut pixels = vec![10u8; 16 * 16 * 4];
        let mut detector = ChangeDetector::new(8);
        let first = detector.push(&pixels, 16, 16);
        assert!(first.changed);
        assert_eq!(first.total_tiles, 4);
        let second = detector.push(&pixels, 16, 16);
        assert!(!second.changed);
        assert_eq!(second.changed_tiles, 0);
        pixels[0] = 11;
        let third = detector.push(&pixels, 16, 16);
        assert!(third.changed);
        assert_eq!(third.changed_tiles, 1);
    }
}
