fn main() {
    // SkyLight is a private framework; tell the linker where to find it.
    println!("cargo:rustc-link-search=framework=/System/Library/PrivateFrameworks");
}
