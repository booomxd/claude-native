//! Gives the program its icon in Explorer and on the taskbar.

fn main() -> std::io::Result<()> {
    println!("cargo::rerun-if-changed=assets/icon.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("ProductName", "Nimblet")
        .set("FileDescription", "Nimblet")
        .compile()
}
