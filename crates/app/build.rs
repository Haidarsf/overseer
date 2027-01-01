fn main() {
    println!("cargo:rerun-if-env-changed=OVERSEER_VERSION");
    tauri_build::build();
}
