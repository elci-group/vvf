use vvf_core::{
    narrow_to_8bit, rgb8_to_ycbcr, widen_from_8bit, ycbcr_to_rgb8, ColourContext, Depth, Matrix,
    Range,
};

fn main() {
    // Test widen/narrow
    println!("widen 128 to 10-bit: {}", widen_from_8bit(128, Depth::B10));
    println!("widen 128 to 12-bit: {}", widen_from_8bit(128, Depth::B12));
    println!("narrow 512 to 8-bit: {}", narrow_to_8bit(512, Depth::B10));
    println!("narrow 2048 to 8-bit: {}", narrow_to_8bit(2048, Depth::B12));

    // Test black/white limited BT.709
    let ctx = ColourContext {
        matrix: Matrix::Bt709,
        range: Range::Limited,
        depth: Depth::B8,
    };
    let black = ycbcr_to_rgb8(ctx, 16, 128, 128).unwrap();
    let white = ycbcr_to_rgb8(ctx, 235, 128, 128).unwrap();
    println!("black: {:?}, white: {:?}", black, white);

    // Test roundtrip for white
    let (y, cb, cr) = rgb8_to_ycbcr(ctx, [255, 255, 255]).unwrap();
    println!("white -> YCbCr: {}, {}, {}", y, cb, cr);
    let rt = ycbcr_to_rgb8(ctx, y, cb, cr).unwrap();
    println!("white roundtrip: {:?}", rt);

    // Test full range roundtrip for red
    let ctx2 = ColourContext {
        matrix: Matrix::Bt709,
        range: Range::Full,
        depth: Depth::B8,
    };
    let (y, cb, cr) = rgb8_to_ycbcr(ctx2, [255, 0, 0]).unwrap();
    println!("red full -> YCbCr: {}, {}, {}", y, cb, cr);
    let rt = ycbcr_to_rgb8(ctx2, y, cb, cr).unwrap();
    println!("red full roundtrip: {:?}", rt);
}
