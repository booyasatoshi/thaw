//! The cards zoomed out while the ring moves between them: the per-pixel
//! work is fledge-pixels' (built for speed), the choices for this unit here.

pub use thaw_pixels::zoom::reach;

fn appearance() {
    let style = super::paint::fledge().then_some(thaw_pixels::zoom::Appearance {
        backdrop: super::paint::face_colour(),
        edge: super::paint::ui_colour(super::paint::BORDER),
        light: true,
        card_scale: 0.82,
    });
    thaw_pixels::zoom::set_appearance(style);
}

pub fn zoomed() -> f32 {
    appearance();
    thaw_pixels::zoom::zoomed()
}

pub fn round(frame: &mut [u8]) {
    appearance();
    thaw_pixels::zoom::round(frame);
}

pub fn shrink(frame: &[u8]) -> super::device::Frame {
    appearance();
    thaw_pixels::zoom::shrink(frame)
}

pub fn compose<'a>(out: &mut [u8], at: f32, z: f32, scale: f32, card: impl Fn(i64) -> Option<&'a [u8]>) {
    appearance();
    thaw_pixels::zoom::compose(out, at, z, scale, card);
}

/// The chosen card's rim and its neighbours' shading (thaw_pixels::zoom::
/// focus): with a soft halo, except on the gen 2, whose core does floating
/// point slowly (it cost 30 ms a frame).
pub fn focus(out: &mut [u8], at: f32, z: f32, accent: Option<[u8; 3]>) {
    appearance();
    thaw_pixels::zoom::focus(
        out,
        at,
        z,
        accent.map(super::paint::ui_colour),
        !super::paint::fledge() && crate::device::current().generation != 2,
    );
}
