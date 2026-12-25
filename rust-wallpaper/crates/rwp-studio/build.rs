fn main() {
    embed_resource::compile("app.rc", embed_resource::NONE).manifest_optional().unwrap();
    // Đổi logo hoặc app.rc thì phải nhúng lại vào exe.
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=sky.ico");
}
