//! Draw the selected 94-pixel boot atlas at twice its native size.
//! The source rectangle and seven-column frame indexing stay unchanged.
use super::{
    arm::Arm,
    discovery,
    elf::{word, Elf},
};
use crate::{device, nestlocal::Overlay, Result};
use std::collections::BTreeSet;

/// The two compiler schedules of the same native Super G atlas draw. Every
/// instruction is checked, including 94-pixel crops, division by seven and
/// the context's scaled-image call. No firmware addresses are assumed.
const SHAPES: &[(&[u32], usize, usize)] = &[
    (
        &[
            0xe594e0ec, 0xe3022493, 0xe3492249, 0xe5956000, 0xe1a00005, 0xe3a0c05e, 0xe28d4014, 0xe0c12e92, 0xe1a02fce,
            0xe58d4008, 0xe3a04801, 0xe58d4004, 0xe58d4000, 0xe5964060, 0xe081100e, 0xe0622141, 0xe0425182, 0xe001029c,
            0xe3e0202e, 0xe085e00e, 0xe00c0e9c, 0xe58d101c, 0xe281105e, 0xe58d1020, 0xe1a01002, 0xe58dc014, 0xe28cc05e,
            0xe58dc018, 0xe12fff34,
        ],
        10,
        18,
    ),
    (
        &[
            0xe59400ec, 0xe3022493, 0xe3492249, 0xe0c12092, 0xe1a02fc0, 0xe0811000, 0xe0622141, 0xe3a0105e, 0xe042c182,
            0xe0020291, 0xe08cc000, 0xe00c0c91, 0xe58d2018, 0xe282205e, 0xe08c1001, 0xe58dc010, 0xe58d1014, 0xe3a01801,
            0xe5950000, 0xe58d201c, 0xe28d2020, 0xeddd0b04, 0xeddd1b06, 0xe98d0006, 0xe3e0202e, 0xe58d1000, 0xe1a01002,
            0xe5904060, 0xe1a00005, 0xedcd0b08, 0xedcd1b0a, 0xe12fff34,
        ],
        17,
        24,
    ),
];

#[derive(Clone, Copy, Debug)]
pub struct Sites {
    /// File offset of the shared X/Y 16.16 scale constant.
    pub scale: usize,
    /// File offset of the shared centered X/Y destination constant.
    pub position: usize,
}

fn dimensions(data: &[u8]) -> Option<(u32, u32)> {
    (data.len() >= 33 && &data[..8] == b"\x89PNG\r\n\x1a\n" && &data[12..16] == b"IHDR").then(|| {
        (u32::from_be_bytes(data[16..20].try_into().unwrap()), u32::from_be_bytes(data[20..24].try_into().unwrap()))
    })
}

/// Only the explicitly selected enlarged splash requests the matching draw
/// scale. Old bundles, stock artwork and other generations keep their draw.
pub fn requested(artwork: Option<&Overlay>) -> Result<bool> {
    let Some(artwork) = artwork else { return Ok(false) };
    let image = |name| artwork.files.iter().find(|(path, _, _)| path == name).map(|(_, _, bytes)| bytes.as_slice());
    if image(crate::setup::BOOT_ARTWORK_FILES[0]).and_then(dimensions) != Some((188, 188)) {
        return Ok(false);
    }
    if image(crate::setup::BOOT_ARTWORK_FILES[1]).and_then(dimensions) != Some((658, 2256)) {
        return device("enlarged boot artwork requires the unchanged 94-pixel, seven-column atlas");
    }
    Ok(true)
}

/// Find the resource loader by its unique key, then its unwind-bounded draw
/// caller. An unknown compiler schedule or already patched input is refused.
pub fn sites(source: &[u8]) -> Result<Sites> {
    let elf = Elf::parse(source)?;
    let arm = Arm::new(&elf)?;
    let resource = discovery::string_address(&elf, b"supergframes\0")
        .ok_or_else(|| crate::Error::Device("missing unique boot-animation resource".into()))?;
    let loader =
        discovery::unique(discovery::referencing_functions(&elf, &arm, resource), "boot-animation resource loader")?;
    let text = elf.section(".text")?;
    let mut callers = BTreeSet::new();
    for at in (text.address..text.address + text.size as u32).step_by(4) {
        let instruction = elf.read(at)?;
        if instruction >> 24 == 0xeb {
            let target = at.wrapping_add(8).wrapping_add(((((instruction & 0xffffff) << 8) as i32) >> 6) as u32);
            if target == loader {
                if let Some(function) = arm.enclosing(at) {
                    callers.insert(function);
                }
            }
        }
    }
    let mut matches = Vec::new();
    for caller in callers {
        let code = arm.full_code(caller)?;
        for &(shape, scale, position) in SHAPES {
            for window in code.windows(shape.len()) {
                if window.iter().map(|ins| ins.word).eq(shape.iter().copied()) {
                    matches.push(Sites {
                        scale: elf.offset(window[scale].address)?,
                        position: elf.offset(window[position].address)?,
                    });
                }
            }
        }
    }
    match matches.as_slice() {
        [one] => Ok(*one),
        _ => device("boot-animation draw does not have one supported stock shape"),
    }
}

/// Change only scale 1.0 -> 2.0 and centered destination -47 -> -94. Existing
/// undo journals include these ordinary display edits with all other UI edits.
pub fn patch(source: &[u8], output: &mut [u8]) -> Result<()> {
    let sites = sites(source)?;
    let scale = word(source, sites.scale)?;
    let position = word(source, sites.position)?;
    if output.len() < source.len()
        || word(output, sites.scale)? != scale
        || word(output, sites.position)? != position
        || !matches!(scale, 0xe3a04801 | 0xe3a01801)
        || position != 0xe3e0202e
    {
        return device("boot-animation draw changed before its display-only patch");
    }
    output[sites.scale..sites.scale + 4].copy_from_slice(&((scale & !0xff) | 2).to_le_bytes());
    output[sites.position..sites.position + 4].copy_from_slice(&0xe3e0205du32.to_le_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut image = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        image.extend(width.to_be_bytes());
        image.extend(height.to_be_bytes());
        image.resize(33, 0);
        image
    }

    #[test]
    fn only_the_selected_enlarged_splash_with_native_atlas_requests_scaling() {
        assert!(!requested(None).unwrap());
        let mut overlay = Overlay {
            files: vec![
                (crate::setup::BOOT_ARTWORK_FILES[0].into(), 0o644, png(88, 88)),
                (crate::setup::BOOT_ARTWORK_FILES[1].into(), 0o644, png(658, 2256)),
            ],
            directories: Vec::new(),
        };
        assert!(!requested(Some(&overlay)).unwrap());
        overlay.files[0].2 = png(188, 188);
        assert!(requested(Some(&overlay)).unwrap());
        overlay.files[1].2 = png(1316, 4512);
        assert!(requested(Some(&overlay)).is_err());
    }
}
