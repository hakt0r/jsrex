fn main() {
    let build_id = std::env::var("JREX_BUILD_ID").unwrap_or_else(|_| "dev".to_string());
    println!("cargo:rustc-env=JREX_BUILD_ID={build_id}");
    println!("cargo:rerun-if-env-changed=JREX_BUILD_ID");
}
