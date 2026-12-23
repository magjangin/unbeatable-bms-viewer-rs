//! 자켓 그림을 풀고 줄이고 PNG로 만든다.

const MAX_SIDE: i64 = 16384;
const MAX_BYTES: i64 = 512 * 1024 * 1024;

/// 위에서 아래로 쌓인 BGRA(알파 곱하지 않음) 그림
#[derive(Debug, PartialEq)]
pub struct Pixels {
    pub width: usize,
    pub height: usize,
    pub bgra: Vec<u8>,
}

/// 손상된 머리말이 터무니없는 크기를 적었을 때 메모리를 잡지 않게 한다.
pub fn valid_size(width: i64, height: i64) -> Option<(usize, usize)> {
    let fits = (1..=MAX_SIDE).contains(&width)
        && (1..=MAX_SIDE).contains(&height)
        && width * height * 4 <= MAX_BYTES;
    fits.then_some((width as usize, height as usize))
}

/// Unity 텍스처를 BGRA로 푼다. 모르는 형식이거나 자료가 모자라면 `None`.
pub fn decode(data: &[u8], width: usize, height: usize, format: i32) -> Option<Vec<u8>> {
    let count = width.checked_mul(height)?;
    let each = |size: usize, to_bgra: fn(&[u8]) -> [u8; 4]| -> Option<Vec<u8>> {
        Some(
            data.get(..count.checked_mul(size)?)?
                .chunks_exact(size)
                .flat_map(to_bgra)
                .collect(),
        )
    };
    let blocks = |decode: fn(&[u8], usize, usize, &mut [u32]) -> Result<(), &'static str>| -> Option<Vec<u8>> {
        let mut out = vec![0u32; count];
        decode(data, width, height, &mut out).ok()?;
        Some(out.iter().flat_map(|p| p.to_le_bytes()).collect())
    };
    match format {
        3 => each(3, |p| [p[2], p[1], p[0], 255]),   // RGB24
        4 => each(4, |p| [p[2], p[1], p[0], p[3]]),  // RGBA32
        5 => each(4, |p| [p[3], p[2], p[1], p[0]]),  // ARGB32
        14 => each(4, |p| [p[0], p[1], p[2], p[3]]), // BGRA32
        10 => blocks(texture2ddecoder::decode_bc1),  // DXT1
        12 => blocks(texture2ddecoder::decode_bc3),  // DXT5
        25 => blocks(texture2ddecoder::decode_bc7),  // BC7
        28 | 29 | 64 | 65 => blocks(texture2ddecoder::decode_unity_crunch)
            .or_else(|| blocks(texture2ddecoder::decode_crunch)),
        34 => blocks(texture2ddecoder::decode_etc1), // ETC_RGB4
        45 => blocks(texture2ddecoder::decode_etc2_rgb), // ETC2_RGB
        47 => blocks(texture2ddecoder::decode_etc2_rgba8), // ETC2_RGBA8
        _ => None,
    }
}

/// 짧은 변이 `short_side`를 넘으면 비율을 지키며 줄인다. 원본 여러 칸의 평균을 내므로 작게 줄여도 깨지지 않는다.
/// Unity 텍스처는 아래 줄부터 들어 있어 `bottom_up`이면 뒤집으면서 줄인다. `src`는 `width * height * 4`바이트여야 한다.
pub fn shrink(src: &[u8], width: usize, height: usize, short_side: u32, bottom_up: bool) -> Pixels {
    let (short, min) = (short_side as usize, width.min(height));
    let fit = |side: usize| {
        if min <= short {
            side
        } else {
            (side * short / min).max(1)
        }
    };
    let (w, h) = (fit(width), fit(height));
    let mut bgra = vec![0; w * h * 4];
    for y in 0..h {
        let y0 = y * height / h;
        let y1 = ((y + 1) * height / h).max(y0 + 1);
        for x in 0..w {
            let x0 = x * width / w;
            let x1 = ((x + 1) * width / w).max(x0 + 1);
            let mut sum = [0u64; 3];
            let mut alpha = 0u64;
            for sy in y0..y1 {
                let row = if bottom_up { height - 1 - sy } else { sy } * width;
                for p in src[(row + x0) * 4..(row + x1) * 4].chunks_exact(4) {
                    let a = p[3] as u64;
                    for (s, c) in sum.iter_mut().zip(p) {
                        *s += *c as u64 * a;
                    }
                    alpha += a;
                }
            }
            if alpha > 0 {
                let out = &mut bgra[(y * w + x) * 4..][..4];
                for (o, s) in out.iter_mut().zip(sum) {
                    *o = ((s + alpha / 2) / alpha) as u8;
                }
                out[3] = (alpha / ((y1 - y0) * (x1 - x0)) as u64) as u8;
            }
        }
    }
    Pixels {
        width: w,
        height: h,
        bgra,
    }
}

impl Pixels {
    pub fn to_png(&self) -> Result<Vec<u8>, String> {
        let rgba: Vec<u8> = self
            .bgra
            .chunks_exact(4)
            .flat_map(|p| [p[2], p[1], p[0], p[3]])
            .collect();
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&rgba))
            .map_err(|e| format!("PNG 만들기 실패: {e}"))?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrink_flips_unity_rows_and_keeps_small_images() {
        let source = [1, 2, 3, 255, 4, 5, 6, 255]; // 1x2, 아래 줄부터
        let result = shrink(&source, 1, 2, 112, true);
        assert_eq!(
            result,
            Pixels {
                width: 1,
                height: 2,
                bgra: vec![4, 5, 6, 255, 1, 2, 3, 255]
            }
        );
    }

    #[test]
    fn shrink_averages_without_leaking_transparent_color() {
        let source = [
            200, 100, 50, 255, 0, 255, 0, 0, 200, 100, 50, 255, 0, 255, 0, 0,
        ];
        assert_eq!(shrink(&source, 2, 2, 1, false).bgra, [200, 100, 50, 127]);
    }

    #[test]
    fn shrink_keeps_aspect_ratio() {
        for (width, height, expected) in [
            (1920, 1080, (199, 112)),
            (500, 1000, (112, 224)),
            (100, 90, (100, 90)),
        ] {
            let result = shrink(&vec![0; width * height * 4], width, height, 112, true);
            assert_eq!((result.width, result.height), expected);
        }
    }

    #[test]
    fn decode_orders_channels_and_rejects_short_data() {
        assert_eq!(decode(&[1, 2, 3], 1, 1, 3), Some(vec![3, 2, 1, 255]));
        assert_eq!(decode(&[1, 2, 3, 4], 1, 1, 4), Some(vec![3, 2, 1, 4]));
        assert_eq!(decode(&[1, 2, 3, 4], 1, 1, 5), Some(vec![4, 3, 2, 1]));
        assert_eq!(decode(&[1, 2, 3], 1, 1, 4), None);
        assert_eq!(decode(&[0; 4], 8, 8, 10), None);
        assert_eq!(decode(&[0; 64], 1, 1, 999), None);
        assert_eq!(valid_size(16385, 1), None);
        assert_eq!(valid_size(0, 1), None);
        assert_eq!(valid_size(-1, 4), None);
    }

    #[test]
    fn png_round_trip() {
        let pixels = Pixels {
            width: 1,
            height: 1,
            bgra: vec![10, 20, 30, 40],
        };
        let bytes = pixels.to_png().unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut out = [0; 4];
        reader.next_frame(&mut out).unwrap();
        assert_eq!(out, [30, 20, 10, 40]);
    }
}
