//! Optional private stock fixtures for the ordinary enlarged boot drawing.
use std::path::PathBuf;
use unfr0zen_core::nlclient::{boot_animation, Patch};

fn samples() -> Vec<PathBuf> {
    let Some(paths) = std::env::var_os("NLCLIENT_BOOT_FIRMWARE") else { return Vec::new() };
    let files: Vec<_> = std::env::split_paths(&paths).collect();
    assert!(!files.is_empty(), "NLCLIENT_BOOT_FIRMWARE has no private stock fixtures");
    files
}

#[test]
fn boot_animation_only_changes_scale_and_position_and_undoes_exactly() {
    for file in samples() {
        let source = std::fs::read(&file).unwrap();
        let sites = boot_animation::sites(&source).unwrap_or_else(|error| panic!("{}: {error}", file.display()));
        let mut output = source.clone();
        boot_animation::patch(&source, &mut output).unwrap();
        let changed: Vec<_> = source
            .chunks_exact(4)
            .zip(output.chunks_exact(4))
            .enumerate()
            .filter_map(|(index, (before, after))| (before != after).then_some(index * 4))
            .collect();
        let mut expected = vec![sites.scale, sites.position];
        expected.sort_unstable();
        assert_eq!(changed, expected);
        let original_scale = u32::from_le_bytes(source[sites.scale..sites.scale + 4].try_into().unwrap());
        assert_eq!(
            u32::from_le_bytes(output[sites.scale..sites.scale + 4].try_into().unwrap()),
            (original_scale & !255) | 2
        );
        assert_eq!(&output[sites.position..sites.position + 4], &0xe3e0205du32.to_le_bytes());
        let journal = Patch::parse(&Patch::journal(&source, &output).unwrap()).unwrap();
        assert_eq!(journal.apply(&source, false).unwrap(), output);
        assert_eq!(journal.apply(&output, true).unwrap(), source);
        assert!(boot_animation::sites(&output).is_err(), "Already enlarged input must not double again");
        let mut changed_input = source.clone();
        changed_input[sites.scale..sites.scale + 4].copy_from_slice(&0xe1a00000u32.to_le_bytes());
        let mut untouched = changed_input.clone();
        assert!(boot_animation::patch(&changed_input, &mut untouched).is_err());
        assert_eq!(untouched, changed_input, "Unknown input must stay byte-for-byte untouched");
        let mut conflict = source.clone();
        conflict[sites.position] ^= 1;
        let before = conflict.clone();
        assert!(boot_animation::patch(&source, &mut conflict).is_err());
        assert_eq!(conflict, before, "Conflicting output must not receive a partial patch");
    }
}
