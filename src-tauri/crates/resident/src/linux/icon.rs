//! Tray pixmaps: the app icon and the progress ring of `desktop/src/tray-icon.ts`.

use ksni::Icon;

const SIZE: usize = 44;
const RING_WIDTH: f64 = 7.0;
static APP_ICON: &[u8] = include_bytes!("../../../../../desktop/resources/icon.png");

/// A ring filled clockwise from 12 o'clock up to `progress` (0–1). ARGB, not premultiplied.
pub fn ring(progress: f64, [red, green, blue]: [u8; 3], dimmed: bool) -> Icon {
    let outer = SIZE as f64 / 2.0 - 1.0;
    let inner = outer - RING_WIDTH;
    let mut data = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f64 + 0.5 - SIZE as f64 / 2.0;
            let dy = y as f64 + 0.5 - SIZE as f64 / 2.0;
            let distance = dx.hypot(dy);
            let coverage = (outer - distance + 0.5).clamp(0.0, 1.0) * (distance - inner + 0.5).clamp(0.0, 1.0);
            let turn = dx.atan2(-dy).rem_euclid(std::f64::consts::TAU) / std::f64::consts::TAU;
            let strength = match turn <= progress {
                true if dimmed => 0.55,
                true => 1.0,
                false => 0.3,
            };
            data.extend([(255.0 * coverage * strength).round() as u8, red, green, blue]);
        }
    }
    Icon { width: SIZE as i32, height: SIZE as i32, data }
}

/// The app icon scaled down to the tray size, or `None` if the PNG can't be read.
pub fn app() -> Option<Icon> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(APP_ICON)).read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    let (width, height) = (info.width as usize, info.height as usize);
    let mut data = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let mut sum = [0u64; 4];
            let mut count = 0;
            for row in y * height / SIZE..(y + 1) * height / SIZE {
                for column in x * width / SIZE..(x + 1) * width / SIZE {
                    let pixel = &pixels[(row * width + column) * 4..][..4];
                    let alpha = u64::from(pixel[3]);
                    for channel in 0..3 {
                        sum[channel] += u64::from(pixel[channel]) * alpha;
                    }
                    sum[3] += alpha;
                    count += 1;
                }
            }
            let color = |channel: usize| sum[channel].checked_div(sum[3]).unwrap_or(0) as u8;
            data.extend([(sum[3] / count.max(1)) as u8, color(0), color(1), color(2)]);
        }
    }
    Some(Icon { width: SIZE as i32, height: SIZE as i32, data })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    const COLOR: [u8; 3] = [1, 2, 3];

    fn alpha(icon: &Icon, x: usize, y: usize) -> u8 {
        icon.data[(y * SIZE + x) * 4]
    }

    #[test]
    fn fills_the_ring_clockwise_from_the_top() {
        let (right, left, middle) = ((SIZE - 5, SIZE / 2), (4, SIZE / 2), (SIZE / 2, SIZE / 2));
        let half = ring(0.5, COLOR, false);
        assert_eq!(half.data.len(), SIZE * SIZE * 4);
        assert_eq!(alpha(&half, right.0, right.1), 255);
        assert_eq!(alpha(&half, left.0, left.1), 77);
        assert_eq!(alpha(&half, middle.0, middle.1), 0);
        assert_eq!(alpha(&ring(0.5, COLOR, true), right.0, right.1), 140);
    }

    #[test]
    fn scales_the_app_icon_to_the_tray_size() {
        let icon = app().expect("app icon");
        assert_eq!((icon.width, icon.height, icon.data.len()), (SIZE as i32, SIZE as i32, SIZE * SIZE * 4));
        assert!(icon.data.chunks(4).any(|pixel| pixel[0] == 255));
    }
}
