//! Artwork supplied by Home Assistant or the active controller pack.

use super::paint::{self, Canvas};

/// Shared catalog art and area photographs arrive as retained MQTT pixels.
/// Their colours and transparency are preserved.
pub fn visual(p: &mut Canvas, visual: &super::model::Visual, cx: f32, cy: f32, size: f32, opacity: f32) -> bool {
    let Some(art) = visual.shown() else { return false };
    let faded;
    let alpha = if opacity < 0.999 {
        faded = (0..(art.size * art.size) as usize)
            .map(|i| (f32::from(art.alpha.as_ref().map_or(255, |a| a[i])) * opacity.clamp(0.0, 1.0)).round() as u8)
            .collect::<Vec<_>>();
        Some(faded.as_slice())
    } else {
        art.alpha.as_deref()
    };
    paint::picture_over(p, &art.rgb, alpha, art.size, size.round().clamp(1.0, art.size as f32) as u32, cx, cy);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::model::{Art, Pic, Visual};
    use std::sync::Arc;

    #[test]
    fn artwork_requires_supplied_pixels_and_keeps_their_transparency() {
        let mut canvas = paint::canvas(paint::BLACK);
        let empty = canvas.pixmap.data().to_vec();
        assert!(!visual(&mut canvas, &Visual::default(), 240.0, 240.0, 4.0, 1.0));
        assert_eq!(canvas.pixmap.data(), empty);
        let supplied = Visual {
            art: Pic(Some(Arc::new(Art { size: 4, rgb: [255, 0, 0].repeat(16), alpha: Some(vec![255; 16]) }))),
            ..Visual::default()
        };
        assert!(visual(&mut canvas, &supplied, 240.0, 240.0, 4.0, 0.0));
        assert_eq!(canvas.pixmap.data(), empty);
        assert!(visual(&mut canvas, &supplied, 240.0, 240.0, 4.0, 1.0));
        assert_ne!(canvas.pixmap.data(), empty);
    }
}
