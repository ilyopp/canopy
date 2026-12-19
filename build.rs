fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("FileDescription", "Canopy - nettoyeur de disque");
        res.set("ProductName", "Canopy");
        res.compile().expect("ressource Windows (icône)");
    }
}
