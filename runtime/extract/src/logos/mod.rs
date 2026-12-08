//! The radio station logos and podcast covers from data/ttdb/ui/ttdb_ui.ttpf (export_logos.py of
//! the Python extraction it replaced (in the git history)).
//!
//! The texture indices were found by eye from contact sheets of the pack, or by matching a
//! screenshot with research/tools/find_logo.py (texture names are hashed). They are positions in
//! the pack's ETPF index and are specific to this build of the pack. Most logos are in zlib chunks;
//! The Vault's is BCPack BC7, decoded by bcpack.rs.
//!
//! Writes logos/<slug>.png for every station matched below, logos/podcasts/<show id>.png for
//! podcast covers and logos/extra/<name>.png for station logos not yet matched to an extracted
//! station. content/logos/logos.json (shipped with the player) says which file is which.
pub mod bc7_tables;
pub mod bcn;
pub mod bcpack;
mod bcpack_tables;
pub mod png;
pub mod ttdb;

use crate::util::{log, write_atomic, Fail};
use std::fs;
use std::path::Path;

const STATIONS: [(&str, usize); 25] = [
    ("st_113d74000", 6586), // AfroBank FM
    ("st_11cea9000", 9128), // Back Country Radio
    ("st_1238d0000", 1192), // Circoloco Records Radio
    ("st_13b66d000", 618),  // Cocoteo FM
    ("st_142c16000", 1787), // Dirty South Classics
    ("st_150349000", 4381), // The Vault (BCPack BC7; found by matching a screenshot)
    ("st_160805000", 7528), // Emotion 98.3
    ("st_16d431000", 2400), // Flash FM
    ("st_18184a000", 1717), // Gloriana Blues Radio
    ("st_18a5f8000", 639),  // The Sniper of La Perle (Kodak Black cover; found by matching a screenshot)
    ("st_19296d000", 9926), // Honey FM
    ("st_1ac875000", 8687), // Kaleidoscope FM
    ("st_1b3219000", 7221), // Leonida Jazz Radio
    ("st_1dec2e000", 714),  // Radio La Ola
    ("st_1eb2fe000", 7718), // Radio On-U
    ("st_1f8e04000", 623),  // Stockyard FM
    ("st_202996000", 5897), // Symphony FM
    ("st_20bc8f000", 6408), // The Chamber 106.6
    ("st_218379000", 881),  // The Wipe
    ("st_222587000", 449),  // V-Rock
    ("st_235918000", 8452), // Vice City Rap Radio
    ("st_24b045000", 7524), // Vice City FM
    ("st_25fd5b000", 1228), // WKTT Talk Radio
    ("st_26c415000", 2601), // Worldwide FM
    ("st_1d154c000", 9418), // Drunk Kings (N.O.R.E. & DJ EFN)
];

/// Podcast covers, keyed by show id in podcasts.json. Shows not listed get a generated tile.
const PODCASTS: [(&str, usize); 5] = [
    ("drunk-kings", 9418),
    ("final-act", 1584),
    ("safe-trap", 5679),
    ("fuck-marry-murder", 2586),
    ("vice-city-history", 8206), // "Vice City True Stories"; matched by theme, not confirmed
];

/// Station or show logos with no matching station folder yet.
const EXTRA: [(&str, usize); 2] = [("bodega_the_dj", 9268), ("early_af", 3686)];

/// Write every logo into <root>/logos.
pub fn export(pack_path: &Path, root: &Path, progress: &mut dyn FnMut(f64, &str)) -> Result<usize, Fail> {
    let pack = ttdb::Pack::open(pack_path)?;
    let out = root.join("logos");
    fs::create_dir_all(out.join("extra"))?;
    fs::create_dir_all(out.join("podcasts"))?;
    let total = STATIONS.len() + PODCASTS.len() + EXTRA.len();
    let mut done = 0;
    let mut written = 0;
    for (list, sub) in [(&STATIONS[..], ""), (&PODCASTS[..], "podcasts"), (&EXTRA[..], "extra")] {
        for &(key, ti) in list {
            done += 1;
            progress(done as f64 / total as f64, &format!("{done} of {total} logos"));
            let Some(t) = pack.textures.get(ti) else {
                log(format!("not in the texture pack: {key} {ti}"));
                continue;
            };
            let Some(im) = pack.image(t)? else {
                log(format!("not decodable: {key} {ti}"));
                continue;
            };
            let rel = ["logos", sub, &format!("{key}.png")].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("/");
            let path = rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s));
            write_atomic(&path, &png::encode(&im))?;
            written += 1;
            log(format!("{rel} (texture {ti}, {}x{})", im.w, im.h));
        }
    }
    log(format!("{written} logos exported"));
    Ok(written)
}

/// Write chosen textures as PNG (`radio_extract dump-textures`): <out dir>/tex_NNNNN.png.
pub fn dump(pack_path: &Path, out: &Path, indices: &[usize]) -> Result<(), Fail> {
    let pack = ttdb::Pack::open(pack_path)?;
    fs::create_dir_all(out)?;
    for &i in indices {
        let im = match pack.textures.get(i) {
            Some(t) => pack.image(t)?,
            None => None,
        };
        match im {
            Some(im) => write_atomic(&out.join(format!("tex_{i:05}.png")), &png::encode(&im))?,
            None => log(format!("{i} not decodable")),
        }
    }
    Ok(())
}
