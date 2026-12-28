fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/dingdong.ico");
        // GPUI registers resource #1 on its window class. Use the same group
        // for Explorer, the taskbar, our tray host and reminder balloons.
        winresource::WindowsResource::new()
            .set_icon_with_id("assets/dingdong.ico", "1")
            .set("ProductName", "DingDong")
            .set("FileDescription", "DingDong")
            .compile()
            .expect("embed DingDong application icon");
    }
}
