//! Defines the name of the program, and adds it to the executable with the icon on Windows.

use std::{env, io};

/// The name of the program, which its code reads from the environment variable `PROGRAM_NAME`.
const NAME: &str = "Hacchi";

fn main() -> io::Result<()> {
    println!("cargo::rerun-if-changed=icon.ico");
    println!("cargo::rustc-env=PROGRAM_NAME={NAME}");
    if env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut resource = winresource::WindowsResource::new();
        resource.set("ProductName", NAME).set("FileDescription", NAME);
        resource.set_icon_with_id("icon.ico", "1").compile()?;
    }
    Ok(())
}
