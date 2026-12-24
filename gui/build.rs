//! Adds the icon and the name of the program to its executable on Windows.

use std::{env, io};

fn main() -> io::Result<()> {
    println!("cargo::rerun-if-changed=icon.ico");
    if env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut resource = winresource::WindowsResource::new();
        resource.set("ProductName", "Hacchi").set("FileDescription", "Hacchi");
        resource.set_icon_with_id("icon.ico", "1").compile()?;
    }
    Ok(())
}
