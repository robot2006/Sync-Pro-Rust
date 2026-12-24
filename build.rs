fn main() {
    if std::path::Path::new("icon.ico").exists() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icon.ico");
        // A fő ablak címsora / taskbar ikon ebből jön.
        res.set("FileDescription", "Sync Pro - Smart Sync Engine");
        res.set("ProductName", "Sync Pro");
        res.set("OriginalFilename", "Sync Pro Rust.exe");
        if let Err(e) = res.compile() {
            println!("cargo:warning={e}");
        }
    }
}
