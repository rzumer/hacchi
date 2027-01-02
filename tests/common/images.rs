//! The images of ROMs and disks that some tests need, whose paths must be set in environment variables.

use hacchi::disk::{d88, imd};
use hacchi::disk_unit::{Model, Pc8031};
use std::{env, fs};

fn path(variable: &str) -> String {
    env::var(variable).unwrap_or_else(|_| panic!("{variable} must be set to the path of an image"))
}

/// Returns the contents of a ROM.
pub fn read_rom(variable: &str) -> Vec<u8> {
    fs::read(path(variable)).unwrap()
}

/// Returns a disk unit of the given model, with the disk of the image in the given environment variable in its first
/// drive. The firmware is in the `PC_80S31_ROM` environment variable for the PC-80S31, and in `DISK_UNIT_ROM` for the
/// others. The image is in the IMD format if its name ends with `.imd`, and in the D88 format otherwise.
pub fn disk_unit(model: Model, image: &str) -> Pc8031 {
    let firmware = if model == Model::Pc80S31 { "PC_80S31_ROM" } else { "DISK_UNIT_ROM" };
    let path = path(image);
    let image = fs::read(&path).unwrap();
    let disk = if path.to_lowercase().ends_with(".imd") {
        imd::read(&image).unwrap()
    } else {
        d88::read(&image).unwrap()
    };
    let mut unit = Pc8031::new(&read_rom(firmware).try_into().unwrap(), model, false);
    unit.drive(0).unwrap().insert(disk);
    unit
}
