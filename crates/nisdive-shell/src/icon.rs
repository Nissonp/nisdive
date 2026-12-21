/// Square NisDive mark: ink field, sand border, sand N.
/// Width and height are multiples of 4 so window-icon loaders accept it.
pub fn mark() -> (Vec<u8>, u32, u32) {
    const SIZE: u32 = 64;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let edge = x < 4 || y < 4 || x + 4 >= SIZE || y + 4 >= SIZE;
            paint(&mut rgba, SIZE, x, y, edge);
        }
    }
    for y in 16..48 {
        paint(&mut rgba, SIZE, 18, y, true);
        paint(&mut rgba, SIZE, 19, y, true);
        paint(&mut rgba, SIZE, 44, y, true);
        paint(&mut rgba, SIZE, 45, y, true);
        let diagonal = 18 + (y - 16);
        paint(&mut rgba, SIZE, diagonal, y, true);
        if diagonal + 1 < SIZE {
            paint(&mut rgba, SIZE, diagonal + 1, y, true);
        }
    }
    (rgba, SIZE, SIZE)
}

fn paint(rgba: &mut [u8], size: u32, x: u32, y: u32, sand: bool) {
    let index = ((y * size + x) * 4) as usize;
    let (red, green, blue) = if sand {
        (0xe2, 0xa8, 0x4a)
    } else {
        (0x10, 0x20, 0x29)
    };
    rgba[index] = red;
    rgba[index + 1] = green;
    rgba[index + 2] = blue;
    rgba[index + 3] = 255;
}
